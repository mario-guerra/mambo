//! SALSA-3-24 T5: restart-safe plan execution closure against a disposable
//! scratch database (the `MAMBO_TEST_*_DATABASE_URL` convention — no test
//! here ever touches a database named `factory`).
//!
//! The harness builds multi-member plan fixtures through the real durable
//! seams — `EvidenceStore::append`, `ArtifactStore::put`,
//! `Approvals::reserve`, `orchestration::consumption::consume_verified`,
//! and `gh::PublicationLedger::insert` — then proves that progression
//! decisions derive from durable records alone:
//!
//! - every `mambo` binary invocation is a fresh process (a restart by
//!   construction): it re-derives the sequencer decision from the database
//!   and never consults process memory or a cursor;
//! - [`derive_from_database`] re-assembles [`PlanFacts`] from durable rows
//!   over a freshly connected pool between steps, mirroring the CLI's
//!   assembly (`crates/mambo-cli/src/execute.rs::assemble_plan_facts`), and
//!   feeds the pure sequencer `orchestration::execution::closure::derive`.
//!
//! Admission-side effects (dispatch-approval consumption under the
//! execution consumer key, execution terminal evidence) are simulated
//! through the same library seams the Restate admission/machine code calls,
//! because no live Restate runtime exists in this harness. Live dispatch is
//! operator-controlled and out of scope (plan T6).

use std::process::{Command, Output};

use approvals::Approvals;
use artifact_store::{ArtifactStore, Provenance};
use chrono::Utc;
use evidence::EvidenceStore;
use gh::persistence::{PublicationLedger, PublicationRecord, PublicationTarget};
use identity::IdentityPolicy;
use orchestration::consumption::consume_verified;
use orchestration::execution::closure::{
    self, ClosureDecision, ClosureRefusal, EscalationDisposition, GateReleaseFact, MemberExecution,
    MemberFacts, MemberOutcome, PlanFacts, PublicationFact,
};
use orchestration::execution::tickets;
use serde_json::{Value, json};
use sqlx::{Connection, PgConnection, PgPool};
use uuid::Uuid;

const APPROVER: &str = "operator/mario-guerra";
const DISPATCH_GATE: &str = "happy-gate";
const MEMBER_GATE: &str = "merge-window";
/// An unreachable ingress: no flow below that uses it may reach a
/// submission (a flow that did would refuse at the MAMBO-5-05 skew
/// preflight, fail-closed, never silently).
const DEAD_INGRESS: &str = "http://127.0.0.1:9";

// ---------------------------------------------------------------------
// Scratch-database harness (after crates/mambo-cli/tests/runs_cli.rs).
// ---------------------------------------------------------------------

fn ensure_not_factory(database: &str, source: &str) -> Result<(), String> {
    if database.eq_ignore_ascii_case("factory") {
        Err(format!(
            "refusing to touch the `factory` database (named by {source}): \
             DB-backed tests must target a disposable scratch database"
        ))
    } else {
        Ok(())
    }
}

fn retarget(url: &str, source: &str, database: &str) -> Result<String, String> {
    ensure_not_factory(database, "the harness retarget name")?;
    let (prefix, tail) = url
        .rsplit_once('/')
        .ok_or_else(|| format!("{source} must hold a PostgreSQL URL with a database path"))?;
    let (dbname, query) = match tail.split_once('?') {
        Some((dbname, query)) => (dbname, Some(query)),
        None => (tail, None),
    };
    ensure_not_factory(dbname, source)?;
    Ok(match query {
        Some(query) => format!("{prefix}/{database}?{query}"),
        None => format!("{prefix}/{database}"),
    })
}

fn guarded_url(environment: &str, database: &str) -> String {
    let url = std::env::var(environment).expect("explicit disposable test database URL");
    match retarget(&url, environment, database) {
        Ok(url) => url,
        Err(message) => panic!("{message}"),
    }
}

fn scratch_database_name() -> String {
    format!(
        "mambo_closure_{}_{}",
        std::process::id(),
        Uuid::now_v7().simple()
    )
}

/// Every migration the closure flow touches, in dependency order: evidence
/// chain, intake (target refs, declared ticket path), approvals ledger,
/// CAS artifacts, the publication ledger, and the SALSA-3-33
/// dispatch-visibility table `mambo execute` writes at submission.
const MIGRATIONS: &[&str] = &[
    include_str!("../../evidence/migrations/0001_evidence_store.sql"),
    include_str!("../../intake/migrations/0001_intake_records.sql"),
    include_str!("../../intake/migrations/0002_declared_ticket_path.sql"),
    include_str!("../../orchestration/migrations/0002_execution_dispatches.sql"),
    include_str!("../../approvals/migrations/0001_approvals.sql"),
    include_str!("../../artifact-store/migrations/0001_artifact_store.sql"),
    include_str!("../../artifact-store/migrations/0002_operator_provenance.sql"),
    include_str!("../../gh/migrations/0001_credential_audit.sql"),
    include_str!("../../gh/migrations/0002_publication_target.sql"),
];

struct Scratch {
    database: String,
    writer_url: String,
}

async fn provision() -> Scratch {
    let database = scratch_database_name();
    let mut admin =
        PgConnection::connect(&guarded_url("MAMBO_TEST_ADMIN_DATABASE_URL", "postgres"))
            .await
            .expect("admin connection");
    sqlx::raw_sql(&format!("CREATE DATABASE {database} OWNER factory_migrate"))
        .execute(&mut admin)
        .await
        .expect("provision: create scratch database");
    admin.close().await.expect("close admin connection");
    let migrate = PgPool::connect(&guarded_url("MAMBO_TEST_MIGRATE_DATABASE_URL", &database))
        .await
        .expect("migrate pool");
    for sql in MIGRATIONS {
        sqlx::raw_sql(sql)
            .execute(&migrate)
            .await
            .expect("migrate: apply migration");
    }
    migrate.close().await;
    let writer_url = guarded_url("MAMBO_TEST_WRITER_DATABASE_URL", &database);
    Scratch {
        database,
        writer_url,
    }
}

async fn drop_scratch(scratch: &Scratch) {
    let mut admin =
        PgConnection::connect(&guarded_url("MAMBO_TEST_ADMIN_DATABASE_URL", "postgres"))
            .await
            .expect("admin connection");
    sqlx::raw_sql(&format!("DROP DATABASE {} WITH (FORCE)", scratch.database))
        .execute(&mut admin)
        .await
        .expect("cleanup: drop scratch database");
    admin.close().await.expect("close admin connection");
}

/// A fresh writer pool: connecting anew between steps is the in-process
/// analogue of a restart — nothing survives but the database.
async fn fresh_pool(scratch: &Scratch) -> PgPool {
    PgPool::connect(&scratch.writer_url)
        .await
        .expect("fresh writer pool")
}

/// The repository identity policy, exactly as the CLI loads it.
fn repository_policy() -> IdentityPolicy {
    let path =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../config/identity.v1.toml");
    IdentityPolicy::load(&path).expect("repository identity policy loads")
}

/// Spawns the real `mambo` binary — a fresh process, i.e. a restart.
fn mambo(scratch: &Scratch, args: &[&str]) -> Output {
    mambo_with_ingress(scratch, args, DEAD_INGRESS)
}

/// Spawns the real `mambo` binary against an explicit ingress URL.
fn mambo_with_ingress(scratch: &Scratch, args: &[&str], ingress_url: &str) -> Output {
    Command::new(env!("CARGO_BIN_EXE_mambo"))
        .args(args)
        .env("FACTORY_WRITER_DATABASE_URL", &scratch.writer_url)
        .env("MAMBO_RESTATE_INGRESS_URL", ingress_url)
        .output()
        .expect("spawn mambo")
}

/// A two-shot stub ingress for the uncertain-submission path: the first
/// request — the MAMBO-5-05 identity preflight — succeeds with a revision
/// equal to this test binary's, and the second — the execute submission
/// itself — is severed without a response, forcing the uncertain-outcome
/// reconciliation guidance.
fn identity_then_severed_ingress() -> (String, std::thread::JoinHandle<()>) {
    use std::io::{Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind stub ingress");
    let url = format!("http://{}", listener.local_addr().unwrap());
    let read_headers = |stream: &mut std::net::TcpStream| {
        let mut buffer = [0u8; 8192];
        let mut collected = Vec::new();
        while !collected.windows(4).any(|window| window == b"\r\n\r\n") {
            match stream.read(&mut buffer) {
                Ok(0) => break,
                Ok(read) => collected.extend_from_slice(&buffer[..read]),
                Err(_) => break,
            }
        }
        String::from_utf8_lossy(&collected)
            .lines()
            .next()
            .unwrap_or_default()
            .to_owned()
    };
    let handle = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().expect("accept identity preflight");
        let line = read_headers(&mut stream);
        assert!(
            line.starts_with("POST /EndpointIdentity/identity"),
            "first request is the skew preflight: {line}"
        );
        let body = format!(
            r#"{{"build_sha":"stub","wire_compat_revision":{}}}"#,
            orchestration::build_identity::WIRE_COMPAT_REVISION
        );
        let response = format!(
            "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\n\
             content-length: {}\r\n\r\n{body}",
            body.len()
        );
        stream.write_all(response.as_bytes()).ok();
        drop(stream);
        // Second connection: the submission, severed before any response.
        let (mut stream, _) = listener.accept().expect("accept submission");
        let line = read_headers(&mut stream);
        assert!(
            line.contains("/ExecutionWorkflow/"),
            "second request is the execute submission: {line}"
        );
        drop(stream);
    });
    (url, handle)
}

fn stdout_of(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

fn stderr_of(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

// ---------------------------------------------------------------------
// Fixture: a three-member plan whose middle member declares a gate.
// ---------------------------------------------------------------------

const PARENT_ID: &str = "SALSA-T5";

struct PlanFixture {
    planning_id: Uuid,
    plan_digest: String,
    member_ticket_digests: Vec<String>,
}

fn decomposition_text() -> String {
    format!(
        "# {PARENT_ID}: closure harness fixture plan\n\npreamble shared context\n\n\
         # {PARENT_ID}-A: first member\n\nbody of member A\n\n\
         # {PARENT_ID}-B: gated member\n\nGate: {MEMBER_GATE}\n\nbody of member B\n\n\
         # {PARENT_ID}-C: last member\n\nbody of member C\n"
    )
}

fn v0_stage(name: &str, artifacts: &[&str]) -> Value {
    json!({
        "stage_id": Uuid::now_v7(),
        "name": name,
        "kind": "deterministic",
        "verdict_kind": "report-only",
        "verdict": "report",
        "started_at": "2026-01-01T00:00:00Z",
        "ended_at": "2026-01-01T00:00:01Z",
        "attempts": 1,
        "artifacts": artifacts,
    })
}

/// Seeds the converged planning run: plan + decomposition + member tickets
/// in CAS, the v0 planning terminal (architect + tickets stages), and the
/// intake row `mambo execute` reads its pinned targets from.
async fn seed_plan(pool: &PgPool) -> PlanFixture {
    let planning_id = Uuid::now_v7();
    let artifacts = ArtifactStore::new(pool.clone());
    let plan_digest = artifacts
        .put(
            b"the converged source plan",
            "text/markdown",
            Provenance::Factory,
        )
        .await
        .expect("seed: plan artifact");
    let decomposition = decomposition_text();
    let decomposition_digest = artifacts
        .put(
            decomposition.as_bytes(),
            "text/markdown",
            Provenance::Factory,
        )
        .await
        .expect("seed: decomposition artifact");
    // Member tickets in CAS exactly as admission persists them: the
    // member's canonical bytes under `admission.ticket_digest`.
    let members = tickets::members(PARENT_ID, decomposition.as_bytes()).expect("fixture members");
    assert_eq!(members.len(), 3, "fixture declares three members");
    let mut member_ticket_digests = Vec::new();
    for member in &members {
        let digest = artifacts
            .put(&member.bytes, "text/markdown", Provenance::Factory)
            .await
            .expect("seed: member ticket artifact");
        assert_eq!(digest, member.digest, "CAS digest matches member digest");
        member_ticket_digests.push(digest);
    }

    let terminal = json!({
        "schema_version": "evidence-envelope.v0",
        "request_id": planning_id,
        "provenance": { "workflow_version": "test", "policy_version": "test" },
        "stages": [
            v0_stage("architect", &[&plan_digest]),
            v0_stage("tickets", &[&decomposition_digest]),
        ],
        "policy": { "risk_tier": "T2", "decisions": [] },
        "economics": { "model_cost_usd": 0.0, "budget_utilization": 0.0 },
        "outcome": { "status": "pending" },
    });
    EvidenceStore::new(pool.clone())
        .append(&serde_json::to_vec(&terminal).expect("serializable terminal"))
        .await
        .expect("seed: planning terminal");

    sqlx::query(
        "INSERT INTO intake_records (request_id, ticket_digest, requester_principal, \
         submitted_at, risk_tier, target_refs, policy_rule, policy_decision, disposition, \
         admitted_at) VALUES ($1::uuid, $2, $3, now(), 'T2', $4::jsonb, 'risk-tiers.v0', \
         'auto-proceed', 'admitted', now())",
    )
    .bind(planning_id.to_string())
    .bind(format!("sha256:{}", "c".repeat(64)))
    .bind(APPROVER)
    .bind(json!([format!("example/repo@{}", "a".repeat(40))]).to_string())
    .execute(pool)
    .await
    .expect("seed: intake record");

    PlanFixture {
        planning_id,
        plan_digest,
        member_ticket_digests,
    }
}

/// Reserves one dispatch approval (`happy-gate`, bound to the plan digest)
/// through the real approvals seam.
async fn reserve_dispatch(pool: &PgPool, fixture: &PlanFixture) -> String {
    Approvals::new(pool.clone())
        .reserve(
            &repository_policy(),
            identity::Action::Approve,
            &fixture.planning_id.to_string(),
            DISPATCH_GATE,
            &fixture.plan_digest,
            APPROVER,
        )
        .await
        .expect("reserve dispatch approval")
}

/// Simulates the admission step of a dispatched execution: consume the
/// reserved dispatch approval under the deterministic execution consumer
/// key, narrating on the planning chain — the exact `consume_verified`
/// call admission performs.
async fn simulate_admission(
    pool: &PgPool,
    fixture: &PlanFixture,
    approval_id: &str,
    execution_id: Uuid,
    ticket_index: u32,
) {
    let consumer_key = format!(
        "execution:{execution_id}:{}:{ticket_index}:{}",
        fixture.planning_id, fixture.plan_digest
    );
    consume_verified(
        &Approvals::new(pool.clone()),
        &ArtifactStore::new(pool.clone()),
        &EvidenceStore::new(pool.clone()),
        approval_id,
        &consumer_key,
        &fixture.plan_digest,
    )
    .await
    .expect("admission consumption");
}

/// Appends an accepted execution terminal carrying the machine's terminal
/// measures (`result-tree.v1=`, `admission.ticket_digest=`).
async fn append_accepted_terminal(
    pool: &PgPool,
    execution_id: Uuid,
    result_tree_digest: &str,
    ticket_digest: &str,
) {
    let envelope = json!({
        "schema_version": "evidence-envelope.v2",
        "request_id": execution_id,
        "request_type": "execute",
        "provenance": { "workflow_version": "test", "policy_version": "test" },
        "stages": [],
        "policy": { "risk_tier": "T2", "decisions": [] },
        "economics": { "model_cost_usd": 0.0, "budget_utilization": 0.0 },
        "outcome": { "status": "accepted", "acceptance_basis": ["ci-green"], "measures": [
            format!("admission.ticket_digest={ticket_digest}"),
            format!("result-tree.v1={result_tree_digest}"),
        ]},
    });
    EvidenceStore::new(pool.clone())
        .append(&serde_json::to_vec(&envelope).expect("serializable terminal"))
        .await
        .expect("append accepted execution terminal");
}

/// Appends an escalated execution terminal.
async fn append_escalated_terminal(pool: &PgPool, execution_id: Uuid, gate: &str) {
    let envelope = json!({
        "schema_version": "evidence-envelope.v2",
        "request_id": execution_id,
        "request_type": "execute",
        "provenance": { "workflow_version": "test", "policy_version": "test" },
        "stages": [],
        "policy": { "risk_tier": "T2", "decisions": [] },
        "economics": { "model_cost_usd": 0.0, "budget_utilization": 0.0 },
        "outcome": { "status": "escalated", "escalation": {
            "gate": gate, "iterations": 1, "defects": ["fixture defect"],
        }},
    });
    EvidenceStore::new(pool.clone())
        .append(&serde_json::to_vec(&envelope).expect("serializable terminal"))
        .await
        .expect("append escalated execution terminal");
}

/// Inserts a publication-ledger row through the real `gh` seam.
async fn publish(pool: &PgPool, execution_id: Uuid, result_tree_digest: &str) {
    PublicationLedger::new(pool.clone())
        .insert(&PublicationRecord {
            request_id: execution_id,
            result_tree_digest: result_tree_digest.to_owned(),
            branch: format!("factory/{execution_id}"),
            head_sha: "b".repeat(40),
            target: PublicationTarget::Local,
            pr_number: None,
            pr_url: None,
            comment_id: None,
            created_at: Utc::now(),
        })
        .await
        .expect("insert publication record");
}

// ---------------------------------------------------------------------
// Durable re-derivation: assemble PlanFacts from database rows only.
// ---------------------------------------------------------------------

/// Mirrors the CLI's fact assembly
/// (`crates/mambo-cli/src/execute.rs::assemble_plan_facts`) using only
/// durable rows read through a given pool, then runs the pure sequencer.
/// Called over freshly connected pools to prove restart re-derivation.
async fn derive_from_database(
    pool: &PgPool,
    planning_id: Uuid,
) -> Result<ClosureDecision, ClosureRefusal> {
    let evidence = EvidenceStore::new(pool.clone());
    let records = evidence
        .get_by_request_id(&planning_id.to_string())
        .await
        .expect("planning evidence chain");
    let envelopes: Vec<Value> = records
        .iter()
        .map(|record| serde_json::from_slice(&record.envelope).expect("stored envelope parses"))
        .collect();
    let terminal = envelopes.first().expect("planning terminal exists");

    let stage_artifact = |name: &str| -> String {
        terminal["stages"]
            .as_array()
            .expect("terminal stages")
            .iter()
            .rev()
            .find(|stage| stage["name"] == name)
            .and_then(|stage| stage["artifacts"][0].as_str())
            .expect("stage artifact digest")
            .to_owned()
    };
    let plan_digest = stage_artifact("architect");
    let decomposition_digest = stage_artifact("tickets");
    let decomposition = ArtifactStore::new(pool.clone())
        .get(&decomposition_digest)
        .await
        .expect("artifact store read")
        .expect("decomposition artifact present");
    let parent_id =
        tickets::preamble_parent_id(&decomposition.content).expect("decomposition preamble");
    let members = tickets::members(&parent_id, &decomposition.content)
        .expect("decomposition members")
        .iter()
        .map(|member| MemberFacts {
            ticket_index: u32::try_from(member.index).expect("index fits u32"),
            member_id: member.id.clone(),
            gate: tickets::member_gate(&member.bytes).expect("valid gate declaration"),
        })
        .collect::<Vec<_>>();

    let mut executions: Vec<MemberExecution> = Vec::new();
    let mut gate_releases = Vec::new();
    for envelope in &envelopes {
        let Some(entries) = envelope["consumptions"].as_array() else {
            continue;
        };
        for entry in entries {
            let consumer_key = entry["consumer_key"].as_str().expect("consumer key");
            if let Some(parsed) = closure::parse_execution_consumer_key(consumer_key) {
                if parsed.planning_request_id != planning_id {
                    continue;
                }
                executions.push(MemberExecution {
                    request_id: parsed.execution_request_id,
                    ticket_index: parsed.ticket_index,
                    asserted_plan_digest: parsed.asserted_plan_digest,
                    outcome: None,
                });
            } else if consumer_key.starts_with("gate-go:") {
                gate_releases.push(GateReleaseFact {
                    gate: entry["gate"].as_str().expect("gate").to_owned(),
                    approved_digest: entry["approved_digest"]
                        .as_str()
                        .expect("approved digest")
                        .to_owned(),
                    consumer_key: consumer_key.to_owned(),
                });
            }
        }
    }

    let ledger = PublicationLedger::new(pool.clone());
    let mut publications = Vec::new();
    for execution in &mut executions {
        let exec_records = evidence
            .get_by_request_id(&execution.request_id.to_string())
            .await
            .expect("execution evidence chain");
        if let Some(first) = exec_records.first() {
            let terminal: Value =
                serde_json::from_slice(&first.envelope).expect("execution terminal parses");
            execution.outcome = match terminal["outcome"]["status"].as_str() {
                Some("accepted") => {
                    let measures = terminal["outcome"]["measures"]
                        .as_array()
                        .expect("accepted terminal measures");
                    let digest = measures
                        .iter()
                        .filter_map(Value::as_str)
                        .find_map(|measure| measure.strip_prefix("result-tree.v1="))
                        .expect("result-tree measure");
                    Some(MemberOutcome::Converged {
                        result_tree_digest: digest.to_owned(),
                    })
                }
                Some("escalated") => Some(MemberOutcome::Escalated {
                    gate: terminal["outcome"]["escalation"]["gate"]
                        .as_str()
                        .expect("escalation gate")
                        .to_owned(),
                    disposition: EscalationDisposition::Unresolved,
                }),
                other => panic!("unexpected execution terminal status {other:?}"),
            };
        }
        if let Some(record) = ledger
            .get(execution.request_id)
            .await
            .expect("publication ledger read")
        {
            publications.push(PublicationFact {
                request_id: record.request_id,
                result_tree_digest: record.result_tree_digest,
            });
        }
    }

    closure::derive(&PlanFacts {
        planning_request_id: planning_id,
        plan_digest,
        members,
        executions,
        publications,
        gate_releases,
    })
}

/// Fresh-pool re-derivation: the restart boundary between every step.
async fn restarted_derivation(
    scratch: &Scratch,
    planning_id: Uuid,
) -> Result<ClosureDecision, ClosureRefusal> {
    let pool = fresh_pool(scratch).await;
    let decision = derive_from_database(&pool, planning_id).await;
    pool.close().await;
    decision
}

fn next_member_index(decision: &Result<ClosureDecision, ClosureRefusal>) -> u32 {
    match decision {
        Ok(ClosureDecision::NextMember { ticket_index, .. }) => *ticket_index,
        other => panic!("expected NextMember, got {other:?}"),
    }
}

/// The planning run's sub-status as `mambo runs --json` reports it.
fn runs_sub_status(scratch: &Scratch, planning_id: Uuid) -> String {
    let output = mambo(scratch, &["runs", "--json"]);
    assert!(output.status.success(), "runs: {}", stderr_of(&output));
    let listing: Vec<Value> = serde_json::from_slice(&output.stdout).expect("runs --json parses");
    listing
        .iter()
        .find(|run| run["request_id"] == planning_id.to_string())
        .expect("planning run listed")["sub_status"]
        .as_str()
        .expect("sub_status string")
        .to_owned()
}

// ---------------------------------------------------------------------
// The sequential progression proof: dispatch → publication barrier →
// gate barrier → release → completion, re-derived across restarts.
// ---------------------------------------------------------------------

#[test]
#[ignore = "requires MAMBO_TEST_*_DATABASE_URL (disposable scratch PostgreSQL)"]
fn restart_safe_progression_publication_and_gate_barriers() {
    let runtime = tokio::runtime::Runtime::new().expect("test runtime");
    let scratch = runtime.block_on(provision());

    // Step 0 — converged plan, nothing dispatched: next member is index 0.
    let fixture = runtime.block_on(async {
        let pool = fresh_pool(&scratch).await;
        let fixture = seed_plan(&pool).await;
        pool.close().await;
        fixture
    });
    let planning = fixture.planning_id;
    assert_eq!(
        next_member_index(&runtime.block_on(restarted_derivation(&scratch, planning))),
        0
    );

    // Step 1 — a reserved dispatch approval makes `mambo execute` eligible;
    // an ingress that passes the skew preflight and then severs the
    // submission forces the uncertain-submission path: the durable request
    // identity is printed BEFORE submission and the refusal carries the
    // reconciliation guidance (never re-dispatch blindly).
    let approval_0 = runtime.block_on(async {
        let pool = fresh_pool(&scratch).await;
        let id = reserve_dispatch(&pool, &fixture).await;
        pool.close().await;
        id
    });
    let (severed_url, severed_handle) = identity_then_severed_ingress();
    let output = mambo_with_ingress(&scratch, &["execute", &planning.to_string()], &severed_url);
    severed_handle.join().expect("severed ingress stub thread");
    assert_eq!(output.status.code(), Some(1), "severed submission fails");
    let stdout = stdout_of(&output);
    assert!(
        stdout.contains("(index 0)"),
        "dispatches member 0: {stdout}"
    );
    assert!(
        stdout.contains("request id:"),
        "identity printed pre-submit"
    );
    let stderr = stderr_of(&output);
    assert!(
        stderr.contains("the submission outcome is uncertain"),
        "reconciliation guidance: {stderr}"
    );
    // The CLI consumed nothing: the approval is still reserved and the
    // sequencer still derives member 0.
    assert_eq!(
        next_member_index(&runtime.block_on(restarted_derivation(&scratch, planning))),
        0
    );

    // Step 2 — simulate admission for member 0, no terminal yet: in-doubt
    // blocks everything, including the execute verb (fresh process).
    let exec_0 = Uuid::now_v7();
    runtime.block_on(async {
        let pool = fresh_pool(&scratch).await;
        simulate_admission(&pool, &fixture, &approval_0, exec_0, 0).await;
        pool.close().await;
    });
    assert!(matches!(
        runtime.block_on(restarted_derivation(&scratch, planning)),
        Ok(ClosureDecision::InDoubt {
            ticket_index: 0,
            ..
        })
    ));
    let output = mambo(&scratch, &["execute", &planning.to_string()]);
    assert_eq!(output.status.code(), Some(1));
    assert!(
        stderr_of(&output).contains("in doubt"),
        "{}",
        stderr_of(&output)
    );

    // Step 3 — accepted terminal, unpublished: the publication barrier
    // parks progression; the accepted member is never re-dispatched and
    // never skipped across restarts.
    let result_tree_0 = runtime.block_on(async {
        let pool = fresh_pool(&scratch).await;
        let digest = ArtifactStore::new(pool.clone())
            .put(
                b"result tree of member A",
                "text/plain",
                Provenance::Factory,
            )
            .await
            .expect("result tree artifact");
        append_accepted_terminal(&pool, exec_0, &digest, &fixture.member_ticket_digests[0]).await;
        pool.close().await;
        digest
    });
    for _ in 0..2 {
        assert!(matches!(
            runtime.block_on(restarted_derivation(&scratch, planning)),
            Ok(ClosureDecision::PublicationParked {
                ticket_index: 0,
                ..
            })
        ));
        let output = mambo(&scratch, &["execute", &planning.to_string()]);
        assert_eq!(output.status.code(), Some(1));
        let stderr = stderr_of(&output);
        assert!(stderr.contains("publication parked"), "{stderr}");
        assert!(stderr.contains("mambo publish"), "{stderr}");
    }
    // The runs read model refines the same durable scenario that blocks
    // the execute verb (T4 integration).
    assert_eq!(runs_sub_status(&scratch, planning), "publication-parked");

    // Step 4 — a publication row for a DIFFERENT execution request does
    // not unblock member 0 (exact-match on request id + digest).
    runtime.block_on(async {
        let pool = fresh_pool(&scratch).await;
        publish(&pool, Uuid::now_v7(), &result_tree_0).await;
        pool.close().await;
    });
    assert!(matches!(
        runtime.block_on(restarted_derivation(&scratch, planning)),
        Ok(ClosureDecision::PublicationParked {
            ticket_index: 0,
            ..
        })
    ));

    // Step 5 — the exact-match publication unblocks exactly one step:
    // member 1 (never member 2, never member 0 again).
    runtime.block_on(async {
        let pool = fresh_pool(&scratch).await;
        publish(&pool, exec_0, &result_tree_0).await;
        pool.close().await;
    });
    assert_eq!(
        next_member_index(&runtime.block_on(restarted_derivation(&scratch, planning))),
        1
    );

    // Step 6 — member 1 (gated) dispatched, accepted, and exactly
    // published: gate parked. A RESERVED gate approval alone (reservation
    // without consumption) does not release it.
    let exec_1 = Uuid::now_v7();
    let result_tree_1 = runtime.block_on(async {
        let pool = fresh_pool(&scratch).await;
        let approval_1 = reserve_dispatch(&pool, &fixture).await;
        simulate_admission(&pool, &fixture, &approval_1, exec_1, 1).await;
        let digest = ArtifactStore::new(pool.clone())
            .put(
                b"result tree of member B",
                "text/plain",
                Provenance::Factory,
            )
            .await
            .expect("result tree artifact");
        append_accepted_terminal(&pool, exec_1, &digest, &fixture.member_ticket_digests[1]).await;
        publish(&pool, exec_1, &digest).await;
        // Reserve the gate approval but do NOT consume it.
        Approvals::new(pool.clone())
            .reserve(
                &repository_policy(),
                identity::Action::Approve,
                &planning.to_string(),
                MEMBER_GATE,
                &digest,
                APPROVER,
            )
            .await
            .expect("reserve gate approval");
        pool.close().await;
        digest
    });
    assert!(matches!(
        runtime.block_on(restarted_derivation(&scratch, planning)),
        Ok(ClosureDecision::GateParked {
            ticket_index: 1,
            ..
        })
    ));
    let output = mambo(&scratch, &["execute", &planning.to_string()]);
    assert_eq!(output.status.code(), Some(1));
    let stderr = stderr_of(&output);
    assert!(stderr.contains("gate parked"), "{stderr}");
    assert!(stderr.contains("mambo approve gate"), "{stderr}");
    assert_eq!(
        runs_sub_status(&scratch, planning),
        format!("gate-parked:{MEMBER_GATE}")
    );

    // Step 7 — `mambo approve gate` (fresh process) consumes the reserved
    // approval under the deterministic consumer key and narrates on the
    // planning chain; only then does member 2 become eligible.
    let output = mambo(
        &scratch,
        &[
            "approve",
            "gate",
            &planning.to_string(),
            "--approver",
            APPROVER,
        ],
    );
    assert!(
        output.status.success(),
        "gate approval: {}",
        stderr_of(&output)
    );
    let stdout = stdout_of(&output);
    assert!(
        stdout.contains(&format!("gate:          {MEMBER_GATE}")),
        "{stdout}"
    );
    assert!(
        stdout.contains(&format!(
            "gate-go:{planning}:1:{MEMBER_GATE}:{result_tree_1}"
        )),
        "deterministic consumer key: {stdout}"
    );
    assert_eq!(
        next_member_index(&runtime.block_on(restarted_derivation(&scratch, planning))),
        2
    );
    // Replaying the gate verb after the release is a refusal, not a second
    // consumption: the next action is dispatching member 2.
    let output = mambo(
        &scratch,
        &[
            "approve",
            "gate",
            &planning.to_string(),
            "--approver",
            APPROVER,
        ],
    );
    assert_eq!(output.status.code(), Some(1));
    assert!(
        stderr_of(&output).contains("no member is gate parked"),
        "{}",
        stderr_of(&output)
    );

    // Step 8 — member 2 accepted + published: the plan is complete, and
    // completion survives restart.
    let exec_2 = Uuid::now_v7();
    runtime.block_on(async {
        let pool = fresh_pool(&scratch).await;
        let approval_2 = reserve_dispatch(&pool, &fixture).await;
        simulate_admission(&pool, &fixture, &approval_2, exec_2, 2).await;
        let digest = ArtifactStore::new(pool.clone())
            .put(
                b"result tree of member C",
                "text/plain",
                Provenance::Factory,
            )
            .await
            .expect("result tree artifact");
        append_accepted_terminal(&pool, exec_2, &digest, &fixture.member_ticket_digests[2]).await;
        publish(&pool, exec_2, &digest).await;
        pool.close().await;
    });
    assert!(matches!(
        runtime.block_on(restarted_derivation(&scratch, planning)),
        Ok(ClosureDecision::Complete)
    ));
    let output = mambo(&scratch, &["execute", &planning.to_string()]);
    assert_eq!(output.status.code(), Some(1));
    assert!(
        stderr_of(&output).contains("already complete"),
        "{}",
        stderr_of(&output)
    );

    runtime.block_on(drop_scratch(&scratch));
}

// ---------------------------------------------------------------------
// Fail-closed states: escalation and duplicate lineage.
// ---------------------------------------------------------------------

#[test]
#[ignore = "requires MAMBO_TEST_*_DATABASE_URL (disposable scratch PostgreSQL)"]
fn escalation_blocks_and_duplicate_lineage_is_surfaced() {
    let runtime = tokio::runtime::Runtime::new().expect("test runtime");
    let scratch = runtime.block_on(provision());

    let (fixture, exec_0) = runtime.block_on(async {
        let pool = fresh_pool(&scratch).await;
        let fixture = seed_plan(&pool).await;
        let approval = reserve_dispatch(&pool, &fixture).await;
        let exec_0 = Uuid::now_v7();
        simulate_admission(&pool, &fixture, &approval, exec_0, 0).await;
        append_escalated_terminal(&pool, exec_0, "budget").await;
        pool.close().await;
        (fixture, exec_0)
    });
    let planning = fixture.planning_id;
    let _ = exec_0;

    // An escalated member parks the plan; the execute verb refuses.
    assert!(matches!(
        runtime.block_on(restarted_derivation(&scratch, planning)),
        Ok(ClosureDecision::EscalationParked {
            ticket_index: 0,
            ..
        })
    ));
    let output = mambo(&scratch, &["execute", &planning.to_string()]);
    assert_eq!(output.status.code(), Some(1));
    let stderr = stderr_of(&output);
    assert!(stderr.contains("escalation parked"), "{stderr}");
    assert!(stderr.contains("budget"), "{stderr}");

    // A second dispatch narration for the SAME member index (the
    // acknowledged concurrent-invocation race) is detected and surfaced as
    // a refusal — never silently resolved.
    runtime.block_on(async {
        let pool = fresh_pool(&scratch).await;
        let approval = reserve_dispatch(&pool, &fixture).await;
        simulate_admission(&pool, &fixture, &approval, Uuid::now_v7(), 0).await;
        pool.close().await;
    });
    assert!(matches!(
        runtime.block_on(restarted_derivation(&scratch, planning)),
        Err(ClosureRefusal::DuplicateLineage {
            ticket_index: 0,
            ..
        })
    ));
    let output = mambo(&scratch, &["execute", &planning.to_string()]);
    assert_eq!(output.status.code(), Some(1));
    assert!(
        stderr_of(&output).contains("invalid lineage"),
        "{}",
        stderr_of(&output)
    );

    runtime.block_on(drop_scratch(&scratch));
}
