//! Command-line entry point for SALSA.

mod migrate;
mod plan;

use std::{
    fs::{self, File},
    io::{self, Write},
    process::ExitCode,
};

use artifact_store::{ArtifactStore, Provenance};

use chrono::{DateTime, Utc};
use clap::{Parser, Subcommand};
use consistency::{AttributionRecord, SpanRecord, check_consistency};
use contracts::{
    AcceptanceBasis, Accounting, EVIDENCE_SCHEMA_VERSION, EVIDENCE_SCHEMA_VERSION_V1,
    EscalationRecordV1, EvidenceApprovalV1, EvidenceEnvelope, EvidenceEnvelopeV1,
    EvidenceOutcomeV1, EvidenceRequestTypeV1, EvidenceSchemaVersionProbe, ModelInvocation,
    OutcomeStatus, StageContract, StageName, StageNameV1,
};
use evidence::{
    ChainBreak, ChainVerification, EvidenceRecord, EvidenceStore, get_by_request_id_database_url,
    verify_chain_database_url,
};
use serde_json::{Value, json};

const DATABASE_URL_ENV: &str = "FACTORY_WRITER_DATABASE_URL";
const MIGRATE_DATABASE_URL_ENV: &str = "FACTORY_MIGRATE_DATABASE_URL";
const JAEGER_QUERY_URL_ENV: &str = "SALSA_JAEGER_QUERY_URL";
const DEFAULT_JAEGER_QUERY_URL: &str = "http://127.0.0.1:16686";
const NOT_FOUND_EXIT_CODE: u8 = 2;

#[derive(Debug, Parser)]
#[command(name = "salsa", version, about = "SALSA control-plane command line")]
struct Cli {
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Verify the complete evidence hash chain using FACTORY_WRITER_DATABASE_URL.
    VerifyChain {
        /// Emit stable JSON fields: status, records_checked, last_seq, chain_head,
        /// first_broken_seq, and reason.
        #[arg(long)]
        json: bool,
    },
    /// Retrieve all stored evidence envelopes for a request.
    Evidence {
        /// Evidence request UUID.
        request_id: String,
        /// Print the stored envelope bytes verbatim.
        #[arg(long, conflicts_with = "hash")]
        raw: bool,
        /// Print only chain metadata for each record.
        #[arg(long, conflicts_with = "raw")]
        hash: bool,
        /// Verify the evidence chain before printing the envelopes.
        #[arg(long)]
        verify: bool,
    },
    /// Approve a pending artifact.
    Approve {
        #[command(subcommand)]
        command: ApproveCommand,
    },
    /// Run cross-store consistency checks.
    Check {
        #[command(subcommand)]
        command: CheckCommand,
    },
    /// Apply registered database migrations.
    Migrate {
        /// Record named migrations as applied without executing their SQL.
        #[arg(long, num_args = 1.., value_name = "IDENTITY")]
        baseline: Vec<String>,
    },
    /// Store or retrieve verified artifacts.
    Artifact {
        #[command(subcommand)]
        command: ArtifactCommand,
    },
    /// Submit a ticket for planning through intake and watch the run.
    Plan {
        /// Ticket markdown file inside the target repository checkout.
        ticket_file: String,
        /// Additional repo-relative context paths to pin in the envelope.
        #[arg(long = "path", value_name = "REPO_PATH")]
        paths: Vec<String>,
        /// Cost budget in USD (defaults to the routing table's planning default).
        #[arg(long)]
        budget_usd: Option<f64>,
        /// Exit immediately after admission instead of watching the run.
        #[arg(long)]
        no_watch: bool,
    },
}

#[derive(Debug, Subcommand)]
enum ApproveCommand {
    /// Grant a digest-bound approval of the latest pending plan envelope.
    Plan {
        /// Evidence request UUID.
        request_id: String,
        /// Human principal granting approval (v1 canonical form).
        #[arg(long)]
        approver: String,
        /// Accept an escalated predecessor after accountable human disposition.
        #[arg(long)]
        resolve_escalation: bool,
        /// Assert the located plan digest matches (for scripted use).
        #[arg(long)]
        digest: Option<String>,
    },
    /// Revoke a reserved approval before the factory consumes it.
    Revoke {
        /// Approval UUID printed by `salsa approve plan`.
        approval_id: String,
        /// Human principal revoking the approval (v1 canonical form).
        #[arg(long)]
        by: String,
    },
}

#[derive(Debug, Subcommand)]
enum CheckCommand {
    /// Check contract, evidence, span, and attribution consistency.
    Consistency {
        /// Evidence request UUID.
        request_id: String,
        /// Emit stable JSON status, counts, and issue fields.
        #[arg(long)]
        json: bool,
    },
}

#[derive(Debug, Subcommand)]
enum ArtifactCommand {
    /// Store a file as a content-addressed artifact.
    Put {
        file: String,
        #[arg(long, default_value = "application/octet-stream")]
        media_type: String,
    },
    /// Retrieve a verified artifact.
    Get {
        digest: String,
        #[arg(short, long)]
        output: Option<String>,
    },
    /// Import historical digest-named artifact files from a directory.
    Import {
        /// Directory whose direct entries are candidate artifact files.
        dir: String,
    },
    /// Report evidence artifact references that the store cannot resolve.
    Coverage,
}

fn main() -> ExitCode {
    match Cli::parse().command {
        Some(Command::VerifyChain { json }) => verify_chain_command(json),
        Some(Command::Evidence {
            request_id,
            raw,
            hash,
            verify,
        }) => evidence_command(&request_id, raw, hash, verify),
        Some(Command::Approve {
            command:
                ApproveCommand::Plan {
                    request_id,
                    approver,
                    resolve_escalation,
                    digest,
                },
        }) => approve_plan_command(
            &request_id,
            &approver,
            resolve_escalation,
            digest.as_deref(),
        ),
        Some(Command::Approve {
            command: ApproveCommand::Revoke { approval_id, by },
        }) => approve_revoke_command(&approval_id, &by),
        Some(Command::Check {
            command: CheckCommand::Consistency { request_id, json },
        }) => consistency_command(&request_id, json),
        Some(Command::Migrate { baseline }) => migrate_command(&baseline),
        Some(Command::Artifact {
            command: ArtifactCommand::Put { file, media_type },
        }) => artifact_put_command(&file, &media_type),
        Some(Command::Artifact {
            command: ArtifactCommand::Get { digest, output },
        }) => artifact_get_command(&digest, output.as_deref()),
        Some(Command::Artifact {
            command: ArtifactCommand::Import { dir },
        }) => artifact_import_command(&dir),
        Some(Command::Artifact {
            command: ArtifactCommand::Coverage,
        }) => artifact_coverage_command(),
        Some(Command::Plan {
            ticket_file,
            paths,
            budget_usd,
            no_watch,
        }) => plan::plan_command(&ticket_file, &paths, budget_usd, no_watch),
        None => {
            println!("salsa {}", env!("CARGO_PKG_VERSION"));
            ExitCode::SUCCESS
        }
    }
}

fn database_url() -> Result<String, std::env::VarError> {
    std::env::var(DATABASE_URL_ENV)
}

fn migrate_command(baseline: &[String]) -> ExitCode {
    let database_url = match std::env::var(MIGRATE_DATABASE_URL_ENV) {
        Ok(url) => url,
        Err(_) => {
            eprintln!("migration failed: {MIGRATE_DATABASE_URL_ENV} is not set");
            return ExitCode::FAILURE;
        }
    };
    let applied_by = std::env::var("SALSA_MIGRATION_APPLIED_BY")
        .unwrap_or_else(|_| "operator:unknown".to_owned());
    let runtime = match tokio::runtime::Runtime::new() {
        Ok(runtime) => runtime,
        Err(error) => {
            eprintln!("migration failed: {error}");
            return ExitCode::FAILURE;
        }
    };
    match runtime.block_on(migrate::migrate(&database_url, baseline, &applied_by)) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("migration failed: {error}");
            ExitCode::FAILURE
        }
    }
}

fn artifact_put_command(path: &str, media_type: &str) -> ExitCode {
    let content = match fs::read(path) {
        Ok(content) => content,
        Err(error) => {
            eprintln!("artifact put failed: {error}");
            return ExitCode::FAILURE;
        }
    };
    let database_url = match database_url() {
        Ok(url) => url,
        Err(_) => {
            eprintln!("artifact put failed: {DATABASE_URL_ENV} is not set");
            return ExitCode::FAILURE;
        }
    };
    let runtime = match tokio::runtime::Runtime::new() {
        Ok(runtime) => runtime,
        Err(error) => {
            eprintln!("artifact put failed: {error}");
            return ExitCode::FAILURE;
        }
    };
    match runtime.block_on(async {
        let pool = sqlx::PgPool::connect(&database_url).await?;
        let result = ArtifactStore::new(pool.clone())
            .put(&content, media_type, Provenance::Factory)
            .await;
        pool.close().await;
        result
    }) {
        Ok(digest) => {
            println!("{digest}");
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("artifact put failed: {error}");
            ExitCode::FAILURE
        }
    }
}

fn artifact_get_command(digest: &str, output: Option<&str>) -> ExitCode {
    let database_url = match database_url() {
        Ok(url) => url,
        Err(_) => {
            eprintln!("artifact get failed: {DATABASE_URL_ENV} is not set");
            return ExitCode::FAILURE;
        }
    };
    let runtime = match tokio::runtime::Runtime::new() {
        Ok(runtime) => runtime,
        Err(error) => {
            eprintln!("artifact get failed: {error}");
            return ExitCode::FAILURE;
        }
    };
    let artifact = match runtime.block_on(async {
        let pool = sqlx::PgPool::connect(&database_url).await?;
        let result = ArtifactStore::new(pool.clone()).get(digest).await;
        pool.close().await;
        result
    }) {
        Ok(Some(artifact)) => artifact,
        Ok(None) => {
            eprintln!("artifact get failed: artifact not found: {digest}");
            return ExitCode::from(NOT_FOUND_EXIT_CODE);
        }
        Err(error) => {
            eprintln!("artifact get failed: {error}");
            return ExitCode::FAILURE;
        }
    };
    let write_result = match output {
        Some(path) => File::create_new(path).and_then(|mut file| file.write_all(&artifact.content)),
        None => io::stdout().lock().write_all(&artifact.content),
    };
    if let Err(error) = write_result {
        eprintln!("artifact get failed: {error}");
        return ExitCode::FAILURE;
    }
    eprintln!(
        "media-type: {}; provenance: {:?}",
        artifact.media_type, artifact.provenance
    );
    ExitCode::SUCCESS
}

/// True when the entry name is exactly one lowercase-hex sha256 digest.
fn is_artifact_hex_name(name: &str) -> bool {
    name.len() == 64
        && name
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

#[derive(Debug, Default, PartialEq, Eq)]
struct ImportOutcome {
    imported: u64,
    skipped_present: u64,
    skipped_nonhex: u64,
    /// Per-file diagnostics for content whose stored digest disagreed with
    /// its filename; the file's bytes are preserved under their true digest.
    mismatched: Vec<String>,
}
impl ImportOutcome {
    fn summary(&self) -> String {
        format!(
            "imported={} skipped_present={} skipped_nonhex={} mismatched={}",
            self.imported,
            self.skipped_present,
            self.skipped_nonhex,
            self.mismatched.len()
        )
    }
}

/// Imports direct entries of `dir` (no recursion) whose names are sha256
/// digests, tagging them `imported-post-hoc`. Already-present digests are
/// skipped so reruns are idempotent.
async fn import_directory(
    store: &ArtifactStore,
    dir: &std::path::Path,
) -> Result<ImportOutcome, String> {
    let mut outcome = ImportOutcome::default();
    let mut entries = fs::read_dir(dir)
        .map_err(|error| format!("cannot read directory {}: {error}", dir.display()))?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|error| format!("cannot list directory {}: {error}", dir.display()))?;
    entries.sort_by_key(std::fs::DirEntry::file_name);
    for entry in entries {
        let file_name = entry.file_name();
        let file_type = entry
            .file_type()
            .map_err(|error| format!("cannot inspect {}: {error}", entry.path().display()))?;
        let Some(name) = file_name.to_str().filter(|name| {
            // Only regular files named by a digest are candidates; symlinks,
            // directories, and other names are counted and left alone.
            file_type.is_file() && is_artifact_hex_name(name)
        }) else {
            outcome.skipped_nonhex += 1;
            continue;
        };
        let expected = format!("sha256:{name}");
        if store
            .exists(&expected)
            .await
            .map_err(|error| format!("existence check for {expected} failed: {error}"))?
        {
            outcome.skipped_present += 1;
            continue;
        }
        let content = fs::read(entry.path())
            .map_err(|error| format!("cannot read {}: {error}", entry.path().display()))?;
        let stored = store
            .put(
                &content,
                "application/octet-stream",
                Provenance::ImportedPostHoc,
            )
            .await
            .map_err(|error| format!("store write for {expected} failed: {error}"))?;
        if stored == expected {
            outcome.imported += 1;
        } else {
            outcome.mismatched.push(format!(
                "mismatch: {} named {expected} but its content stored as {stored}",
                entry.path().display()
            ));
        }
    }
    Ok(outcome)
}

fn artifact_import_command(dir: &str) -> ExitCode {
    let database_url = match database_url() {
        Ok(url) => url,
        Err(_) => {
            eprintln!("artifact import failed: {DATABASE_URL_ENV} is not set");
            return ExitCode::FAILURE;
        }
    };
    let runtime = match tokio::runtime::Runtime::new() {
        Ok(runtime) => runtime,
        Err(error) => {
            eprintln!("artifact import failed: {error}");
            return ExitCode::FAILURE;
        }
    };
    let outcome = runtime.block_on(async {
        let pool = sqlx::PgPool::connect(&database_url)
            .await
            .map_err(|error| format!("database connect failed: {error}"))?;
        let result = import_directory(&ArtifactStore::new(pool.clone()), dir.as_ref()).await;
        pool.close().await;
        result
    });
    match outcome {
        Ok(outcome) => {
            for diagnostic in &outcome.mismatched {
                eprintln!("{diagnostic}");
            }
            println!("{}", outcome.summary());
            if outcome.mismatched.is_empty() {
                ExitCode::SUCCESS
            } else {
                ExitCode::FAILURE
            }
        }
        Err(error) => {
            eprintln!("artifact import failed: {error}");
            ExitCode::FAILURE
        }
    }
}

#[derive(Debug, Default, PartialEq, Eq)]
struct CoverageOutcome {
    referenced: usize,
    resolvable: usize,
    /// Unresolvable references with the first evidence seq citing them,
    /// ordered by seq then digest.
    missing: Vec<(String, i64)>,
}

/// Walks the full evidence chain through the canonical contract and checks
/// that every referenced stage artifact resolves in the store.
async fn coverage_report(
    evidence: &EvidenceStore,
    store: &ArtifactStore,
) -> Result<CoverageOutcome, String> {
    let head = evidence
        .head()
        .await
        .map_err(|error| format!("evidence chain head read failed: {error}"))?;
    let mut first_seen = std::collections::BTreeMap::new();
    for seq in 1..=head.last_seq {
        let record = evidence
            .get_by_seq(seq)
            .await
            .map_err(|error| format!("evidence seq {seq} read failed: {error}"))?
            .ok_or_else(|| format!("evidence seq {seq} is missing from the chain"))?;
        let envelope = evidence::validate_envelope(&record.envelope).map_err(|error| {
            format!("evidence seq {seq} is not readable through the canonical contract: {error}")
        })?;
        for stage in &envelope.stages {
            for reference in stage.artifacts.iter().flatten() {
                first_seen.entry(reference.clone()).or_insert(seq);
            }
        }
    }
    let mut outcome = CoverageOutcome {
        referenced: first_seen.len(),
        ..CoverageOutcome::default()
    };
    for (reference, seq) in first_seen {
        if store
            .exists(&reference)
            .await
            .map_err(|error| format!("existence check for {reference} failed: {error}"))?
        {
            outcome.resolvable += 1;
        } else {
            outcome.missing.push((reference, seq));
        }
    }
    outcome
        .missing
        .sort_by(|a, b| a.1.cmp(&b.1).then_with(|| a.0.cmp(&b.0)));
    Ok(outcome)
}

fn artifact_coverage_command() -> ExitCode {
    let database_url = match database_url() {
        Ok(url) => url,
        Err(_) => {
            eprintln!("artifact coverage failed: {DATABASE_URL_ENV} is not set");
            return ExitCode::FAILURE;
        }
    };
    let runtime = match tokio::runtime::Runtime::new() {
        Ok(runtime) => runtime,
        Err(error) => {
            eprintln!("artifact coverage failed: {error}");
            return ExitCode::FAILURE;
        }
    };
    let outcome = runtime.block_on(async {
        let pool = sqlx::PgPool::connect(&database_url)
            .await
            .map_err(|error| format!("database connect failed: {error}"))?;
        let result = coverage_report(
            &EvidenceStore::new(pool.clone()),
            &ArtifactStore::new(pool.clone()),
        )
        .await;
        pool.close().await;
        result
    });
    match outcome {
        Ok(outcome) => {
            for (reference, seq) in &outcome.missing {
                println!("{reference} first-referenced-seq={seq}");
            }
            println!(
                "referenced={} resolvable={} missing={}",
                outcome.referenced,
                outcome.resolvable,
                outcome.missing.len()
            );
            // Missing references are a report, not an operational failure.
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("artifact coverage failed: {error}");
            ExitCode::FAILURE
        }
    }
}

fn verify_chain_command(json: bool) -> ExitCode {
    let database_url = match database_url() {
        Ok(url) => url,
        Err(_) => {
            if json {
                println!("{{\"status\":\"error\",\"reason\":\"missing_database_url\"}}");
            } else {
                eprintln!("verification failed: {DATABASE_URL_ENV} is not set");
            }
            return ExitCode::FAILURE;
        }
    };

    match verify_chain_database_url(&database_url) {
        Ok(ChainVerification::Clean {
            records_checked,
            chain_head,
        }) => {
            if json {
                println!(
                    "{{\"status\":\"clean\",\"records_checked\":{records_checked},\"last_seq\":{},\"chain_head\":\"{}\"}}",
                    chain_head.last_seq, chain_head.last_hash
                );
            } else {
                println!(
                    "Evidence chain is clean: {records_checked} records checked; head seq {} hash {}",
                    chain_head.last_seq, chain_head.last_hash
                );
            }
            ExitCode::SUCCESS
        }
        Ok(ChainVerification::Broken(chain_break)) => {
            emit_broken(json, &chain_break);
            ExitCode::FAILURE
        }
        Err(error) => {
            if json {
                println!("{{\"status\":\"error\",\"reason\":\"database_error\"}}");
            } else {
                eprintln!("verification failed: {error}");
            }
            ExitCode::FAILURE
        }
    }
}

fn evidence_command(request_id: &str, raw: bool, hash: bool, verify: bool) -> ExitCode {
    let database_url = match database_url() {
        Ok(url) => url,
        Err(_) => {
            eprintln!("evidence retrieval failed: {DATABASE_URL_ENV} is not set");
            return ExitCode::FAILURE;
        }
    };

    let verification_failed = verify && !verify_before_retrieval(&database_url);
    let records = match get_by_request_id_database_url(&database_url, request_id) {
        Ok(records) if records.is_empty() => {
            eprintln!("evidence request id not found: {request_id}");
            return ExitCode::from(NOT_FOUND_EXIT_CODE);
        }
        Ok(records) => records,
        Err(error) => {
            eprintln!("evidence retrieval failed for {request_id}: {error}");
            return ExitCode::FAILURE;
        }
    };

    let output = if raw {
        write_raw(&records)
    } else if hash {
        write_hashes(&records)
    } else {
        write_pretty(&records)
    };
    if let Err(error) = output {
        eprintln!("evidence output failed: {error}");
        return ExitCode::FAILURE;
    }

    if verification_failed {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    }
}

/// The one wired approval gate: the happy gate's plan approval (SALSA-2-05).
const PLAN_APPROVAL_GATE: &str = "happy-gate";

/// A command failure with its message and process exit code.
#[derive(Debug)]
struct CommandFailure {
    message: String,
    code: ExitCode,
}

impl CommandFailure {
    fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            code: ExitCode::FAILURE,
        }
    }

    fn not_found(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            code: ExitCode::from(NOT_FOUND_EXIT_CODE),
        }
    }
}

/// The latest evidence envelope for a request, dispatched by its declared
/// schema version only — never by guessing.
enum LatestEnvelope {
    V0(Box<EvidenceEnvelope>),
    V1(Box<EvidenceEnvelopeV1>),
}

impl LatestEnvelope {
    fn parse(envelope_bytes: &[u8]) -> Result<Self, String> {
        let probe: EvidenceSchemaVersionProbe = serde_json::from_slice(envelope_bytes)
            .map_err(|error| format!("latest evidence envelope is invalid: {error}"))?;
        if probe.schema_version == EVIDENCE_SCHEMA_VERSION {
            let envelope: EvidenceEnvelope = serde_json::from_slice(envelope_bytes)
                .map_err(|error| format!("latest evidence envelope is invalid: {error}"))?;
            Ok(Self::V0(Box::new(envelope)))
        } else if probe.schema_version == EVIDENCE_SCHEMA_VERSION_V1 {
            let envelope: EvidenceEnvelopeV1 = serde_json::from_slice(envelope_bytes)
                .map_err(|error| format!("latest evidence envelope is invalid: {error}"))?;
            Ok(Self::V1(Box::new(envelope)))
        } else {
            Err(format!(
                "latest evidence envelope declares unsupported schema_version {:?}",
                probe.schema_version
            ))
        }
    }

    fn outcome_status(&self) -> OutcomeStatus {
        match self {
            Self::V0(envelope) => envelope.outcome.status,
            Self::V1(envelope) => envelope.outcome.status,
        }
    }

    /// Locates the gated plan digest: the single `artifacts` entry of the
    /// last plan-producing stage (`architect` or `revise`). The happy-gate
    /// record carries the gate's own verdict output, not the plan, so it is
    /// never used. Fails closed when no plan-producing stage exists or its
    /// artifacts are not exactly one digest.
    fn plan_digest(&self) -> Result<String, String> {
        let (name, artifacts) = match self {
            Self::V0(envelope) => envelope
                .stages
                .iter()
                .rfind(|stage| matches!(stage.name, StageName::Architect | StageName::Revise))
                .map(|stage| (stage.name.as_str(), stage.artifacts.as_deref()))
                .ok_or_else(|| {
                    "latest evidence envelope has no plan-producing stage (architect or revise)"
                        .to_owned()
                })?,
            Self::V1(envelope) => envelope
                .stages
                .iter()
                .rfind(|stage| matches!(stage.name, StageNameV1::Architect | StageNameV1::Revise))
                .map(|stage| (stage.name.as_str(), stage.artifacts.as_deref()))
                .ok_or_else(|| {
                    "latest evidence envelope has no plan-producing stage (architect or revise)"
                        .to_owned()
                })?,
        };
        let artifacts = artifacts.unwrap_or_default();
        let [digest] = artifacts else {
            return Err(format!(
                "plan-producing stage {name} must carry exactly one artifacts entry, found {}",
                artifacts.len()
            ));
        };
        if !approvals::is_digest(digest) {
            return Err(format!(
                "plan-producing stage {name} artifact is not a sha256 digest reference: {digest}"
            ));
        }
        Ok(digest.clone())
    }

    /// Builds a v1 evidence envelope for the same request carrying forward
    /// provenance, policy, and economics. v0 stage records cannot be
    /// re-asserted in v1 (no recorded actor), so `stages` is empty: the
    /// record narrates the approval event; the state-machine row stays
    /// authoritative for consumption (N4/N5).
    fn derived_v1(&self, outcome: EvidenceOutcomeV1) -> EvidenceEnvelopeV1 {
        let (request_id, provenance, policy, economics) = match self {
            Self::V0(envelope) => (
                envelope.request_id,
                envelope.provenance.clone(),
                envelope.policy.clone(),
                envelope.economics.clone(),
            ),
            Self::V1(envelope) => (
                envelope.request_id,
                envelope.provenance.clone(),
                envelope.policy.clone(),
                envelope.economics.clone(),
            ),
        };
        EvidenceEnvelopeV1 {
            schema_version: EVIDENCE_SCHEMA_VERSION_V1.to_owned(),
            request_id,
            request_type: EvidenceRequestTypeV1::Plan,
            provenance,
            stages: Vec::new(),
            compensations: None,
            checks: None,
            policy,
            economics,
            decisions: None,
            approvals: None,
            pull_request: None,
            release: None,
            outcome,
        }
    }
}

/// N3's `--digest` assertion for scripted use: the located digest must match
/// the asserted one exactly; a mismatch fails closed.
fn assert_located_digest(located: &str, asserted: Option<&str>) -> Result<(), String> {
    match asserted {
        Some(asserted) if asserted != located => Err(format!(
            "located plan digest {located} does not match asserted --digest {asserted}"
        )),
        _ => Ok(()),
    }
}

/// The pending/escalated precondition preserved from the pre-2-05 command.
fn approvable_status(status: OutcomeStatus, resolve_escalation: bool) -> Result<(), String> {
    let approvable = status == OutcomeStatus::Pending
        || (resolve_escalation && status == OutcomeStatus::Escalated);
    if approvable {
        Ok(())
    } else {
        let expected = if resolve_escalation {
            "pending or escalated"
        } else {
            "pending"
        };
        Err(format!(
            "latest evidence outcome is {}, expected {expected}",
            status.as_str()
        ))
    }
}

/// The v1 grant evidence record: top-level digest-bound `approvals[]` entry
/// plus the accepted outcome on a human verdict.
fn plan_grant_envelope(
    latest: &LatestEnvelope,
    approver: &str,
    approved_digest: &str,
    granted_at: DateTime<Utc>,
) -> Result<Vec<u8>, String> {
    let mut envelope = latest.derived_v1(EvidenceOutcomeV1 {
        status: OutcomeStatus::Accepted,
        acceptance_basis: Some(vec![AcceptanceBasis::HumanVerdict]),
        measures: None,
        escalation: None,
    });
    envelope.approvals = Some(vec![EvidenceApprovalV1 {
        gate: PLAN_APPROVAL_GATE.to_owned(),
        approver: approver.to_owned(),
        approved_digest: approved_digest.to_owned(),
        granted_at,
    }]);
    serde_json::to_vec(&envelope)
        .map_err(|error| format!("grant evidence envelope could not be encoded: {error}"))
}

/// The deterministic defect line a revocation evidence record carries; the
/// consistency check matches it verbatim.
fn revocation_defect(approval_id: &str, approved_digest: &str, approver: &str, by: &str) -> String {
    format!(
        "approval {approval_id} binding digest {approved_digest} granted to {approver} \
         revoked by {by}"
    )
}

/// The N4 revocation evidence record: outcome `escalated` with the
/// escalation identifying the revoked approval, digest, and principal — a
/// revoked approval returns the request to needs-human-attention.
fn revocation_envelope(
    latest: &LatestEnvelope,
    row: &approvals::ApprovalRow,
    by: &str,
) -> Result<Vec<u8>, String> {
    let envelope = latest.derived_v1(EvidenceOutcomeV1 {
        status: OutcomeStatus::Escalated,
        acceptance_basis: None,
        measures: None,
        escalation: Some(EscalationRecordV1 {
            gate: row.gate.clone(),
            iterations: 1,
            defects: vec![revocation_defect(
                &row.approval_id,
                &row.approved_digest,
                &row.approver,
                by,
            )],
            disposition: None,
        }),
    });
    serde_json::to_vec(&envelope)
        .map_err(|error| format!("revocation evidence envelope could not be encoded: {error}"))
}

fn approve_plan_command(
    request_id: &str,
    approver: &str,
    resolve_escalation: bool,
    asserted_digest: Option<&str>,
) -> ExitCode {
    let database_url = match database_url() {
        Ok(url) => url,
        Err(_) => {
            eprintln!("plan approval failed: {DATABASE_URL_ENV} is not set");
            return ExitCode::FAILURE;
        }
    };
    let runtime = match tokio::runtime::Runtime::new() {
        Ok(runtime) => runtime,
        Err(error) => {
            eprintln!("plan approval failed: {error}");
            return ExitCode::FAILURE;
        }
    };
    let result = runtime.block_on(async {
        let pool = sqlx::PgPool::connect(&database_url)
            .await
            .map_err(|error| CommandFailure::new(format!("database connection failed: {error}")))?;
        let result = approve_plan_inner(
            &pool,
            request_id,
            approver,
            resolve_escalation,
            asserted_digest,
        )
        .await;
        pool.close().await;
        result
    });
    match result {
        Ok(seq) => {
            println!("approved plan for {request_id}; evidence seq {seq}");
            ExitCode::SUCCESS
        }
        Err(failure) => {
            eprintln!("plan approval failed for {request_id}: {}", failure.message);
            failure.code
        }
    }
}

/// Grant flow (N3/N5): locate and display the gated plan digest, reserve the
/// state-machine row first, then append the grant evidence record. If the
/// process dies between the two writes, `salsa check consistency` reports
/// the row-without-evidence gap — detection, not prevention.
async fn approve_plan_inner(
    pool: &sqlx::PgPool,
    request_id: &str,
    approver: &str,
    resolve_escalation: bool,
    asserted_digest: Option<&str>,
) -> Result<i64, CommandFailure> {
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
    let Some(latest_record) = records.last() else {
        return Err(CommandFailure::not_found(format!(
            "evidence request id not found: {request_id}"
        )));
    };
    let latest = LatestEnvelope::parse(&latest_record.envelope).map_err(CommandFailure::new)?;
    approvable_status(latest.outcome_status(), resolve_escalation).map_err(CommandFailure::new)?;
    let digest = latest.plan_digest().map_err(CommandFailure::new)?;
    assert_located_digest(&digest, asserted_digest).map_err(CommandFailure::new)?;
    println!("plan digest: {digest}");

    let store = approvals::Approvals::new(pool.clone());
    let approval_id = store
        .reserve(request_id, PLAN_APPROVAL_GATE, &digest, approver)
        .await
        .map_err(|error| CommandFailure::new(error.to_string()))?;
    println!("approval id: {approval_id}");

    let envelope =
        plan_grant_envelope(&latest, approver, &digest, Utc::now()).map_err(CommandFailure::new)?;
    let (seq, _) = evidence.append(&envelope).await.map_err(|error| {
        CommandFailure::new(format!(
            "approval {approval_id} is reserved but its grant evidence append failed \
             (salsa check consistency will report the gap): {error}"
        ))
    })?;
    Ok(seq)
}

fn approve_revoke_command(approval_id: &str, by: &str) -> ExitCode {
    let database_url = match database_url() {
        Ok(url) => url,
        Err(_) => {
            eprintln!("approval revocation failed: {DATABASE_URL_ENV} is not set");
            return ExitCode::FAILURE;
        }
    };
    let runtime = match tokio::runtime::Runtime::new() {
        Ok(runtime) => runtime,
        Err(error) => {
            eprintln!("approval revocation failed: {error}");
            return ExitCode::FAILURE;
        }
    };
    let result = runtime.block_on(async {
        let pool = sqlx::PgPool::connect(&database_url)
            .await
            .map_err(|error| CommandFailure::new(format!("database connection failed: {error}")))?;
        let result = approve_revoke_inner(&pool, approval_id, by).await;
        pool.close().await;
        result
    });
    match result {
        Ok((digest, seq)) => {
            println!("revoked approval {approval_id} for digest {digest}; evidence seq {seq}");
            ExitCode::SUCCESS
        }
        Err(failure) => {
            eprintln!(
                "approval revocation failed for {approval_id}: {}",
                failure.message
            );
            failure.code
        }
    }
}

/// Revoke flow (N2/N4/N5): the single-row CAS commits first; a lost race
/// fails closed naming the exact recorded state. The escalated evidence
/// record is appended after the state-machine write.
async fn approve_revoke_inner(
    pool: &sqlx::PgPool,
    approval_id: &str,
    by: &str,
) -> Result<(String, i64), CommandFailure> {
    let store = approvals::Approvals::new(pool.clone());
    store.revoke(approval_id, by).await.map_err(|error| {
        if matches!(error, approvals::ApprovalsError::NotFound(_)) {
            CommandFailure::not_found(error.to_string())
        } else {
            CommandFailure::new(error.to_string())
        }
    })?;
    let row = store
        .get(approval_id)
        .await
        .map_err(|error| CommandFailure::new(error.to_string()))?
        .ok_or_else(|| {
            CommandFailure::new("revoked approval row could not be read back".to_owned())
        })?;

    let evidence = EvidenceStore::new(pool.clone());
    let records = evidence
        .get_by_request_id(&row.request_id)
        .await
        .map_err(|error| CommandFailure::new(error.to_string()))?;
    let evidence_failure = |error: String| {
        CommandFailure::new(format!(
            "approval {approval_id} is revoked but its revocation evidence append failed \
             (salsa check consistency will report the gap): {error}"
        ))
    };
    let latest = records
        .last()
        .ok_or_else(|| {
            evidence_failure(format!(
                "request {} has no evidence records",
                row.request_id
            ))
        })
        .and_then(|record| LatestEnvelope::parse(&record.envelope).map_err(evidence_failure))?;
    let envelope = revocation_envelope(&latest, &row, by).map_err(evidence_failure)?;
    let (seq, _) = evidence
        .append(&envelope)
        .await
        .map_err(|error| evidence_failure(error.to_string()))?;
    Ok((row.approved_digest, seq))
}

/// N6: every approvals row must have matching grant (and revocation, when
/// revoked) evidence, and every v1 envelope `approvals[]` entry must have a
/// matching row. Matching is equality on gate, approver, and digest.
fn approval_consistency_issues(
    rows: &[approvals::ApprovalRow],
    envelopes: &[EvidenceEnvelopeV1],
) -> Vec<String> {
    let entries: Vec<&EvidenceApprovalV1> = envelopes
        .iter()
        .flat_map(|envelope| envelope.approvals.iter().flatten())
        .collect();
    let mut issues = Vec::new();
    for row in rows {
        let granted = entries.iter().any(|entry| {
            entry.gate == row.gate
                && entry.approver == row.approver
                && entry.approved_digest == row.approved_digest
        });
        if !granted {
            issues.push(format!(
                "approval {} ({}) has no grant evidence entry with gate {}, approver {}, digest {}",
                row.approval_id,
                row.state.as_str(),
                row.gate,
                row.approver,
                row.approved_digest
            ));
        }
        if row.state == approvals::ApprovalState::Revoked {
            let by = row.state_changed_by.as_deref().unwrap_or("unknown");
            let expected_defect =
                revocation_defect(&row.approval_id, &row.approved_digest, &row.approver, by);
            let revocation_evidenced = envelopes.iter().any(|envelope| {
                envelope.outcome.status == OutcomeStatus::Escalated
                    && envelope.outcome.escalation.as_ref().is_some_and(|record| {
                        record.gate == row.gate && record.defects.contains(&expected_defect)
                    })
            });
            if !revocation_evidenced {
                issues.push(format!(
                    "approval {} is revoked by {by} but has no revocation evidence record \
                     naming it",
                    row.approval_id
                ));
            }
        }
    }
    for entry in entries {
        let matched = rows.iter().any(|row| {
            row.gate == entry.gate
                && row.approver == entry.approver
                && row.approved_digest == entry.approved_digest
        });
        if !matched {
            issues.push(format!(
                "evidence approval entry (gate {}, approver {}, digest {}) has no approvals row",
                entry.gate, entry.approver, entry.approved_digest
            ));
        }
    }
    issues
}

fn verify_before_retrieval(database_url: &str) -> bool {
    match verify_chain_database_url(database_url) {
        Ok(ChainVerification::Clean {
            records_checked,
            chain_head,
        }) => {
            eprintln!(
                "evidence chain verification: clean ({records_checked} records, head seq {})",
                chain_head.last_seq
            );
            true
        }
        Ok(ChainVerification::Broken(chain_break)) => {
            eprintln!(
                "WARNING: EVIDENCE CHAIN VERIFICATION FAILED at seq {}: {}. Serving evidence anyway.",
                chain_break.seq,
                chain_break.reason.as_str()
            );
            false
        }
        Err(error) => {
            eprintln!(
                "WARNING: EVIDENCE CHAIN VERIFICATION FAILED: {error}. Serving evidence anyway."
            );
            false
        }
    }
}

fn write_raw(records: &[EvidenceRecord]) -> io::Result<()> {
    let mut stdout = io::stdout().lock();
    for record in records {
        stdout.write_all(&record.envelope)?;
    }
    stdout.flush()
}

fn write_hashes(records: &[EvidenceRecord]) -> io::Result<()> {
    let mut stdout = io::stdout().lock();
    for record in records {
        writeln!(
            stdout,
            "seq={} record_hash={} prev_record_hash={}",
            record.seq, record.record_hash, record.prev_record_hash
        )?;
    }
    Ok(())
}

fn write_pretty(records: &[EvidenceRecord]) -> io::Result<()> {
    let mut stdout = io::stdout().lock();
    for record in records {
        stdout.write_all(&pretty_json(&record.envelope))?;
        stdout.write_all(b"\n")?;
    }
    Ok(())
}

fn pretty_json(input: &[u8]) -> Vec<u8> {
    let mut output = Vec::with_capacity(input.len() + input.len() / 2);
    let mut indent = 0_usize;
    let mut in_string = false;
    let mut escaped = false;

    for (index, &byte) in input.iter().enumerate() {
        if in_string {
            output.push(byte);
            if escaped {
                escaped = false;
            } else if byte == b'\\' {
                escaped = true;
            } else if byte == b'"' {
                in_string = false;
            }
            continue;
        }

        match byte {
            b'"' => {
                in_string = true;
                output.push(byte);
            }
            b'{' | b'[' => {
                output.push(byte);
                let closing = if byte == b'{' { b'}' } else { b']' };
                if input[index + 1..]
                    .iter()
                    .find(|next| !next.is_ascii_whitespace())
                    != Some(&closing)
                {
                    indent += 1;
                    output.push(b'\n');
                    write_indent(&mut output, indent);
                }
            }
            b'}' | b']' => {
                if !matches!(output.last(), Some(b'{') | Some(b'[')) {
                    indent = indent.saturating_sub(1);
                    output.push(b'\n');
                    write_indent(&mut output, indent);
                }
                output.push(byte);
            }
            b',' => {
                output.push(byte);
                output.push(b'\n');
                write_indent(&mut output, indent);
            }
            b':' => output.extend_from_slice(b": "),
            byte if byte.is_ascii_whitespace() => {}
            _ => output.push(byte),
        }
    }

    output
}

fn write_indent(output: &mut Vec<u8>, indent: usize) {
    output.extend(std::iter::repeat_n(b' ', indent * 2));
}

fn emit_broken(json: bool, chain_break: &ChainBreak) {
    if json {
        println!(
            "{{\"status\":\"broken\",\"first_broken_seq\":{},\"reason\":\"{}\"}}",
            chain_break.seq,
            chain_break.reason.as_str()
        );
    } else {
        println!(
            "Evidence chain is broken at seq {}: {}",
            chain_break.seq,
            chain_break.reason.as_str()
        );
    }
}

fn consistency_command(request_id: &str, json_output: bool) -> ExitCode {
    let database_url = match database_url() {
        Ok(url) => url,
        Err(_) => {
            emit_consistency_error(
                json_output,
                "missing_database_url",
                &format!("{DATABASE_URL_ENV} is not set"),
            );
            return ExitCode::FAILURE;
        }
    };
    let records = match get_by_request_id_database_url(&database_url, request_id) {
        Ok(records) if records.is_empty() => {
            emit_consistency_error(
                json_output,
                "request_not_found",
                &format!("evidence request id not found: {request_id}"),
            );
            return ExitCode::from(NOT_FOUND_EXIT_CODE);
        }
        Ok(records) => records,
        Err(error) => {
            emit_consistency_error(json_output, "database_error", &error.to_string());
            return ExitCode::FAILURE;
        }
    };
    let envelope: EvidenceEnvelope = match serde_json::from_slice(&records[0].envelope) {
        Ok(envelope) => envelope,
        Err(error) => {
            emit_consistency_error(json_output, "invalid_evidence", &error.to_string());
            return ExitCode::FAILURE;
        }
    };
    let contracts = match load_contracts(&envelope) {
        Ok(contracts) => contracts,
        Err(error) => {
            emit_consistency_error(json_output, "contract_error", &error);
            return ExitCode::FAILURE;
        }
    };
    let runtime = match tokio::runtime::Runtime::new() {
        Ok(runtime) => runtime,
        Err(error) => {
            emit_consistency_error(json_output, "runtime_error", &error.to_string());
            return ExitCode::FAILURE;
        }
    };
    // The approval checks (N6) read every v1 record for the request: grant
    // and revocation evidence is appended after the planning envelope.
    let v1_envelopes = match v1_envelopes(&records) {
        Ok(envelopes) => envelopes,
        Err(error) => {
            emit_consistency_error(json_output, "invalid_evidence", &error);
            return ExitCode::FAILURE;
        }
    };
    let jaeger_url =
        std::env::var(JAEGER_QUERY_URL_ENV).unwrap_or_else(|_| DEFAULT_JAEGER_QUERY_URL.to_owned());
    let (spans, attributions, approval_rows) = match runtime.block_on(async {
        let spans = query_jaeger_spans(&jaeger_url, request_id).await?;
        let attributions = query_attributions(&database_url, request_id).await?;
        let pool = sqlx::PgPool::connect(&database_url)
            .await
            .map_err(|error| format!("approvals database connection failed: {error}"))?;
        let approval_rows = approvals::Approvals::new(pool.clone())
            .for_request(request_id)
            .await
            .map_err(|error| format!("approvals query failed: {error}"));
        pool.close().await;
        Ok::<_, String>((spans, attributions, approval_rows?))
    }) {
        Ok(values) => values,
        Err(error) => {
            let reason = if error.starts_with("no Jaeger spans") {
                "span_store_empty"
            } else {
                "live_store_error"
            };
            emit_consistency_error(json_output, reason, &error);
            return ExitCode::FAILURE;
        }
    };
    let report = check_consistency(&envelope, &contracts, &spans, &attributions);
    let approval_issues = approval_consistency_issues(&approval_rows, &v1_envelopes);
    let clean = report.is_clean() && approval_issues.is_empty();
    if json_output {
        let mut value = serde_json::to_value(&report).expect("consistency report serializes");
        value["approval_issues"] =
            serde_json::to_value(&approval_issues).expect("approval issues serialize");
        if !clean {
            value["status"] = Value::String("inconsistent".to_owned());
        }
        println!(
            "{}",
            serde_json::to_string(&value).expect("consistency report serializes")
        );
    } else if clean {
        println!(
            "Consistency is clean for {}: {} stages, {} invocations, and {} approval(s) checked",
            report.request_id,
            report.stages_checked,
            report.invocations_checked,
            approval_rows.len()
        );
    } else {
        println!(
            "Consistency check found {} issue(s) for {}:",
            report.issues.len() + approval_issues.len(),
            report.request_id
        );
        for issue in &report.issues {
            println!("- {}", issue.message());
        }
        for issue in &approval_issues {
            println!("- {issue}");
        }
    }
    if clean {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

/// Decodes every record of a request that declares `evidence-envelope.v1`,
/// skipping v0 records; an undecodable declared-v1 record is an error.
fn v1_envelopes(records: &[EvidenceRecord]) -> Result<Vec<EvidenceEnvelopeV1>, String> {
    let mut envelopes = Vec::new();
    for record in records {
        let probe: EvidenceSchemaVersionProbe = serde_json::from_slice(&record.envelope)
            .map_err(|error| format!("evidence seq {} is invalid: {error}", record.seq))?;
        if probe.schema_version == EVIDENCE_SCHEMA_VERSION_V1 {
            let envelope: EvidenceEnvelopeV1 = serde_json::from_slice(&record.envelope)
                .map_err(|error| format!("evidence seq {} is invalid: {error}", record.seq))?;
            envelopes.push(envelope);
        }
    }
    Ok(envelopes)
}

fn load_contracts(envelope: &EvidenceEnvelope) -> Result<Vec<StageContract>, String> {
    envelope
        .stages
        .iter()
        .map(|stage| {
            let bytes = embedded_contract(stage.name).ok_or_else(|| {
                format!(
                    "no frozen stage contract is available for {}",
                    stage.name.as_str()
                )
            })?;
            serde_json::from_slice(bytes).map_err(|error| {
                format!(
                    "contracts/stages/{}.v0.json is invalid: {error}",
                    stage.name.as_str()
                )
            })
        })
        .collect()
}

fn embedded_contract(name: StageName) -> Option<&'static [u8]> {
    match name {
        StageName::IntakeClassify => Some(include_bytes!(
            "../../../contracts/stages/intake-classify.v0.json"
        )),
        StageName::ContextSnapshot => Some(include_bytes!(
            "../../../contracts/stages/context-snapshot.v0.json"
        )),
        StageName::Architect => Some(include_bytes!(
            "../../../contracts/stages/architect.v0.json"
        )),
        StageName::Critique => Some(include_bytes!("../../../contracts/stages/critique.v0.json")),
        StageName::Revise => Some(include_bytes!("../../../contracts/stages/revise.v0.json")),
        StageName::HappyGate => Some(include_bytes!(
            "../../../contracts/stages/happy-gate.v0.json"
        )),
        StageName::Tickets => Some(include_bytes!("../../../contracts/stages/tickets.v0.json")),
        _ => None,
    }
}

async fn query_attributions(
    database_url: &str,
    request_id: &str,
) -> Result<Vec<AttributionRecord>, String> {
    let (client, connection) = tokio_postgres::connect(database_url, tokio_postgres::NoTls)
        .await
        .map_err(|error| format!("attribution database connection failed: {error}"))?;
    tokio::spawn(async move {
        if let Err(error) = connection.await {
            eprintln!("attribution database connection failed: {error}");
        }
    });
    let rows = client
        .query(
            "SELECT invocation_id, request_id, stage_id, provider, model, input_tokens, \
             cached_input_tokens, output_tokens, cost_usd, accounting_class, \
             row_number() OVER (PARTITION BY stage_id ORDER BY invocation_id) - 1 AS invocation_index \
             FROM model_gateway_attribution WHERE request_id = $1 ORDER BY invocation_id",
            &[&request_id],
        )
        .await
        .map_err(|error| format!("attribution query failed: {error}"))?;
    rows.into_iter()
        .map(|row| {
            let accounting: String = row.get("accounting_class");
            let accounting = match accounting.as_str() {
                "gateway-metered" => Accounting::GatewayMetered,
                "agent-reconciled" => Accounting::AgentReconciled,
                "subscription-imputed" => Accounting::SubscriptionImputed,
                value => return Err(format!("unknown attribution accounting class: {value}")),
            };
            Ok(AttributionRecord {
                invocation_id: row.get("invocation_id"),
                request_id: row.get("request_id"),
                stage_id: row.get("stage_id"),
                invocation_index: to_usize(row.get("invocation_index"), "invocation_index")?,
                invocation: ModelInvocation {
                    provider: row.get("provider"),
                    model: row.get("model"),
                    input_tokens: to_u64(row.get("input_tokens"), "input_tokens")?,
                    cached_input_tokens: row
                        .get::<_, Option<i64>>("cached_input_tokens")
                        .map(|value| to_u64(value, "cached_input_tokens"))
                        .transpose()?,
                    output_tokens: to_u64(row.get("output_tokens"), "output_tokens")?,
                    cost_usd: Some(row.get("cost_usd")),
                    accounting,
                    imputation_method: None,
                },
            })
        })
        .collect()
}

async fn query_jaeger_spans(base_url: &str, request_id: &str) -> Result<Vec<SpanRecord>, String> {
    let tags = json!({ evidence::telemetry::REQUEST_ID_ATTRIBUTE: request_id }).to_string();
    let response = reqwest::Client::new()
        .get(format!("{}/api/traces", base_url.trim_end_matches('/')))
        .query(&[
            ("service", evidence::telemetry::SERVICE_NAME),
            ("tags", tags.as_str()),
        ])
        .send()
        .await
        .map_err(|error| format!("Jaeger query failed: {error}"))?
        .error_for_status()
        .map_err(|error| format!("Jaeger query failed: {error}"))?
        .text()
        .await
        .map_err(|error| format!("Jaeger response failed: {error}"))?;
    let payload: Value = serde_json::from_str(&response)
        .map_err(|error| format!("Jaeger returned invalid JSON: {error}"))?;
    let mut spans = Vec::new();
    for trace in payload
        .get("data")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        for span in trace
            .get("spans")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            let tags = span.get("tags").and_then(Value::as_array);
            let request = tag_value(tags, evidence::telemetry::REQUEST_ID_ATTRIBUTE);
            let stage = tag_value(tags, evidence::telemetry::STAGE_ID_ATTRIBUTE);
            if let (Some(request_id), Some(stage_id)) = (request, stage) {
                spans.push(SpanRecord {
                    request_id,
                    stage_id,
                });
            }
        }
    }
    if spans.is_empty() {
        return Err(format!(
            "no Jaeger spans found for request {request_id}; the endpoint may have run without SALSA_OTLP_ENDPOINT, or the OpenTelemetry collector may be down"
        ));
    }
    Ok(spans)
}

fn tag_value(tags: Option<&Vec<Value>>, key: &str) -> Option<String> {
    tags?.iter().find_map(|tag| {
        (tag.get("key").and_then(Value::as_str) == Some(key))
            .then(|| tag.get("value").and_then(Value::as_str).map(str::to_owned))
            .flatten()
    })
}

fn to_u64(value: i64, field: &str) -> Result<u64, String> {
    u64::try_from(value).map_err(|_| format!("negative attribution {field}: {value}"))
}

fn to_usize(value: i64, field: &str) -> Result<usize, String> {
    usize::try_from(value).map_err(|_| format!("invalid attribution {field}: {value}"))
}

fn emit_consistency_error(json_output: bool, reason: &str, message: &str) {
    if json_output {
        println!(
            "{}",
            json!({"status": "error", "reason": reason, "message": message})
        );
    } else {
        eprintln!("consistency check failed: {message}");
    }
}

#[cfg(test)]
mod tests {
    use super::{
        ApproveCommand, ArtifactCommand, CheckCommand, Cli, Command, CoverageOutcome,
        ImportOutcome, LatestEnvelope, PLAN_APPROVAL_GATE, approvable_status,
        approval_consistency_issues, approve_plan_inner, approve_revoke_inner,
        assert_located_digest, coverage_report, import_directory, is_artifact_hex_name,
        plan_grant_envelope, pretty_json, revocation_defect, revocation_envelope, v1_envelopes,
    };
    use approvals::{ApprovalRow, ApprovalState};
    use artifact_store::{ArtifactStore, Provenance, digest};
    use chrono::{DateTime, Utc};
    use clap::Parser;
    use contracts::{AcceptanceBasis, EvidenceEnvelopeV1, OutcomeStatus};
    use evidence::EvidenceStore;
    use sqlx::{PgPool, postgres::PgConnectOptions};
    use std::{path::PathBuf, str::FromStr};

    #[test]
    fn parses_artifact_import_and_coverage_commands() {
        let import = Cli::try_parse_from(["salsa", "artifact", "import", "/tmp/legacy"]).unwrap();
        assert!(matches!(
            import.command,
            Some(Command::Artifact {
                command: ArtifactCommand::Import { dir }
            }) if dir == "/tmp/legacy"
        ));
        let coverage = Cli::try_parse_from(["salsa", "artifact", "coverage"]).unwrap();
        assert!(matches!(
            coverage.command,
            Some(Command::Artifact {
                command: ArtifactCommand::Coverage
            })
        ));
        assert!(Cli::try_parse_from(["salsa", "artifact", "import"]).is_err());
    }

    #[test]
    fn hex_name_filter_accepts_only_full_lowercase_sha256_names() {
        let valid = "a".repeat(64);
        assert!(is_artifact_hex_name(&valid));
        assert!(is_artifact_hex_name(&format!("{}1234abcd", "0".repeat(56))));
        assert!(!is_artifact_hex_name(&"a".repeat(63)));
        assert!(!is_artifact_hex_name(&"a".repeat(65)));
        assert!(!is_artifact_hex_name(&"A".repeat(64)));
        assert!(!is_artifact_hex_name(&"g".repeat(64)));
        assert!(!is_artifact_hex_name("README.md"));
        assert!(!is_artifact_hex_name(""));
    }

    #[test]
    fn import_summary_has_the_stable_operator_format() {
        let outcome = ImportOutcome {
            imported: 3,
            skipped_present: 2,
            skipped_nonhex: 1,
            mismatched: vec!["mismatch: x".to_owned()],
        };
        assert_eq!(
            outcome.summary(),
            "imported=3 skipped_present=2 skipped_nonhex=1 mismatched=1"
        );
    }

    fn isolated_options(environment: &str, database: &str) -> PgConnectOptions {
        let url = std::env::var(environment).expect("explicit disposable test database URL");
        PgConnectOptions::from_str(&url).unwrap().database(database)
    }

    /// Creates a disposable database (never the live factory database) with
    /// the artifact and evidence schemas, runs `body`, then drops it.
    async fn with_disposable_database<F, Fut>(label: &str, body: F)
    where
        F: FnOnce(PgPool) -> Fut,
        Fut: std::future::Future<Output = ()>,
    {
        let suffix = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let database = format!("salsa_cli_{label}_test_{}_{}", std::process::id(), suffix);
        let maintenance = PgPool::connect_with(isolated_options(
            "SALSA_TEST_ADMIN_DATABASE_URL",
            "postgres",
        ))
        .await
        .unwrap();
        sqlx::raw_sql(&format!("CREATE DATABASE {database} OWNER factory_migrate"))
            .execute(&maintenance)
            .await
            .unwrap();
        let migrator = PgPool::connect_with(isolated_options(
            "SALSA_TEST_MIGRATE_DATABASE_URL",
            &database,
        ))
        .await
        .unwrap();
        sqlx::raw_sql(include_str!(
            "../../artifact-store/migrations/0001_artifact_store.sql"
        ))
        .execute(&migrator)
        .await
        .unwrap();
        sqlx::raw_sql(include_str!(
            "../../evidence/migrations/0001_evidence_store.sql"
        ))
        .execute(&migrator)
        .await
        .unwrap();
        sqlx::raw_sql(include_str!(
            "../../approvals/migrations/0001_approvals.sql"
        ))
        .execute(&migrator)
        .await
        .unwrap();
        migrator.close().await;
        let writer = PgPool::connect_with(isolated_options(
            "SALSA_TEST_WRITER_DATABASE_URL",
            &database,
        ))
        .await
        .unwrap();
        body(writer.clone()).await;
        writer.close().await;
        sqlx::raw_sql(&format!("DROP DATABASE {database} WITH (FORCE)"))
            .execute(&maintenance)
            .await
            .unwrap();
        maintenance.close().await;
    }

    fn scratch_directory(label: &str) -> PathBuf {
        let suffix = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = std::env::temp_dir().join(format!(
            "salsa-cli-{label}-{}-{}",
            std::process::id(),
            suffix
        ));
        std::fs::create_dir_all(&path).unwrap();
        path
    }

    #[test]
    #[ignore = "requires explicit disposable PostgreSQL credentials; never targets the factory database"]
    fn import_filters_names_is_idempotent_and_detects_corruption() {
        tokio::runtime::Runtime::new().unwrap().block_on(async {
            with_disposable_database("import", |writer| async move {
                let store = ArtifactStore::new(writer);
                let dir = scratch_directory("import");
                let content: &[u8] = b"historical artifact payload";
                let hex_name = digest(content).strip_prefix("sha256:").unwrap().to_owned();
                std::fs::write(dir.join(&hex_name), content).unwrap();
                std::fs::write(dir.join("README.txt"), b"not an artifact").unwrap();
                std::fs::write(dir.join("A".repeat(64)), b"uppercase name").unwrap();
                std::fs::create_dir(dir.join("b".repeat(64))).unwrap();

                let first = import_directory(&store, &dir).await.unwrap();
                assert_eq!(
                    first.summary(),
                    "imported=1 skipped_present=0 skipped_nonhex=3 mismatched=0"
                );
                let stored = store.get(&digest(content)).await.unwrap().unwrap();
                assert_eq!(stored.content, content);
                assert_eq!(stored.media_type, "application/octet-stream");
                assert_eq!(stored.provenance, Provenance::ImportedPostHoc);

                // Re-running the sweep is a no-op: the digest already exists.
                let second = import_directory(&store, &dir).await.unwrap();
                assert_eq!(
                    second.summary(),
                    "imported=0 skipped_present=1 skipped_nonhex=3 mismatched=0"
                );

                // A digest-named file whose bytes do not hash to its name is
                // reported per file and counted, and the sweep still finishes.
                let liar = digest(b"some other content")
                    .strip_prefix("sha256:")
                    .unwrap()
                    .to_owned();
                std::fs::write(dir.join(&liar), b"corrupted bytes").unwrap();
                let third = import_directory(&store, &dir).await.unwrap();
                assert_eq!(
                    third.summary(),
                    "imported=0 skipped_present=1 skipped_nonhex=3 mismatched=1"
                );
                assert!(third.mismatched[0].contains(&format!("sha256:{liar}")));
                assert!(third.mismatched[0].contains(&digest(b"corrupted bytes")));

                std::fs::remove_dir_all(&dir).unwrap();
            })
            .await;
        });
    }

    #[test]
    #[ignore = "requires explicit disposable PostgreSQL credentials; never targets the factory database"]
    fn coverage_walks_the_chain_and_names_unresolvable_references() {
        tokio::runtime::Runtime::new().unwrap().block_on(async {
            with_disposable_database("coverage", |writer| async move {
                let store = ArtifactStore::new(writer.clone());
                let evidence = EvidenceStore::new(writer);
                let resolvable = store
                    .put(b"stored artifact", "text/plain", Provenance::Factory)
                    .await
                    .unwrap();
                let missing = digest(b"never persisted");
                let envelope = serde_json::json!({
                    "schema_version": "evidence-envelope.v0",
                    "request_id": "01900000-0000-7000-8000-000000000333",
                    "provenance": {"workflow_version": "test", "policy_version": "test"},
                    "stages": [{
                        "stage_id": "01900000-0000-7000-8000-000000000334",
                        "name": "context-snapshot",
                        "kind": "deterministic",
                        "verdict_kind": "pass-fail",
                        "verdict": "pass",
                        "started_at": "2026-11-17T12:00:00Z",
                        "ended_at": "2026-11-17T12:00:00Z",
                        "attempts": 1,
                        "format_repairs": 0,
                        "artifacts": [resolvable, missing]
                    }],
                    "policy": {"risk_tier": "T0", "decisions": []},
                    "economics": {"model_cost_usd": 0.0, "budget_utilization": 0.0},
                    "outcome": {"status": "pending"}
                });
                evidence
                    .append(&serde_json::to_vec(&envelope).unwrap())
                    .await
                    .unwrap();

                let outcome = coverage_report(&evidence, &store).await.unwrap();
                assert_eq!(
                    outcome,
                    CoverageOutcome {
                        referenced: 2,
                        resolvable: 1,
                        missing: vec![(missing.clone(), 1)],
                    }
                );

                // Importing the missing bytes closes the gap.
                let dir = scratch_directory("coverage");
                std::fs::write(
                    dir.join(missing.strip_prefix("sha256:").unwrap()),
                    b"never persisted",
                )
                .unwrap();
                let imported = import_directory(&store, &dir).await.unwrap();
                assert_eq!(
                    imported.summary(),
                    "imported=1 skipped_present=0 skipped_nonhex=0 mismatched=0"
                );
                let closed = coverage_report(&evidence, &store).await.unwrap();
                assert_eq!(
                    closed,
                    CoverageOutcome {
                        referenced: 2,
                        resolvable: 2,
                        missing: Vec::new(),
                    }
                );
                std::fs::remove_dir_all(&dir).unwrap();
            })
            .await;
        });
    }

    #[test]
    fn parses_artifact_commands_with_safe_defaults() {
        let put = Cli::try_parse_from(["salsa", "artifact", "put", "input.bin"]).unwrap();
        assert!(matches!(
            put.command,
            Some(Command::Artifact {
                command: ArtifactCommand::Put { media_type, .. }
            }) if media_type == "application/octet-stream"
        ));
        assert!(
            Cli::try_parse_from(["salsa", "artifact", "get", "sha256:abc", "-o", "output.bin"])
                .is_ok()
        );
        assert!(
            Cli::try_parse_from([
                "salsa",
                "migrate",
                "--baseline",
                "evidence/0001_evidence_store.sql",
                "model-gateway/0001_model_attribution.sql"
            ])
            .is_ok()
        );
    }

    #[test]
    fn create_new_refuses_to_clobber_an_existing_artifact_file() {
        let path = std::env::temp_dir().join(format!("salsa-cli-test-{}", std::process::id()));
        std::fs::write(&path, b"original").unwrap();
        assert!(std::fs::File::create_new(&path).is_err());
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn parses_all_evidence_modes() {
        for mode in [None, Some("--raw"), Some("--hash"), Some("--verify")] {
            let mut arguments = vec!["salsa", "evidence", "01900000-0000-7000-8000-000000000001"];
            arguments.extend(mode);
            assert!(Cli::try_parse_from(arguments).is_ok());
        }
    }

    #[test]
    fn raw_and_hash_modes_conflict() {
        assert!(
            Cli::try_parse_from([
                "salsa",
                "evidence",
                "01900000-0000-7000-8000-000000000001",
                "--raw",
                "--hash",
            ])
            .is_err()
        );
    }

    #[test]
    fn evidence_arguments_are_preserved() {
        let cli = Cli::try_parse_from([
            "salsa",
            "evidence",
            "01900000-0000-7000-8000-000000000001",
            "--raw",
            "--verify",
        ])
        .unwrap();
        assert!(matches!(
            cli.command,
            Some(Command::Evidence {
                raw: true,
                hash: false,
                verify: true,
                ..
            })
        ));
    }

    #[test]
    fn pretty_prints_json_without_changing_string_contents() {
        assert_eq!(
            pretty_json(br#"{"message":"comma, brace } and escaped \" quote","items":[]}"#),
            b"{\n  \"message\": \"comma, brace } and escaped \\\" quote\",\n  \"items\": []\n}"
        );
    }

    #[test]
    fn parses_json_verification_mode() {
        let cli = Cli::try_parse_from(["salsa", "verify-chain", "--json"]);
        assert!(cli.is_ok());
    }

    #[test]
    fn parses_plan_approval_and_revocation() {
        let cli = Cli::try_parse_from([
            "salsa",
            "approve",
            "plan",
            "01900000-0000-7000-8000-000000000001",
            "--approver",
            "operator/mario",
        ])
        .expect("plan approval command parses");
        assert!(matches!(
            cli.command,
            Some(Command::Approve {
                command: ApproveCommand::Plan { approver, digest: None, .. }
            }) if approver == "operator/mario"
        ));
        let with_digest = Cli::try_parse_from([
            "salsa",
            "approve",
            "plan",
            "01900000-0000-7000-8000-000000000001",
            "--approver",
            "operator/mario",
            "--resolve-escalation",
            "--digest",
            "sha256:aa",
        ])
        .unwrap();
        assert!(matches!(
            with_digest.command,
            Some(Command::Approve {
                command: ApproveCommand::Plan { resolve_escalation: true, digest: Some(digest), .. }
            }) if digest == "sha256:aa"
        ));
        let revoke = Cli::try_parse_from([
            "salsa",
            "approve",
            "revoke",
            "01900000-0000-7000-8000-0000000000aa",
            "--by",
            "operator/mario",
        ])
        .unwrap();
        assert!(matches!(
            revoke.command,
            Some(Command::Approve {
                command: ApproveCommand::Revoke { approval_id, by }
            }) if approval_id == "01900000-0000-7000-8000-0000000000aa" && by == "operator/mario"
        ));
        assert!(
            Cli::try_parse_from(["salsa", "approve", "revoke", "x"]).is_err(),
            "--by is required"
        );
    }

    #[test]
    fn approvable_status_preserves_the_pending_and_escalated_preconditions() {
        assert!(approvable_status(OutcomeStatus::Pending, false).is_ok());
        assert!(approvable_status(OutcomeStatus::Pending, true).is_ok());
        let unresolved = approvable_status(OutcomeStatus::Escalated, false)
            .expect_err("escalation resolution must be explicit");
        assert!(unresolved.contains("expected pending"));
        assert!(approvable_status(OutcomeStatus::Escalated, true).is_ok());
        for status in [
            OutcomeStatus::Accepted,
            OutcomeStatus::Rejected,
            OutcomeStatus::Abandoned,
        ] {
            let error = approvable_status(status, true)
                .expect_err("terminal non-escalated outcome must remain unapprovable");
            assert!(error.contains("expected pending or escalated"));
        }
    }

    fn plan_digest_fixture(index: u8) -> String {
        format!("sha256:{}", format!("{index:x}").repeat(64))
    }

    fn v0_stage(stage_id: u8, name: &str, artifacts: &str) -> String {
        format!(
            r#"{{"stage_id":"01900000-0000-7000-8000-0000000000{stage_id:02x}","name":"{name}","kind":"probabilistic","verdict_kind":"report-only","verdict":"report","started_at":"2026-11-20T12:00:00Z","ended_at":"2026-11-20T12:00:01Z","attempts":1,"artifacts":{artifacts}}}"#
        )
    }

    fn v0_latest(stages: &str, outcome: &str) -> LatestEnvelope {
        let bytes = format!(
            r#"{{"schema_version":"evidence-envelope.v0","request_id":"01900000-0000-7000-8000-000000000001","provenance":{{"workflow_version":"test","policy_version":"test"}},"stages":[{stages}],"policy":{{"risk_tier":"T0","decisions":[]}},"economics":{{"model_cost_usd":0.0,"budget_utilization":0.0}},"outcome":{outcome}}}"#
        );
        LatestEnvelope::parse(bytes.as_bytes()).expect("fixture envelope parses")
    }

    #[test]
    fn locates_the_last_plan_producing_stage_digest_never_the_gate() {
        let architect = plan_digest_fixture(0xa);
        let revised = plan_digest_fixture(0xb);
        let verdict = plan_digest_fixture(0xc);
        let stages = [
            v0_stage(1, "architect", &format!(r#"["{architect}"]"#)),
            v0_stage(2, "revise", &format!(r#"["{revised}"]"#)),
            v0_stage(3, "happy-gate", &format!(r#"["{verdict}"]"#)),
        ]
        .join(",");
        let latest = v0_latest(&stages, r#"{"status":"pending"}"#);
        assert_eq!(latest.plan_digest().unwrap(), revised);

        let v1 = format!(
            r#"{{"schema_version":"evidence-envelope.v1","request_id":"01900000-0000-7000-8000-000000000001","request_type":"plan","provenance":{{"workflow_version":"test","policy_version":"test"}},"stages":[{{"stage_id":"01900000-0000-7000-8000-000000000002","name":"architect","kind":"probabilistic","actor":{{"performer":{{"kind":"model","id":"planner"}},"accountable":"operator/mario"}},"verdict_kind":"report-only","verdict":"report","started_at":"2026-11-20T12:00:00Z","ended_at":"2026-11-20T12:00:01Z","attempts":1,"artifacts":["{architect}"]}}],"policy":{{"risk_tier":"T0","decisions":[]}},"economics":{{"model_cost_usd":0.0,"budget_utilization":0.0}},"outcome":{{"status":"pending"}}}}"#
        );
        let latest = LatestEnvelope::parse(v1.as_bytes()).unwrap();
        assert_eq!(latest.plan_digest().unwrap(), architect);
    }

    #[test]
    fn plan_digest_locating_fails_closed() {
        let verdict = plan_digest_fixture(0xc);
        let gate_only = v0_latest(
            &v0_stage(3, "happy-gate", &format!(r#"["{verdict}"]"#)),
            r#"{"status":"pending"}"#,
        );
        assert!(
            gate_only
                .plan_digest()
                .unwrap_err()
                .contains("no plan-producing stage")
        );

        let two = v0_latest(
            &v0_stage(
                1,
                "architect",
                &format!(r#"["{}","{}"]"#, plan_digest_fixture(0xa), verdict),
            ),
            r#"{"status":"pending"}"#,
        );
        assert!(
            two.plan_digest()
                .unwrap_err()
                .contains("exactly one artifacts entry, found 2")
        );

        let not_a_digest = v0_latest(
            &v0_stage(1, "architect", r#"["plan.v1"]"#),
            r#"{"status":"pending"}"#,
        );
        assert!(
            not_a_digest
                .plan_digest()
                .unwrap_err()
                .contains("not a sha256 digest reference")
        );
    }

    #[test]
    fn digest_assertion_fails_closed_on_mismatch() {
        let located = plan_digest_fixture(0xa);
        assert!(assert_located_digest(&located, None).is_ok());
        assert!(assert_located_digest(&located, Some(&located)).is_ok());
        let error = assert_located_digest(&located, Some(&plan_digest_fixture(0xb)))
            .expect_err("asserted digest mismatch must fail closed");
        assert!(error.contains(&located));
        assert!(error.contains(&plan_digest_fixture(0xb)));
    }

    #[test]
    fn grant_envelope_is_v1_and_carries_the_reserved_digest() {
        let approved = plan_digest_fixture(0xa);
        let latest = v0_latest(
            &v0_stage(1, "architect", &format!(r#"["{approved}"]"#)),
            r#"{"status":"pending"}"#,
        );
        let at = DateTime::parse_from_rfc3339("2026-11-20T16:05:00Z")
            .unwrap()
            .with_timezone(&Utc);
        let encoded = plan_grant_envelope(&latest, "operator/mario", &approved, at).unwrap();
        let envelope: EvidenceEnvelopeV1 =
            serde_json::from_slice(&encoded).expect("grant envelope decodes as v1");
        assert_eq!(envelope.schema_version, "evidence-envelope.v1");
        assert_eq!(
            envelope.request_id.to_string(),
            "01900000-0000-7000-8000-000000000001"
        );
        assert_eq!(envelope.outcome.status, OutcomeStatus::Accepted);
        assert_eq!(
            envelope.outcome.acceptance_basis,
            Some(vec![AcceptanceBasis::HumanVerdict])
        );
        let approvals = envelope.approvals.expect("approval recorded");
        assert_eq!(approvals.len(), 1);
        assert_eq!(approvals[0].gate, PLAN_APPROVAL_GATE);
        assert_eq!(approvals[0].approver, "operator/mario");
        assert_eq!(approvals[0].approved_digest, approved);
        assert_eq!(approvals[0].granted_at, at);
    }

    fn approval_row(state: ApprovalState) -> ApprovalRow {
        let revoked = state == ApprovalState::Revoked;
        ApprovalRow {
            approval_id: "01900000-0000-7000-8000-0000000000aa".to_owned(),
            request_id: "01900000-0000-7000-8000-000000000001".to_owned(),
            gate: PLAN_APPROVAL_GATE.to_owned(),
            approved_digest: plan_digest_fixture(0xa),
            approver: "operator/mario".to_owned(),
            state,
            consumer_key: revoked.then(|| "revoked".to_owned()),
            state_changed_by: revoked.then(|| "operator/sam".to_owned()),
        }
    }

    #[test]
    fn revocation_envelope_is_escalated_and_names_the_approval() {
        let latest = v0_latest(
            &v0_stage(
                1,
                "architect",
                &format!(r#"["{}"]"#, plan_digest_fixture(0xa)),
            ),
            r#"{"status":"accepted","acceptance_basis":["human-verdict"]}"#,
        );
        let row = approval_row(ApprovalState::Revoked);
        let encoded = revocation_envelope(&latest, &row, "operator/sam").unwrap();
        let envelope: EvidenceEnvelopeV1 =
            serde_json::from_slice(&encoded).expect("revocation envelope decodes as v1");
        assert_eq!(envelope.outcome.status, OutcomeStatus::Escalated);
        assert!(envelope.approvals.is_none());
        let escalation = envelope.outcome.escalation.expect("escalation recorded");
        assert_eq!(escalation.gate, PLAN_APPROVAL_GATE);
        assert_eq!(escalation.iterations, 1);
        assert_eq!(
            escalation.defects,
            vec![revocation_defect(
                &row.approval_id,
                &row.approved_digest,
                &row.approver,
                "operator/sam"
            )]
        );
    }

    fn v1_record(extra: &str, outcome: &str) -> EvidenceEnvelopeV1 {
        let bytes = format!(
            r#"{{"schema_version":"evidence-envelope.v1","request_id":"01900000-0000-7000-8000-000000000001","request_type":"plan","provenance":{{"workflow_version":"test","policy_version":"test"}},"stages":[],"policy":{{"risk_tier":"T0","decisions":[]}},"economics":{{"model_cost_usd":0.0,"budget_utilization":0.0}},{extra}"outcome":{outcome}}}"#
        );
        serde_json::from_slice(bytes.as_bytes()).expect("v1 fixture decodes")
    }

    fn grant_record(row: &ApprovalRow) -> EvidenceEnvelopeV1 {
        v1_record(
            &format!(
                r#""approvals":[{{"gate":"{}","approver":"{}","approved_digest":"{}","granted_at":"2026-11-20T16:05:00Z"}}],"#,
                row.gate, row.approver, row.approved_digest
            ),
            r#"{"status":"accepted","acceptance_basis":["human-verdict"]}"#,
        )
    }

    #[test]
    fn approval_consistency_reports_rows_without_evidence_and_entries_without_rows() {
        let reserved = approval_row(ApprovalState::Reserved);

        // A row whose grant evidence record is missing is reported (N5 gap).
        let issues = approval_consistency_issues(std::slice::from_ref(&reserved), &[]);
        assert_eq!(issues.len(), 1);
        assert!(issues[0].contains(&reserved.approval_id));
        assert!(issues[0].contains("no grant evidence entry"));

        // A matching grant record closes the gap.
        let grant = grant_record(&reserved);
        assert!(
            approval_consistency_issues(
                std::slice::from_ref(&reserved),
                std::slice::from_ref(&grant)
            )
            .is_empty()
        );

        // An envelope approvals[] entry without a row is reported.
        let issues = approval_consistency_issues(&[], std::slice::from_ref(&grant));
        assert_eq!(issues.len(), 1);
        assert!(issues[0].contains("no approvals row"));

        // A revoked row needs the revocation evidence record too.
        let revoked = approval_row(ApprovalState::Revoked);
        let issues = approval_consistency_issues(
            std::slice::from_ref(&revoked),
            std::slice::from_ref(&grant),
        );
        assert_eq!(issues.len(), 1);
        assert!(issues[0].contains("no revocation evidence record"));
        let revocation = v1_record(
            "",
            &format!(
                r#"{{"status":"escalated","escalation":{{"gate":"{}","iterations":1,"defects":["{}"]}}}}"#,
                revoked.gate,
                revocation_defect(
                    &revoked.approval_id,
                    &revoked.approved_digest,
                    &revoked.approver,
                    "operator/sam"
                )
            ),
        );
        assert!(
            approval_consistency_issues(std::slice::from_ref(&revoked), &[grant, revocation])
                .is_empty()
        );
    }

    #[test]
    #[ignore = "requires explicit disposable PostgreSQL credentials; never targets the factory database"]
    fn grants_and_revokes_a_digest_bound_plan_approval_end_to_end() {
        tokio::runtime::Runtime::new().unwrap().block_on(async {
            with_disposable_database("approve", |writer| async move {
                let request_id = "01900000-0000-7000-8000-000000000601";
                let approved = plan_digest_fixture(0xd);
                let seed = format!(
                    r#"{{"schema_version":"evidence-envelope.v0","request_id":"{request_id}","provenance":{{"workflow_version":"test","policy_version":"test"}},"stages":[{{"stage_id":"01900000-0000-7000-8000-000000000602","name":"architect","kind":"deterministic","verdict_kind":"report-only","verdict":"report","started_at":"2026-11-20T12:00:00Z","ended_at":"2026-11-20T12:00:01Z","attempts":1,"artifacts":["{approved}"]}}],"policy":{{"risk_tier":"T0","decisions":[]}},"economics":{{"model_cost_usd":0.0,"budget_utilization":0.0}},"outcome":{{"status":"pending"}}}}"#
                );
                let evidence = EvidenceStore::new(writer.clone());
                evidence.append(seed.as_bytes()).await.unwrap();

                // An asserted digest that does not match the located one
                // fails closed before any row is written.
                let mismatch = approve_plan_inner(
                    &writer,
                    request_id,
                    "operator/mario",
                    false,
                    Some(&plan_digest_fixture(0xe)),
                )
                .await
                .expect_err("digest mismatch fails closed");
                assert!(mismatch.message.contains("does not match asserted"));

                let seq = approve_plan_inner(
                    &writer,
                    request_id,
                    "operator/mario",
                    false,
                    Some(&approved),
                )
                .await
                .expect("grant succeeds");
                let store = approvals::Approvals::new(writer.clone());
                let rows = store.for_request(request_id).await.unwrap();
                assert_eq!(rows.len(), 1);
                assert_eq!(rows[0].state, ApprovalState::Reserved);
                assert_eq!(rows[0].approved_digest, approved);
                assert_eq!(rows[0].approver, "operator/mario");

                let records = evidence.get_by_request_id(request_id).await.unwrap();
                let envelopes = v1_envelopes(&records).unwrap();
                assert!(approval_consistency_issues(&rows, &envelopes).is_empty());

                let (digest, revoke_seq) =
                    approve_revoke_inner(&writer, &rows[0].approval_id, "operator/sam")
                        .await
                        .expect("revocation succeeds");
                assert_eq!(digest, approved);
                assert!(revoke_seq > seq);
                let rows = store.for_request(request_id).await.unwrap();
                assert_eq!(rows[0].state, ApprovalState::Revoked);
                assert_eq!(rows[0].state_changed_by.as_deref(), Some("operator/sam"));

                let second = approve_revoke_inner(&writer, &rows[0].approval_id, "operator/sam")
                    .await
                    .expect_err("an already-revoked approval cannot be revoked again");
                assert!(second.message.contains("revoked"));

                let records = evidence.get_by_request_id(request_id).await.unwrap();
                let envelopes = v1_envelopes(&records).unwrap();
                assert!(approval_consistency_issues(&rows, &envelopes).is_empty());
            })
            .await;
        });
    }

    #[test]
    fn parses_consistency_check() {
        let cli = Cli::try_parse_from([
            "salsa",
            "check",
            "consistency",
            "01900000-0000-7000-8000-000000000001",
            "--json",
        ])
        .expect("consistency command parses");
        assert!(matches!(
            cli.command,
            Some(Command::Check {
                command: CheckCommand::Consistency { json: true, .. }
            })
        ));
    }
}
