//! Gate D human half (MAMBO-3-47, ADR-0012 §Decision item 5): `mambo
//! approve dag` ratifies or rejects the ticket DAG the MAMBO-3-46 machine
//! half parked at `awaiting-ratification`, and `mambo program show` renders
//! that DAG for review.
//!
//! Ratification mirrors Gate P's one accountable command exactly: locate
//! the pinned digest (the validated `decomposition-tree.v1` index digest,
//! recorded first on the terminal tickets stage — MAMBO-3-46 §0.2/§0.4),
//! reserve the approvals row under gate `dag`, append the digest-bound
//! grant evidence record, consume through the blessed `consume_verified`
//! path, then write the `program-authority.v1` record enumerating the
//! member tickets and their tiers (the ADR-0012 autonomy bound: T0/T1 plan
//! approvals later resolve from it; T2+ still require a human).
//!
//! Rejection buys exactly one decomposition rework run carrying the
//! operator's note into the tickets stage input; a second rejection
//! escalates to the operator instead of looping.
//!
//! MAMBO-3-48 closes the loop the factory actually reads from: once the
//! Gate D approval is consumed, the ratified ticket files are published
//! into `docs/tickets/<program-id>/` of the operator's local publication
//! target (ADR-0010), digest-checked against the ratified artifact and
//! narrated onto the program chain. Publication derives entirely from
//! durable state — the consumed approval's digest and instant — so
//! `mambo program publish` re-drives a crashed publication onto the
//! identical factory-authored commit instead of a divergent twin.

use std::fs;
use std::path::Path;
use std::process::ExitCode;

use artifact_store::{ArtifactStore, Provenance};
use chrono::{DateTime, Utc};
use contracts::{
    AcceptanceBasis, EVIDENCE_SCHEMA_VERSION, EscalationRecord, EvidenceApprovalV1,
    EvidenceEnvelope, EvidenceOutcome, EvidenceSchemaVersionProbe, OutcomeStatus,
    PROGRAM_EVIDENCE_SCHEMA_VERSION, PreInvocationFailure, ProgramEvidenceEnvelope,
    ProgramRequestEnvelope, StageName,
    program_dag::{PROGRAM_DAG_SCHEMA_VERSION, ProgramDagManifest},
};
use evidence::{EvidenceRecord, EvidenceStore};
use gh::program_publication::{
    ProgramPublication, RatifiedSpec, RatifiedTicket, StandingRuling, program_tickets_dir,
    publish_program_tickets,
};
use identity::{Action, IdentityPolicy};
use orchestration::decomposition::{
    DAG_MANIFEST_PATH, DECOMPOSITION_TREE_SCHEMA_VERSION, DECOMPOSITION_WORKFLOW_VERSION,
    DecompositionTreeIndex, architecture_spec_digest,
};
use orchestration::design_manifest::DesignVerifyReport;
use orchestration::program_authority::{
    DAG_APPROVAL_GATE, ProgramAuthority, authority_digest_from_measure, authority_measure,
};
use serde_json::json;
use uuid::Uuid;

use crate::{
    CommandFailure, DATABASE_URL_ENV, LOCAL_PUBLISH_REPO_ENV, NamedInvariantsView, ProgramRecord,
    assert_located_digest, database_url, identity_check, recover_program_envelope,
    render_named_invariants, validate_local_repository,
};

/// Run-key suffix of the single bounded rework run a DAG rejection
/// buys (the Gate D twin of `--prd-retry-1`).
const DECOMPOSITION_RETRY_SUFFIX: &str = "--decomposition-retry-1";
/// Escalation gate recorded when a second rejection exhausts the retry.
const DAG_RATIFICATION_ESCALATION_GATE: &str = "dag-ratification";
/// Measure prefix marking a Gate D rejection record. Distinct from the
/// Gate P marker (`prd rejected by `) so DAG rejection counting never
/// mistakes an earlier PRD rejection on the same chain for a spent DAG
/// rework.
const DAG_REJECTION_MEASURE_PREFIX: &str = "dag rejected by ";
/// Measure prefix of the Gate D publication record (MAMBO-3-48). The
/// commit measure is what a replay matches on: a chain already carrying
/// the publication of this exact commit is narrated, not re-narrated.
const PUBLICATION_COMMIT_MEASURE_PREFIX: &str = "program-publication commit ";

pub(crate) fn approve_dag_command(
    request_id: &str,
    approver: &str,
    reject: bool,
    note_file: Option<&str>,
    asserted_digest: Option<&str>,
) -> ExitCode {
    let database_url = match database_url() {
        Ok(url) => url,
        Err(_) => {
            eprintln!("dag ratification failed: {DATABASE_URL_ENV} is not set");
            return ExitCode::FAILURE;
        }
    };
    // Fail closed before any store is touched: no policy, no command.
    let policy = match identity_check::load_repository_policy() {
        Ok(policy) => policy,
        Err(error) => {
            eprintln!("dag ratification failed: {error}");
            return ExitCode::FAILURE;
        }
    };
    let runtime = match tokio::runtime::Runtime::new() {
        Ok(runtime) => runtime,
        Err(error) => {
            eprintln!("dag ratification failed: {error}");
            return ExitCode::FAILURE;
        }
    };
    let result = runtime.block_on(async {
        let pool = sqlx::PgPool::connect(&database_url)
            .await
            .map_err(|error| CommandFailure::new(format!("database connection failed: {error}")))?;
        let result = if reject {
            let note_file = note_file.expect("clap enforces --note-file with --reject");
            reject_dag_inner(&pool, &policy, request_id, approver, note_file).await
        } else {
            approve_dag_inner(&pool, &policy, request_id, approver, asserted_digest).await
        };
        pool.close().await;
        result
    });
    match result {
        Ok(message) => {
            println!("{message}");
            ExitCode::SUCCESS
        }
        Err(failure) => {
            eprintln!(
                "dag ratification failed for {request_id}: {}",
                failure.message
            );
            failure.code
        }
    }
}

/// One record of the mixed-schema program chain: Gate P and the PM runs
/// write `program-evidence.v0` records, while the decomposition run's
/// terminal is an `evidence-envelope.v0` document (the frozen planning
/// vocabulary carries `architect` and `tickets`; the frozen program
/// vocabulary does not). Any other schema version fails the read closed.
#[derive(Debug)]
struct ChainRecord {
    seq: i64,
    envelope: ChainEnvelope,
}

#[derive(Debug)]
enum ChainEnvelope {
    Program(Box<ProgramEvidenceEnvelope>),
    Planning(Box<EvidenceEnvelope>),
    /// A later-schema planning-family record on the program chain — the
    /// escalation-resolution tooling appends `evidence-envelope.v1/v2/v3`
    /// disposition records next to the v0 decomposition terminals. They
    /// carry no DAG facts, so the program views skip them rather than
    /// refuse the whole chain.
    Resolution,
}

fn parse_mixed_chain(records: &[EvidenceRecord]) -> Result<Vec<ChainRecord>, String> {
    records
        .iter()
        .map(|record| {
            let probe: EvidenceSchemaVersionProbe = serde_json::from_slice(&record.envelope)
                .map_err(|error| format!("evidence seq {}: invalid JSON: {error}", record.seq))?;
            let envelope = if probe.schema_version == PROGRAM_EVIDENCE_SCHEMA_VERSION {
                ChainEnvelope::Program(serde_json::from_slice(&record.envelope).map_err(
                    |error| format!("evidence seq {}: invalid envelope: {error}", record.seq),
                )?)
            } else if probe.schema_version == EVIDENCE_SCHEMA_VERSION {
                ChainEnvelope::Planning(serde_json::from_slice(&record.envelope).map_err(
                    |error| format!("evidence seq {}: invalid envelope: {error}", record.seq),
                )?)
            } else if probe.schema_version == contracts::EVIDENCE_SCHEMA_VERSION_V1
                || probe.schema_version == contracts::EVIDENCE_SCHEMA_VERSION_V2
                || probe.schema_version == contracts::EVIDENCE_SCHEMA_VERSION_V3
            {
                ChainEnvelope::Resolution
            } else {
                return Err(format!(
                    "evidence seq {} declares schema_version {:?}; the request is not a \
                     program chain",
                    record.seq, probe.schema_version
                ));
            };
            Ok(ChainRecord {
                seq: record.seq,
                envelope,
            })
        })
        .collect()
}

/// Gate D eligibility: the latest record must be the parked decomposition
/// terminal (`program-decomposition.v1`, outcome pending) and no record on
/// the chain may already carry a consumed `dag`-gate approval. Earlier
/// `prd`-gate consumptions are the normal Gate P history and never block.
fn dag_ratification_eligibility(history: &[ChainRecord]) -> Result<&EvidenceEnvelope, String> {
    let latest = history
        .last()
        .ok_or_else(|| "request has no evidence records".to_owned())?;
    let ChainEnvelope::Planning(terminal) = &latest.envelope else {
        return Err(
            "latest evidence record is not a decomposition terminal; nothing is awaiting \
             DAG ratification"
                .to_owned(),
        );
    };
    if terminal.provenance.workflow_version != DECOMPOSITION_WORKFLOW_VERSION {
        return Err(format!(
            "latest evidence record pins workflow {:?}, expected \
             {DECOMPOSITION_WORKFLOW_VERSION:?}",
            terminal.provenance.workflow_version
        ));
    }
    if terminal.outcome.status != OutcomeStatus::Pending {
        return Err(format!(
            "latest evidence outcome is {}, expected pending",
            terminal.outcome.status.as_str()
        ));
    }
    if let Some(consumed) = history.iter().find(|record| match &record.envelope {
        ChainEnvelope::Program(envelope) => envelope
            .consumptions
            .iter()
            .flatten()
            .any(|consumption| consumption.gate == DAG_APPROVAL_GATE),
        ChainEnvelope::Planning(_) | ChainEnvelope::Resolution => false,
    }) {
        return Err(format!(
            "the DAG was already ratified and consumed (evidence seq {})",
            consumed.seq
        ));
    }
    Ok(terminal)
}

/// The digest Gate D binds: the validated `decomposition-tree.v1` index
/// digest, recorded first on the terminal's last passing tickets stage
/// (MAMBO-3-46 §0.2/§0.4 — the index, never the bare manifest).
fn dag_digest(terminal: &EvidenceEnvelope) -> Result<String, String> {
    let stage = terminal
        .stages
        .iter()
        .rev()
        .find(|stage| stage.name == StageName::Tickets)
        .ok_or_else(|| "the decomposition terminal records no tickets stage".to_owned())?;
    if stage
        .defects
        .as_deref()
        .is_some_and(|defects| !defects.is_empty())
    {
        return Err(
            "the terminal tickets stage records defects; the DAG is not ratifiable".to_owned(),
        );
    }
    stage
        .artifacts
        .as_deref()
        .and_then(|artifacts| artifacts.first())
        .cloned()
        .ok_or_else(|| "the terminal tickets stage records no artifact digest".to_owned())
}

/// Loads the ratified `decomposition-tree.v1` index through the
/// digest-verifying store path (`ArtifactStore::get` re-hashes, so any
/// post-park tampering of the index bytes fails closed).
async fn load_tree_index(
    artifacts: &ArtifactStore,
    tree_digest: &str,
) -> Result<DecompositionTreeIndex, CommandFailure> {
    let index_bytes = artifacts
        .get(tree_digest)
        .await
        .map_err(|error| CommandFailure::new(format!("tree index read failed: {error}")))?
        .ok_or_else(|| {
            CommandFailure::new(format!("tree index artifact {tree_digest} is missing"))
        })?;
    let index: DecompositionTreeIndex = serde_json::from_slice(&index_bytes.content)
        .map_err(|error| CommandFailure::new(format!("stored tree index is invalid: {error}")))?;
    if index.schema_version != DECOMPOSITION_TREE_SCHEMA_VERSION {
        return Err(CommandFailure::new(format!(
            "tree index declares schema_version {:?}, expected \
             {DECOMPOSITION_TREE_SCHEMA_VERSION:?}",
            index.schema_version
        )));
    }
    Ok(index)
}

/// Loads the ratified tree index and its DAG manifest through the
/// digest-verifying store path (`ArtifactStore::get` re-hashes, so any
/// post-park tampering of the index or the manifest bytes fails closed).
async fn load_dag_manifest(
    artifacts: &ArtifactStore,
    tree_digest: &str,
) -> Result<(String, ProgramDagManifest), CommandFailure> {
    let index = load_tree_index(artifacts, tree_digest).await?;
    load_manifest_from_index(artifacts, &index).await
}

/// The DAG manifest an already-loaded tree index names.
async fn load_manifest_from_index(
    artifacts: &ArtifactStore,
    index: &DecompositionTreeIndex,
) -> Result<(String, ProgramDagManifest), CommandFailure> {
    let manifest_ref = index.files.get(DAG_MANIFEST_PATH).cloned().ok_or_else(|| {
        CommandFailure::new(format!(
            "tree index carries no {DAG_MANIFEST_PATH} entry; the DAG manifest cannot \
             be located"
        ))
    })?;
    let manifest_bytes = artifacts
        .get(&manifest_ref)
        .await
        .map_err(|error| CommandFailure::new(format!("DAG manifest read failed: {error}")))?
        .ok_or_else(|| {
            CommandFailure::new(format!("DAG manifest artifact {manifest_ref} is missing"))
        })?;
    let manifest: ProgramDagManifest = serde_json::from_slice(&manifest_bytes.content)
        .map_err(|error| CommandFailure::new(format!("stored DAG manifest is invalid: {error}")))?;
    if manifest.schema_version != PROGRAM_DAG_SCHEMA_VERSION {
        return Err(CommandFailure::new(format!(
            "DAG manifest declares schema_version {:?}, expected {PROGRAM_DAG_SCHEMA_VERSION:?}",
            manifest.schema_version
        )));
    }
    Ok((manifest_ref, manifest))
}

/// Recovers the ratified ticket files of a pinned decomposition tree
/// (MAMBO-3-48): every path the DAG manifest declares a ticket for,
/// resolved to the digest the tree index pins and the bytes the artifact
/// store re-hashes on read. A ticket the index does not name fails the
/// recovery closed — publication never invents a file.
async fn load_ratified_tickets(
    artifacts: &ArtifactStore,
    tree_digest: &str,
) -> Result<Vec<RatifiedTicket>, CommandFailure> {
    let index = load_tree_index(artifacts, tree_digest).await?;
    let (_, manifest) = load_manifest_from_index(artifacts, &index).await?;
    let mut tickets = Vec::with_capacity(manifest.tickets.len());
    for ticket in &manifest.tickets {
        let declared_digest = index.files.get(&ticket.path).cloned().ok_or_else(|| {
            CommandFailure::new(format!(
                "ratified ticket {} declares file {} which the tree index does not name",
                ticket.id, ticket.path
            ))
        })?;
        let artifact = artifacts
            .get(&declared_digest)
            .await
            .map_err(|error| {
                CommandFailure::new(format!("ticket {} read failed: {error}", ticket.path))
            })?
            .ok_or_else(|| {
                CommandFailure::new(format!(
                    "ticket artifact {declared_digest} ({}) is missing",
                    ticket.path
                ))
            })?;
        tickets.push(RatifiedTicket {
            tree_path: ticket.path.clone(),
            declared_digest,
            content: artifact.content,
        });
    }
    Ok(tickets)
}

/// The ratified architecture spec of the decomposition terminal: the
/// architect-stage artifact the member tickets implement, digest-addressed
/// from CAS so the published spec is the VERBATIM stage artifact, never a
/// re-synthesis. Fails OPEN to `None` when the terminal records no
/// architect-or-revise stage (chains and fixtures predating spec
/// co-publication publish tickets exactly as before); fails CLOSED when
/// the stage pins a digest the store cannot produce — a missing spec
/// artifact is an integrity defect, not a degradation.
async fn load_ratified_spec(
    artifacts: &ArtifactStore,
    terminal: &EvidenceEnvelope,
) -> Result<Option<RatifiedSpec>, CommandFailure> {
    let Ok(digest) = architecture_spec_digest(terminal) else {
        return Ok(None);
    };
    let artifact = artifacts
        .get(&digest)
        .await
        .map_err(|error| CommandFailure::new(format!("architecture spec read failed: {error}")))?
        .ok_or_else(|| {
            CommandFailure::new(format!(
                "architecture spec artifact {digest} is pinned by the decomposition \
                 terminal but missing from the artifact store"
            ))
        })?;
    Ok(Some(RatifiedSpec {
        digest,
        content: artifact.content,
    }))
}

/// Standing operator rulings per member: each member's newest REJECTED
/// disposition text, read back through the dispatch facts assembly (the
/// same cumulative-ruling view a retry's `operator_guidance` is briefed
/// with) and keyed by its CAS digest for provenance. A chain that narrates
/// no member-dispatch lineage — the `approve dag` initial publication —
/// has no rulings by construction, so the facts assembly (which expects a
/// dispatched program's intake records) is skipped entirely.
async fn standing_rulings(
    pool: &sqlx::PgPool,
    history: &[ChainRecord],
    program_id: uuid::Uuid,
) -> Result<Vec<StandingRuling>, CommandFailure> {
    let dispatched = history.iter().any(|record| match &record.envelope {
        ChainEnvelope::Program(envelope) => {
            envelope.outcome.measures.iter().flatten().any(|measure| {
                orchestration::program_dispatch::parse_lineage_measure(measure).is_some()
            })
        }
        ChainEnvelope::Planning(_) | ChainEnvelope::Resolution => false,
    });
    if !dispatched {
        return Ok(Vec::new());
    }
    let artifacts = ArtifactStore::new(pool.clone());
    let context = orchestration::program_dispatch::facts::assemble_program_dispatch_facts(
        pool, &artifacts, program_id,
    )
    .await
    .map_err(|error| {
        CommandFailure::new(format!(
            "standing rulings could not be assembled for republication: {error}"
        ))
    })?;
    Ok(context
        .rejected_dispositions
        .into_iter()
        .map(|(member_id, text)| StandingRuling {
            // The disposition artifact is content-addressed, so its CAS
            // digest is exactly the hash of the text read back from it.
            disposition_digest: artifact_store::digest(text.as_bytes()),
            member_id,
            text,
        })
        .collect())
}

/// The consumed Gate D approval on the chain: the ratified tree digest and
/// the instant its consumption was narrated. Both are durable, so a
/// publication re-driven after a crash derives the identical commit.
fn consumed_dag_ratification(history: &[ChainRecord]) -> Result<(String, DateTime<Utc>), String> {
    history
        .iter()
        .rev()
        .find_map(|record| match &record.envelope {
            ChainEnvelope::Program(envelope) => envelope
                .consumptions
                .iter()
                .flatten()
                .find(|consumption| consumption.gate == DAG_APPROVAL_GATE)
                .map(|consumption| (consumption.approved_digest.clone(), consumption.consumed_at)),
            ChainEnvelope::Planning(_) | ChainEnvelope::Resolution => None,
        })
        .ok_or_else(|| {
            "no consumed dag-gate approval exists on this chain; ratify the DAG with \
             `mambo approve dag` before publishing"
                .to_owned()
        })
}

/// The newest decomposition terminal on the chain — the run whose
/// provenance the publication record inherits.
fn latest_decomposition_terminal(history: &[ChainRecord]) -> Result<&EvidenceEnvelope, String> {
    history
        .iter()
        .rev()
        .find_map(|record| match &record.envelope {
            ChainEnvelope::Planning(envelope)
                if envelope.provenance.workflow_version == DECOMPOSITION_WORKFLOW_VERSION =>
            {
                Some(envelope.as_ref())
            }
            _ => None,
        })
        .ok_or_else(|| "no decomposition run on this chain; nothing to publish".to_owned())
}

/// The seq of an existing publication record for exactly this commit, if
/// the chain already carries one: the durable state a replay derives
/// "nothing left to narrate" from.
fn published_commit_seq(history: &[ChainRecord], head_sha: &str) -> Option<i64> {
    let measure = format!("{PUBLICATION_COMMIT_MEASURE_PREFIX}{head_sha}");
    history
        .iter()
        .find(|record| match &record.envelope {
            ChainEnvelope::Program(envelope) => envelope
                .outcome
                .measures
                .iter()
                .flatten()
                .any(|recorded| recorded == &measure),
            ChainEnvelope::Planning(_) | ChainEnvelope::Resolution => false,
        })
        .map(|record| record.seq)
}

/// The publication record's measures: the branch, the commit, the ratified
/// tree the bytes came from, and every published file with its digest.
fn publication_measures(publication: &ProgramPublication, tree_digest: &str) -> Vec<String> {
    let mut measures = vec![
        format!(
            "{PUBLICATION_COMMIT_MEASURE_PREFIX}{}",
            publication.head_sha
        ),
        format!("program-publication branch {}", publication.branch),
        format!("program-publication base {}", publication.base),
        format!("program-publication ratified-tree {tree_digest}"),
    ];
    measures.extend(
        publication
            .tickets
            .iter()
            .map(|ticket| format!("program-publication file {} {}", ticket.path, ticket.digest)),
    );
    // The co-published spec rides its own measure — never a `file`
    // measure, whose stems dispatch reads as member ids.
    if let Some(spec) = &publication.spec {
        measures.push(format!(
            "program-publication spec {} {}",
            spec.path, spec.digest
        ));
    }
    // Each folded standing ruling, cited by the disposition digest whose
    // verbatim text the published ticket now carries.
    measures.extend(publication.rulings.iter().map(|ruling| {
        format!(
            "program-publication rulings {} {}",
            ruling.member_id, ruling.disposition_digest
        )
    }));
    measures
}

/// Gate D publication (MAMBO-3-48), derived end to end from durable
/// state: the consumed approval's digest and instant, the ratified ticket
/// bytes behind that digest, and the local target's own base. The
/// publication itself is idempotent (content-anchored create-or-adopt),
/// and its narration is appended only when the chain does not already
/// carry this exact commit — so a crash anywhere in the sequence converges
/// on one factory-authored commit and one publication record.
async fn publish_ratified_tickets(
    pool: &sqlx::PgPool,
    request_id: &str,
    repository: &Path,
) -> Result<String, CommandFailure> {
    let evidence = EvidenceStore::new(pool.clone());
    let records = evidence
        .get_by_request_id(request_id)
        .await
        .map_err(|error| CommandFailure::new(error.to_string()))?;
    if records.is_empty() {
        return Err(CommandFailure::not_found(format!(
            "evidence request id not found: {request_id}"
        )));
    }
    let history = parse_mixed_chain(&records).map_err(CommandFailure::new)?;
    let (tree_digest, ratified_at) =
        consumed_dag_ratification(&history).map_err(CommandFailure::new)?;
    let terminal = latest_decomposition_terminal(&history).map_err(CommandFailure::new)?;
    let program_id = terminal.request_id;

    let artifacts = ArtifactStore::new(pool.clone());
    let tickets = load_ratified_tickets(&artifacts, &tree_digest).await?;
    let spec = load_ratified_spec(&artifacts, terminal).await?;
    let rulings = standing_rulings(pool, &history, program_id).await?;
    let publication = publish_program_tickets(
        repository,
        program_id,
        &tree_digest,
        &tickets,
        spec.as_ref(),
        &rulings,
        ratified_at,
    )
    .map_err(|error| CommandFailure::new(format!("ticket publication refused: {error}")))?;

    if let Some(seq) = published_commit_seq(&history, &publication.head_sha) {
        return Ok(format!(
            "published tickets for {request_id} are already on the chain (commit {}, \
             branch {}, evidence seq {seq}); nothing to re-narrate",
            publication.head_sha, publication.branch
        ));
    }
    let record = dag_outcome_envelope(
        terminal,
        EvidenceOutcome {
            status: OutcomeStatus::Accepted,
            acceptance_basis: Some(vec![AcceptanceBasis::HumanVerdict]),
            measures: Some(publication_measures(&publication, &tree_digest)),
            escalation: None,
        },
        None,
    );
    let record_bytes = serde_json::to_vec(&record).map_err(|error| {
        CommandFailure::new(format!(
            "publication evidence envelope could not be encoded: {error}"
        ))
    })?;
    let (seq, _) = evidence.append(&record_bytes).await.map_err(|error| {
        CommandFailure::new(format!(
            "the tickets are published at commit {} on branch {} but the publication \
             evidence append failed; re-run `mambo program publish {request_id}` to \
             narrate it: {error}",
            publication.head_sha, publication.branch
        ))
    })?;
    Ok(format!(
        "published {} ticket(s){}{} for {request_id} into {}/ at commit {} (branch {}, \
         base {}); publication record seq {seq}{}",
        publication.tickets.len(),
        match &publication.spec {
            Some(spec) => format!(" and the architecture spec ({})", spec.path),
            None => " (no architect-stage spec on this terminal)".to_owned(),
        },
        if publication.rulings.is_empty() {
            String::new()
        } else {
            format!(", folding {} standing ruling(s)", publication.rulings.len())
        },
        program_tickets_dir(program_id),
        publication.head_sha,
        publication.branch,
        publication.base,
        if publication.adopted {
            " (adopted the existing publication branch)"
        } else {
            ""
        }
    ))
}

/// Resolves the local publication target the Gate D publication writes to.
/// Validated before any ratification write so a misconfigured target
/// refuses the whole command instead of stranding a consumed approval.
fn publication_target() -> Result<std::path::PathBuf, CommandFailure> {
    validate_local_repository(std::env::var(LOCAL_PUBLISH_REPO_ENV).ok().as_deref())
        .map_err(CommandFailure::new)
}

/// `mambo program publish <program-id>` (MAMBO-3-48): re-drives the
/// publication of an already-ratified DAG from durable state. Idempotent
/// by construction — the normal operator use is resuming a publication a
/// crash interrupted.
pub(crate) fn program_publish_command(request_id: &str) -> ExitCode {
    let database_url = match database_url() {
        Ok(url) => url,
        Err(_) => {
            eprintln!("program publish failed: {DATABASE_URL_ENV} is not set");
            return ExitCode::FAILURE;
        }
    };
    let repository = match publication_target() {
        Ok(repository) => repository,
        Err(failure) => {
            eprintln!("program publish failed: {}", failure.message);
            return failure.code;
        }
    };
    let runtime = match tokio::runtime::Runtime::new() {
        Ok(runtime) => runtime,
        Err(error) => {
            eprintln!("program publish failed: {error}");
            return ExitCode::FAILURE;
        }
    };
    let result = runtime.block_on(async {
        let pool = sqlx::PgPool::connect(&database_url)
            .await
            .map_err(|error| CommandFailure::new(format!("database connection failed: {error}")))?;
        let result = publish_ratified_tickets(&pool, request_id, &repository).await;
        pool.close().await;
        result
    });
    match result {
        Ok(message) => {
            println!("{message}");
            ExitCode::SUCCESS
        }
        Err(failure) => {
            eprintln!(
                "program publish failed for {request_id}: {}",
                failure.message
            );
            failure.code
        }
    }
}

/// The Gate D grant/outcome evidence record: a stage-less program envelope
/// derived from the decomposition terminal it rules on, so the grant pins
/// the exact run (workflow version, skills, target refs) it ratifies.
fn dag_outcome_envelope(
    terminal: &EvidenceEnvelope,
    outcome: EvidenceOutcome,
    approvals: Option<Vec<EvidenceApprovalV1>>,
) -> ProgramEvidenceEnvelope {
    ProgramEvidenceEnvelope {
        schema_version: PROGRAM_EVIDENCE_SCHEMA_VERSION.to_owned(),
        request_id: terminal.request_id,
        provenance: terminal.provenance.clone(),
        stages: Vec::new(),
        compensations: None,
        checks: None,
        policy: terminal.policy.clone(),
        economics: terminal.economics.clone(),
        approvals,
        consumptions: None,
        decisions: None,
        release: None,
        outcome,
    }
}

/// Grant flow, mirroring Gate P's one accountable command: locate and
/// display the pinned tree-index digest, reserve the approvals row under
/// gate `dag`, append the digest-bound grant record, consume through the
/// blessed `consume_verified` path, then write the `program-authority.v1`
/// artifact and its narration record enumerating members and tiers. A
/// crash between writes is detection territory (`mambo check consistency`),
/// exactly as for plans and PRDs.
async fn approve_dag_inner(
    pool: &sqlx::PgPool,
    policy: &IdentityPolicy,
    request_id: &str,
    approver: &str,
    asserted_digest: Option<&str>,
) -> Result<String, CommandFailure> {
    if !approvals::is_principal(approver) {
        return Err(CommandFailure::new(format!(
            "approver must be a canonical principal (v1 form): {approver}"
        )));
    }
    let evidence = EvidenceStore::new(pool.clone());
    let records = evidence
        .get_by_request_id(request_id)
        .await
        .map_err(|error| CommandFailure::new(error.to_string()))?;
    if records.is_empty() {
        return Err(CommandFailure::not_found(format!(
            "evidence request id not found: {request_id}"
        )));
    }
    let history = parse_mixed_chain(&records).map_err(CommandFailure::new)?;
    let terminal = dag_ratification_eligibility(&history).map_err(CommandFailure::new)?;
    policy
        .require(approver, Action::Approve)
        .map_err(|error| CommandFailure::new(error.to_string()))?;
    let digest = dag_digest(terminal).map_err(CommandFailure::new)?;
    assert_located_digest(&digest, asserted_digest).map_err(CommandFailure::new)?;

    // MAMBO-3-48: ratification publishes, so the publication target is a
    // prerequisite of the whole command — a misconfigured target refuses
    // here, before anything is reserved, granted, or consumed.
    let repository = publication_target()?;

    // Everything the authority record needs is recovered BEFORE the first
    // write: a missing or tampered tree index or manifest fails the whole
    // command closed with nothing reserved.
    let artifacts = ArtifactStore::new(pool.clone());
    let (_, manifest) = load_dag_manifest(&artifacts, &digest).await?;

    let store = approvals::Approvals::new(pool.clone());
    let approval_id = store
        .reserve(
            policy,
            Action::Approve,
            request_id,
            DAG_APPROVAL_GATE,
            &digest,
            approver,
        )
        .await
        .map_err(|error| CommandFailure::new(error.to_string()))?;

    let grant = dag_outcome_envelope(
        terminal,
        EvidenceOutcome {
            status: OutcomeStatus::Accepted,
            acceptance_basis: Some(vec![AcceptanceBasis::HumanVerdict]),
            measures: None,
            escalation: None,
        },
        Some(vec![EvidenceApprovalV1 {
            gate: DAG_APPROVAL_GATE.to_owned(),
            approver: approver.to_owned(),
            approved_digest: digest.clone(),
            granted_at: Utc::now(),
        }]),
    );
    let envelope_bytes = serde_json::to_vec(&grant).map_err(|error| {
        CommandFailure::new(format!(
            "grant evidence envelope could not be encoded: {error}"
        ))
    })?;
    let (seq, _) = evidence.append(&envelope_bytes).await.map_err(|error| {
        CommandFailure::new(format!(
            "approval {approval_id} is reserved but its grant evidence append failed \
             (mambo check consistency will report the gap): {error}"
        ))
    })?;

    let consumer_key = format!("program:{request_id}:dag-ratification");
    let consumed = orchestration::consumption::consume_verified(
        &store,
        &artifacts,
        &evidence,
        &approval_id,
        &consumer_key,
        &digest,
    )
    .await
    .map_err(|error| {
        CommandFailure::new(format!(
            "approval {approval_id} is granted (evidence seq {seq}) but its consumption \
             failed (mambo check consistency will report the gap): {error}"
        ))
    })?;

    // The authority record: the durable fan-out of this one human judgment
    // (ADR-0012 autonomy bound — T0/T1 plan approvals resolve from it).
    let authority = ProgramAuthority::from_ratified_manifest(
        &manifest,
        terminal.request_id,
        approver,
        &approval_id,
        &digest,
    );
    let authority_bytes = serde_json::to_vec(&authority).map_err(|error| {
        CommandFailure::new(format!(
            "program-authority record could not be encoded: {error}"
        ))
    })?;
    let authority_ref = artifacts
        .put(&authority_bytes, "application/json", Provenance::Factory)
        .await
        .map_err(|error| {
            CommandFailure::new(format!(
                "the ratification is fully recorded (consumption narration seq {}) but the \
                 program-authority artifact put failed (mambo check consistency will report \
                 the gap): {error}",
                consumed.narration.seq
            ))
        })?;
    let mut measures = vec![authority_measure(&authority_ref)];
    measures.extend(authority.members.iter().map(|member| {
        format!(
            "program-authority member {} tier {} budget ${:.2}",
            member.id,
            member.risk_tier.as_str(),
            member.budget_usd
        )
    }));
    let authority_record = dag_outcome_envelope(
        terminal,
        EvidenceOutcome {
            status: OutcomeStatus::Accepted,
            acceptance_basis: Some(vec![AcceptanceBasis::HumanVerdict]),
            measures: Some(measures),
            escalation: None,
        },
        None,
    );
    let authority_record_bytes = serde_json::to_vec(&authority_record).map_err(|error| {
        CommandFailure::new(format!(
            "program-authority evidence envelope could not be encoded: {error}"
        ))
    })?;
    let (authority_seq, _) = evidence
        .append(&authority_record_bytes)
        .await
        .map_err(|error| {
            CommandFailure::new(format!(
                "the ratification is fully recorded (consumption narration seq {}) but the \
                 program-authority evidence append failed (mambo check consistency will \
                 report the gap): {error}",
                consumed.narration.seq
            ))
        })?;
    // MAMBO-3-48: the ratified bytes now land where the factory and every
    // human surface read tickets from. Publication derives from the
    // durable chain this ratification just wrote, so a crash here is
    // resumable with `mambo program publish` onto the identical commit.
    let published = publish_ratified_tickets(pool, request_id, &repository)
        .await
        .map_err(|failure| {
            CommandFailure::new(format!(
                "the ratification is fully recorded (program-authority record seq \
                 {authority_seq}) but publication failed; re-run `mambo program publish \
                 {request_id}` to converge: {}",
                failure.message
            ))
        })?;
    Ok(format!(
        "dag digest: {digest}\napproval id: {approval_id}\n\
         ratified dag for {request_id}; grant evidence seq {seq}; consumption narration \
         seq {}; program-authority record seq {authority_seq} ({authority_ref}, {} members); \
         {published}",
        consumed.narration.seq,
        authority.members.len()
    ))
}

/// Prior Gate D rejections on the chain, counted by the DAG-specific
/// measure marker so Gate P rejection records on the same chain never
/// consume the single DAG rework.
fn prior_dag_rejections(history: &[ChainRecord]) -> usize {
    history
        .iter()
        .filter(|record| match &record.envelope {
            ChainEnvelope::Program(envelope) => {
                envelope.outcome.status == OutcomeStatus::Rejected
                    && envelope
                        .outcome
                        .measures
                        .iter()
                        .flatten()
                        .any(|measure| measure.starts_with(DAG_REJECTION_MEASURE_PREFIX))
            }
            ChainEnvelope::Planning(_) | ChainEnvelope::Resolution => false,
        })
        .count()
}

/// The ratified PRD's digest, recovered from the chain's consumed Gate P
/// approval: the rework decomposition run must decompose the same PRD.
fn chain_prd_ref(history: &[ChainRecord]) -> Result<String, String> {
    history
        .iter()
        .rev()
        .find_map(|record| match &record.envelope {
            ChainEnvelope::Program(envelope) => envelope
                .consumptions
                .iter()
                .flatten()
                .find(|consumption| consumption.gate == "prd")
                .map(|consumption| consumption.approved_digest.clone()),
            ChainEnvelope::Planning(_) | ChainEnvelope::Resolution => None,
        })
        .ok_or_else(|| {
            "no consumed prd-gate approval exists on the chain; the rework run cannot pin \
             the ratified PRD"
                .to_owned()
        })
}

/// Model spend already accrued on the chain across both schemas; the
/// rework run respects the one epic envelope.
fn chain_spend_usd(history: &[ChainRecord]) -> f64 {
    history
        .iter()
        .flat_map(|record| -> Box<dyn Iterator<Item = Option<f64>> + '_> {
            match &record.envelope {
                ChainEnvelope::Program(envelope) => Box::new(
                    envelope
                        .stages
                        .iter()
                        .flat_map(|stage| stage.model_invocations.as_deref().unwrap_or_default())
                        .map(|invocation| invocation.cost_usd),
                ),
                ChainEnvelope::Planning(envelope) => Box::new(
                    envelope
                        .stages
                        .iter()
                        .flat_map(|stage| stage.model_invocations.as_deref().unwrap_or_default())
                        .map(|invocation| invocation.cost_usd),
                ),
                // Disposition records carry no stages; their spend is
                // accounted on the chain they resolve.
                ChainEnvelope::Resolution => Box::new(std::iter::empty()),
            }
        })
        .flatten()
        .sum()
}

/// The program-typed records of the chain, in order, for the shared
/// Gate P envelope-recovery helper.
fn program_records(history: &[ChainRecord]) -> Vec<ProgramRecord> {
    history
        .iter()
        .filter_map(|record| match &record.envelope {
            ChainEnvelope::Program(envelope) => Some(ProgramRecord {
                seq: record.seq,
                envelope: (**envelope).clone(),
            }),
            ChainEnvelope::Planning(_) | ChainEnvelope::Resolution => None,
        })
        .collect()
}

/// Rejection flow (ADR-0012: one bounded rework). The accountable note is
/// content-addressed first; the rejection evidence record names it. A
/// first rejection dispatches the single rework decomposition run
/// (`{id}--decomposition-retry-1`) with the note threaded into the tickets
/// stage input; any further rejection escalates the chain to the operator
/// instead of looping.
pub(crate) async fn accept_dag_ratification(
    pool: &sqlx::PgPool,
    policy: &IdentityPolicy,
    request_id: &str,
    approver: &str,
    asserted_digest: Option<&str>,
) -> Result<String, CommandFailure> {
    approve_dag_inner(pool, policy, request_id, approver, asserted_digest).await
}

pub(crate) async fn reject_dag_ratification(
    pool: &sqlx::PgPool,
    policy: &IdentityPolicy,
    request_id: &str,
    approver: &str,
    note: &str,
) -> Result<String, CommandFailure> {
    reject_dag_note_inner(pool, policy, request_id, approver, note).await
}

async fn reject_dag_inner(
    pool: &sqlx::PgPool,
    policy: &IdentityPolicy,
    request_id: &str,
    approver: &str,
    note_file: &str,
) -> Result<String, CommandFailure> {
    let note = fs::read_to_string(note_file)
        .map_err(|error| CommandFailure::new(format!("cannot read note file: {error}")))?;
    reject_dag_note_inner(pool, policy, request_id, approver, &note).await
}

async fn reject_dag_note_inner(
    pool: &sqlx::PgPool,
    policy: &IdentityPolicy,
    request_id: &str,
    approver: &str,
    note: &str,
) -> Result<String, CommandFailure> {
    if !approvals::is_principal(approver) {
        return Err(CommandFailure::new(format!(
            "approver must be a canonical principal (v1 form): {approver}"
        )));
    }
    if note.trim().is_empty() {
        return Err(CommandFailure::new(
            "rejection note must not be empty".to_owned(),
        ));
    }
    let evidence = EvidenceStore::new(pool.clone());
    let records = evidence
        .get_by_request_id(request_id)
        .await
        .map_err(|error| CommandFailure::new(error.to_string()))?;
    if records.is_empty() {
        return Err(CommandFailure::not_found(format!(
            "evidence request id not found: {request_id}"
        )));
    }
    let history = parse_mixed_chain(&records).map_err(CommandFailure::new)?;
    let terminal = dag_ratification_eligibility(&history).map_err(CommandFailure::new)?;
    policy
        .require(approver, Action::Approve)
        .map_err(|error| CommandFailure::new(error.to_string()))?;

    let artifacts = ArtifactStore::new(pool.clone());
    let note_digest = artifacts
        .put(note.as_bytes(), "text/markdown", Provenance::Factory)
        .await
        .map_err(|error| CommandFailure::new(format!("note artifact put failed: {error}")))?;

    // Bounded rework: DAG rejections already on the chain count against
    // the single retry the design grants, before this one is appended.
    let prior_rejections = prior_dag_rejections(&history);
    if prior_rejections >= 1 {
        // Retry already spent: escalate to the operator, do not loop.
        let escalated = dag_outcome_envelope(
            terminal,
            EvidenceOutcome {
                status: OutcomeStatus::Escalated,
                acceptance_basis: None,
                measures: None,
                escalation: Some(EscalationRecord {
                    gate: DAG_RATIFICATION_ESCALATION_GATE.to_owned(),
                    iterations: u32::try_from(prior_rejections + 1).unwrap_or(u32::MAX),
                    defects: vec![format!(
                        "dag rejected again by {approver} after the bounded rework run; \
                         note {note_digest}"
                    )],
                }),
            },
            None,
        );
        let envelope_bytes = serde_json::to_vec(&escalated).map_err(|error| {
            CommandFailure::new(format!("escalation envelope could not be encoded: {error}"))
        })?;
        let (seq, _) = evidence
            .append(&envelope_bytes)
            .await
            .map_err(|error| CommandFailure::new(error.to_string()))?;
        return Ok(format!(
            "rejection note: {note_digest}\n\
             rejected dag for {request_id}; rework exhausted — escalated to the operator \
             (gate {DAG_RATIFICATION_ESCALATION_GATE}, evidence seq {seq})"
        ));
    }

    // Everything the rework dispatch needs is recovered BEFORE the write.
    let program = recover_program_envelope(&program_records(&history), &artifacts).await?;
    let target_refs = terminal
        .provenance
        .target_refs
        .clone()
        .filter(|refs| !refs.is_empty())
        .ok_or_else(|| {
            CommandFailure::new(
                "the decomposition terminal records no target refs; the rework dispatch \
                 cannot pin the checkout"
                    .to_owned(),
            )
        })?;
    let prd_ref = chain_prd_ref(&history).map_err(CommandFailure::new)?;
    let prior_model_spend_usd = chain_spend_usd(&history);

    let rejected = dag_outcome_envelope(
        terminal,
        EvidenceOutcome {
            status: OutcomeStatus::Rejected,
            acceptance_basis: None,
            measures: Some(vec![format!(
                "{DAG_REJECTION_MEASURE_PREFIX}{approver}; note {note_digest}; one \
                 decomposition rework run dispatched"
            )]),
            escalation: None,
        },
        None,
    );
    let envelope_bytes = serde_json::to_vec(&rejected).map_err(|error| {
        CommandFailure::new(format!("rejection envelope could not be encoded: {error}"))
    })?;
    let (seq, _) = evidence
        .append(&envelope_bytes)
        .await
        .map_err(|error| CommandFailure::new(error.to_string()))?;

    let disposition = dispatch_decomposition_retry(
        pool,
        request_id,
        &program,
        &target_refs,
        &prd_ref,
        prior_model_spend_usd,
        note,
    )
    .await?;
    Ok(format!(
        "rejection note: {note_digest}\n\
         rejected dag for {request_id}; rejection evidence seq {seq}; rework run \
         {request_id}{DECOMPOSITION_RETRY_SUFFIX} {}",
        disposition.describe()
    ))
}

/// Everything the bounded decomposition rework dispatch needs, recovered
/// from the durable chain BEFORE any evidence write — a chain that cannot
/// supply these must refuse the rework instead of stranding a recorded
/// rejection it cannot honor.
pub(crate) struct DecompositionReworkInputs {
    program: ProgramRequestEnvelope,
    target_refs: Vec<String>,
    prd_ref: String,
    prior_model_spend_usd: f64,
}

/// Recovers the rework-dispatch inputs from the chain's durable records:
/// the admitted program envelope (Gate P history), the latest
/// decomposition terminal's target refs, the consumed ratified-PRD digest,
/// and the spend already accrued. Shared by Gate D rejection (parked DAG)
/// and the escalation-resolve rework path (critique-gate escalation, which
/// parks nothing).
pub(crate) async fn prepare_decomposition_rework(
    pool: &sqlx::PgPool,
    records: &[EvidenceRecord],
) -> Result<DecompositionReworkInputs, CommandFailure> {
    let history = parse_mixed_chain(records).map_err(CommandFailure::new)?;
    let terminal = history
        .iter()
        .rev()
        .find_map(|record| match &record.envelope {
            ChainEnvelope::Planning(envelope)
                if envelope.provenance.workflow_version == DECOMPOSITION_WORKFLOW_VERSION =>
            {
                Some(envelope.as_ref())
            }
            ChainEnvelope::Planning(_) | ChainEnvelope::Program(_) | ChainEnvelope::Resolution => {
                None
            }
        })
        .ok_or_else(|| {
            CommandFailure::new(
                "the chain records no decomposition terminal; there is no rework to dispatch"
                    .to_owned(),
            )
        })?;
    let target_refs = terminal
        .provenance
        .target_refs
        .clone()
        .filter(|refs| !refs.is_empty())
        .ok_or_else(|| {
            CommandFailure::new(
                "the decomposition terminal records no target refs; the rework dispatch \
                 cannot pin the checkout"
                    .to_owned(),
            )
        })?;
    let artifacts = ArtifactStore::new(pool.clone());
    let program = recover_program_envelope(&program_records(&history), &artifacts).await?;
    let prd_ref = chain_prd_ref(&history).map_err(CommandFailure::new)?;
    let prior_model_spend_usd = chain_spend_usd(&history);
    Ok(DecompositionReworkInputs {
        program,
        target_refs,
        prd_ref,
        prior_model_spend_usd,
    })
}

/// True when the chain already spent its one bounded decomposition rework:
/// a prior Gate D rejection record dispatched it (its run key is taken),
/// so a further dispatch could only attach to that run and never execute.
pub(crate) fn decomposition_rework_dispatched(records: &[EvidenceRecord]) -> Result<bool, String> {
    let history = parse_mixed_chain(records)?;
    Ok(prior_dag_rejections(&history) >= 1)
}

/// Dispatches the single bounded rework decomposition run from recovered
/// inputs. The run key is `{id}--decomposition-retry-1`, so a repeat after
/// a crash is idempotent (the admission write's uniqueness).
pub(crate) async fn dispatch_decomposition_rework(
    pool: &sqlx::PgPool,
    request_id: &str,
    inputs: &DecompositionReworkInputs,
    note: &str,
) -> Result<crate::run_submit::SubmitDisposition, CommandFailure> {
    dispatch_decomposition_retry(
        pool,
        request_id,
        &inputs.program,
        &inputs.target_refs,
        &inputs.prd_ref,
        inputs.prior_model_spend_usd,
        note,
    )
    .await
}

/// The rework run key for `request_id` — named in operator-facing messages.
pub(crate) fn decomposition_rework_run_key(request_id: &str) -> String {
    format!("{request_id}{DECOMPOSITION_RETRY_SUFFIX}")
}

fn dispatched_rework_measure(records: &[EvidenceRecord], run_key: &str) -> bool {
    let expected = format!("decomposition rework dispatched: one bounded run {run_key}");
    records.iter().any(|record| {
        serde_json::from_slice::<serde_json::Value>(&record.envelope)
            .ok()
            .and_then(|value| value.get("outcome")?.get("measures")?.as_array().cloned())
            .is_some_and(|measures| {
                measures
                    .iter()
                    .any(|measure| measure.as_str() == Some(&expected))
            })
    })
}

fn tooling_failed_decomposition_terminal(history: &[ChainRecord]) -> Result<(), String> {
    let latest = history
        .last()
        .ok_or_else(|| "program chain has no evidence records".to_owned())?;
    let ChainEnvelope::Planning(envelope) = &latest.envelope else {
        return Err("latest evidence is not a decomposition terminal".to_owned());
    };
    if envelope.provenance.workflow_version != DECOMPOSITION_WORKFLOW_VERSION
        || envelope.outcome.status != OutcomeStatus::Abandoned
    {
        return Err("latest evidence is not an abandoned decomposition run".to_owned());
    }
    let stage = envelope
        .stages
        .last()
        .ok_or_else(|| "abandoned decomposition records no failed stage".to_owned())?;
    if stage.pre_invocation_failure != Some(PreInvocationFailure::DispatchTimeout)
        || stage
            .model_invocations
            .as_ref()
            .is_some_and(|invocations| !invocations.is_empty())
    {
        return Err(
            "abandoned decomposition is not an invocation-free dispatch-timeout tooling failure"
                .to_owned(),
        );
    }
    Ok(())
}

/// Re-arms the SAME single bounded decomposition rework after an
/// invocation-free dispatch timeout. This consumes no second semantic rework:
/// the deterministic run key and original payload are retained.
pub async fn retry_decomposition_rework(
    pool: &sqlx::PgPool,
    request_id: &str,
) -> Result<String, CommandFailure> {
    Uuid::parse_str(request_id)
        .map_err(|_| CommandFailure::new(format!("{request_id} is not a UUID")))?;
    let evidence = EvidenceStore::new(pool.clone());
    let records = evidence
        .get_by_request_id(request_id)
        .await
        .map_err(|error| CommandFailure::new(error.to_string()))?;
    if records.is_empty() {
        return Err(CommandFailure::not_found(format!(
            "evidence request id not found: {request_id}"
        )));
    }
    let history = parse_mixed_chain(&records).map_err(CommandFailure::new)?;
    tooling_failed_decomposition_terminal(&history).map_err(CommandFailure::new)?;
    let run_key = decomposition_rework_run_key(request_id);
    if !dispatched_rework_measure(&records, &run_key) {
        return Err(CommandFailure::new(
            "the chain does not record dispatch of the bounded decomposition rework".to_owned(),
        ));
    }
    let store = crate::run_submit::store_for(pool);
    let row = store
        .find(&run_key)
        .await
        .map_err(|error| CommandFailure::new(error.to_string()))?
        .ok_or_else(|| CommandFailure::new(format!("rework run {run_key} is missing")))?;
    if row.workflow != run_state::WorkflowKind::ProgramDecomposition
        || row.status != run_state::RunStatus::Terminal
        || row.step != "decomposition-abandoned"
    {
        return Err(CommandFailure::new(format!(
            "rework run {run_key} is not terminal at decomposition-abandoned"
        )));
    }
    let rearmed = store
        .rearm_terminal(
            &run_key,
            "decomposition-abandoned",
            "decomposition-tooling-rearmed",
        )
        .await
        .map_err(|error| CommandFailure::new(error.to_string()))?;
    if !rearmed {
        return Err(CommandFailure::new(format!(
            "rework run {run_key} changed concurrently; inspect it before retrying"
        )));
    }
    Ok(run_key)
}

/// Enqueues the single bounded rework decomposition run for the run-state
/// engine, mirroring the Gate P dispatch payloads exactly, plus the
/// rejection note the tickets stage consumes in its deterministic
/// instruction. The run key is `{id}--decomposition-retry-1`, so a repeat
/// of this command after a crash is idempotent.
#[allow(clippy::too_many_arguments)]
async fn dispatch_decomposition_retry(
    pool: &sqlx::PgPool,
    request_id: &str,
    program: &ProgramRequestEnvelope,
    target_refs: &[String],
    prd_ref: &str,
    prior_model_spend_usd: f64,
    note: &str,
) -> Result<crate::run_submit::SubmitDisposition, CommandFailure> {
    let (checkout_ref, context_budget_bytes) = crate::dispatch_context()?;
    let payload = crate::decomposition_run_payload(
        program,
        target_refs,
        &checkout_ref,
        context_budget_bytes,
        prd_ref,
        prior_model_spend_usd,
        Some(note),
    );
    crate::run_submit::submit_run(
        &crate::run_submit::store_for(pool),
        &format!("{request_id}{DECOMPOSITION_RETRY_SUFFIX}"),
        run_state::WorkflowKind::ProgramDecomposition,
        &payload,
    )
    .await
}

// ---------------------------------------------------------------------------
// `mambo program show` — Gate D review rendering (MAMBO-3-47).
// ---------------------------------------------------------------------------

pub(crate) fn program_show_command(request_id: &str, json: bool) -> ExitCode {
    let database_url = match database_url() {
        Ok(url) => url,
        Err(_) => {
            eprintln!("program show failed: {DATABASE_URL_ENV} is not set");
            return ExitCode::FAILURE;
        }
    };
    let runtime = match tokio::runtime::Runtime::new() {
        Ok(runtime) => runtime,
        Err(error) => {
            eprintln!("program show failed: {error}");
            return ExitCode::FAILURE;
        }
    };
    let result = runtime.block_on(async {
        let pool = sqlx::PgPool::connect(&database_url)
            .await
            .map_err(|error| CommandFailure::new(format!("database connection failed: {error}")))?;
        let result = program_show_inner(&pool, request_id, json).await;
        pool.close().await;
        result
    });
    match result {
        Ok(rendered) => {
            println!("{rendered}");
            ExitCode::SUCCESS
        }
        Err(failure) => {
            eprintln!("program show failed for {request_id}: {}", failure.message);
            failure.code
        }
    }
}

async fn program_show_inner(
    pool: &sqlx::PgPool,
    request_id: &str,
    json: bool,
) -> Result<String, CommandFailure> {
    let evidence = EvidenceStore::new(pool.clone());
    let records = evidence
        .get_by_request_id(request_id)
        .await
        .map_err(|error| CommandFailure::new(error.to_string()))?;
    if records.is_empty() {
        return Err(CommandFailure::not_found(format!(
            "evidence request id not found: {request_id}"
        )));
    }
    let history = parse_mixed_chain(&records).map_err(CommandFailure::new)?;
    let tree_digest = latest_dag_tree_digest(&history).map_err(CommandFailure::new)?;
    let artifacts = ArtifactStore::new(pool.clone());
    let (manifest_ref, manifest) = load_dag_manifest(&artifacts, &tree_digest).await?;
    let ratified = history.iter().any(|record| match &record.envelope {
        ChainEnvelope::Program(envelope) => envelope
            .outcome
            .measures
            .iter()
            .flatten()
            .any(|measure| authority_digest_from_measure(measure).is_some()),
        ChainEnvelope::Planning(_) | ChainEnvelope::Resolution => false,
    });
    let invariants = chain_named_invariants(&history, &artifacts).await;
    let coverage = invariant_coverage(&artifacts, &tree_digest, &manifest, &invariants).await;
    let design_verify = design_verify_view(&history, &artifacts).await;
    let views = ReviewViews {
        invariants: &invariants,
        coverage: &coverage,
        design_verify: &design_verify,
    };
    // SALSA-3-37: the live dispatch queue, assembled best-effort. A
    // program that is not ratified or not yet dispatched has no queue, and
    // that is a fact to render rather than a failure to abort the review.
    let queue = crate::program_queue::queue_view(pool, request_id).await;
    if json {
        let mut value = program_show_json(
            request_id,
            &tree_digest,
            &manifest_ref,
            ratified,
            &manifest,
            &views,
        );
        if let Some(object) = value.as_object_mut() {
            object.insert(
                "dispatch_queue".to_owned(),
                crate::program_queue::queue_json(&queue),
            );
        }
        return serde_json::to_string_pretty(&value)
            .map_err(|error| CommandFailure::new(format!("rendering failed: {error}")));
    }
    let mut rendered = render_manifest(
        request_id,
        &tree_digest,
        &manifest_ref,
        ratified,
        &manifest,
        &views,
    );
    rendered.push_str(&crate::program_queue::render_queue(&queue));
    Ok(rendered)
}

/// The Gate D invariant coverage map (MAMBO-3-66): which tickets of the
/// shown plan stamp each invariant the requirements document names, so an
/// operator's ratification visibly covers the assignment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum InvariantCoverageView {
    /// There is nothing to map: the requirements document declares no
    /// named invariants, or none could be read. Carries the stated reason.
    NotApplicable(String),
    /// The invariants are known but the plan's ticket stamps could not be
    /// read. Review rendering states the reason rather than claiming
    /// coverage it did not verify.
    Unavailable(String),
    /// The mapped assignment: each invariant with the tickets stamping it
    /// (an empty list is an uncovered invariant), plus every stamp naming
    /// an invariant the requirements document does not declare.
    Mapped {
        entries: Vec<(String, Vec<String>)>,
        unknown: Vec<(String, String)>,
    },
}

impl InvariantCoverageView {
    /// The machine form: one object carrying the state and the mapping, so
    /// a consumer never has to re-read the ticket files.
    pub(crate) fn to_json(&self) -> serde_json::Value {
        let (status, entries, unknown) = match self {
            Self::NotApplicable(_) => ("not_applicable", &[][..], &[][..]),
            Self::Unavailable(_) => ("unavailable", &[][..], &[][..]),
            Self::Mapped { entries, unknown } => ("mapped", entries.as_slice(), unknown.as_slice()),
        };
        json!({
            "status": status,
            "entries": entries
                .iter()
                .map(|(id, tickets)| json!({"id": id, "tickets": tickets}))
                .collect::<Vec<_>>(),
            "unknown": unknown
                .iter()
                .map(|(ticket, id)| json!({"ticket": ticket, "id": id}))
                .collect::<Vec<_>>(),
        })
    }
}

/// Maps declared invariants against the plan's stamps (MAMBO-3-66). Pure:
/// `stamps` is `(ticket id, stamped ids)` in manifest (build) order, and
/// only stamps the frozen ticket lint accepts ever reach it, so the map
/// never honors what intake would refuse.
fn map_invariant_coverage(
    declared: &[contracts::prd_lint::NamedInvariant],
    stamps: &[(String, Vec<String>)],
) -> InvariantCoverageView {
    let entries = declared
        .iter()
        .map(|invariant| {
            let tickets = stamps
                .iter()
                .filter(|(_, stamped)| stamped.contains(&invariant.id))
                .map(|(ticket, _)| ticket.clone())
                .collect();
            (invariant.id.clone(), tickets)
        })
        .collect();
    let unknown = stamps
        .iter()
        .flat_map(|(ticket, stamped)| {
            stamped
                .iter()
                .filter(|id| !declared.iter().any(|invariant| invariant.id == **id))
                .map(move |id| (ticket.clone(), id.clone()))
        })
        .collect();
    InvariantCoverageView::Mapped { entries, unknown }
}

/// Reads the plan's ticket stamps and maps them against the requirements
/// document's named invariants. A plan whose requirements document names
/// no invariants costs no extra read: the map is not applicable and the
/// ticket files are never fetched.
async fn invariant_coverage(
    artifacts: &ArtifactStore,
    tree_digest: &str,
    manifest: &ProgramDagManifest,
    invariants: &NamedInvariantsView,
) -> InvariantCoverageView {
    let declared = match invariants {
        NamedInvariantsView::Unavailable(why) => {
            return InvariantCoverageView::NotApplicable(format!(
                "the named invariants are unavailable: {why}"
            ));
        }
        NamedInvariantsView::Absent => {
            return InvariantCoverageView::NotApplicable(format!(
                "the requirements document declares no `{}` section",
                contracts::prd_lint::NAMED_INVARIANTS_MARKER
            ));
        }
        NamedInvariantsView::Declared(declared) if declared.is_empty() => {
            return InvariantCoverageView::NotApplicable(
                "the requirements document declares no well-formed invariant".to_owned(),
            );
        }
        NamedInvariantsView::Declared(declared) => declared,
    };
    let tickets = match load_ratified_tickets(artifacts, tree_digest).await {
        Ok(tickets) => tickets,
        Err(failure) => return InvariantCoverageView::Unavailable(failure.message),
    };
    let ticket_id = |path: &str| {
        manifest
            .tickets
            .iter()
            .find(|ticket| ticket.path == path)
            .map_or_else(|| path.to_owned(), |ticket| ticket.id.clone())
    };
    let stamps: Vec<(String, Vec<String>)> = tickets
        .iter()
        .map(|ticket| {
            let stamped = match std::str::from_utf8(&ticket.content) {
                Ok(content) => contracts::ticket_lint::stamped_invariants(content),
                Err(_) => Vec::new(),
            };
            (ticket_id(&ticket.tree_path), stamped)
        })
        .collect();
    map_invariant_coverage(declared, &stamps)
}

/// The invariant coverage block every plan review surface renders: which
/// tickets uphold each named invariant, which invariant nobody claimed,
/// and which stamp names an invariant the requirements document does not
/// declare. Pure rendering — no IO, no truncation.
fn render_invariant_coverage(view: &InvariantCoverageView) -> String {
    use std::fmt::Write as _;
    let mut out = String::from("invariant coverage:\n");
    match view {
        InvariantCoverageView::NotApplicable(why) => {
            let _ = writeln!(out, "  (not applicable: {why})");
        }
        InvariantCoverageView::Unavailable(why) => {
            let _ = writeln!(out, "  (unavailable: {why})");
        }
        InvariantCoverageView::Mapped { entries, unknown } => {
            for (id, tickets) in entries {
                if tickets.is_empty() {
                    let _ = writeln!(out, "  {id} -> (no ticket stamps this invariant)");
                } else {
                    let _ = writeln!(out, "  {id} -> {}", tickets.join(", "));
                }
            }
            for (ticket, id) in unknown {
                let _ = writeln!(
                    out,
                    "  {ticket} stamps {id}, which the requirements document does not declare"
                );
            }
        }
    }
    out.trim_end().to_owned()
}

/// The named invariants of the chain's ratified PRD (MAMBO-3-62). Review
/// rendering never fails closed on them: a chain with no ratified PRD, or
/// an unreadable one, renders the stated reason instead of nothing.
async fn chain_named_invariants(
    history: &[ChainRecord],
    artifacts: &ArtifactStore,
) -> NamedInvariantsView {
    let prd_ref = match chain_prd_ref(history) {
        Ok(prd_ref) => prd_ref,
        Err(why) => return NamedInvariantsView::Unavailable(why),
    };
    match artifacts.get(&prd_ref).await {
        Ok(Some(blob)) => match String::from_utf8(blob.content) {
            Ok(content) => NamedInvariantsView::of_prd(&content),
            Err(_) => NamedInvariantsView::Unavailable(format!(
                "ratified prd {prd_ref} is not valid UTF-8"
            )),
        },
        Ok(None) => NamedInvariantsView::Unavailable(format!("ratified prd {prd_ref} is missing")),
        Err(error) => {
            NamedInvariantsView::Unavailable(format!("ratified prd {prd_ref} read failed: {error}"))
        }
    }
}

/// The design-verify outcome of the shown plan (MAMBO-3-63): what the
/// formal step decided per architecture component before this plan's
/// tickets were written. Review rendering never fails closed on it — a
/// chain with no design-verify record renders the stated reason.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum DesignVerifyView {
    /// No readable design-verify report exists for this plan. Carries the
    /// stated reason; it is never read as a pass.
    Unavailable(String),
    /// The recorded report, as the step decided it.
    Reported(DesignVerifyReport),
}

impl DesignVerifyView {
    /// The machine form: the step's status and one entry per component,
    /// so a consumer never has to re-read the architecture artifact.
    pub(crate) fn to_json(&self) -> serde_json::Value {
        match self {
            Self::Unavailable(why) => json!({
                "status": "unavailable",
                "reason": why,
                "components": [],
                "findings": [],
            }),
            Self::Reported(report) => {
                let mut value = report.to_json();
                // `schema_version` is the artifact's own kind id; the view
                // carries the decided fields, not a second kind claim.
                if let Some(object) = value.as_object_mut() {
                    object.remove("schema_version");
                    object.insert("reason".to_owned(), json!(null));
                }
                value
            }
        }
    }
}

/// Reads the design-verify report the accepted architecture of the shown
/// plan was gated on (MAMBO-3-63). Fail-closed: only a document that
/// declares the report kind in its own bytes is honored as one.
async fn design_verify_view(
    history: &[ChainRecord],
    artifacts: &ArtifactStore,
) -> DesignVerifyView {
    let Some(envelope) = history
        .iter()
        .rev()
        .find_map(|record| match &record.envelope {
            ChainEnvelope::Planning(envelope)
                if envelope.provenance.workflow_version == DECOMPOSITION_WORKFLOW_VERSION =>
            {
                Some(envelope)
            }
            _ => None,
        })
    else {
        return DesignVerifyView::Unavailable(
            "no decomposition run on this chain recorded a design-verify step".to_owned(),
        );
    };
    let references: Vec<&String> = envelope
        .stages
        .iter()
        .rev()
        .find(|stage| stage.name == StageName::Critique)
        .and_then(|stage| stage.artifacts.as_ref())
        .map(|artifacts| artifacts.iter().collect())
        .unwrap_or_default();
    if references.is_empty() {
        return DesignVerifyView::Unavailable(
            "the accepted architecture of this plan records no design-verify artifact".to_owned(),
        );
    }
    let mut last_error = None;
    for reference in references {
        match artifacts.get(reference).await {
            Ok(Some(blob)) => match DesignVerifyReport::parse(&blob.content) {
                Ok(report) => return DesignVerifyView::Reported(report),
                Err(why) => last_error = Some(why),
            },
            Ok(None) => last_error = Some(format!("artifact {reference} is missing")),
            Err(error) => last_error = Some(format!("artifact {reference} read failed: {error}")),
        }
    }
    DesignVerifyView::Unavailable(format!(
        "no design-verify report could be read from the accepted architecture: {}",
        last_error.unwrap_or_else(|| "no candidate artifact".to_owned())
    ))
}

/// The design-verify block every plan review surface renders: which
/// components were machine-checked, which were skipped and on what stated
/// justification, and what any refusal found. Pure rendering — no IO.
fn render_design_verify(view: &DesignVerifyView) -> String {
    use std::fmt::Write as _;
    let mut out = String::from("design verify:\n");
    match view {
        DesignVerifyView::Unavailable(why) => {
            let _ = writeln!(out, "  (unavailable: {why})");
        }
        DesignVerifyView::Reported(report) => {
            let _ = writeln!(out, "  status: {}", report.status.as_str());
            for component in &report.components {
                let _ = writeln!(
                    out,
                    "  {} — formal {} — {}",
                    component.name,
                    component.formal.as_str(),
                    component.status.as_str()
                );
                if let Some(justification) = &component.justification {
                    let _ = writeln!(out, "    justification: {justification}");
                }
                if !component.invariants.is_empty() {
                    let _ = writeln!(out, "    invariants: {}", component.invariants.join(", "));
                }
                if !component.properties.is_empty() {
                    let _ = writeln!(out, "    properties: {}", component.properties.join(", "));
                }
                if let Some(digest) = &component.transcript_digest {
                    let _ = writeln!(out, "    transcript: {digest}");
                }
                for finding in &component.findings {
                    let _ = writeln!(out, "    {finding}");
                }
            }
            for finding in &report.findings {
                let _ = writeln!(out, "  {finding}");
            }
        }
    }
    out.trim_end().to_owned()
}

/// The derived review blocks `mambo program show` renders beside the
/// plan manifest: the ratified requirements document's named invariants
/// (MAMBO-3-62), the plan's coverage of them (MAMBO-3-66), and the
/// design-verify outcome the architecture was gated on (MAMBO-3-63).
struct ReviewViews<'a> {
    invariants: &'a NamedInvariantsView,
    coverage: &'a InvariantCoverageView,
    design_verify: &'a DesignVerifyView,
}

/// The machine form of `mambo program show` (MAMBO-3-47). MAMBO-3-62
/// appends `named_invariants`, MAMBO-3-66 `invariant_coverage` and
/// MAMBO-3-63 `design_verify`; every pre-existing key is byte-identical.
fn program_show_json(
    request_id: &str,
    tree_digest: &str,
    manifest_ref: &str,
    ratified: bool,
    manifest: &ProgramDagManifest,
    views: &ReviewViews<'_>,
) -> serde_json::Value {
    json!({
        "program_id": request_id,
        "tree_digest": tree_digest,
        "manifest_digest": manifest_ref,
        "ratified": ratified,
        "manifest": manifest,
        "named_invariants": views.invariants.to_json(),
        "invariant_coverage": views.coverage.to_json(),
        "design_verify": views.design_verify.to_json(),
    })
}

/// The newest emitted ticket DAG on the chain: the last decomposition
/// record whose tickets stage emitted a tree index. Rendering is review
/// tooling, so unlike ratification it also renders an already-ratified or
/// rejected DAG.
fn latest_dag_tree_digest(history: &[ChainRecord]) -> Result<String, String> {
    history
        .iter()
        .rev()
        .find_map(|record| match &record.envelope {
            ChainEnvelope::Planning(envelope)
                if envelope.provenance.workflow_version == DECOMPOSITION_WORKFLOW_VERSION =>
            {
                dag_digest(envelope).ok()
            }
            _ => None,
        })
        .ok_or_else(|| {
            "no decomposition run on this chain emitted a ticket DAG; nothing to show".to_owned()
        })
}

fn render_manifest(
    request_id: &str,
    tree_digest: &str,
    manifest_ref: &str,
    ratified: bool,
    manifest: &ProgramDagManifest,
    views: &ReviewViews<'_>,
) -> String {
    use std::fmt::Write as _;
    let mut out = String::new();
    let _ = writeln!(
        out,
        "program {request_id} — ticket plan (DAG) ({}, namespace {})",
        manifest.schema_version, manifest.ticket_namespace
    );
    let _ = writeln!(out, "decomposition tree:    {tree_digest}");
    let _ = writeln!(out, "ticket plan manifest:  {manifest_ref}");
    let _ = writeln!(
        out,
        "ratified:              {}",
        if ratified {
            "yes (program authority recorded)"
        } else {
            "no (awaiting plan review (Gate D))"
        }
    );
    let _ = writeln!(out, "\ntickets (build order):");
    let mut allocated = 0.0_f64;
    for ticket in &manifest.tickets {
        allocated += ticket.budget_usd;
        let _ = writeln!(
            out,
            "  {}  tier {}  budget ${:.2}  {}  {}",
            ticket.id,
            ticket.risk_tier.as_str(),
            ticket.budget_usd,
            ticket.path,
            ticket.title
        );
    }
    let _ = writeln!(
        out,
        "  total allocated ${allocated:.2} across {} tickets",
        manifest.tickets.len()
    );
    let _ = writeln!(out, "\nedges (from depends on to):");
    if manifest.edges.is_empty() {
        let _ = writeln!(out, "  (none)");
    }
    for edge in &manifest.edges {
        let _ = writeln!(out, "  {} -> {}", edge.from, edge.to);
    }
    let _ = writeln!(out, "\np0 coverage:");
    if manifest.p0_coverage.is_empty() {
        let _ = writeln!(
            out,
            "  (the ratified requirements document (PRD) declares no P0 requirement lines)"
        );
    }
    for (requirement, tickets) in &manifest.p0_coverage {
        let _ = writeln!(out, "  {requirement} -> {}", tickets.join(", "));
    }
    let _ = writeln!(out, "\n{}", render_named_invariants(views.invariants));
    let _ = writeln!(out, "\n{}", render_invariant_coverage(views.coverage));
    let _ = writeln!(out, "\n{}", render_design_verify(views.design_verify));
    out.trim_end().to_owned()
}

#[cfg(test)]
mod tests {
    use super::{
        ChainEnvelope, ChainRecord, DAG_REJECTION_MEASURE_PREFIX, DesignVerifyView,
        InvariantCoverageView, ReviewViews, chain_prd_ref, chain_spend_usd, dag_digest,
        dag_ratification_eligibility, decomposition_rework_run_key, dispatched_rework_measure,
        latest_dag_tree_digest, map_invariant_coverage, parse_mixed_chain, prior_dag_rejections,
        program_show_json, render_design_verify, render_invariant_coverage, render_manifest,
        tooling_failed_decomposition_terminal,
    };
    use crate::NamedInvariantsView;
    use chrono::Utc;
    use contracts::{
        AcceptanceBasis, EVIDENCE_SCHEMA_VERSION, Economics, EvidenceConsumptionV2,
        EvidenceEnvelope, EvidenceOutcome, OutcomeStatus, PROGRAM_EVIDENCE_SCHEMA_VERSION,
        PolicyRecord, PreInvocationFailure, ProgramEvidenceEnvelope, Provenance, StageKind,
        StageName, StageRecord, StageVerdict, VerdictKind, program_dag::ProgramDagManifest,
    };
    use evidence::EvidenceRecord;
    use orchestration::design_manifest::DesignVerifyReport;
    use uuid::Uuid;

    const PROGRAM_ID: &str = "01900000-0000-7000-8000-000000000347";

    fn digest(seed: u8) -> String {
        format!("sha256:{}", format!("{seed:02x}").repeat(32))
    }

    fn provenance(workflow_version: &str) -> Provenance {
        Provenance {
            workflow_version: workflow_version.to_owned(),
            policy_version: "policy.v1".to_owned(),
            skill_versions: None,
            context_sources: None,
            target_refs: Some(vec![
                "fixture/repo@0123456789abcdef0123456789abcdef01234567".to_owned(),
            ]),
        }
    }

    fn economics() -> Economics {
        Economics {
            model_cost_usd: 0.25,
            imputed_cost_usd: None,
            execution_seconds: None,
            human_review_seconds: None,
            budget_utilization: 0.01,
        }
    }

    fn policy_record() -> PolicyRecord {
        PolicyRecord {
            risk_tier: contracts::RiskTier::T1,
            tier_raised: None,
            decisions: Vec::new(),
            exceptions: None,
        }
    }

    fn tickets_stage(artifacts: Vec<String>, defects: Option<Vec<String>>) -> StageRecord {
        let at = Utc::now();
        StageRecord {
            stage_id: Uuid::parse_str("01900000-0000-7000-8000-000000000335").unwrap(),
            name: StageName::Tickets,
            kind: StageKind::Probabilistic,
            verdict_kind: VerdictKind::PassFail,
            verdict: if defects.is_some() {
                StageVerdict::Fail
            } else {
                StageVerdict::Pass
            },
            defects,
            started_at: at,
            ended_at: at,
            attempts: 1,
            format_repairs: None,
            execution_plane: None,
            artifacts: Some(artifacts),
            pre_invocation_failure: None,
            model_invocations: Some(vec![contracts::ModelInvocation {
                provider: "fixture".to_owned(),
                model: "scripted".to_owned(),
                input_tokens: 10,
                cached_input_tokens: None,
                output_tokens: 10,
                cost_usd: Some(0.25),
                accounting: contracts::Accounting::GatewayMetered,
                imputation_method: None,
            }]),
        }
    }

    fn decomposition_terminal(status: OutcomeStatus) -> EvidenceEnvelope {
        EvidenceEnvelope {
            schema_version: EVIDENCE_SCHEMA_VERSION.to_owned(),
            request_id: Uuid::parse_str(PROGRAM_ID).unwrap(),
            provenance: provenance("program-decomposition.v1"),
            stages: vec![tickets_stage(vec![digest(0xaa), digest(0xab)], None)],
            compensations: None,
            checks: None,
            policy: policy_record(),
            economics: economics(),
            decisions: None,
            release: None,
            outcome: EvidenceOutcome {
                status,
                acceptance_basis: None,
                measures: None,
                escalation: None,
            },
        }
    }

    fn program_record(
        status: OutcomeStatus,
        measures: Option<Vec<String>>,
        consumptions: Option<Vec<EvidenceConsumptionV2>>,
    ) -> ProgramEvidenceEnvelope {
        ProgramEvidenceEnvelope {
            schema_version: PROGRAM_EVIDENCE_SCHEMA_VERSION.to_owned(),
            request_id: Uuid::parse_str(PROGRAM_ID).unwrap(),
            provenance: provenance("program-prd.v1"),
            stages: Vec::new(),
            compensations: None,
            checks: None,
            policy: policy_record(),
            economics: economics(),
            approvals: None,
            consumptions,
            decisions: None,
            release: None,
            outcome: EvidenceOutcome {
                status,
                acceptance_basis: (status == OutcomeStatus::Accepted)
                    .then(|| vec![AcceptanceBasis::HumanVerdict]),
                measures,
                escalation: None,
            },
        }
    }

    fn consumption(gate: &str, approved_digest: &str) -> EvidenceConsumptionV2 {
        EvidenceConsumptionV2 {
            approval_id: Uuid::parse_str("01900000-0000-7000-8000-00000000c0de").unwrap(),
            gate: gate.to_owned(),
            approved_digest: approved_digest.to_owned(),
            consumer_key: format!("program:{PROGRAM_ID}:{gate}-ratification"),
            consumed_at: Utc::now(),
        }
    }

    fn record<T: serde::Serialize>(seq: i64, envelope: &T) -> EvidenceRecord {
        EvidenceRecord {
            seq,
            request_id: PROGRAM_ID.to_owned(),
            prev_record_hash: "0".repeat(64),
            record_hash: "1".repeat(64),
            envelope: serde_json::to_vec(envelope).expect("fixture envelope serializes"),
        }
    }

    /// A ratifiable chain: a Gate P history (program records, one with the
    /// consumed prd approval) followed by the parked decomposition
    /// terminal.
    fn parked_chain() -> Vec<ChainRecord> {
        let records = vec![
            record(
                1,
                &program_record(
                    OutcomeStatus::Pending,
                    None,
                    Some(vec![consumption("prd", &digest(0x0d))]),
                ),
            ),
            record(2, &decomposition_terminal(OutcomeStatus::Pending)),
        ];
        parse_mixed_chain(&records).expect("fixture chain parses")
    }

    #[test]
    fn tooling_retry_accepts_only_invocation_free_dispatch_timeouts() {
        let mut abandoned = decomposition_terminal(OutcomeStatus::Abandoned);
        abandoned.stages[0].pre_invocation_failure = Some(PreInvocationFailure::DispatchTimeout);
        abandoned.stages[0].model_invocations = None;
        let history = parse_mixed_chain(&[record(1, &abandoned)]).expect("chain parses");
        assert_eq!(tooling_failed_decomposition_terminal(&history), Ok(()));

        abandoned.stages[0].pre_invocation_failure =
            Some(PreInvocationFailure::BudgetAdmissionRefused);
        let history = parse_mixed_chain(&[record(1, &abandoned)]).expect("chain parses");
        assert!(tooling_failed_decomposition_terminal(&history).is_err());

        abandoned.stages[0].pre_invocation_failure = Some(PreInvocationFailure::DispatchTimeout);
        abandoned.stages[0].model_invocations = Some(vec![contracts::ModelInvocation {
            provider: "fixture".to_owned(),
            model: "fixture".to_owned(),
            input_tokens: 1,
            cached_input_tokens: Some(0),
            output_tokens: 1,
            cost_usd: Some(0.01),
            accounting: contracts::Accounting::GatewayMetered,
            imputation_method: None,
        }]);
        let history = parse_mixed_chain(&[record(1, &abandoned)]).expect("chain parses");
        assert!(tooling_failed_decomposition_terminal(&history).is_err());
    }

    #[test]
    fn dispatched_rework_measure_requires_the_exact_run_key() {
        let run_key = decomposition_rework_run_key(PROGRAM_ID);
        let record = record(
            1,
            &serde_json::json!({
                "schema_version": "evidence-envelope.v3",
                "outcome": {"measures": [format!(
                    "decomposition rework dispatched: one bounded run {run_key}"
                )]}
            }),
        );
        assert!(dispatched_rework_measure(&[record], &run_key));
    }

    #[test]
    fn mixed_chain_parses_and_unknown_schema_versions_fail_closed() {
        let history = parked_chain();
        assert!(matches!(history[0].envelope, ChainEnvelope::Program(_)));
        assert!(matches!(history[1].envelope, ChainEnvelope::Planning(_)));
        let alien = record(
            3,
            &serde_json::json!({"schema_version": "evidence-envelope.v9"}),
        );
        let error = parse_mixed_chain(&[alien]).unwrap_err();
        assert!(error.contains("evidence-envelope.v9"), "{error}");
    }

    /// The escalation-resolution tooling appends `evidence-envelope.v3`
    /// disposition records onto the program chain; the program views skip
    /// them instead of refusing the whole read (the seq-532 regression).
    #[test]
    fn mixed_chain_tolerates_planning_family_resolution_records() {
        for version in [
            "evidence-envelope.v1",
            "evidence-envelope.v2",
            "evidence-envelope.v3",
        ] {
            let records = vec![
                record(
                    1,
                    &program_record(
                        OutcomeStatus::Pending,
                        None,
                        Some(vec![consumption("prd", &digest(0x0d))]),
                    ),
                ),
                record(2, &serde_json::json!({"schema_version": version})),
                record(3, &decomposition_terminal(OutcomeStatus::Pending)),
            ];
            let history = parse_mixed_chain(&records).expect("resolution records are tolerated");
            assert!(matches!(history[1].envelope, ChainEnvelope::Resolution));
            // The chain's DAG facts are unaffected by the skipped record.
            assert!(dag_ratification_eligibility(&history).is_ok());
        }
    }

    #[test]
    fn eligibility_requires_the_parked_decomposition_terminal() {
        assert!(dag_ratification_eligibility(&parked_chain()).is_ok());
        // Latest record is a program record: nothing is parked.
        let history = parse_mixed_chain(&[record(
            1,
            &program_record(OutcomeStatus::Pending, None, None),
        )])
        .unwrap();
        let error = dag_ratification_eligibility(&history).unwrap_err();
        assert!(error.contains("not a decomposition terminal"), "{error}");
        // Terminal escalated, not pending.
        let history =
            parse_mixed_chain(&[record(1, &decomposition_terminal(OutcomeStatus::Escalated))])
                .unwrap();
        let error = dag_ratification_eligibility(&history).unwrap_err();
        assert!(error.contains("expected pending"), "{error}");
        // Wrong workflow version on the latest planning record.
        let mut wrong = decomposition_terminal(OutcomeStatus::Pending);
        wrong.provenance.workflow_version = "planning.v1".to_owned();
        let history = parse_mixed_chain(&[record(1, &wrong)]).unwrap();
        let error = dag_ratification_eligibility(&history).unwrap_err();
        assert!(error.contains("program-decomposition.v1"), "{error}");
    }

    /// The chain's Gate P consumption never blocks Gate D; a consumed
    /// `dag`-gate approval always does.
    #[test]
    fn a_consumed_dag_gate_blocks_but_the_prd_gate_does_not() {
        let records = vec![
            record(
                1,
                &program_record(
                    OutcomeStatus::Pending,
                    None,
                    Some(vec![consumption("prd", &digest(0x0d))]),
                ),
            ),
            record(
                2,
                &program_record(
                    OutcomeStatus::Pending,
                    None,
                    Some(vec![consumption("dag", &digest(0xaa))]),
                ),
            ),
            record(3, &decomposition_terminal(OutcomeStatus::Pending)),
        ];
        let history = parse_mixed_chain(&records).unwrap();
        let error = dag_ratification_eligibility(&history).unwrap_err();
        assert!(error.contains("already ratified"), "{error}");
        assert!(dag_ratification_eligibility(&parked_chain()).is_ok());
    }

    /// MAMBO-3-46 §0.4: the validated tree-index digest is recorded first;
    /// a Gate-D retry terminal binds its *last* (passing) tickets stage.
    #[test]
    fn dag_digest_is_the_last_passing_tickets_stages_first_artifact() {
        let terminal = decomposition_terminal(OutcomeStatus::Pending);
        assert_eq!(dag_digest(&terminal).unwrap(), digest(0xaa));
        let mut retry = decomposition_terminal(OutcomeStatus::Pending);
        retry.stages = vec![
            tickets_stage(vec![digest(0x01)], Some(vec!["DAG001 cycle".to_owned()])),
            tickets_stage(vec![digest(0xbb)], None),
        ];
        assert_eq!(dag_digest(&retry).unwrap(), digest(0xbb));
        let mut defective = decomposition_terminal(OutcomeStatus::Pending);
        defective.stages = vec![tickets_stage(
            vec![digest(0x01)],
            Some(vec!["DAG001 cycle".to_owned()]),
        )];
        let error = dag_digest(&defective).unwrap_err();
        assert!(error.contains("defects"), "{error}");
        let mut bare = decomposition_terminal(OutcomeStatus::Pending);
        bare.stages = vec![tickets_stage(Vec::new(), None)];
        let error = dag_digest(&bare).unwrap_err();
        assert!(error.contains("no artifact digest"), "{error}");
    }

    /// Gate P rejection records on the same chain never consume the single
    /// DAG rework; only the DAG-specific marker counts.
    #[test]
    fn dag_rejection_counting_ignores_prd_rejections() {
        let records = vec![
            record(
                1,
                &program_record(
                    OutcomeStatus::Rejected,
                    Some(vec![format!(
                        "prd rejected by operator/mario-guerra; note {}; one rework run \
                         dispatched",
                        digest(0x0e)
                    )]),
                    None,
                ),
            ),
            record(
                2,
                &program_record(
                    OutcomeStatus::Rejected,
                    Some(vec![format!(
                        "{DAG_REJECTION_MEASURE_PREFIX}operator/mario-guerra; note {}; one \
                         decomposition rework run dispatched",
                        digest(0x0f)
                    )]),
                    None,
                ),
            ),
            record(3, &decomposition_terminal(OutcomeStatus::Pending)),
        ];
        let history = parse_mixed_chain(&records).unwrap();
        assert_eq!(prior_dag_rejections(&history), 1);
    }

    #[test]
    fn prd_ref_recovers_from_the_consumed_prd_gate_and_spend_sums_both_schemas() {
        let history = parked_chain();
        assert_eq!(chain_prd_ref(&history).unwrap(), digest(0x0d));
        // One planning tickets stage invocation at $0.25; the stage-less
        // program record contributes nothing.
        assert!((chain_spend_usd(&history) - 0.25).abs() < f64::EPSILON);
        let no_prd =
            parse_mixed_chain(&[record(1, &decomposition_terminal(OutcomeStatus::Pending))])
                .unwrap();
        let error = chain_prd_ref(&no_prd).unwrap_err();
        assert!(error.contains("prd-gate"), "{error}");
    }

    #[test]
    fn show_locates_the_newest_emitted_tree_even_after_later_records() {
        let records = vec![
            record(1, &decomposition_terminal(OutcomeStatus::Pending)),
            record(2, &program_record(OutcomeStatus::Accepted, None, None)),
        ];
        let history = parse_mixed_chain(&records).unwrap();
        assert_eq!(latest_dag_tree_digest(&history).unwrap(), digest(0xaa));
        let empty = parse_mixed_chain(&[record(
            1,
            &program_record(OutcomeStatus::Pending, None, None),
        )])
        .unwrap();
        assert!(latest_dag_tree_digest(&empty).is_err());
    }

    /// The SALSA-3-35 fixture manifest shape every rendering test uses.
    fn fixture_manifest() -> ProgramDagManifest {
        serde_json::from_value(serde_json::json!({
            "schema_version": "program-dag.v0",
            "ticket_namespace": "MAMBO-785",
            "tickets": [
                {"id": "MAMBO-785-01", "path": "tickets/MAMBO-785-01.md",
                 "title": "Fixture work item 1", "risk_tier": "T1", "budget_usd": 2.0},
                {"id": "MAMBO-785-02", "path": "tickets/MAMBO-785-02.md",
                 "title": "Fixture work item 2", "risk_tier": "T2", "budget_usd": 1.5}
            ],
            "edges": [{"from": "MAMBO-785-02", "to": "MAMBO-785-01"}],
            "p0_coverage": {
                "- P0: the fixture widget must exist (binary: command exits zero).":
                    ["MAMBO-785-01"]
            }
        }))
        .expect("typed manifest")
    }

    /// The coverage view of a program whose requirements document names
    /// no invariants: the MAMBO-3-47/3-62 rendering is unchanged under it.
    fn not_applicable() -> InvariantCoverageView {
        InvariantCoverageView::NotApplicable("fixture declares none".to_owned())
    }

    /// The design-verify view of a plan predating the MAMBO-3-63 step:
    /// unavailable, never silently read as a pass.
    fn no_design_verify() -> DesignVerifyView {
        DesignVerifyView::Unavailable("fixture records no design-verify step".to_owned())
    }

    /// The fixture program's ratified PRD: two well-formed named
    /// invariants whose `from:` references resolve to its own P0 lines.
    fn fixture_prd() -> String {
        "## Executive Summary\nA fixture widget service.\n\n\
         ## Problem Statement\nWidgets are hand-made.\n\n\
         ## User Personas\n- Operator: makes widgets.\n\n\
         ## User Journeys\n1. Operator makes a widget.\n\n\
         ## Feature Requirements\n\
         - P0: the fixture widget must exist\n\
         - [ ] The command exits zero.\n\n\
         Budget envelope: $40.00 USD\n\n\
         Named invariants:\n\
         - INV-1: A widget is never created twice for the same request. \
         (from: P0: the fixture widget must exist)\n"
            .to_owned()
    }

    /// AC5 rendering seam: tickets, edges, tiers, allocations, and P0
    /// traceability all appear, from the SALSA-3-35 fixture manifest shape.
    #[test]
    fn render_carries_tickets_edges_tiers_allocations_and_p0_coverage() {
        let manifest = fixture_manifest();
        let rendered = render_manifest(
            PROGRAM_ID,
            &digest(0xaa),
            &digest(0xcc),
            false,
            &manifest,
            &ReviewViews {
                invariants: &NamedInvariantsView::Absent,
                coverage: &not_applicable(),
                design_verify: &no_design_verify(),
            },
        );
        for needle in [
            "namespace MAMBO-785",
            "MAMBO-785-01  tier T1  budget $2.00  tickets/MAMBO-785-01.md  Fixture work item 1",
            "MAMBO-785-02  tier T2  budget $1.50",
            "total allocated $3.50 across 2 tickets",
            "MAMBO-785-02 -> MAMBO-785-01",
            "- P0: the fixture widget must exist (binary: command exits zero). -> MAMBO-785-01",
            "no (awaiting plan review (Gate D))",
            "named invariants:",
            "(skipped: the requirements document declares no `Named invariants:` section)",
        ] {
            assert!(
                rendered.contains(needle),
                "missing {needle:?} in:\n{rendered}"
            );
        }
        let ratified = render_manifest(
            PROGRAM_ID,
            &digest(0xaa),
            &digest(0xcc),
            true,
            &manifest,
            &ReviewViews {
                invariants: &NamedInvariantsView::Absent,
                coverage: &not_applicable(),
                design_verify: &no_design_verify(),
            },
        );
        assert!(ratified.contains("yes (program authority recorded)"));
    }

    /// MAMBO-3-59 AC3: `mambo program show`'s human-readable rendering uses
    /// the plain-language labels (not the bare internal acronyms) — the
    /// ticket's own examples, "ticket plan (DAG)" and "plan review
    /// (Gate D)" — while the JSON output (tested elsewhere) is untouched.
    #[test]
    fn render_manifest_uses_plain_language_labels() {
        let manifest: ProgramDagManifest = serde_json::from_value(serde_json::json!({
            "schema_version": "program-dag.v0",
            "ticket_namespace": "MAMBO-359",
            "tickets": [],
            "edges": [],
            "p0_coverage": {}
        }))
        .expect("typed manifest");

        let unratified = render_manifest(
            PROGRAM_ID,
            &digest(0xaa),
            &digest(0xcc),
            false,
            &manifest,
            &ReviewViews {
                invariants: &NamedInvariantsView::Absent,
                coverage: &not_applicable(),
                design_verify: &no_design_verify(),
            },
        );
        assert!(
            unratified.contains("ticket plan (DAG)"),
            "program show must label the plan \"ticket plan (DAG)\": {unratified}"
        );
        assert!(
            unratified.contains("awaiting plan review (Gate D)"),
            "program show must label the pending gate \"plan review (Gate D)\": {unratified}"
        );
        assert!(
            unratified.contains("ratified requirements document (PRD)"),
            "program show must label the PRD \"requirements document (PRD)\": {unratified}"
        );
        // Plain-language pass forbids the bare internal acronym outside its
        // own definition — every remaining "DAG"/"PRD" in the render must be
        // the parenthetical itself, never a standalone mention.
        for bare in [
            "ticket DAG",
            "awaiting Gate D ratification",
            "ratified PRD declares",
        ] {
            assert!(
                !unratified.contains(bare),
                "the bare internal label {bare:?} must not survive the plain-language pass: {unratified}"
            );
        }

        let ratified = render_manifest(
            PROGRAM_ID,
            &digest(0xaa),
            &digest(0xcc),
            true,
            &manifest,
            &ReviewViews {
                invariants: &NamedInvariantsView::Absent,
                coverage: &not_applicable(),
                design_verify: &no_design_verify(),
            },
        );
        assert!(ratified.contains("ticket plan (DAG)"));
    }

    /// MAMBO-3-62 AC3 (human half): the review output renders the
    /// ratified PRD's named invariants as their own block, each claim
    /// carrying the requirement it was distilled from.
    #[test]
    fn render_carries_the_named_invariant_block_for_a_fixture_program() {
        let view = NamedInvariantsView::of_prd(&fixture_prd());
        let rendered = render_manifest(
            PROGRAM_ID,
            &digest(0xaa),
            &digest(0xcc),
            true,
            &fixture_manifest(),
            &ReviewViews {
                invariants: &view,
                coverage: &not_applicable(),
                design_verify: &no_design_verify(),
            },
        );
        for needle in [
            "named invariants:",
            "  INV-1: A widget is never created twice for the same request.",
            "    from: P0: the fixture widget must exist",
        ] {
            assert!(
                rendered.contains(needle),
                "missing {needle:?} in:\n{rendered}"
            );
        }
        let unavailable = render_manifest(
            PROGRAM_ID,
            &digest(0xaa),
            &digest(0xcc),
            false,
            &fixture_manifest(),
            &ReviewViews {
                invariants: &NamedInvariantsView::Unavailable("no ratified prd".to_owned()),
                coverage: &not_applicable(),
                design_verify: &no_design_verify(),
            },
        );
        assert!(unavailable.contains("(unavailable: no ratified prd)"));
    }

    /// MAMBO-3-62 AC3 (machine half): `named_invariants` is purely
    /// additive — strip the new key and the document is byte-identical to
    /// the MAMBO-3-47 machine output.
    #[test]
    fn program_show_json_adds_named_invariants_and_leaves_every_other_key_byte_identical() {
        let manifest = fixture_manifest();
        let legacy = serde_json::json!({
            "program_id": PROGRAM_ID,
            "tree_digest": digest(0xaa),
            "manifest_digest": digest(0xcc),
            "ratified": true,
            "manifest": manifest,
        });
        let view = NamedInvariantsView::of_prd(&fixture_prd());
        let mut actual = program_show_json(
            PROGRAM_ID,
            &digest(0xaa),
            &digest(0xcc),
            true,
            &manifest,
            &ReviewViews {
                invariants: &view,
                coverage: &not_applicable(),
                design_verify: &no_design_verify(),
            },
        );
        let added = actual
            .as_object_mut()
            .expect("object")
            .remove("named_invariants")
            .expect("new key present");
        // MAMBO-3-66 appends under its own key only; strip it too and the
        // MAMBO-3-47 document must still be byte-identical.
        actual
            .as_object_mut()
            .expect("object")
            .remove("invariant_coverage")
            .expect("the MAMBO-3-66 key is additive");
        // MAMBO-3-63 appends under its own key only; strip it too and the
        // MAMBO-3-47 document must still be byte-identical.
        actual
            .as_object_mut()
            .expect("object")
            .remove("design_verify")
            .expect("the MAMBO-3-63 key is additive");
        assert_eq!(
            serde_json::to_string_pretty(&actual).unwrap(),
            serde_json::to_string_pretty(&legacy).unwrap()
        );
        assert_eq!(added["status"], "declared");
        assert_eq!(added["entries"][0]["id"], "INV-1");
        assert_eq!(
            added["entries"][0]["from"],
            "P0: the fixture widget must exist"
        );
        assert_eq!(
            program_show_json(
                PROGRAM_ID,
                &digest(0xaa),
                &digest(0xcc),
                true,
                &manifest,
                &ReviewViews {
                    invariants: &NamedInvariantsView::Absent,
                    coverage: &not_applicable(),
                    design_verify: &no_design_verify(),
                },
            )["named_invariants"],
            serde_json::json!({"status": "absent", "entries": []})
        );
    }

    /// The fixture program's declared invariants, as the review surface
    /// reads them from its ratified requirements document.
    fn fixture_declared() -> Vec<contracts::prd_lint::NamedInvariant> {
        match NamedInvariantsView::of_prd(&fixture_prd()) {
            NamedInvariantsView::Declared(declared) => declared,
            other => panic!("fixture PRD declares invariants: {other:?}"),
        }
    }

    /// MAMBO-3-66 AC1 (review surface): a stamped, fully covering ticket
    /// set renders as a coverage map naming the stamping tickets.
    #[test]
    fn render_carries_the_invariant_coverage_map() {
        let coverage = map_invariant_coverage(
            &fixture_declared(),
            &[
                ("MAMBO-785-01".to_owned(), vec!["INV-1".to_owned()]),
                ("MAMBO-785-02".to_owned(), vec!["INV-1".to_owned()]),
            ],
        );
        let rendered = render_manifest(
            PROGRAM_ID,
            &digest(0xaa),
            &digest(0xcc),
            true,
            &fixture_manifest(),
            &ReviewViews {
                invariants: &NamedInvariantsView::of_prd(&fixture_prd()),
                coverage: &coverage,
                design_verify: &no_design_verify(),
            },
        );
        assert!(
            rendered.contains("invariant coverage:\n  INV-1 -> MAMBO-785-01, MAMBO-785-02"),
            "missing the coverage map in:\n{rendered}"
        );
    }

    /// A recorded design-verify report as the review surface reads it:
    /// one machine-checked component and one justified skip.
    fn fixture_design_verify() -> DesignVerifyView {
        let document = serde_json::json!({
            "schema_version": "design-verify-report.v1",
            "status": "passed",
            "components": [
                {
                    "name": "ledger",
                    "formal": "required",
                    "status": "checked",
                    "justification": null,
                    "invariants": ["INV-1"],
                    "properties": ["NoDoubleSpend"],
                    "transcript_digest": digest(0x11),
                    "findings": [],
                },
                {
                    "name": "renderer",
                    "formal": "none",
                    "status": "skipped",
                    "justification": "stateless view assembly; holds no durable state",
                    "invariants": [],
                    "properties": [],
                    "transcript_digest": null,
                    "findings": [],
                },
            ],
            "findings": [],
        });
        DesignVerifyView::Reported(
            DesignVerifyReport::parse(document.to_string().as_bytes()).expect("fixture report"),
        )
    }

    /// MAMBO-3-63 AC6 (human half): the review output renders each
    /// component's design-verify status — what was machine-checked (and
    /// on what transcript), and what was skipped on what justification.
    #[test]
    fn render_carries_the_per_component_design_verify_status() {
        let rendered = render_manifest(
            PROGRAM_ID,
            &digest(0xaa),
            &digest(0xcc),
            true,
            &fixture_manifest(),
            &ReviewViews {
                invariants: &NamedInvariantsView::Absent,
                coverage: &not_applicable(),
                design_verify: &fixture_design_verify(),
            },
        );
        for needle in [
            "design verify:",
            "status: passed",
            "ledger — formal required — checked",
            "invariants: INV-1",
            "properties: NoDoubleSpend",
            &format!("transcript: {}", digest(0x11)),
            "renderer — formal none — skipped",
            "justification: stateless view assembly; holds no durable state",
        ] {
            assert!(
                rendered.contains(needle),
                "missing {needle:?} in:\n{rendered}"
            );
        }
        // A refusal renders its findings, and a plan with no recorded step
        // renders the stated reason rather than an implied pass.
        let refused = DesignVerifyView::Reported(
            DesignVerifyReport::parse(
                serde_json::json!({
                    "schema_version": "design-verify-report.v1",
                    "status": "failed",
                    "components": [{
                        "name": "ledger",
                        "formal": "required",
                        "status": "failed",
                        "invariants": ["INV-1"],
                        "findings": ["DV009: the pinned checker refuted component \"ledger\""],
                    }],
                    "findings": [],
                })
                .to_string()
                .as_bytes(),
            )
            .expect("refused report"),
        );
        let rendered = render_design_verify(&refused);
        assert!(rendered.contains("status: failed"), "{rendered}");
        assert!(
            rendered.contains("DV009: the pinned checker refuted"),
            "{rendered}"
        );
        assert!(
            render_design_verify(&no_design_verify())
                .contains("(unavailable: fixture records no design-verify step)")
        );
    }

    /// MAMBO-3-63 AC6 (machine half): `design_verify` is purely additive
    /// — strip the new key (and the MAMBO-3-62/3-66 ones) and the document
    /// is byte-identical to the MAMBO-3-47 machine output.
    #[test]
    fn program_show_json_adds_design_verify_and_leaves_every_other_key_byte_identical() {
        let manifest = fixture_manifest();
        let legacy = serde_json::json!({
            "program_id": PROGRAM_ID,
            "tree_digest": digest(0xaa),
            "manifest_digest": digest(0xcc),
            "ratified": true,
            "manifest": manifest,
        });
        let mut actual = program_show_json(
            PROGRAM_ID,
            &digest(0xaa),
            &digest(0xcc),
            true,
            &manifest,
            &ReviewViews {
                invariants: &NamedInvariantsView::Absent,
                coverage: &not_applicable(),
                design_verify: &fixture_design_verify(),
            },
        );
        let object = actual.as_object_mut().expect("object");
        let added = object.remove("design_verify").expect("new key present");
        object.remove("named_invariants").expect("MAMBO-3-62 key");
        object.remove("invariant_coverage").expect("MAMBO-3-66 key");
        assert_eq!(
            serde_json::to_string_pretty(&actual).unwrap(),
            serde_json::to_string_pretty(&legacy).unwrap()
        );
        assert_eq!(added["status"], "passed");
        assert_eq!(added["components"][0]["name"], "ledger");
        assert_eq!(added["components"][0]["formal"], "required");
        assert_eq!(added["components"][0]["status"], "checked");
        assert_eq!(added["components"][0]["transcript_digest"], digest(0x11));
        assert_eq!(added["components"][1]["status"], "skipped");
        assert_eq!(
            added["components"][1]["justification"],
            "stateless view assembly; holds no durable state"
        );
        // A plan with no readable report says so; it never renders as a pass.
        assert_eq!(
            program_show_json(
                PROGRAM_ID,
                &digest(0xaa),
                &digest(0xcc),
                true,
                &manifest,
                &ReviewViews {
                    invariants: &NamedInvariantsView::Absent,
                    coverage: &not_applicable(),
                    design_verify: &no_design_verify(),
                },
            )["design_verify"],
            serde_json::json!({
                "status": "unavailable",
                "reason": "fixture records no design-verify step",
                "components": [],
                "findings": [],
            })
        );
    }

    /// MAMBO-3-66: the map shows an uncovered invariant and a stamp the
    /// requirements document does not declare, rather than hiding either.
    #[test]
    fn render_names_uncovered_invariants_and_undeclared_stamps() {
        let coverage = map_invariant_coverage(
            &fixture_declared(),
            &[("MAMBO-785-01".to_owned(), vec!["INV-4".to_owned()])],
        );
        let rendered = render_invariant_coverage(&coverage);
        assert!(
            rendered.contains("INV-1 -> (no ticket stamps this invariant)"),
            "{rendered}"
        );
        assert!(
            rendered.contains(
                "MAMBO-785-01 stamps INV-4, which the requirements document does not declare"
            ),
            "{rendered}"
        );
    }

    /// MAMBO-3-66 AC3 (review surface): a program whose requirements
    /// document names no invariants renders the stated skip, and the
    /// coverage map costs no claim it did not verify.
    #[test]
    fn coverage_without_named_invariants_renders_the_stated_skip() {
        for (view, needle) in [
            (
                InvariantCoverageView::NotApplicable(
                    "the requirements document declares no `Named invariants:` section".to_owned(),
                ),
                "(not applicable: the requirements document declares no",
            ),
            (
                InvariantCoverageView::Unavailable("ticket read failed".to_owned()),
                "(unavailable: ticket read failed)",
            ),
        ] {
            let rendered = render_invariant_coverage(&view);
            assert!(rendered.contains(needle), "{rendered}");
        }
    }

    /// MAMBO-3-66 AC1/AC3 (machine half): `invariant_coverage` carries the
    /// mapping, the uncovered invariants, and the undeclared stamps.
    #[test]
    fn program_show_json_carries_the_invariant_coverage_map() {
        let coverage = map_invariant_coverage(
            &fixture_declared(),
            &[(
                "MAMBO-785-01".to_owned(),
                vec!["INV-1".to_owned(), "INV-4".to_owned()],
            )],
        );
        let document = program_show_json(
            PROGRAM_ID,
            &digest(0xaa),
            &digest(0xcc),
            true,
            &fixture_manifest(),
            &ReviewViews {
                invariants: &NamedInvariantsView::of_prd(&fixture_prd()),
                coverage: &coverage,
                design_verify: &no_design_verify(),
            },
        );
        assert_eq!(
            document["invariant_coverage"],
            serde_json::json!({
                "status": "mapped",
                "entries": [{"id": "INV-1", "tickets": ["MAMBO-785-01"]}],
                "unknown": [{"ticket": "MAMBO-785-01", "id": "INV-4"}],
            })
        );
        assert_eq!(
            program_show_json(
                PROGRAM_ID,
                &digest(0xaa),
                &digest(0xcc),
                true,
                &fixture_manifest(),
                &ReviewViews {
                    invariants: &NamedInvariantsView::Absent,
                    coverage: &not_applicable(),
                    design_verify: &no_design_verify(),
                },
            )["invariant_coverage"]["status"],
            "not_applicable"
        );
    }

    fn concurrent_facts(lanes: usize) -> orchestration::program_dispatch::ProgramDispatchFacts {
        use orchestration::program_authority::{
            AuthorityMember, PROGRAM_AUTHORITY_SCHEMA_VERSION, ProgramAuthority,
        };
        use orchestration::program_dispatch::{
            MemberLineage, MemberLineageState, ProgramDispatchFacts,
        };
        use std::collections::BTreeMap;

        let program_id = Uuid::parse_str(PROGRAM_ID).expect("program fixture");
        let members: Vec<AuthorityMember> = (0..lanes)
            .map(|index| AuthorityMember {
                id: format!("MEMBER-{index:02}"),
                path: format!("docs/tickets/{PROGRAM_ID}/MEMBER-{index:02}.md"),
                title: format!("Member {index}"),
                risk_tier: contracts::RiskTier::T0,
                budget_usd: 5.0,
            })
            .collect();
        let lineages: Vec<MemberLineage> = (0..lanes)
            .map(|index| MemberLineage {
                member_id: format!("MEMBER-{index:02}"),
                attempt: 0,
                planning_request_id: Uuid::from_u128(0x1000 + index as u128),
                state: MemberLineageState::Running,
            })
            .collect();
        ProgramDispatchFacts {
            program_id,
            authority: ProgramAuthority {
                schema_version: PROGRAM_AUTHORITY_SCHEMA_VERSION.to_owned(),
                program_id,
                gate: "dag".to_owned(),
                approver: "operator/fixture".to_owned(),
                approval_id: "approval-row".to_owned(),
                approved_digest: digest(0xcc),
                members,
            },
            edges: Vec::new(),
            lineages,
            envelope_budget_usd: 100.0,
            spent_usd: 0.0,
            paused: false,
            retry_grants: BTreeMap::new(),
            budget_grants: BTreeMap::new(),
            feature_tickets: Vec::new(),
            session_grants: BTreeMap::new(),
            member_deliverables: BTreeMap::new(),
        }
    }

    /// MAMBO-4754-01 AC4: under `N=2..4`, `mambo program show` derives
    /// the queue with the configured concurrency and displays every
    /// concurrent in-flight lane — never the serial-invariant refusal.
    #[test]
    fn program_show_displays_every_concurrent_in_flight_lane_for_n_2_to_4() {
        use orchestration::program_dispatch::derive_queue_with_limit;
        use orchestration::program_dispatch::driver::QueueView;

        for lanes in 2..=4usize {
            let facts = concurrent_facts(lanes);
            // The serial limit still refuses N>1; the configured limit
            // is what `mambo program show` passes.
            assert!(derive_queue_with_limit(&facts, 1).is_err());
            let queue = derive_queue_with_limit(&facts, lanes)
                .expect("configured concurrency derives every concurrent lane");
            let view = QueueView::from_derived(&facts, &queue, None);
            assert_eq!(view.in_flight.len(), lanes);

            let rendered = crate::program_queue::render_queue(&Ok(view.clone()));
            assert!(
                rendered.starts_with("\nDispatch queue (SALSA-3-37)\n"),
                "the existing heading is preserved: {rendered}"
            );
            assert!(
                !rendered.contains("unavailable: serial dispatch is violated"),
                "N={lanes} must not report the serial refusal: {rendered}"
            );
            for index in 0..lanes {
                let lane = format!(
                    "  in flight: MEMBER-{index:02} (plan {})",
                    Uuid::from_u128(0x1000 + index as u128)
                );
                assert!(
                    rendered.contains(&lane),
                    "missing lane {lane:?} in:\n{rendered}"
                );
            }
            let json = crate::program_queue::queue_json(&Ok(view));
            assert_eq!(
                json["in_flight"].as_array().map(Vec::len),
                Some(lanes),
                "the JSON form carries every concurrent lane"
            );
        }
    }
}
