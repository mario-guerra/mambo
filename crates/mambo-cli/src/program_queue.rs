//! Operator controls for the dependency-aware program dispatch
//! (SALSA-3-37 §2.6): `mambo program dispatch|pause|resume`, and the live
//! queue block `mambo program show` renders.
//!
//! Pause and resume are evidence, not configuration. Each appends a
//! control record onto the program chain and the next derivation reads it
//! like any other fact — which is why a pause survives a crash of
//! everything holding it, and why the operator's act is auditable after
//! the fact.
//!
//! `mambo program dispatch` starts the durable driver by enqueuing the
//! dispatch run in the run-state table under the program's deterministic
//! `{id}--dispatch-1` key, so a repeat of the command after a crash
//! attaches to the running driver instead of starting a second one.

use std::process::ExitCode;

use artifact_store::ArtifactStore;
use orchestration::program_dispatch::DispatchControl;
use orchestration::program_dispatch::driver::{
    QueueView, program_queue_view, record_amend_edge, record_control,
};
use orchestration::program_dispatch::feature_sessions::{EdgeAmendment, EdgeAmendmentAction};
use serde_json::{Value, json};
use uuid::Uuid;

use crate::{CommandFailure, DATABASE_URL_ENV, database_url, run_submit};

/// Run-key suffix of the dependency-aware dispatch driver: deterministic
/// per program (the `--decomposition-1` convention), and distinct from the
/// bare program id, which already names the PRD run itself.
const DISPATCH_RUN_SUFFIX: &str = "--dispatch-1";

/// `mambo program pause <id>` — hold the program before its next dispatch.
pub(crate) fn program_pause_command(request_id: &str) -> ExitCode {
    control_command(request_id, DispatchControl::Pause)
}

/// `mambo program resume <id>` — release a held program.
pub(crate) fn program_resume_command(request_id: &str) -> ExitCode {
    control_command(request_id, DispatchControl::Resume)
}

fn control_command(request_id: &str, control: DispatchControl) -> ExitCode {
    let verb = match control {
        DispatchControl::Pause => "pause",
        DispatchControl::Resume => "resume",
    };
    let Ok(program_id) = Uuid::parse_str(request_id) else {
        eprintln!("program {verb} failed: {request_id} is not a UUID");
        return ExitCode::FAILURE;
    };
    let Ok(url) = database_url() else {
        eprintln!("program {verb} failed: {DATABASE_URL_ENV} is not set");
        return ExitCode::FAILURE;
    };
    let runtime = match tokio::runtime::Runtime::new() {
        Ok(runtime) => runtime,
        Err(error) => {
            eprintln!("program {verb} failed: {error}");
            return ExitCode::FAILURE;
        }
    };
    let result = runtime.block_on(async {
        let pool = sqlx::PgPool::connect(&url)
            .await
            .map_err(|error| format!("database connection failed: {error}"))?;
        let artifacts = ArtifactStore::new(pool.clone());
        let result = record_control(&pool, &artifacts, program_id, control).await;
        pool.close().await;
        result
    });
    match result {
        Ok((seq, effective)) => {
            if effective {
                println!("program {program_id} {verb}d; recorded at evidence seq {seq}");
            } else {
                println!(
                    "program {program_id} was already {}; the {verb} is recorded at evidence \
                     seq {seq} and changes nothing",
                    match control {
                        DispatchControl::Pause => "paused",
                        DispatchControl::Resume => "running",
                    }
                );
            }
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("program {verb} failed for {program_id}: {error}");
            ExitCode::FAILURE
        }
    }
}

/// `mambo program amend-edge <id> <from> <to> [--remove]` — record a seam
/// edge amendment on a parked/escalated program without replanning
/// (MAMBO-V2-05). Evidence, not configuration: the amendment appends an
/// operator-verb record the next derivation folds over the ratified edges.
pub(crate) fn program_amend_edge_command(
    request_id: &str,
    from: &str,
    to: &str,
    remove: bool,
) -> ExitCode {
    let amendment = EdgeAmendment {
        action: if remove {
            EdgeAmendmentAction::Remove
        } else {
            EdgeAmendmentAction::Add
        },
        from: from.to_owned(),
        to: to.to_owned(),
    };
    let Ok(program_id) = Uuid::parse_str(request_id) else {
        eprintln!("program amend-edge failed: {request_id} is not a UUID");
        return ExitCode::FAILURE;
    };
    let Ok(url) = database_url() else {
        eprintln!("program amend-edge failed: {DATABASE_URL_ENV} is not set");
        return ExitCode::FAILURE;
    };
    let runtime = match tokio::runtime::Runtime::new() {
        Ok(runtime) => runtime,
        Err(error) => {
            eprintln!("program amend-edge failed: {error}");
            return ExitCode::FAILURE;
        }
    };
    let result = runtime.block_on(async {
        let pool = sqlx::PgPool::connect(&url)
            .await
            .map_err(|error| format!("database connection failed: {error}"))?;
        let artifacts = ArtifactStore::new(pool.clone());
        let result = record_amend_edge(&pool, &artifacts, program_id, amendment).await;
        pool.close().await;
        result
    });
    match result {
        Ok((seq, remaining)) => {
            println!(
                "program {program_id} edge {} {from} -> {to} recorded at evidence seq {seq}",
                if remove { "removed" } else { "added" }
            );
            match remaining {
                Some(conflict) => println!("seam check still refuses: {conflict}"),
                None => println!("seam check passes; re-run `mambo program dispatch`"),
            }
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("program amend-edge failed for {program_id}: {error}");
            ExitCode::FAILURE
        }
    }
}

/// `mambo program dispatch <id>` — start the durable dependency-aware
/// driver for a ratified program.
pub(crate) fn program_dispatch_command(request_id: &str) -> ExitCode {
    let Ok(program_id) = Uuid::parse_str(request_id) else {
        eprintln!("program dispatch failed: {request_id} is not a UUID");
        return ExitCode::FAILURE;
    };
    let Ok(url) = database_url() else {
        eprintln!("program dispatch failed: {DATABASE_URL_ENV} is not set");
        return ExitCode::FAILURE;
    };
    let runtime = match tokio::runtime::Runtime::new() {
        Ok(runtime) => runtime,
        Err(error) => {
            eprintln!("program dispatch failed: {error}");
            return ExitCode::FAILURE;
        }
    };
    let result = runtime.block_on(async {
        let pool = sqlx::PgPool::connect(&url)
            .await
            .map_err(|error| CommandFailure::new(format!("database connection failed: {error}")))?;
        let result = dispatch_program(&run_submit::store_for(&pool), program_id).await;
        pool.close().await;
        result
    });
    match result {
        Ok(()) => {
            println!(
                "program {program_id} dispatch running; watch it with `mambo program show \
                 {program_id}`"
            );
            ExitCode::SUCCESS
        }
        Err(failure) => {
            eprintln!(
                "program dispatch failed for {program_id}: {}",
                failure.message
            );
            failure.code
        }
    }
}

/// The dispatch-driver run payload — exactly the JSON the engine
/// deserializes as `ProgramDispatchWorkflowRequest`.
pub(crate) fn dispatch_run_payload(program_id: Uuid) -> Value {
    json!({ "program_id": program_id })
}

async fn dispatch_program(
    store: &run_state::RunStateStore,
    program_id: Uuid,
) -> Result<(), CommandFailure> {
    // An already-existing run under the same key is the idempotent repeat
    // (the old ingress 409): the driver already exists for this program,
    // which is the outcome the operator asked for.
    let run_key = format!("{program_id}{DISPATCH_RUN_SUFFIX}");
    let disposition = run_submit::submit_run(
        store,
        &run_key,
        run_state::WorkflowKind::ProgramDispatch,
        &dispatch_run_payload(program_id),
    )
    .await?;
    // A park is an operator intervention point, not the program's end: once
    // the blocking escalation is resolved, the SAME command re-arms the
    // parked driver so the next derivation reads the resolution. Guarded in
    // the store — only a terminal `dispatch-parked` row re-arms; a complete
    // program stays complete.
    if let run_submit::SubmitDisposition::AlreadyExists {
        status: run_state::RunStatus::Terminal,
        step,
    } = disposition
        && step == "dispatch-parked"
    {
        store
            .rearm_terminal(&run_key, "dispatch-parked", "dispatch-rearmed")
            .await
            .map_err(|error| {
                CommandFailure::new(format!("parked dispatch run re-arm failed: {error}"))
            })?;
    }
    Ok(())
}

/// The live queue block for `mambo program show`. Assembled best-effort:
/// an un-ratified or never-dispatched program has no queue yet, and that
/// is a fact to render, not a failure to abort the review on.
pub(crate) async fn queue_view(pool: &sqlx::PgPool, request_id: &str) -> Result<QueueView, String> {
    let program_id =
        Uuid::parse_str(request_id).map_err(|_| format!("{request_id} is not a UUID"))?;
    let artifacts = ArtifactStore::new(pool.clone());
    program_queue_view(pool, &artifacts, program_id).await
}

/// Renders the queue block appended to the text `program show`.
pub(crate) fn render_queue(view: &Result<QueueView, String>) -> String {
    let mut out = String::from("\nDispatch queue (SALSA-3-37)\n");
    let view = match view {
        Ok(view) => view,
        Err(reason) => {
            out.push_str(&format!("  unavailable: {reason}\n"));
            return out;
        }
    };
    out.push_str(&format!(
        "  state: {}\n  spend: ${:.2} of ${:.2} envelope\n",
        if view.paused { "paused" } else { "running" },
        view.spent_usd,
        view.envelope_budget_usd,
    ));
    if view.in_flight.is_empty() {
        out.push_str("  in flight: none\n");
    } else {
        for (member, plan) in &view.in_flight {
            out.push_str(&format!("  in flight: {member} (plan {plan})\n"));
        }
    }
    out.push_str(&format!(
        "  ready: {}\n",
        if view.ready.is_empty() {
            "none".to_owned()
        } else {
            view.ready.join(", ")
        }
    ));
    out.push_str(&format!(
        "  blocked: {}\n",
        if view.blocked.is_empty() {
            "none".to_owned()
        } else {
            view.blocked.join(", ")
        }
    ));
    if view.parked.is_empty() {
        out.push_str("  parked: none\n");
    } else {
        out.push_str("  parked:\n");
        for (member, reason) in &view.parked {
            out.push_str(&format!("    {member}: {reason}\n"));
        }
    }
    if let Some(next) = &view.next_dispatch {
        out.push_str(&format!("  next dispatch: {next}\n"));
    }
    out
}

/// The queue block for `program show --json`, added alongside the existing
/// keys rather than reshaping them.
pub(crate) fn queue_json(view: &Result<QueueView, String>) -> Value {
    match view {
        Ok(view) => json!({
            "available": true,
            "paused": view.paused,
            "spent_usd": view.spent_usd,
            "envelope_budget_usd": view.envelope_budget_usd,
            "in_flight": view
                .in_flight
                .iter()
                .map(|(member, plan)| json!({
                    "member_id": member,
                    "planning_request_id": plan,
                }))
                .collect::<Vec<_>>(),
            "ready": view.ready,
            "blocked": view.blocked,
            "parked": view
                .parked
                .iter()
                .map(|(member, reason)| json!({"member_id": member, "status": reason}))
                .collect::<Vec<_>>(),
            "members": view
                .statuses
                .iter()
                .map(|(member, status)| json!({"member_id": member, "status": status}))
                .collect::<Vec<_>>(),
            "next_dispatch": view.next_dispatch,
        }),
        Err(reason) => json!({ "available": false, "reason": reason }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn view() -> QueueView {
        QueueView {
            paused: false,
            spent_usd: 12.5,
            envelope_budget_usd: 100.0,
            in_flight: vec![(
                "SALSA-9-01".to_owned(),
                Uuid::parse_str("01900000-0000-7000-8000-000000000001").expect("fixture"),
            )],
            ready: vec![],
            blocked: vec!["SALSA-9-02".to_owned()],
            parked: vec![("SALSA-9-03".to_owned(), "escalated".to_owned())],
            statuses: vec![("SALSA-9-01".to_owned(), "running".to_owned())],
            next_dispatch: None,
        }
    }

    /// The operator reading `program show` sees every queue fact the
    /// ticket names: the ready set, what is in flight, and what is parked
    /// with why.
    #[test]
    fn the_queue_block_names_ready_in_flight_and_parked_members() {
        let rendered = render_queue(&Ok(view()));
        assert!(rendered.contains("in flight: SALSA-9-01"));
        assert!(rendered.contains("ready: none"));
        assert!(rendered.contains("blocked: SALSA-9-02"));
        assert!(rendered.contains("SALSA-9-03: escalated"));
        assert!(rendered.contains("$12.50 of $100.00"));
    }

    /// A program with no dispatch queue yet renders the reason instead of
    /// failing the review rendering around it.
    #[test]
    fn an_unavailable_queue_renders_its_reason_in_both_forms() {
        let unavailable: Result<QueueView, String> = Err("program is not ratified".to_owned());
        assert!(render_queue(&unavailable).contains("unavailable: program is not ratified"));
        let json = queue_json(&unavailable);
        assert_eq!(json["available"], json!(false));
        assert_eq!(json["reason"], json!("program is not ratified"));
    }

    /// A parked dispatch driver is an intervention point, not the end:
    /// after the operator resolves the blocker, repeating
    /// `mambo program dispatch` re-arms the terminal `dispatch-parked` run
    /// so the engine derives again.
    #[tokio::test]
    async fn redispatch_rearms_a_parked_driver_run() {
        let store = run_state::RunStateStore::Memory(run_state::MemoryRuns::default());
        let program_id = Uuid::parse_str("01900000-0000-7000-8000-000000000414").unwrap();
        let run_key = format!("{program_id}{DISPATCH_RUN_SUFFIX}");
        dispatch_program(&store, program_id).await.expect("enqueue");
        store
            .complete(&run_key, run_state::RunStatus::Terminal, "dispatch-parked")
            .await
            .expect("park");

        dispatch_program(&store, program_id).await.expect("re-arm");
        let row = store.find(&run_key).await.expect("find").expect("row");
        assert_eq!(row.status, run_state::RunStatus::InFlight);
        assert_eq!(row.step, "dispatch-rearmed");
    }

    /// A completed program stays complete: re-dispatch is the idempotent
    /// no-op, never a restart.
    #[tokio::test]
    async fn redispatch_leaves_a_complete_driver_run_terminal() {
        let store = run_state::RunStateStore::Memory(run_state::MemoryRuns::default());
        let program_id = Uuid::parse_str("01900000-0000-7000-8000-000000000415").unwrap();
        let run_key = format!("{program_id}{DISPATCH_RUN_SUFFIX}");
        dispatch_program(&store, program_id).await.expect("enqueue");
        store
            .complete(
                &run_key,
                run_state::RunStatus::Terminal,
                "dispatch-complete",
            )
            .await
            .expect("complete");

        dispatch_program(&store, program_id).await.expect("no-op");
        let row = store.find(&run_key).await.expect("find").expect("row");
        assert_eq!(row.status, run_state::RunStatus::Terminal);
        assert_eq!(row.step, "dispatch-complete");
    }

    /// ADR-0014 §S2 payload parity: the dispatch run payload is exactly
    /// what the engine deserializes as `ProgramDispatchWorkflowRequest`.
    #[test]
    fn dispatch_run_payload_matches_the_engine_request_shape() {
        let program_id = Uuid::parse_str("01900000-0000-7000-8000-000000000313").unwrap();
        let decoded: orchestration::ProgramDispatchWorkflowRequest =
            serde_json::from_value(dispatch_run_payload(program_id))
                .expect("the engine deserializes the payload");
        assert_eq!(decoded.program_id, program_id);
    }
}
