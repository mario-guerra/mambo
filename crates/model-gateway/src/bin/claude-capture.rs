//! Dev-only Claude Code wire-capture listener (SALSA-3-31 Phase A).
//!
//! Binds a loopback-only HTTP listener for the operator capture procedure
//! (`docs/reports/phase-3/SALSA-3-31-capture-procedure.md`). Every incoming
//! request is recorded as a numbered fixture pair in `--out-dir`:
//!
//! - `claude-<pin>-req-NNN.meta.txt`: method, path, query, the status the
//!   listener answered, then every header in arrival order with the values
//!   of credential headers (`authorization`, `x-api-key`,
//!   `proxy-authorization`) replaced by `[REDACTED]`. The header NAMES are
//!   preserved so the capture proves which auth transport the runtime used.
//! - `claude-<pin>-req-NNN.body.json` (or `.body.txt` when the request
//!   content type is not JSON): the exact body bytes, unmodified, directly
//!   consumable via `include_str!` the same way the Codex capture fixture
//!   (`tests/fixtures/codex-0.171.0-responses-request.json`) is.
//!
//! `POST /v1/messages` (any query) is answered with a hand-authored
//! Anthropic Messages SSE turn (full event sequence including `ping`, a
//! terminal `message_stop`, and authoritative usage fields) so the pinned
//! runtime can complete a turn. The reply is configurable via `--sse-file`.
//! Every non-enumerated path is answered 404 AND recorded: out-of-
//! enumeration traffic must be visible, never silent.
//!
//! Existing workspace dependencies only (ticket SALSA-3-31 §5): axum,
//! tokio, and the model-gateway library for the runtime pin constant.

use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use axum::Router;
use axum::extract::{Request, State};
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode, Uri, header};
use axum::response::{IntoResponse, Response};

use model_gateway::wire_profile::CLAUDE_RUNTIME_PIN;

/// Upper bound on a recorded request body; a capture turn is far smaller.
const BODY_LIMIT: usize = 64 * 1024 * 1024;

/// Default listener port; the capture procedure doc names this value.
const DEFAULT_PORT: u16 = 4010;

/// Header names whose VALUES are redacted in recorded fixtures. Names are
/// kept so the capture proves which credential transport the runtime used.
const REDACTED_HEADER_NAMES: &[&str] = &["authorization", "x-api-key", "proxy-authorization"];
const REDACTED_VALUE: &str = "[REDACTED]";

/// Hand-authored Anthropic Messages SSE reply: the full event sequence the
/// runtime requires (ticket SALSA-3-31 §1b), including `ping`, a terminal
/// `message_stop`, and authoritative usage fields (`input_tokens` on
/// `message_start`, final `output_tokens` on `message_delta`). Override
/// with `--sse-file` if the pinned runtime rejects this shape.
const DEFAULT_SSE: &str = r#"event: message_start
data: {"type":"message_start","message":{"id":"msg_claude_capture_fixture_001","type":"message","role":"assistant","model":"claude-opus-4-5-20251101","content":[],"stop_reason":null,"stop_sequence":null,"usage":{"input_tokens":64,"cache_creation_input_tokens":0,"cache_read_input_tokens":0,"output_tokens":1}}}

event: content_block_start
data: {"type":"content_block_start","index":0,"content_block":{"type":"text","text":""}}

event: ping
data: {"type":"ping"}

event: content_block_delta
data: {"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"CAPTURE OK"}}

event: content_block_stop
data: {"type":"content_block_stop","index":0}

event: message_delta
data: {"type":"message_delta","delta":{"stop_reason":"end_turn","stop_sequence":null},"usage":{"output_tokens":5}}

event: message_stop
data: {"type":"message_stop"}

"#;

const USAGE: &str = "usage: claude-capture [--port <u16>] [--out-dir <dir>] [--sse-file <path>]";

struct CaptureState {
    out_dir: PathBuf,
    sse_body: String,
    sequence: AtomicU64,
}

struct Args {
    port: u16,
    out_dir: PathBuf,
    sse_file: Option<PathBuf>,
}

fn parse_args(mut raw: impl Iterator<Item = String>) -> Result<Args, String> {
    let mut args = Args {
        port: DEFAULT_PORT,
        out_dir: PathBuf::from("claude-capture-out"),
        sse_file: None,
    };
    while let Some(flag) = raw.next() {
        let mut value = |name: &str| raw.next().ok_or(format!("{name} requires a value"));
        match flag.as_str() {
            "--port" => {
                args.port = value("--port")?
                    .parse()
                    .map_err(|error| format!("--port: {error}"))?;
            }
            "--out-dir" => args.out_dir = PathBuf::from(value("--out-dir")?),
            "--sse-file" => args.sse_file = Some(PathBuf::from(value("--sse-file")?)),
            other => return Err(format!("unknown argument {other:?}\n{USAGE}")),
        }
    }
    Ok(args)
}

/// Render the recorded request metadata: method, path, query, the status
/// the listener answered, then every header with credential values
/// redacted. Header names arrive lowercased from the HTTP layer.
fn render_meta(method: &Method, uri: &Uri, headers: &HeaderMap, responded: u16) -> String {
    let mut meta = format!(
        "method: {method}\npath: {}\nquery: {}\nresponded: {responded}\n\n",
        uri.path(),
        uri.query().unwrap_or("")
    );
    for (name, value) in headers {
        let rendered = if REDACTED_HEADER_NAMES.contains(&name.as_str()) {
            REDACTED_VALUE
        } else {
            value.to_str().unwrap_or("[NON-UTF8 VALUE]")
        };
        meta.push_str(name.as_str());
        meta.push_str(": ");
        meta.push_str(rendered);
        meta.push('\n');
    }
    meta
}

/// Write the numbered fixture pair; the body file keeps the exact bytes.
fn record(
    out_dir: &Path,
    sequence: u64,
    meta: &str,
    body: &[u8],
    content_type: Option<&HeaderValue>,
) -> std::io::Result<()> {
    let prefix = format!("claude-{CLAUDE_RUNTIME_PIN}-req-{sequence:03}");
    let body_extension = if content_type
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| value.contains("json"))
    {
        "json"
    } else {
        "txt"
    };
    std::fs::write(out_dir.join(format!("{prefix}.meta.txt")), meta)?;
    std::fs::write(
        out_dir.join(format!("{prefix}.body.{body_extension}")),
        body,
    )
}

async fn capture(State(state): State<Arc<CaptureState>>, request: Request) -> Response {
    let (parts, body) = request.into_parts();
    let body = match axum::body::to_bytes(body, BODY_LIMIT).await {
        Ok(bytes) => bytes,
        Err(error) => {
            eprintln!("claude-capture: failed to read a request body: {error}");
            return StatusCode::BAD_REQUEST.into_response();
        }
    };
    let enumerated = parts.method == Method::POST && parts.uri.path() == "/v1/messages";
    let responded = if enumerated { 200 } else { 404 };
    let sequence = state.sequence.fetch_add(1, Ordering::SeqCst);
    let meta = render_meta(&parts.method, &parts.uri, &parts.headers, responded);
    if let Err(error) = record(
        &state.out_dir,
        sequence,
        &meta,
        &body,
        parts.headers.get(header::CONTENT_TYPE),
    ) {
        eprintln!("claude-capture: failed to record request {sequence:03}: {error}");
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    }
    println!(
        "claude-capture: req-{sequence:03} {} {} -> {responded} (recorded)",
        parts.method,
        parts
            .uri
            .path_and_query()
            .map_or_else(|| parts.uri.path().to_owned(), ToString::to_string),
    );
    if enumerated {
        (
            StatusCode::OK,
            [(header::CONTENT_TYPE, "text/event-stream; charset=utf-8")],
            state.sse_body.clone(),
        )
            .into_response()
    } else {
        (
            StatusCode::NOT_FOUND,
            "claude-capture: non-enumerated path (recorded)",
        )
            .into_response()
    }
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args = parse_args(std::env::args().skip(1))?;
    std::fs::create_dir_all(&args.out_dir)?;
    let sse_body = match &args.sse_file {
        Some(path) => std::fs::read_to_string(path)?,
        None => DEFAULT_SSE.to_owned(),
    };
    let state = Arc::new(CaptureState {
        out_dir: args.out_dir.clone(),
        sse_body,
        sequence: AtomicU64::new(1),
    });
    let router = Router::new().fallback(capture).with_state(state);
    // Loopback only, by construction; re-verified after bind.
    let addr = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), args.port);
    let listener = tokio::net::TcpListener::bind(addr).await?;
    let local_addr = listener.local_addr()?;
    if !local_addr.ip().is_loopback() {
        return Err(format!("refusing non-loopback bind {local_addr}").into());
    }
    println!(
        "claude-capture: pinned runtime {CLAUDE_RUNTIME_PIN}; listening on http://{local_addr}; recording to {}",
        args.out_dir.display()
    );
    axum::serve(listener, router).await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redacts_credential_header_values_but_keeps_their_names() {
        let mut headers = HeaderMap::new();
        headers.insert(
            header::AUTHORIZATION,
            HeaderValue::from_static("Bearer inert-placeholder"),
        );
        headers.insert("x-api-key", HeaderValue::from_static("inert-key"));
        headers.insert("anthropic-version", HeaderValue::from_static("2023-06-01"));
        let uri: Uri = "/v1/messages?beta=true".parse().expect("valid uri");
        let meta = render_meta(&Method::POST, &uri, &headers, 200);
        assert!(
            meta.starts_with(
                "method: POST\npath: /v1/messages\nquery: beta=true\nresponded: 200\n\n"
            )
        );
        assert!(meta.contains("authorization: [REDACTED]\n"));
        assert!(meta.contains("x-api-key: [REDACTED]\n"));
        assert!(meta.contains("anthropic-version: 2023-06-01\n"));
        assert!(!meta.contains("inert-placeholder"));
        assert!(!meta.contains("inert-key"));
    }

    #[test]
    fn default_sse_reply_carries_the_required_event_sequence() {
        for event in [
            "event: message_start",
            "event: content_block_start",
            "event: ping",
            "event: content_block_delta",
            "event: content_block_stop",
            "event: message_delta",
            "event: message_stop",
        ] {
            assert!(DEFAULT_SSE.contains(event), "missing {event}");
        }
        assert!(DEFAULT_SSE.contains("\"input_tokens\":64"));
        assert!(DEFAULT_SSE.contains("\"output_tokens\":5"));
        assert!(DEFAULT_SSE.ends_with("data: {\"type\":\"message_stop\"}\n\n"));
    }

    #[test]
    fn parses_arguments_and_rejects_unknown_flags() {
        let args = parse_args(
            [
                "--port",
                "4010",
                "--out-dir",
                "/tmp/x",
                "--sse-file",
                "/tmp/sse.txt",
            ]
            .into_iter()
            .map(str::to_owned),
        )
        .expect("valid arguments");
        assert_eq!(args.port, 4010);
        assert_eq!(args.out_dir, PathBuf::from("/tmp/x"));
        assert_eq!(args.sse_file, Some(PathBuf::from("/tmp/sse.txt")));
        assert!(parse_args(["--nope".to_owned()].into_iter()).is_err());
        assert!(parse_args(["--port".to_owned()].into_iter()).is_err());
    }
}
