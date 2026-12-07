//! SALSA-3-33: dispatch-time visibility for execution runs.
//!
//! An execution run writes its first (and only) evidence record at the very
//! end — the terminal envelope — so between workflow submission and
//! completion it used to be invisible to the runs index. [`record_dispatch`]
//! writes one `execution_dispatches` row at dispatch time, carrying the
//! planning run's declared ticket path and risk tier forward, so the
//! read-only index (`crates/runs`) can surface the run immediately as
//! `in-flight / dispatched-awaiting-evidence`.
//!
//! Boundaries:
//! - **Not evidence.** The row is index metadata only; evidence-chain
//!   semantics (content, hashing, chain) are untouched.
//! - **Not intake.** `salsa execute` never routes through intake
//!   (SALSA-3-24 §6 Amendment); this table is the execution-side analogue
//!   of the intake row's visibility role, nothing more.
//! - **Idempotent.** `ON CONFLICT DO NOTHING` under the durable execution
//!   request id: the CLI write at submission and the workflow write at
//!   admission may both run (and replay) safely.

use artifact_store::{ArtifactStore, Provenance};
use sqlx::PgPool;
use uuid::Uuid;

use super::ExecutionRequest;

/// MAMBO-5-07 (gap #78): persists the prepared [`ExecutionRequest`] to the
/// CAS so `mambo kill` can resolve the execution by request id while it
/// runs — before this write, the only durable trace of an execution was
/// its terminal evidence record, so a live, spending execution was exactly
/// the thing the kill switch could not see. Idempotent: the deterministic
/// request id makes re-preparation serialize byte-identical content stored
/// at the same digest (`ON CONFLICT DO NOTHING` inside the store).
///
/// # Errors
///
/// Returns the serialization or store failure; callers fail closed — a
/// request that cannot be made durable is not submitted.
pub async fn persist_request_envelope(
    pool: &PgPool,
    request: &ExecutionRequest,
) -> Result<String, String> {
    let bytes = serde_json::to_vec(request)
        .map_err(|error| format!("execution request serialization failed: {error}"))?;
    ArtifactStore::new(pool.clone())
        .put(&bytes, "application/json", Provenance::Factory)
        .await
        .map_err(|error| format!("execution request CAS persistence failed: {error}"))
}

/// One idempotent insert. The planning intake row is left-joined so a
/// dispatch with no resolvable planning intake record (never the case in
/// production, but possible in fixtures) still becomes visible — with a
/// NULL ticket path rather than no row at all. Empty declared paths are
/// normalized to NULL (the index renders both as `unknown`).
const RECORD_DISPATCH_SQL: &str = "INSERT INTO execution_dispatches \
     (request_id, planning_request_id, ticket_path, risk_tier) \
     SELECT $1::uuid, $2::uuid, nullif(i.declared_ticket_path, ''), i.risk_tier \
     FROM (VALUES (1)) AS one(x) \
     LEFT JOIN intake_records AS i ON i.request_id = $2::uuid \
     ON CONFLICT (request_id) DO NOTHING";

/// Records one execution dispatch for runs-index visibility. Call at
/// workflow submission (CLI) and/or admission (workflow) — both writes are
/// idempotent under `request_id` and the first one wins.
///
/// # Errors
///
/// Propagates the database error; callers fail closed (a dispatch that
/// cannot be made visible is not submitted/admitted).
pub async fn record_dispatch(
    pool: &PgPool,
    request_id: Uuid,
    planning_request_id: Uuid,
) -> Result<(), sqlx::Error> {
    sqlx::query(RECORD_DISPATCH_SQL)
        .bind(request_id.to_string())
        .bind(planning_request_id.to_string())
        .execute(pool)
        .await?;
    Ok(())
}
