//! The notification channel contract (discovery §12.6): exactly one
//! backend is instantiated per process — the local JSONL sink by default,
//! the generic webhook when selected. Both implementations are always
//! compiled and tested; neither ever logs a URL or credential.

use std::fmt;
use std::future::Future;
use std::io::Write;
use std::path::PathBuf;
use std::pin::Pin;
use std::time::Duration;

use crate::config::{ChannelKind, Config};
use crate::event::AlertEvent;

/// A delivery failure. The message is constructed from error
/// classification only — never from `Display` of an underlying error that
/// could embed a URL or credential.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChannelError(pub String);

impl fmt::Display for ChannelError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for ChannelError {}

/// Object-safe async delivery (boxed-future dispatch, the workspace's
/// `LedgerFuture` precedent).
pub type DeliverFuture<'a> = Pin<Box<dyn Future<Output = Result<(), ChannelError>> + Send + 'a>>;

/// One alert delivery backend.
pub trait AlertChannel: Send + Sync {
    /// The selected backend's wire name for the cycle log.
    fn kind(&self) -> ChannelKind;
    /// Delivers one event. Success means the backend durably accepted it.
    fn deliver<'a>(&'a self, event: &'a AlertEvent) -> DeliverFuture<'a>;
}

/// Default channel: appends one compact serialized JSON event per line to
/// the alerts sink file.
pub struct LocalJsonlSink {
    path: PathBuf,
}

impl LocalJsonlSink {
    #[must_use]
    pub fn new(path: PathBuf) -> Self {
        Self { path }
    }
}

impl AlertChannel for LocalJsonlSink {
    fn kind(&self) -> ChannelKind {
        ChannelKind::Local
    }

    fn deliver<'a>(&'a self, event: &'a AlertEvent) -> DeliverFuture<'a> {
        Box::pin(async move {
            let mut file = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(&self.path)
                .map_err(|error| {
                    ChannelError(format!("local sink open failed: {}", error.kind()))
                })?;
            writeln!(file, "{}", event.to_line()).map_err(|error| {
                ChannelError(format!("local sink append failed: {}", error.kind()))
            })
        })
    }
}

/// Optional channel: one compact `salsa-alert.v1` JSON object per HTTP
/// POST with `Content-Type: application/json`; any 2xx response is
/// success. The URL is a secret and never appears in diagnostics.
pub struct WebhookSink {
    client: reqwest::Client,
    url: String,
}

impl WebhookSink {
    /// Builds the sink with the configured per-request timeout.
    ///
    /// # Errors
    ///
    /// A URL-free [`ChannelError`] when the HTTP client cannot be built.
    pub fn new(url: String, timeout_secs: u64) -> Result<Self, ChannelError> {
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(timeout_secs))
            .build()
            .map_err(|_| ChannelError("webhook client construction failed".to_owned()))?;
        Ok(Self { client, url })
    }
}

impl AlertChannel for WebhookSink {
    fn kind(&self) -> ChannelKind {
        ChannelKind::Webhook
    }

    fn deliver<'a>(&'a self, event: &'a AlertEvent) -> DeliverFuture<'a> {
        Box::pin(async move {
            let response = self
                .client
                .post(&self.url)
                .header(reqwest::header::CONTENT_TYPE, "application/json")
                .body(event.to_line())
                .send()
                .await
                .map_err(|error| {
                    // Classification only: reqwest `Display` embeds the URL.
                    let reason = if error.is_timeout() {
                        "timeout"
                    } else if error.is_connect() {
                        "connection error"
                    } else {
                        "request error"
                    };
                    ChannelError(format!("webhook delivery failed: {reason}"))
                })?;
            if response.status().is_success() {
                Ok(())
            } else {
                Err(ChannelError(format!(
                    "webhook delivery failed: HTTP {}",
                    response.status().as_u16()
                )))
            }
        })
    }
}

/// Instantiates exactly the one configured backend (discovery §12.6):
/// there is no fan-out path, and in webhook mode the local sink is never
/// constructed.
///
/// # Errors
///
/// A URL-free [`ChannelError`] when the webhook client cannot be built.
pub fn build(config: &Config) -> Result<Box<dyn AlertChannel>, ChannelError> {
    match config.channel {
        ChannelKind::Local => Ok(Box::new(LocalJsonlSink::new(config.alerts_path.clone()))),
        ChannelKind::Webhook => {
            let url = config
                .webhook_url
                .clone()
                .ok_or_else(|| ChannelError("webhook channel without URL".to_owned()))?;
            Ok(Box::new(WebhookSink::new(
                url,
                config.webhook_timeout_secs,
            )?))
        }
    }
}
