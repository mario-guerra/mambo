//! The MAMBO engine host (ADR-0014 §S2): the Postgres run-state resume
//! loop that replaced the Restate driver. On startup and every poll
//! interval it scans `run_state` for in-flight runs and drives each one's
//! next step with the same stage-machine logic the Restate handlers used.
//!
//! Environment:
//! - `FACTORY_WRITER_DATABASE_URL` — run state + evidence writer role.
//! - `MAMBO_CHECKOUT_ROOT`, `MAMBO_REPOSITORY_ROOT`,
//!   `MAMBO_STAGE_CONTRACT_ROOT`, `MAMBO_ARTIFACT_DATABASE_URL`
//!   (+ optional `MAMBO_LOCAL_PUBLISH_REPO`) — the trusted runtime.
//! - `MAMBO_ENGINE_POLL_SECONDS` (default 10), `MAMBO_ENGINE_MAX_ATTEMPTS`
//!   (default 20) — loop tuning.
//! - `MAMBO_OTLP_ENDPOINT` — optional telemetry.

#[tokio::main]
async fn main() {
    if let Err(error) = orchestration::engine::run_from_env().await {
        eprintln!("mambo-engine: {error}");
        std::process::exit(1);
    }
}
