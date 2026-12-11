//! SALSA-3-42 plumbing — the PostgreSQL-backed [`TranscriptStore`] the
//! execution wiring hands to the stage runner.
//!
//! One dedicated `tokio_postgres` connection per stage attempt (opened
//! lazily at workload start, only for probabilistic stages), writing
//! append-only `stage_transcripts` rows. Everything here is fire-and-
//! forget by construction: an open failure yields `None` (capture
//! disabled, stage untouched), and a write failure surfaces only through
//! the runner's degradation span event. Rows are observability, never
//! evidence — no hash linkage, prunable (ADR-0002 posture).

use stage_runner::adapters::StageIdentityValues;
use stage_runner::transcript::{TranscriptSink, TranscriptStore};

/// One redacted chunk insert. `request_id`/`stage_id` are TEXT by schema
/// design (matching `model_gateway_attribution`); `captured_at` defaults
/// to the database clock. Idempotent under the (request, stage, seq) key:
/// a control-plane retry of the same stage attempt replays the same
/// chunks, and observability rows must never fail the retry.
const APPEND_SQL: &str = "INSERT INTO stage_transcripts \
     (request_id, stage_id, seq, content) VALUES ($1, $2, $3, $4) \
     ON CONFLICT (request_id, stage_id, seq) DO NOTHING";

/// The production transcript store: connects per opened stage sink using
/// the factory-writer URL the execution runtime already resolved.
pub struct PostgresTranscripts {
    handle: tokio::runtime::Handle,
    database_url: String,
}

impl PostgresTranscripts {
    #[must_use]
    pub fn new(handle: tokio::runtime::Handle, database_url: String) -> Self {
        Self {
            handle,
            database_url,
        }
    }
}

impl TranscriptStore for PostgresTranscripts {
    /// Opens the per-stage sink. Best-effort by contract: a connection
    /// failure logs one diagnostic (no URL, no credentials) and returns
    /// `None`, degrading to the pre-transcript behavior.
    ///
    /// Callers are off the async executor (the runner thread inside
    /// `block_in_place`), so blocking on the shared handle is sound; the
    /// sink itself is only ever driven from the supervisor's drain thread.
    fn open(&mut self, identity: &StageIdentityValues) -> Option<Box<dyn TranscriptSink>> {
        let connected = self.handle.block_on(tokio_postgres::connect(
            &self.database_url,
            tokio_postgres::NoTls,
        ));
        match connected {
            Ok((client, connection)) => {
                self.handle.spawn(async move {
                    let _ = connection.await;
                });
                Some(Box::new(PostgresTranscriptSink {
                    handle: self.handle.clone(),
                    client,
                    request_id: identity.request_id.clone(),
                    stage_id: identity.stage_id.clone(),
                }))
            }
            Err(error) => {
                eprintln!(
                    "stage transcript capture disabled for stage {}: connect failed: {error}",
                    identity.stage_id
                );
                None
            }
        }
    }
}

struct PostgresTranscriptSink {
    handle: tokio::runtime::Handle,
    client: tokio_postgres::Client,
    request_id: String,
    stage_id: String,
}

impl TranscriptSink for PostgresTranscriptSink {
    fn append(&mut self, seq: i64, content: &str) -> Result<(), String> {
        self.handle
            .block_on(self.client.execute(
                APPEND_SQL,
                &[&self.request_id, &self.stage_id, &seq, &content],
            ))
            .map(|_| ())
            .map_err(|error| error.to_string())
    }
}
