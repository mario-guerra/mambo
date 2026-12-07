//! MAMBO-6-01 (gap #92) — planning-plane live transcripts: the gateway
//! boundary tee.
//!
//! Planning stages run in-process through synchronous gateway calls, so no
//! harness stdout stream exists for the SALSA-3-42 execution tee to tail
//! and nothing reached `stage_transcripts`. This module tees every gateway
//! request/response pair at the invoker boundary into the same table,
//! keyed by `(request_id, stage_id)`, through the SAME write path the
//! execution tee uses: [`PostgresTranscripts`] opens the per-stage sink,
//! and [`TranscriptTail`] applies the identical redaction and per-stage
//! byte budget. Request and response land as separate rows in monotonic
//! `seq` order, each labeled with the stage name and its pair ordinal so
//! the existing transcript UI can distinguish them without any schema
//! change.
//!
//! Failure isolation is absolute, in both directions (ticket §2.3): a
//! sink that cannot open disables capture for the stage (one diagnostic,
//! no URL); a write failure latches the tail's degradation slot (logged
//! once) and the stage proceeds untouched; a failed gateway call still
//! records its request row plus whatever error detail the response row
//! can carry. Rows are observability, never evidence (ADR-0002).

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::sync::{Arc, Mutex};

use stage_runner::adapters::StageIdentityValues;
use stage_runner::transcript::{TranscriptRedactor, TranscriptStore as _, TranscriptTail};
use stage_runner::{
    AccountedGatewayInvoker, GatewayAccounting, GatewayInvoker, GatewayReply, InvocationFailure,
};

use crate::execution::transcripts::PostgresTranscripts;

/// The lazily opened per-stage tee. The sink connects on the first
/// gateway call only — a planning stage that makes zero gateway calls
/// writes zero rows — and every persistence path degrades silently.
pub struct PlanningTranscriptTee {
    store: PostgresTranscripts,
    identity: StageIdentityValues,
    /// Consumed by the tail on open (the redactor moves into it).
    redactor: Option<TranscriptRedactor>,
    state: TeeState,
    /// Shared with the open tail; `Some` after the first write failure.
    degradation: Option<Arc<Mutex<Option<String>>>>,
    degradation_logged: bool,
    /// Request/response pair ordinal, starting at 1 for the first call.
    pairs: u64,
}

enum TeeState {
    Unopened,
    Open(TranscriptTail),
    Disabled,
}

impl PlanningTranscriptTee {
    /// Production construction: redaction secrets come from the
    /// orchestration process environment — every `*_API_KEY`, `*_TOKEN`,
    /// and password-bearing value, the same credential classes the
    /// execution tee scrubs — because the gateway provider credentials
    /// live in this process's environment.
    #[must_use]
    pub fn from_process_env(
        handle: tokio::runtime::Handle,
        database_url: String,
        identity: StageIdentityValues,
    ) -> Self {
        let environment: BTreeMap<OsString, OsString> = std::env::vars_os().collect();
        Self::new(
            handle,
            database_url,
            identity,
            TranscriptRedactor::for_stage(&environment, None),
        )
    }

    /// Construction with an explicit redactor (tests inject known
    /// secrets; production goes through [`Self::from_process_env`]).
    #[must_use]
    pub fn new(
        handle: tokio::runtime::Handle,
        database_url: String,
        identity: StageIdentityValues,
        redactor: TranscriptRedactor,
    ) -> Self {
        Self {
            store: PostgresTranscripts::new(handle, database_url),
            identity,
            redactor: Some(redactor),
            state: TeeState::Unopened,
            degradation: None,
            degradation_logged: false,
            pairs: 0,
        }
    }

    /// The stage name the row labels carry.
    #[must_use]
    pub fn stage_name(&self) -> &str {
        &self.identity.stage_name
    }

    /// The next request/response pair ordinal (1-based).
    fn next_pair(&mut self) -> u64 {
        self.pairs += 1;
        self.pairs
    }

    /// Appends one labeled block as its own `stage_transcripts` row.
    /// Lazy-opens the sink on first use; every failure degrades capture
    /// only. The sink blocks on the shared runtime handle, so both the
    /// open and the write park the worker (`block_in_place`) exactly like
    /// the landed invoker's own gateway bridge.
    fn append_block(&mut self, block: &str) {
        if matches!(self.state, TeeState::Unopened) {
            let sink = tokio::task::block_in_place(|| self.store.open(&self.identity));
            self.state = match (sink, self.redactor.take()) {
                (Some(sink), Some(redactor)) => {
                    let tail = TranscriptTail::new(sink, redactor);
                    self.degradation = Some(tail.degradation());
                    TeeState::Open(tail)
                }
                _ => TeeState::Disabled,
            };
        }
        let TeeState::Open(tail) = &self.state else {
            return;
        };
        tokio::task::block_in_place(|| tail.append_block(block));
        if !self.degradation_logged
            && let Some(slot) = &self.degradation
            && let Ok(detail) = slot.lock()
            && let Some(detail) = detail.as_deref()
        {
            self.degradation_logged = true;
            eprintln!(
                "planning transcript capture degraded for stage {}: {detail}",
                self.identity.stage_id
            );
        }
    }
}

/// The invoker wrapper applied at the landed gateway boundary: every
/// request/response pair the wrapped invoker carries is teed into
/// `stage_transcripts` around the call, and the reply passes through
/// unchanged — the stage result can never differ from the untee'd one.
pub struct TranscribingGateway<G> {
    inner: G,
    tee: PlanningTranscriptTee,
}

impl<G> TranscribingGateway<G> {
    #[must_use]
    pub fn new(inner: G, tee: PlanningTranscriptTee) -> Self {
        Self { inner, tee }
    }

    /// Hands the wrapped invoker back (tests thread one scripted gateway
    /// through per-stage tees the way production builds one landed
    /// invoker per stage).
    #[must_use]
    pub fn into_inner(self) -> G {
        self.inner
    }
}

impl<G: GatewayInvoker> GatewayInvoker for TranscribingGateway<G> {
    fn invoke(&mut self, prompt: &str) -> Result<GatewayReply, InvocationFailure> {
        let pair = self.tee.next_pair();
        let stage = self.tee.stage_name().to_owned();
        self.tee
            .append_block(&format!("[{stage} gateway request {pair}]\n{prompt}"));
        let reply = self.inner.invoke(prompt);
        match &reply {
            Ok(reply) => self.tee.append_block(&format!(
                "[{stage} gateway response {pair}]\n{}",
                reply.output
            )),
            Err(failure) => self
                .tee
                .append_block(&format!("[{stage} gateway failure {pair}]\n{failure:?}")),
        }
        reply
    }
}

impl<G: AccountedGatewayInvoker> AccountedGatewayInvoker for TranscribingGateway<G> {
    fn take_accounting(&mut self) -> GatewayAccounting {
        self.inner.take_accounting()
    }
}
