//! The merge-policy engine: evidence-gated autonomous merge.
//!
//! This crate answers one question — *may this request's published
//! result land on the target branch, and by whose authority?* — and then
//! acts on the answer. It does not publish, does not scan, and does not
//! classify requests on its own; publication lives in `gh`, admission
//! scanning lives in `gh::publish`, and risk-tier classification lives
//! in `intake`. The engine composes them.
//!
//! The shape of the answer comes from ADR-0011: autonomy is a *policy
//! outcome* of risk tier crossed with track record, under a permanent
//! human-sampling floor. Three pieces express that:
//!
//! - [`bars`] loads the operator-authored evidence bar
//!   (`config/merge-bars.v1.toml`). The bar names, per workflow and
//!   tier, which evidence predicates must hold and what autonomy the
//!   operator is willing to grant. Changing merge behaviour is a bar
//!   edit, not a code change.
//! - [`evaluator`] is a pure function from recorded evidence to a
//!   verdict. Same inputs, same verdict, no clock and no network inside
//!   it. Every gate it applies can only *lower* the autonomy the bar
//!   granted; nothing in this crate can raise it.
//! - [`engine`] wires the pure function to the durable world: it reads
//!   the evidence chain and the publication ledger, records the verdict
//!   before acting, and merges only when the recorded verdict says so.
//!
//! Supporting that: [`predicates`] is the closed evidence vocabulary,
//! [`tier`] recomputes the risk tier from the paths a merge would
//! actually change, [`ratchet`] derives the track record from the chain
//! on every evaluation, [`sampling`] enforces the human-review floor
//! mechanically, [`revert`] proves reversibility by performing a real
//! merge and revert rather than asserting it, and [`record`] builds and
//! reads the evidence records that make every merge decision auditable.
//!
//! The posture this crate ships with grants no unattended merges: the
//! bar's most permissive cell is `sampled`, and every autonomous merge
//! is reviewable after the fact. Earning more is an operator edit backed
//! by a track record the chain can prove.

pub mod bars;
pub mod engine;
pub mod evaluator;
pub mod predicates;
pub mod ratchet;
pub mod record;
pub mod revert;
pub mod sampling;
pub mod tier;

pub use bars::{Autonomy, Bar, BarsError, MergeBars, WorkflowType};
pub use engine::{Engine, EngineError, MergeReport};
pub use evaluator::{MergeDecision, MergeInputs, MergeVerdict, evaluate};
pub use predicates::{EvidenceFacts, Predicate};
pub use ratchet::{MergeObservation, TrackRecord};
pub use revert::{RevertOutcome, RevertReadiness};
pub use sampling::SamplingPosition;

/// Whether a string has the house digest shape (`sha256:` + 64 lowercase
/// hex) the approvals store binds to. Re-exported so a caller can check
/// a verdict digest without depending on `approvals` directly.
#[must_use]
pub fn approvals_digest_shape(value: &str) -> bool {
    approvals::is_digest(value)
}
