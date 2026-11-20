//! Command-line entry point for SALSA.

mod migrate;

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
    AcceptanceBasis, Accounting, Approval, ApprovalSurface, Decisions, EvidenceEnvelope,
    ModelInvocation, OutcomeStatus, StageContract, StageName,
};
use evidence::{
    ChainBreak, ChainVerification, EvidenceRecord, EvidenceStore, append_database_url,
    get_by_request_id_database_url, verify_chain_database_url,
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
}

#[derive(Debug, Subcommand)]
enum ApproveCommand {
    /// Record human approval of the latest pending plan envelope.
    Plan {
        /// Evidence request UUID.
        request_id: String,
        /// Human principal granting approval.
        #[arg(long)]
        approver: String,
        /// Accept an escalated predecessor after accountable human disposition.
        #[arg(long)]
        resolve_escalation: bool,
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
                },
        }) => approve_plan_command(&request_id, &approver, resolve_escalation),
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

fn approve_plan_command(request_id: &str, approver: &str, resolve_escalation: bool) -> ExitCode {
    let database_url = match database_url() {
        Ok(url) => url,
        Err(_) => {
            eprintln!("plan approval failed: {DATABASE_URL_ENV} is not set");
            return ExitCode::FAILURE;
        }
    };

    let records = match get_by_request_id_database_url(&database_url, request_id) {
        Ok(records) if records.is_empty() => {
            eprintln!("evidence request id not found: {request_id}");
            return ExitCode::from(NOT_FOUND_EXIT_CODE);
        }
        Ok(records) => records,
        Err(error) => {
            eprintln!("plan approval failed for {request_id}: {error}");
            return ExitCode::FAILURE;
        }
    };
    let latest = records
        .last()
        .expect("nonempty evidence records checked above");
    let envelope =
        match approved_plan_envelope(&latest.envelope, approver, Utc::now(), resolve_escalation) {
            Ok(envelope) => envelope,
            Err(error) => {
                eprintln!("plan approval failed for {request_id}: {error}");
                return ExitCode::FAILURE;
            }
        };

    match append_database_url(&database_url, &envelope) {
        Ok((seq, _)) => {
            println!("approved plan for {request_id}; evidence seq {seq}");
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("plan approval failed for {request_id}: {error}");
            ExitCode::FAILURE
        }
    }
}

fn approved_plan_envelope(
    envelope_bytes: &[u8],
    approver: &str,
    at: DateTime<Utc>,
    resolve_escalation: bool,
) -> Result<Vec<u8>, String> {
    let mut envelope: EvidenceEnvelope = serde_json::from_slice(envelope_bytes)
        .map_err(|error| format!("latest evidence envelope is invalid: {error}"))?;
    let approvable = envelope.outcome.status == OutcomeStatus::Pending
        || (resolve_escalation && envelope.outcome.status == OutcomeStatus::Escalated);
    if !approvable {
        let expected = if resolve_escalation {
            "pending or escalated"
        } else {
            "pending"
        };
        return Err(format!(
            "latest evidence outcome is {}, expected {expected}",
            envelope.outcome.status.as_str()
        ));
    }

    envelope.outcome.status = OutcomeStatus::Accepted;
    envelope.outcome.acceptance_basis = Some(vec![AcceptanceBasis::HumanVerdict]);
    envelope.outcome.escalation = None;
    let decisions = envelope.decisions.get_or_insert(Decisions {
        approvals: None,
        sampling: None,
    });
    decisions
        .approvals
        .get_or_insert_with(Vec::new)
        .push(Approval {
            approver: approver.to_owned(),
            surface: ApprovalSurface::PlanApproval,
            at,
        });

    serde_json::to_vec(&envelope)
        .map_err(|error| format!("approved evidence envelope could not be encoded: {error}"))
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
    let jaeger_url =
        std::env::var(JAEGER_QUERY_URL_ENV).unwrap_or_else(|_| DEFAULT_JAEGER_QUERY_URL.to_owned());
    let (spans, attributions) = match runtime.block_on(async {
        let spans = query_jaeger_spans(&jaeger_url, request_id).await?;
        let attributions = query_attributions(&database_url, request_id).await?;
        Ok::<_, String>((spans, attributions))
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
    if json_output {
        println!(
            "{}",
            serde_json::to_string(&report).expect("consistency report serializes")
        );
    } else if report.is_clean() {
        println!(
            "Consistency is clean for {}: {} stages and {} invocations checked",
            report.request_id, report.stages_checked, report.invocations_checked
        );
    } else {
        println!(
            "Consistency check found {} issue(s) for {}:",
            report.issues.len(),
            report.request_id
        );
        for issue in &report.issues {
            println!("- {}", issue.message());
        }
    }
    if report.is_clean() {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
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
        ImportOutcome, approved_plan_envelope, coverage_report, import_directory,
        is_artifact_hex_name, pretty_json,
    };
    use artifact_store::{ArtifactStore, Provenance, digest};
    use chrono::{DateTime, Utc};
    use clap::Parser;
    use contracts::{AcceptanceBasis, ApprovalSurface, EvidenceEnvelope, OutcomeStatus};
    use evidence::{EvidenceStore, validate_envelope};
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
    fn parses_plan_approval() {
        let cli = Cli::try_parse_from([
            "salsa",
            "approve",
            "plan",
            "01900000-0000-7000-8000-000000000001",
            "--approver",
            "user@example.com",
        ])
        .expect("plan approval command parses");
        assert!(matches!(
            cli.command,
            Some(Command::Approve {
                command: ApproveCommand::Plan { approver, .. }
            }) if approver == "user@example.com"
        ));
    }

    #[test]
    fn approves_pending_plan_and_preserves_existing_decisions() {
        let pending = br#"{"schema_version":"evidence-envelope.v0","request_id":"01900000-0000-7000-8000-000000000001","provenance":{"workflow_version":"test","policy_version":"test"},"stages":[],"policy":{"risk_tier":"T0","decisions":[]},"economics":{"model_cost_usd":0.0,"budget_utilization":0.0},"decisions":{"sampling":{"sampled":true,"verdict":"accept"}},"outcome":{"status":"pending"}}"#;
        let at = DateTime::parse_from_rfc3339("2026-11-18T01:31:01Z")
            .expect("valid timestamp")
            .with_timezone(&Utc);

        let encoded = approved_plan_envelope(pending, "user@example.com", at, false)
            .expect("pending plan can be approved");
        let envelope: EvidenceEnvelope =
            serde_json::from_slice(&encoded).expect("approved envelope decodes");
        validate_envelope(&encoded).expect("approved envelope satisfies evidence contract");

        assert_eq!(envelope.outcome.status, OutcomeStatus::Accepted);
        assert_eq!(
            envelope.outcome.acceptance_basis,
            Some(vec![AcceptanceBasis::HumanVerdict])
        );
        let decisions = envelope.decisions.expect("decisions recorded");
        assert!(decisions.sampling.is_some());
        let approvals = decisions.approvals.expect("approval recorded");
        assert_eq!(approvals.len(), 1);
        assert_eq!(approvals[0].approver, "user@example.com");
        assert_eq!(approvals[0].surface, ApprovalSurface::PlanApproval);
        assert_eq!(approvals[0].at, at);
    }

    #[test]
    fn resolves_escalated_plan_only_with_explicit_flag() {
        let escalated = br#"{"schema_version":"evidence-envelope.v0","request_id":"01900000-0000-7000-8000-000000000001","provenance":{"workflow_version":"test","policy_version":"test"},"stages":[],"policy":{"risk_tier":"T0","decisions":[]},"economics":{"model_cost_usd":0.0,"budget_utilization":0.0},"outcome":{"status":"escalated","escalation":{"gate":"critique","iterations":3,"defects":["operator decision required"]}}}"#;
        let without_flag = approved_plan_envelope(escalated, "user@example.com", Utc::now(), false)
            .expect_err("escalation resolution must be explicit");
        assert!(without_flag.contains("expected pending"));

        let encoded = approved_plan_envelope(escalated, "user@example.com", Utc::now(), true)
            .expect("explicit escalation resolution succeeds");
        validate_envelope(&encoded).expect("resolved envelope satisfies evidence contract");
        let envelope: EvidenceEnvelope = serde_json::from_slice(&encoded).unwrap();
        assert_eq!(envelope.outcome.status, OutcomeStatus::Accepted);
        assert!(envelope.outcome.escalation.is_none());
    }

    #[test]
    fn refuses_rejected_and_abandoned_even_with_resolution_flag() {
        for status in ["rejected", "abandoned"] {
            let bytes = format!(
                "{{\"schema_version\":\"evidence-envelope.v0\",\"request_id\":\"01900000-0000-7000-8000-000000000001\",\"provenance\":{{\"workflow_version\":\"test\",\"policy_version\":\"test\"}},\"stages\":[],\"policy\":{{\"risk_tier\":\"T0\",\"decisions\":[]}},\"economics\":{{\"model_cost_usd\":0.0,\"budget_utilization\":0.0}},\"outcome\":{{\"status\":\"{status}\"}}}}"
            );
            let error =
                approved_plan_envelope(bytes.as_bytes(), "user@example.com", Utc::now(), true)
                    .expect_err("terminal non-escalated outcome must remain unapprovable");
            assert!(error.contains("expected pending or escalated"));
        }
    }

    #[test]
    fn pending_approval_also_works_with_resolution_flag() {
        let pending = br#"{"schema_version":"evidence-envelope.v0","request_id":"01900000-0000-7000-8000-000000000001","provenance":{"workflow_version":"test","policy_version":"test"},"stages":[],"policy":{"risk_tier":"T0","decisions":[]},"economics":{"model_cost_usd":0.0,"budget_utilization":0.0},"outcome":{"status":"pending"}}"#;
        let encoded = approved_plan_envelope(pending, "user@example.com", Utc::now(), true)
            .expect("pending remains approvable with flag");
        validate_envelope(&encoded).unwrap();
    }

    #[test]
    fn refuses_to_approve_nonpending_latest_envelope() {
        let accepted = br#"{"schema_version":"evidence-envelope.v0","request_id":"01900000-0000-7000-8000-000000000001","provenance":{"workflow_version":"test","policy_version":"test"},"stages":[],"policy":{"risk_tier":"T0","decisions":[]},"economics":{"model_cost_usd":0.0,"budget_utilization":0.0},"outcome":{"status":"accepted","acceptance_basis":["human-verdict"]}}"#;
        let error = approved_plan_envelope(accepted, "user@example.com", Utc::now(), false)
            .expect_err("accepted envelope must not be approved again");
        assert!(error.contains("expected pending"));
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
