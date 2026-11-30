//! Offline channel-backend suite (discovery §12.6/§12.10): webhook wire
//! format against a loopback listener, failure classification without
//! URL leakage, and one-channel-per-process exclusivity.

mod common;

use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::mpsc;
use std::time::Duration;

use alerter::channel::{self, AlertChannel, WebhookSink};
use alerter::config::{ChannelKind, Config};
use alerter::event::{AlertEvent, CHAIN_BROKEN, Check, EventKind};
use chrono::{TimeZone, Utc};
use common::scratch_dir;
use serde_json::json;

fn sample_event() -> AlertEvent {
    AlertEvent::new(
        EventKind::Fired,
        CHAIN_BROKEN,
        Check::Chain,
        Utc.with_ymd_and_hms(2026, 11, 30, 12, 0, 0).unwrap(),
        json!({"seq": 7}),
    )
}

struct CapturedRequest {
    content_type: String,
    body: Vec<u8>,
}

/// A one-shot loopback HTTP listener that captures the request and
/// answers with the given status line.
fn one_shot_listener(status_line: &'static str) -> (u16, mpsc::Receiver<CapturedRequest>) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
    let port = listener.local_addr().unwrap().port();
    let (sender, receiver) = mpsc::channel();
    std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().expect("accept");
        let mut raw = Vec::new();
        let mut buffer = [0_u8; 4096];
        let (headers_end, content_length) = loop {
            let read = stream.read(&mut buffer).expect("read request");
            raw.extend_from_slice(&buffer[..read]);
            if let Some(position) = raw.windows(4).position(|window| window == b"\r\n\r\n") {
                let header_text = String::from_utf8_lossy(&raw[..position]).into_owned();
                let content_length = header_text
                    .lines()
                    .find_map(|line| {
                        line.to_ascii_lowercase()
                            .strip_prefix("content-length:")
                            .map(|value| value.trim().parse::<usize>().unwrap())
                    })
                    .unwrap_or(0);
                break (position + 4, content_length);
            }
        };
        while raw.len() < headers_end + content_length {
            let read = stream.read(&mut buffer).expect("read body");
            raw.extend_from_slice(&buffer[..read]);
        }
        let header_text = String::from_utf8_lossy(&raw[..headers_end]).into_owned();
        let content_type = header_text
            .lines()
            .find_map(|line| {
                line.to_ascii_lowercase()
                    .strip_prefix("content-type:")
                    .map(|value| value.trim().to_owned())
            })
            .unwrap_or_default();
        let body = raw[headers_end..headers_end + content_length].to_vec();
        write!(stream, "{status_line}\r\ncontent-length: 0\r\n\r\n").expect("respond");
        stream.flush().ok();
        sender.send(CapturedRequest { content_type, body }).ok();
    });
    (port, receiver)
}

#[tokio::test]
async fn webhook_posts_the_exact_event_line_as_json() {
    let (port, receiver) = one_shot_listener("HTTP/1.1 200 OK");
    let sink = WebhookSink::new(format!("http://127.0.0.1:{port}/hook"), 5).unwrap();
    let event = sample_event();
    sink.deliver(&event).await.expect("2xx is success");
    let request = receiver.recv_timeout(Duration::from_secs(5)).unwrap();
    assert_eq!(request.content_type, "application/json");
    assert_eq!(
        request.body,
        event.to_line().into_bytes(),
        "body is exactly the event line"
    );
}

#[tokio::test]
async fn webhook_treats_non_2xx_as_failure_without_leaking_the_url() {
    let (port, _receiver) = one_shot_listener("HTTP/1.1 500 Internal Server Error");
    let sink = WebhookSink::new(format!("http://127.0.0.1:{port}/hook"), 5).unwrap();
    let error = sink.deliver(&sample_event()).await.unwrap_err();
    assert_eq!(error.0, "webhook delivery failed: HTTP 500");
    assert!(!error.0.contains("127.0.0.1"), "no URL in diagnostics");
}

#[tokio::test]
async fn webhook_classifies_connection_failures_without_leaking_the_url() {
    // Nothing listens on this port: TCP connect is refused immediately.
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    drop(listener);
    let sink = WebhookSink::new(format!("http://127.0.0.1:{port}/hook"), 1).unwrap();
    let error = sink.deliver(&sample_event()).await.unwrap_err();
    assert!(
        error.0.starts_with("webhook delivery failed: "),
        "classified: {}",
        error.0
    );
    assert!(!error.0.contains("127.0.0.1"), "no URL in diagnostics");
    assert!(!error.0.contains("/hook"), "no path in diagnostics");
}

fn config_with(vars: &[(&str, String)]) -> Config {
    let map: HashMap<String, String> = vars
        .iter()
        .map(|(key, value)| ((*key).to_owned(), value.clone()))
        .collect();
    Config::from_vars(&map).expect("valid config")
}

#[tokio::test]
async fn webhook_mode_never_writes_the_local_alerts_sink() {
    let dir = scratch_dir("one-channel-webhook");
    let alerts_path = dir.join("alerts.jsonl");
    let (port, receiver) = one_shot_listener("HTTP/1.1 204 No Content");
    let config = config_with(&[
        (
            "FACTORY_WRITER_DATABASE_URL",
            "postgres://factory_writer:secret@127.0.0.1:1/void".to_owned(),
        ),
        ("SALSA_ALERTER_CHANNEL", "webhook".to_owned()),
        (
            "SALSA_ALERTER_WEBHOOK_URL",
            format!("http://127.0.0.1:{port}/hook"),
        ),
        (
            "SALSA_ALERTER_ALERTS_PATH",
            alerts_path.to_string_lossy().into_owned(),
        ),
        (
            "SALSA_ALERTER_STATE_PATH",
            dir.join("state.jsonl").to_string_lossy().into_owned(),
        ),
    ]);
    let channel = channel::build(&config).expect("build webhook channel");
    assert_eq!(channel.kind(), ChannelKind::Webhook);
    channel.deliver(&sample_event()).await.expect("deliver");
    receiver.recv_timeout(Duration::from_secs(5)).unwrap();
    assert!(
        !alerts_path.exists(),
        "exactly one channel: webhook mode must never create alerts.jsonl"
    );
}

#[tokio::test]
async fn local_default_appends_event_lines_to_the_alerts_sink() {
    let dir = scratch_dir("one-channel-local");
    let alerts_path = dir.join("alerts.jsonl");
    let config = config_with(&[
        (
            "FACTORY_WRITER_DATABASE_URL",
            "postgres://factory_writer:secret@127.0.0.1:1/void".to_owned(),
        ),
        (
            "SALSA_ALERTER_ALERTS_PATH",
            alerts_path.to_string_lossy().into_owned(),
        ),
        (
            "SALSA_ALERTER_STATE_PATH",
            dir.join("state.jsonl").to_string_lossy().into_owned(),
        ),
    ]);
    let channel = channel::build(&config).expect("build local channel");
    assert_eq!(channel.kind(), ChannelKind::Local);
    let event = sample_event();
    channel.deliver(&event).await.expect("deliver");
    channel.deliver(&event).await.expect("deliver again");
    let contents = std::fs::read_to_string(&alerts_path).unwrap();
    let lines: Vec<&str> = contents.lines().collect();
    assert_eq!(lines.len(), 2);
    assert_eq!(lines[0], event.to_line());
    assert_eq!(lines[1], event.to_line());
}
