//! The MAMBO / MAMBO control-plane verbs as a library.
//!
//! The `mambo` and `mambo` binaries are thin shims over [`cli_main`]; the
//! MCP operator server (`crates/mcp-operator`, MAMBO-5-09) calls the same
//! exported verb functions directly, so both operator surfaces share one
//! implementation of submit, dispatch, retry, escalation resolution,
//! publish, and kill — identical refusal strings, identical evidence.

mod autonomy;
mod dag;
mod doctor;
pub mod execute;
mod help_text;
pub mod identity_check;
pub mod kill;
pub mod merge;
mod migrate;
pub mod operator_actions;
pub mod plan;
pub mod program;
mod program_queue;
mod resume_watch;
mod run_submit;
mod runs;
pub mod shape;
mod status;
mod ticket;
mod version;
mod watch;

use std::{
    collections::BTreeMap,
    fs::{self, File},
    io::{self, Write},
    process::ExitCode,
};

use artifact_store::{ArtifactStore, ArtifactStoreError, Provenance};

use chrono::Utc;
use clap::{Parser, Subcommand};
use consistency::{
    AttributionRecord, SpanRecord,
    binding::{
        BindingApproval, BindingApprovalState, BindingRecord, DigestBindingReport,
        check_digest_binding,
    },
    check_consistency,
    execution::{
        ExecutionObservation, RESULT_TREE_CLAIM_KEY, ResultTreeMutation, check_execution,
        terminal_result_tree,
    },
};
/// MAMBO-8-03: the one disposition-summary validator, re-exported so the
/// MCP operator server refuses exactly what `mambo escalation resolve`
/// refuses — one implementation, two operator surfaces (MAMBO-5-09).
pub use contracts::validate_disposition_summary;
use contracts::{
    AcceptanceBasis, Accounting, DispositionResolutionV2, EVIDENCE_SCHEMA_VERSION_V1,
    EscalationRecord, EscalationRecordV1, EvidenceApprovalV1, EvidenceEnvelope, EvidenceEnvelopeV1,
    EvidenceEnvelopeV2, EvidenceOutcome, EvidenceOutcomeV1, EvidenceOutcomeV2,
    EvidenceRequestTypeV1, EvidenceSchemaVersionProbe, ModelInvocation, OutcomeStatus,
    PROGRAM_EVIDENCE_SCHEMA_VERSION, ProgramEvidenceEnvelope, ProgramRequestEnvelope,
    ProgramStageName, StageContract, StageName,
    prd_lint::{self, NamedInvariant},
};
use evidence::{
    ChainBreak, ChainVerification, EvidenceError, EvidenceRecord, EvidenceStore,
    get_by_request_id_database_url, verify_chain_database_url,
};
use gh::{
    api::HttpGitHubApi,
    check::{CredentialsReport, PublicationObservation, credentials_report},
    config::{GITHUB_APP_CONFIG_RELATIVE_PATH, GitHubAppConfig, read_private_key_pem},
    credentials::TOKEN_EXPIRY_GRACE_SECONDS,
    persistence::{CredentialLedger, PublicationLedger, PublicationTarget},
    publish::{
        BranchAction, DryRunContext, DryRunTarget, PublicationFacts, PublicationIntent,
        PublishContext, PublishError, PublishTarget, plan_publish, publish,
    },
    scan::ScannerConfig,
};
use identity::{Action, IdentityPolicy};
use serde::Serialize;
use serde_json::{Value, json};
use uuid::Uuid;

/// The writer-role database URL every mutating verb connects through.
pub const DATABASE_URL_ENV: &str = "FACTORY_WRITER_DATABASE_URL";
const MIGRATE_DATABASE_URL_ENV: &str = "FACTORY_MIGRATE_DATABASE_URL";
/// Names the local Git repository (bare or working clone) that the
/// default `mambo publish` target pushes to (SALSA-3-08, ADR-0010).
/// Shared with the delivery pipeline, which the program-dispatch await
/// loop drives under the same variable.
const LOCAL_PUBLISH_REPO_ENV: &str = delivery::LOCAL_PUBLISH_REPO_ENV;
const JAEGER_QUERY_URL_ENV: &str = "MAMBO_JAEGER_QUERY_URL";
const DEFAULT_JAEGER_QUERY_URL: &str = "http://127.0.0.1:16686";
const NOT_FOUND_EXIT_CODE: u8 = 2;

#[derive(Debug, Parser)]
#[command(
    name = "mambo",
    version,
    about = "MAMBO control-plane command line",
    long_about = help_text::ROOT_LONG_ABOUT,
    after_help = help_text::ROOT_SHORT_FOOTER,
    after_long_help = help_text::ROOT_LONG_FOOTER
)]
struct Cli {
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Report the compiled package version and Git provenance.
    #[command(
        about = "Report version and Git provenance",
        long_about = "Report the compiled package version and Git provenance."
    )]
    Version {
        /// Emit the fixed machine-readable version contract.
        #[arg(long)]
        json: bool,
    },
    /// Verify the complete evidence hash chain using FACTORY_WRITER_DATABASE_URL.
    #[command(
        about = "Verify the evidence hash chain",
        long_about = "Verify the complete evidence hash chain using FACTORY_WRITER_DATABASE_URL."
    )]
    VerifyChain {
        /// Emit stable JSON fields: status, records_checked, last_seq, chain_head,
        /// first_broken_seq, and reason.
        #[arg(long)]
        json: bool,
    },
    /// Retrieve all stored evidence envelopes for a request.
    #[command(
        about = "Retrieve evidence for a request",
        long_about = "Retrieve all stored evidence envelopes for a request."
    )]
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
    #[command(
        about = "Approve a pending artifact or gate",
        long_about = "Grant, revoke, ratify, or reject a governed approval.",
        after_help = help_text::PARENT_NAVIGATION_FOOTER,
        after_long_help = help_text::PARENT_NAVIGATION_FOOTER
    )]
    Approve {
        #[command(subcommand)]
        command: ApproveCommand,
    },
    /// Derive and dispatch the next eligible member of a converged plan
    /// (SALSA-3-24). All member, digest, and approval identity is derived
    /// from durable records; nothing is caller-overridable.
    #[command(
        about = "Dispatch the next eligible plan member",
        long_about = "Derive and dispatch the next eligible member of a converged plan. Member, digest, and approval identity come from durable records and cannot be overridden by the caller."
    )]
    Execute {
        /// Planning request UUID whose approved plan is being executed.
        request_id: String,
        /// Submit without watching the execution to its terminal record.
        #[arg(long)]
        no_watch: bool,
        /// Re-arm the converged plan after an environment-rejected
        /// execution (gap #62): verifies the parked escalation carries an
        /// accountable REJECT disposition and only Tooling-class defects,
        /// mints a fresh approval under risk-tiers.v0, and dispatches a
        /// new execution recording `execution.retry_of=<dead-request-id>`.
        #[arg(long)]
        retry: bool,
    },
    /// Run cross-store consistency checks.
    #[command(
        about = "Check cross-store consistency",
        long_about = "Run consistency checks across contracts, evidence, spans, and attribution.",
        after_help = help_text::PARENT_NAVIGATION_FOOTER,
        after_long_help = help_text::PARENT_NAVIGATION_FOOTER
    )]
    Check {
        #[command(subcommand)]
        command: CheckCommand,
    },
    /// List or resolve escalated plans awaiting human disposition.
    #[command(
        about = "List pending escalations or record a human disposition",
        long_about = help_text::ESCALATION_LONG_ABOUT,
        after_help = help_text::PARENT_NAVIGATION_FOOTER,
        after_long_help = help_text::ESCALATION_LONG_FOOTER
    )]
    Escalation {
        #[command(subcommand)]
        command: EscalationCommand,
    },
    /// Apply registered database migrations.
    #[command(
        about = "Apply database migrations",
        long_about = "Apply registered database migrations, or baseline named migrations without executing their SQL."
    )]
    Migrate {
        /// Record named migrations as applied without executing their SQL.
        #[arg(long, num_args = 1.., value_name = "IDENTITY")]
        baseline: Vec<String>,
    },
    /// Store or retrieve verified artifacts.
    #[command(
        about = "Store, retrieve, or inspect artifacts",
        long_about = "Operate the verified content-addressed artifact store.",
        after_help = help_text::PARENT_NAVIGATION_FOOTER,
        after_long_help = help_text::PARENT_NAVIGATION_FOOTER
    )]
    Artifact {
        #[command(subcommand)]
        command: ArtifactCommand,
    },
    /// Publish an accepted execution result (SALSA-2-13, SALSA-3-08).
    /// The default `local` target pushes the verified result tree as
    /// branch `mambo/<request-id>` to the repository named by
    /// MAMBO_LOCAL_PUBLISH_REPO, with zero GitHub credentials; the
    /// explicit `github` target opens a draft PR with its
    /// evidence-envelope comment.
    #[command(
        about = "Publish an accepted execution result",
        long_about = "Publish an accepted execution result. The default local target pushes the verified result tree as branch mambo/<request-id> to MAMBO_LOCAL_PUBLISH_REPO without GitHub credentials; the github target opens a draft pull request with its evidence-envelope comment."
    )]
    Publish {
        /// Evidence request UUID of the completed execution.
        request_id: String,
        /// Publication target (ADR-0010: local is the golden path).
        #[arg(long, value_enum, default_value_t = PublishTargetArg::Local)]
        target: PublishTargetArg,
        /// Rehearse the publication (SALSA-3-06): run every read-only
        /// verification and admission step of the real path, then render
        /// what would be published instead of publishing. Zero side
        /// effects: no credential mint, no git push, no GitHub API write,
        /// no publication record, no evidence append.
        #[arg(long)]
        dry_run: bool,
        /// Emit stable JSON publication facts.
        #[arg(long)]
        json: bool,
        /// Write the rendered local evidence envelope markdown to PATH.
        /// By default no file is written to disk.
        #[arg(long, value_name = "PATH")]
        write_envelope: Option<std::path::PathBuf>,
    },
    /// Decide and act on an accepted execution result's publication
    /// (SALSA-3-26, ADR-0011): evaluate the operator-authored evidence
    /// bar (`config/merge-bars.v1.toml`) against the recorded evidence,
    /// record the verdict, and merge only when the verdict says so.
    /// Every autonomous merge stays reviewable after the fact.
    #[command(
        about = "Evaluate or operate merge governance",
        long_about = "Evaluate the operator-authored evidence bar, record the verdict, and merge an accepted execution only when that verdict permits it. Autonomous merges remain reviewable.",
        args_conflicts_with_subcommands = true,
        after_help = help_text::PARENT_NAVIGATION_FOOTER,
        after_long_help = help_text::PARENT_NAVIGATION_FOOTER
    )]
    Merge {
        /// Evidence request UUID of the published execution.
        request_id: Option<String>,
        /// Evaluate and render the verdict without recording or merging.
        #[arg(long)]
        dry_run: bool,
        /// Emit stable JSON merge facts.
        #[arg(long)]
        json: bool,
        #[command(subcommand)]
        command: Option<MergeCommand>,
    },
    /// GitHub App credential-audit operations.
    #[command(
        about = "Resolve GitHub credential audit defects",
        long_about = "Perform accountable GitHub App credential-audit operations.",
        after_help = help_text::PARENT_NAVIGATION_FOOTER,
        after_long_help = help_text::PARENT_NAVIGATION_FOOTER
    )]
    Gh {
        #[command(subcommand)]
        command: GhCommand,
    },
    /// Submit a ticket and drive it through the full pipeline: intake,
    /// planning, policy approval, and execution dispatch, watching to the
    /// terminal record.
    #[command(
        about = "Submit a ticket and drive its workflow",
        long_about = "Submit a ticket through intake, planning, policy approval, and execution dispatch, watching through its terminal record.",
        visible_alias = "plan"
    )]
    Submit {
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
    /// Submit an epic brief to the program layer through intake and watch
    /// the run (SALSA-3-34, ADR-0012). Subcommands: `show` renders the
    /// decomposed ticket plan (DAG) for plan review (Gate D) (MAMBO-3-47);
    /// `publish` re-drives the ratified ticket plan's publication
    /// (MAMBO-3-48).
    #[command(
        about = "Submit or operate a multi-ticket program",
        long_about = "Submit an epic brief through program intake, inspect or publish its ratified ticket plan, and control dependency-aware program dispatch.",
        args_conflicts_with_subcommands = true,
        after_help = help_text::PARENT_NAVIGATION_FOOTER,
        after_long_help = help_text::PARENT_NAVIGATION_FOOTER
    )]
    Program {
        /// Epic markdown file inside the target repository checkout.
        epic_file: Option<String>,
        /// Additional repo-relative context paths to pin in the envelope.
        #[arg(long = "path", value_name = "REPO_PATH")]
        paths: Vec<String>,
        /// Cost budget in USD (defaults to the routing table's planning default).
        #[arg(long)]
        budget_usd: Option<f64>,
        /// Exit immediately after admission instead of watching the run.
        #[arg(long)]
        no_watch: bool,
        #[command(subcommand)]
        command: Option<ProgramCommand>,
    },
    /// Ticket-contract operations (SALSA-3-10).
    #[command(
        about = "Validate ticket contracts",
        long_about = "Run deterministic, offline ticket-contract operations.",
        after_help = help_text::PARENT_NAVIGATION_FOOTER,
        after_long_help = help_text::PARENT_NAVIGATION_FOOTER
    )]
    Ticket {
        #[command(subcommand)]
        command: TicketCommand,
    },
    /// Kill a request: park its durable run(s) on the run-state engine,
    /// stop its labeled sandbox containers, and append a terminal kill
    /// evidence record (SALSA-3-03).
    #[command(
        about = "Kill one or all active requests",
        long_about = "Kill a request by parking its durable runs, stopping its labeled sandbox containers, and appending a terminal kill evidence record."
    )]
    Kill {
        /// Evidence request UUID of the run to kill.
        #[arg(required_unless_present = "all", conflicts_with = "all")]
        request_id: Option<String>,
        /// Kill every request with a non-terminal engine run.
        #[arg(long)]
        all: bool,
        /// Explicit confirmation; required by --all (and only valid there).
        #[arg(long)]
        yes: bool,
    },
    /// List every run in the factory with its operator queue, sub-status,
    /// activity window, and evidence count (SALSA-3-17). Read-only.
    /// Subcommands (SALSA-3-18): `show` and `spend`.
    #[command(
        about = "List runs or inspect timelines and spend",
        long_about = "List every run with its operator queue, status, activity, and evidence count, or inspect one run and factory spend. All forms are read-only.",
        args_conflicts_with_subcommands = true,
        after_help = help_text::PARENT_NAVIGATION_FOOTER,
        after_long_help = help_text::PARENT_NAVIGATION_FOOTER
    )]
    Runs {
        /// Only list runs in one queue.
        #[arg(long, value_enum)]
        queue: Option<runs::QueueArg>,
        /// Only list runs whose ticket path is genuinely unknown
        /// (SALSA-3-33): no declared intake value and no dispatch-carried
        /// value.
        #[arg(long)]
        orphans: bool,
        /// Emit the compact JSON array of run summaries.
        #[arg(long)]
        json: bool,
        #[command(subcommand)]
        command: Option<RunsCommand>,
    },
    /// Ticket-centric rollup (SALSA-3-33): every run for one ticket in
    /// dispatch order with takes, the current run and its stage/attempt,
    /// cumulative spend, and open escalations. Read-only.
    #[command(
        about = "Show a ticket-centric status rollup",
        long_about = "Show every run for one ticket in dispatch order, including takes, the current stage and attempt, cumulative spend, and open escalations. Read-only."
    )]
    Status {
        /// Full ticket path (e.g. docs/tickets/phase-3/SALSA-3-33-….md) or
        /// a short id matched case-insensitively against the file name
        /// (e.g. SALSA-3-33). An ambiguous short id is refused with the
        /// candidate paths.
        ticket: String,
        /// Emit the rollup as one compact JSON object:
        /// {"ticket_path","runs":[{"take","current","summary":{run
        /// summary}}],"current":{"request_id","take","queue","sub_status",
        /// "stage":{"name","verdict","attempts"}|null}|null,
        /// "spend":{"cost_usd","input_tokens","cached_input_tokens",
        /// "output_tokens","invocations"},"open_escalations":[
        /// {"request_id","gate"}]}. A ticket with no runs emits the same
        /// shape with empty runs and zero spend.
        #[arg(long)]
        json: bool,
    },
    /// Report on every host prerequisite the golden path depends on
    /// (MAMBO-3-67): Docker, the compose stack, the pinned secret/
    /// dependency scanners. Prints one
    /// line per check, pass or fail, with the fix command on failure;
    /// never panics or exits early on a failing check.
    #[command(
        about = "Check golden-path host prerequisites",
        long_about = "Check Docker, the compose stack, pinned secret and dependency scanners, and optional Java. Print every result and a fix command for each failure without panicking or exiting early."
    )]
    Doctor,
    /// Block until a run reaches an actionable state (awaiting ratification,
    /// escalated, or terminal) or changes state, printing a compact event
    /// summary and exiting 0. Designed for zero-LLM-token Foreman wakeups.
    #[command(
        about = "Wait until a run (or any factory run with --all) needs attention",
        long_about = "Poll read-only run projections until the target run enters awaiting-ratification, escalated, or terminal (or changes state with --wait-for-change), or with --all until any run in the factory newly enters awaiting-ratification, escalated, abandoned, or program completion, then print a compact summary and exit 0."
    )]
    Watch {
        /// Request UUID to watch (omit when using --all).
        #[arg(required_unless_present = "all", conflicts_with = "all")]
        request_id: Option<String>,
        /// Watch every run in the factory and wake on any new or changed run
        /// that needs Foreman attention (awaiting-ratification, escalated,
        /// abandoned, or program.v1 terminal).
        #[arg(long)]
        all: bool,
        /// Polling interval in seconds (minimum 1).
        #[arg(long, default_value_t = 5)]
        poll_secs: u64,
        /// Optional timeout in seconds (0 = wait indefinitely; exits 2 on timeout).
        #[arg(long, default_value_t = 0)]
        timeout_secs: u64,
        /// Wake on the next state transition from the initial snapshot rather
        /// than waking immediately if already non-in-flight (single-run mode).
        #[arg(long)]
        wait_for_change: bool,
        /// Emit machine-readable JSON.
        #[arg(long)]
        json: bool,
    },
}

/// SALSA-3-18 `runs` subcommands. The parent's bare/`--queue`/`--json`
/// parses are frozen (SALSA-3-17); `args_conflicts_with_subcommands = true`
/// keeps parent flags and subcommands disjoint, so a mixed invocation is a
/// clap usage error (exit 2), never a silent reinterpretation.
#[derive(Debug, Subcommand)]
enum RunsCommand {
    /// Render one run's timeline: stages, verdicts, artifacts, approvals,
    /// spend (SALSA-3-18). Read-only.
    #[command(
        about = "Show one run's timeline and spend",
        long_about = "Render one run's stages, verdicts, artifacts, approvals, and spend. Read-only."
    )]
    Show {
        /// The run's request id (UUID).
        request_id: Uuid,
        /// Emit the run detail as compact JSON.
        #[arg(long)]
        json: bool,
    },
    /// Render spend roll-ups grouped by declared ticket path (SALSA-3-18).
    /// Read-only.
    #[command(
        about = "Show spend grouped by ticket",
        long_about = "Render spend roll-ups grouped by declared ticket path. Read-only."
    )]
    Spend {
        /// Emit the spend report as compact JSON.
        #[arg(long)]
        json: bool,
    },
}

#[derive(Debug, Subcommand)]
enum TicketCommand {
    /// Validate ticket files against the normative template
    /// (docs/operations/ticket-template.md). Deterministic and offline;
    /// exits 0 silently when every file conforms, otherwise emits one
    /// actionable diagnostic per violation and exits nonzero.
    #[command(
        about = "Validate ticket files",
        long_about = "Validate ticket files against the normative template. The check is deterministic and offline; it exits silently with status 0 when all files conform, otherwise emits one actionable diagnostic per violation and exits nonzero."
    )]
    Lint {
        /// One or more ticket markdown files.
        #[arg(required = true, value_name = "PATH")]
        paths: Vec<String>,
        /// Base commit against which `Cited seams:` entries are verified
        /// (MAMBO-3-57): every cited `path[:symbol]` is resolved via
        /// `git show <base>:<path>` in the current repository — never the
        /// working tree. Tickets without the section pass unchanged.
        #[arg(long, default_value = "HEAD", value_name = "COMMIT")]
        base: String,
    },
}

#[derive(Debug, Subcommand)]
enum ApproveCommand {
    /// Grant a digest-bound approval of the latest pending plan envelope.
    #[command(
        about = "Approve the latest pending plan",
        long_about = "Grant a digest-bound approval of the latest pending plan envelope."
    )]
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
    /// Requirements review (Gate P) (SALSA-3-34): ratify or reject the
    /// latest pending requirements document (PRD) of a program chain.
    /// Ratification reserves, grants, and consumes the digest-bound
    /// approval in one accountable step; rejection records the note and
    /// re-runs the PM stage once before escalating.
    #[command(
        about = "Ratify or reject program requirements",
        long_about = "Requirements review (Gate P): ratify or reject the latest pending requirements document (PRD). Ratification reserves, grants, and consumes its digest-bound approval in one accountable step; rejection records the note and reruns the PM stage once before escalating."
    )]
    Prd {
        /// Program request UUID.
        request_id: String,
        /// Human principal ratifying or rejecting (v1 canonical form).
        #[arg(long)]
        approver: String,
        /// Reject the PRD instead of ratifying it; requires --note-file.
        #[arg(long, requires = "note_file")]
        reject: bool,
        /// Markdown rejection note naming what must change (UTF-8, non-empty).
        #[arg(long, requires = "reject")]
        note_file: Option<String>,
        /// Assert the located PRD digest matches (for scripted use).
        #[arg(long)]
        digest: Option<String>,
    },
    /// Plan review (Gate D) (MAMBO-3-47, ADR-0012 §Decision item 5): ratify
    /// or reject the ticket plan (DAG) the decomposition machine half
    /// parked at awaiting-ratification. Ratification reserves, grants, and
    /// consumes the digest-bound approval in one accountable step and
    /// writes the program-authority record; rejection records the note and
    /// re-runs decomposition once before escalating.
    #[command(
        about = "Ratify or reject a program ticket plan",
        long_about = "Plan review (Gate D): ratify or reject the awaiting-ratification ticket plan (DAG). Ratification reserves, grants, and consumes its digest-bound approval in one accountable step and writes program authority; rejection records the note and reruns decomposition once before escalating."
    )]
    Dag {
        /// Program request UUID.
        request_id: String,
        /// Human principal ratifying or rejecting (v1 canonical form).
        #[arg(long)]
        approver: String,
        /// Reject the DAG instead of ratifying it; requires --note-file.
        #[arg(long, requires = "note_file")]
        reject: bool,
        /// Markdown rejection note naming what must change (UTF-8, non-empty).
        #[arg(long, requires = "reject")]
        note_file: Option<String>,
        /// Assert the located tree-index digest matches (for scripted use).
        #[arg(long)]
        digest: Option<String>,
    },
    /// Revoke a reserved approval before the factory consumes it.
    #[command(
        about = "Revoke an unconsumed approval",
        long_about = "Revoke a reserved approval before the factory consumes it."
    )]
    Revoke {
        /// Approval UUID printed by `mambo approve plan`.
        approval_id: String,
        /// Human principal revoking the approval (v1 canonical form).
        #[arg(long)]
        by: String,
    },
    /// Grant and consume a digest-bound gate-GO approval for the plan's
    /// gate-parked member (SALSA-3-24). Gate, member, and digest identity
    /// are derived from durable records; nothing is caller-overridable.
    #[command(
        about = "Release a gate-parked plan member",
        long_about = "Grant and consume a digest-bound gate-GO approval for a gate-parked plan member. Gate, member, and digest identity come from durable records and cannot be overridden by the caller."
    )]
    Gate {
        /// Planning request UUID.
        request_id: String,
        /// Human principal granting the gate release (v1 canonical form).
        #[arg(long)]
        approver: String,
    },
}

#[derive(Debug, Subcommand)]
enum ProgramCommand {
    /// Render the program's decomposed ticket plan (DAG) for plan review
    /// (Gate D) (MAMBO-3-47): tickets, edges, tiers, allocations, P0
    /// traceability. Read-only.
    #[command(
        about = "Show a program's ticket plan",
        long_about = "Render the program's decomposed ticket plan (DAG) for plan review (Gate D), including tickets, edges, tiers, allocations, and P0 traceability. Read-only."
    )]
    Show {
        /// Program request UUID.
        request_id: String,
        /// Emit stable JSON (the typed manifest plus digests).
        #[arg(long)]
        json: bool,
    },
    /// Publish a ratified program's ticket files into
    /// `docs/tickets/<program-id>/` of the local publication target
    /// (MAMBO-3-48, ADR-0010). `mambo approve dag` already runs this on
    /// ratification; re-running it resumes a publication a crash
    /// interrupted, converging on the identical factory-authored commit.
    #[command(
        about = "Publish a ratified program's tickets",
        long_about = "Publish a ratified program's ticket files into docs/tickets/<program-id>/ of the local publication target. Approval already triggers this; rerunning resumes a crash-interrupted publication and converges on the identical factory-authored commit."
    )]
    Publish {
        /// Program request UUID.
        request_id: String,
    },
    /// Start the dependency-aware durable dispatch for a ratified program
    /// (SALSA-3-37): walk the ticket DAG, driving one ready member at a
    /// time through the per-ticket pipeline. Idempotent — re-running
    /// attaches to a driver already in flight.
    #[command(
        about = "Dispatch a ratified program",
        long_about = "Start dependency-aware durable dispatch for a ratified program, walking the ticket DAG one ready member at a time. This is idempotent: rerunning attaches to a driver already in flight."
    )]
    Dispatch {
        /// Program request UUID.
        request_id: String,
    },
    /// Hold the program before its next member dispatch. The in-flight
    /// member finishes; nothing new starts until `resume`.
    #[command(
        about = "Pause future program dispatches",
        long_about = "Hold the program before its next member dispatch. The in-flight member finishes; nothing new starts until resume."
    )]
    Pause {
        /// Program request UUID.
        request_id: String,
    },
    /// Release a paused program.
    #[command(
        about = "Resume a paused program",
        long_about = "Release a paused program so member dispatch can continue."
    )]
    Resume {
        /// Program request UUID.
        request_id: String,
    },
    /// Amend a seam edge on a parked or escalated program without
    /// replanning (MAMBO-V2-05): record that <FROM> depends on <TO>. The
    /// amendment is an operator-verb evidence record the next derivation
    /// folds over the ratified edges; the ratified manifest stays frozen.
    #[command(
        about = "Amend a parked program's dependency edge",
        long_about = "Add or remove a dependency edge on a parked or escalated program without replanning. The amendment is recorded as operator evidence and folded over ratified edges during the next derivation; the ratified manifest remains frozen."
    )]
    AmendEdge {
        /// Program request UUID.
        request_id: String,
        /// The member that depends (the seam consumer).
        from: String,
        /// The member depended upon (the seam provider).
        to: String,
        /// Remove the recorded edge instead of adding it.
        #[arg(long)]
        remove: bool,
    },
}

/// The `mambo merge` subcommands (SALSA-3-26). The default form — no
/// subcommand, just a request id — is the decide-and-act path; these are
/// the human-in-the-loop surfaces around it.
#[derive(Debug, Subcommand)]
enum MergeCommand {
    /// Release a parked merge on a digest-bound human approval and
    /// perform it. The approval authorizes acting on the recorded
    /// verdict; if re-evaluating now yields a different verdict, the
    /// release refuses rather than acting on a stale read.
    #[command(
        about = "Approve and release a parked merge",
        long_about = "Release and perform a parked merge on digest-bound human approval. The approval authorizes the recorded verdict; if reevaluation now produces a different verdict, release refuses rather than acting on stale evidence."
    )]
    Approve {
        /// Evidence request UUID of the parked merge.
        request_id: String,
        /// Canonical principal granting the release.
        #[arg(long)]
        approver: String,
        /// The verdict digest the approver read, asserted.
        #[arg(long)]
        digest: Option<String>,
        /// Emit stable JSON merge facts.
        #[arg(long)]
        json: bool,
    },
    /// Record a human's post-hoc verdict on a sampled merge. This is the
    /// human-sampling floor closing: a rejection demotes the cell.
    #[command(
        about = "Review a sampled merge",
        long_about = "Record a human post-hoc verdict on a sampled merge. This closes the human-sampling floor; a rejection demotes the cell."
    )]
    Review {
        /// Evidence request UUID of the sampled merge.
        request_id: String,
        /// Canonical principal performing the review.
        #[arg(long)]
        reviewer: String,
        /// Accept the sampled merge.
        #[arg(long, conflicts_with = "reject")]
        accept: bool,
        /// Reject it; requires at least one --reason.
        #[arg(long)]
        reject: bool,
        /// A named defect. Required for a rejection, repeatable.
        #[arg(long = "reason", value_name = "REASON")]
        reason: Vec<String>,
    },
    /// Revert a merge the engine performed and record the revert.
    #[command(
        about = "Revert and record an engine merge",
        long_about = "Revert a merge performed by the engine and record the revert."
    )]
    Revert {
        /// Evidence request UUID of the merged request.
        request_id: String,
        /// Why the merge is being reverted.
        #[arg(long)]
        reason: String,
        /// Canonical principal ordering the revert.
        #[arg(long)]
        actor: String,
    },
    /// Show the posture the bar and the evidence chain currently
    /// produce, per workflow and tier.
    #[command(
        about = "Show merge posture",
        long_about = "Show the posture currently produced by the merge bar and evidence chain for each workflow and tier."
    )]
    Status {
        /// Emit stable JSON.
        #[arg(long)]
        json: bool,
    },
}

#[derive(Debug, Subcommand)]
enum GhCommand {
    /// Record an accountable operator disposition of one active credential
    /// defect (revocation failure or expired-unrevoked token).
    #[command(
        about = "Resolve a credential audit defect",
        long_about = "Record an accountable operator disposition for an active credential defect: a revocation failure or expired, unrevoked token."
    )]
    ResolveCredential {
        /// Mint row UUID from the credentials consistency section.
        mint_row_id: String,
        /// Human principal authoring the disposition (v1 canonical form).
        #[arg(long)]
        resolver: String,
        /// Non-empty plain-language account of the containment action.
        #[arg(long)]
        note: String,
    },
}

#[derive(Debug, Subcommand)]
enum EscalationCommand {
    /// List requests whose latest evidence record is an unresolved escalation.
    #[command(
        about = "List unresolved escalations",
        long_about = "List requests whose latest evidence record is an unresolved escalation."
    )]
    List {
        /// Emit stable JSON: {"pending_escalations": [...]}.
        #[arg(long)]
        json: bool,
    },
    /// Record an accountable human disposition for a request's latest escalation.
    #[command(
        about = "Accept or reject an escalation and record the disposition as evidence",
        long_about = help_text::ESCALATION_RESOLVE_LONG_ABOUT,
        after_long_help = help_text::ESCALATION_RESOLVE_LONG_FOOTER
    )]
    Resolve {
        /// Evidence request UUID.
        #[arg(
            help = "Escalated request UUID",
            long_help = "UUID of the request whose latest escalation is being resolved."
        )]
        request_id: String,
        /// The accountable verdict: accept or reject the escalated plan.
        #[arg(
            long,
            value_enum,
            help = "Accountable verdict",
            long_help = "Accountable verdict for the escalated request or work: accept or reject."
        )]
        decision: EscalationDecision,
        /// Human principal authoring the disposition (v1 canonical form).
        #[arg(
            long,
            help = "Canonical principal authoring the disposition",
            long_help = "Canonical asserted policy principal authoring the disposition; this value does not authenticate the caller."
        )]
        approver: String,
        /// Plain-language Markdown disposition document (UTF-8, non-empty).
        #[arg(
            long,
            help = "Non-empty UTF-8 Markdown disposition",
            long_help = "Path to the non-empty UTF-8 Markdown disposition document."
        )]
        disposition_file: String,
        #[arg(
            long,
            help = "One-line reason recorded in evidence",
            long_help = help_text::SUMMARY_LONG_HELP
        )]
        summary: String,
        #[arg(
            long,
            value_name = "N",
            help = "Resume an eligible review hold at fix with 1-3 more loops",
            long_help = help_text::REVIEW_LOOPS_LONG_HELP
        )]
        grant_review_loops: Option<u32>,
        #[arg(
            long,
            help = "Rerun eligible review after enlarging its stage budget",
            long_help = help_text::REVIEW_BUDGET_LONG_HELP
        )]
        grant_review_budget: bool,
        #[arg(
            long,
            help = "Resume eligible planning revision with supplied answers",
            long_help = help_text::ANSWER_CLARIFICATIONS_LONG_HELP
        )]
        answer_clarifications: bool,
    },
}

/// Where `mambo publish` lands the verified result tree (SALSA-3-08).
/// Defaults to `local`, ADR-0010's zero-credential golden path.
#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub enum PublishTargetArg {
    /// Push to the local Git repository named by MAMBO_LOCAL_PUBLISH_REPO.
    Local,
    /// Push to the configured GitHub repository and open a draft PR.
    Github,
}

/// The operator's accountable verdict on an escalated plan. No default:
/// the decision must always be explicit.
#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub enum EscalationDecision {
    /// Accept the escalated work as-is (optionally resuming it).
    Accept,
    /// Reject the escalated work; a re-arm or resubmission follows.
    Reject,
}

impl EscalationDecision {
    /// The decision as its canonical lowercase evidence string.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Accept => "accept",
            Self::Reject => "reject",
        }
    }
}

#[derive(Debug, Subcommand)]
enum CheckCommand {
    /// Check contract, evidence, span, and attribution consistency.
    #[command(
        about = "Check request consistency",
        long_about = "Check contract, evidence, span, and attribution consistency for a request."
    )]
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
    #[command(
        about = "Store a content-addressed artifact",
        long_about = "Store a file as a content-addressed artifact."
    )]
    Put {
        file: String,
        #[arg(long, default_value = "application/octet-stream")]
        media_type: String,
    },
    /// Retrieve a verified artifact.
    #[command(
        about = "Retrieve a verified artifact",
        long_about = "Retrieve and verify a content-addressed artifact."
    )]
    Get {
        digest: String,
        #[arg(short, long)]
        output: Option<String>,
    },
    /// Import historical digest-named artifact files from a directory.
    #[command(
        about = "Import historical artifacts",
        long_about = "Import historical digest-named artifact files from a directory."
    )]
    Import {
        /// Directory whose direct entries are candidate artifact files.
        dir: String,
    },
    /// Report evidence artifact references that the store cannot resolve.
    #[command(
        about = "Report unresolved artifact references",
        long_about = "Report evidence artifact references that the store cannot resolve."
    )]
    Coverage,
}

/// Parses the command line and runs the selected verb — the entire CLI.
/// Both binaries (`mambo`, canonical; `mambo`, rebrand alias) call this.
pub fn cli_main() -> ExitCode {
    match Cli::parse().command {
        Some(Command::Version { json }) => version::version_command(json),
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
            command:
                ApproveCommand::Prd {
                    request_id,
                    approver,
                    reject,
                    note_file,
                    digest,
                },
        }) => approve_prd_command(
            &request_id,
            &approver,
            reject,
            note_file.as_deref(),
            digest.as_deref(),
        ),
        Some(Command::Approve {
            command:
                ApproveCommand::Dag {
                    request_id,
                    approver,
                    reject,
                    note_file,
                    digest,
                },
        }) => dag::approve_dag_command(
            &request_id,
            &approver,
            reject,
            note_file.as_deref(),
            digest.as_deref(),
        ),
        Some(Command::Approve {
            command: ApproveCommand::Revoke { approval_id, by },
        }) => approve_revoke_command(&approval_id, &by),
        Some(Command::Approve {
            command:
                ApproveCommand::Gate {
                    request_id,
                    approver,
                },
        }) => execute::approve_gate_command(&request_id, &approver),
        Some(Command::Execute {
            request_id,
            no_watch,
            retry,
        }) => execute::execute_command(&request_id, no_watch, retry),
        Some(Command::Check {
            command: CheckCommand::Consistency { request_id, json },
        }) => consistency_command(&request_id, json),
        Some(Command::Escalation {
            command: EscalationCommand::List { json },
        }) => escalation_list_command(json),
        Some(Command::Escalation {
            command:
                EscalationCommand::Resolve {
                    request_id,
                    decision,
                    approver,
                    disposition_file,
                    summary,
                    grant_review_loops,
                    grant_review_budget,
                    answer_clarifications,
                },
        }) => escalation_resolve_command(
            &request_id,
            decision,
            &approver,
            &disposition_file,
            &summary,
            grant_review_loops,
            grant_review_budget,
            answer_clarifications,
        ),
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
        Some(Command::Publish {
            request_id,
            target,
            dry_run,
            json,
            write_envelope,
        }) => publish_command(
            &request_id,
            target,
            dry_run,
            json,
            write_envelope.as_deref(),
        ),
        Some(Command::Merge {
            request_id,
            dry_run,
            json,
            command,
        }) => match command {
            Some(MergeCommand::Approve {
                request_id,
                approver,
                digest,
                json,
            }) => merge::merge_approve_command(&request_id, &approver, digest.as_deref(), json),
            Some(MergeCommand::Review {
                request_id,
                reviewer,
                accept,
                reason,
                reject: _,
            }) => merge::merge_review_command(&request_id, &reviewer, accept, &reason),
            Some(MergeCommand::Revert {
                request_id,
                reason,
                actor,
            }) => merge::merge_revert_command(&request_id, &reason, &actor),
            Some(MergeCommand::Status { json }) => merge::merge_status_command(json),
            None => match request_id {
                Some(request_id) => merge::merge_command(&request_id, dry_run, json),
                None => {
                    eprintln!(
                        "merge failed: provide a request id to decide, or a subcommand \
                         (approve, review, revert, status)"
                    );
                    ExitCode::FAILURE
                }
            },
        },
        Some(Command::Gh {
            command:
                GhCommand::ResolveCredential {
                    mint_row_id,
                    resolver,
                    note,
                },
        }) => gh_resolve_credential_command(&mint_row_id, &resolver, &note),
        Some(Command::Submit {
            ticket_file,
            paths,
            budget_usd,
            no_watch,
        }) => plan::plan_command(&ticket_file, &paths, budget_usd, no_watch),
        Some(Command::Program {
            epic_file,
            paths,
            budget_usd,
            no_watch,
            command,
        }) => match command {
            Some(ProgramCommand::Show { request_id, json }) => {
                dag::program_show_command(&request_id, json)
            }
            Some(ProgramCommand::Publish { request_id }) => {
                dag::program_publish_command(&request_id)
            }
            Some(ProgramCommand::Dispatch { request_id }) => {
                program_queue::program_dispatch_command(&request_id)
            }
            Some(ProgramCommand::Pause { request_id }) => {
                program_queue::program_pause_command(&request_id)
            }
            Some(ProgramCommand::Resume { request_id }) => {
                program_queue::program_resume_command(&request_id)
            }
            Some(ProgramCommand::AmendEdge {
                request_id,
                from,
                to,
                remove,
            }) => program_queue::program_amend_edge_command(&request_id, &from, &to, remove),
            None => match epic_file {
                Some(epic_file) => {
                    program::program_command(&epic_file, &paths, budget_usd, no_watch)
                }
                None => {
                    eprintln!(
                        "program failed: provide an epic markdown file to submit, or a \
                         subcommand (show, publish, dispatch, pause, resume, amend-edge)"
                    );
                    ExitCode::FAILURE
                }
            },
        },
        Some(Command::Ticket {
            command: TicketCommand::Lint { paths, base },
        }) => ticket::lint_command(&paths, &base),
        Some(Command::Kill {
            request_id,
            all,
            yes,
        }) => kill::kill_command(request_id.as_deref(), all, yes),
        Some(Command::Runs {
            queue,
            orphans,
            json,
            command,
        }) => match command {
            None => runs::runs_command(queue, orphans, json),
            Some(RunsCommand::Show { request_id, json }) => runs::show_command(&request_id, json),
            Some(RunsCommand::Spend { json }) => runs::spend_command(json),
        },
        Some(Command::Status { ticket, json }) => status::status_command(&ticket, json),
        Some(Command::Doctor) => doctor::doctor_command(),
        Some(Command::Watch {
            request_id,
            all,
            poll_secs,
            timeout_secs,
            wait_for_change,
            json,
        }) => {
            if all {
                watch::watch_all_command(poll_secs, timeout_secs, json)
            } else {
                let id = request_id
                    .as_deref()
                    .expect("clap requires request_id unless --all is set");
                watch::watch_command(id, poll_secs, timeout_secs, wait_for_change, json)
            }
        }
        None => {
            println!("mambo {}", env!("CARGO_PKG_VERSION"));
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
    let applied_by = std::env::var("MAMBO_MIGRATION_APPLIED_BY")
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

// The envelope reasoning and approval/dispatch machinery moved to
// `orchestration::autonomy` (MAMBO-5-03, gap #75) so the planning
// workflow's pending terminal and the CLI verbs share one implementation.
pub(crate) use orchestration::autonomy::{
    DriverFailure, LatestEnvelope, RequestRecord, approve_plan_inner, assert_located_digest,
    parse_request_records, plan_digest_at_or_before, validate_disposition_linkage,
};

/// A command failure with its message and process exit code. The MCP
/// operator server surfaces [`CommandFailure::message`] verbatim, so both
/// operator surfaces refuse with identical strings.
#[derive(Debug)]
pub struct CommandFailure {
    message: String,
    code: ExitCode,
}

impl CommandFailure {
    /// The operator-facing failure message.
    #[must_use]
    pub fn message(&self) -> &str {
        &self.message
    }

    pub(crate) fn new(message: impl Into<String>) -> Self {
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

/// The shared autonomy driver reports failures transport-agnostically;
/// the CLI maps its not-found flag to the distinct not-found exit code.
impl From<DriverFailure> for CommandFailure {
    fn from(failure: DriverFailure) -> Self {
        if failure.not_found {
            Self::not_found(failure.message)
        } else {
            Self::new(failure.message)
        }
    }
}

/// Whether a value has the evidence-chain record-hash form: exactly 64
/// lowercase hexadecimal characters, unprefixed.
fn is_chain_record_hash(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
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
    // Fail closed before any store is touched: no policy, no command.
    let policy = match identity_check::load_repository_policy() {
        Ok(policy) => policy,
        Err(error) => {
            eprintln!("plan approval failed: {error}");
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
            &policy,
            request_id,
            approver,
            resolve_escalation,
            asserted_digest,
        )
        .await
        .map_err(CommandFailure::from);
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

// ---------------------------------------------------------------------------
// Gate P: `mambo approve prd` (SALSA-3-34, ADR-0012 §Decision item 2).
// ---------------------------------------------------------------------------

/// The program layer's PRD ratification gate name.
const PRD_APPROVAL_GATE: &str = "prd";
/// Workflow-key suffix of the single bounded rework run a rejection buys.
const PRD_RETRY_SUFFIX: &str = "--prd-retry-1";
/// Workflow-key suffix of the decomposition run an approval dispatches
/// (SALSA-3-35, ADR-0012 §Decision items 3-4).
const DECOMPOSITION_RUN_SUFFIX: &str = "--decomposition-1";
/// Escalation gate recorded when a second rejection exhausts the retry.
const PRD_RATIFICATION_ESCALATION_GATE: &str = "prd-ratification";

/// A requirements document's named invariants (MAMBO-3-62) as a review
/// surface sees them. The three states are distinct on purpose: an
/// absent section is an opt-in skip the operator must see stated, and an
/// unreadable PRD is never silently rendered as "none declared".
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum NamedInvariantsView {
    /// No requirements document was available to read.
    Unavailable(String),
    /// The PRD declares no `Named invariants:` section — the recorded skip.
    Absent,
    /// The well-formed invariants the PRD declares.
    Declared(Vec<NamedInvariant>),
}

impl NamedInvariantsView {
    /// Read one PRD's declaration. Malformed entries are never honored
    /// here; the Gate P guard refuses to reserve against them.
    pub(crate) fn of_prd(content: &str) -> Self {
        match prd_lint::named_invariants(content) {
            None => Self::Absent,
            Some(invariants) => Self::Declared(invariants),
        }
    }

    /// The machine form: one object carrying the state and the parsed
    /// entries, so a consumer never has to re-parse the PRD.
    pub(crate) fn to_json(&self) -> serde_json::Value {
        let (status, entries) = match self {
            Self::Unavailable(_) => ("unavailable", &[][..]),
            Self::Absent => ("absent", &[][..]),
            Self::Declared(invariants) => ("declared", invariants.as_slice()),
        };
        json!({
            "status": status,
            "entries": entries
                .iter()
                .map(|invariant| json!({
                    "id": invariant.id,
                    "claim": invariant.claim,
                    "from": invariant.from,
                    "line": invariant.line,
                }))
                .collect::<Vec<_>>(),
        })
    }
}

/// The named-invariant review block every ratification surface renders:
/// the claims the operator's verdict covers, each with the requirement it
/// was distilled from. Pure rendering — no IO, no truncation.
pub(crate) fn render_named_invariants(view: &NamedInvariantsView) -> String {
    use std::fmt::Write as _;
    let mut out = String::from("named invariants:\n");
    match view {
        NamedInvariantsView::Unavailable(why) => {
            let _ = writeln!(out, "  (unavailable: {why})");
        }
        NamedInvariantsView::Absent => {
            let _ = writeln!(
                out,
                "  (skipped: the requirements document declares no `{}` section)",
                prd_lint::NAMED_INVARIANTS_MARKER
            );
        }
        NamedInvariantsView::Declared(invariants) if invariants.is_empty() => {
            let _ = writeln!(out, "  (none well-formed)");
        }
        NamedInvariantsView::Declared(invariants) => {
            for invariant in invariants {
                let _ = writeln!(out, "  {}: {}", invariant.id, invariant.claim);
                let _ = writeln!(out, "    from: {}", invariant.from);
            }
        }
    }
    out.trim_end().to_owned()
}

/// The Gate P fail-closed guard (MAMBO-3-62): a malformed `Named
/// invariants:` section blocks the reservation, naming every bad line.
/// A PRD without the section passes — adoption is opt-in.
fn refuse_malformed_invariants(content: &str) -> Result<(), CommandFailure> {
    let violations = prd_lint::check_named_invariants(content);
    if violations.is_empty() {
        return Ok(());
    }
    let findings: Vec<String> = violations
        .iter()
        .map(|violation| {
            format!(
                "{} (line {}): {} Remedy: {}",
                violation.rule, violation.line, violation.message, violation.remedy
            )
        })
        .collect();
    Err(CommandFailure::new(format!(
        "the requirements document's named invariants are malformed; nothing was \
         reserved:\n{}",
        findings.join("\n")
    )))
}

/// Reads the PRD at `digest` as UTF-8 text for the Gate P review surface.
async fn read_prd_text(artifacts: &ArtifactStore, digest: &str) -> Result<String, CommandFailure> {
    let blob = artifacts
        .get(digest)
        .await
        .map_err(|error| CommandFailure::new(format!("prd read failed: {error}")))?
        .ok_or_else(|| CommandFailure::new(format!("prd artifact {digest} is missing")))?;
    String::from_utf8(blob.content)
        .map_err(|_| CommandFailure::new(format!("prd artifact {digest} is not valid UTF-8")))
}

fn approve_prd_command(
    request_id: &str,
    approver: &str,
    reject: bool,
    note_file: Option<&str>,
    asserted_digest: Option<&str>,
) -> ExitCode {
    let database_url = match database_url() {
        Ok(url) => url,
        Err(_) => {
            eprintln!("prd ratification failed: {DATABASE_URL_ENV} is not set");
            return ExitCode::FAILURE;
        }
    };
    // Fail closed before any store is touched: no policy, no command.
    let policy = match identity_check::load_repository_policy() {
        Ok(policy) => policy,
        Err(error) => {
            eprintln!("prd ratification failed: {error}");
            return ExitCode::FAILURE;
        }
    };
    let runtime = match tokio::runtime::Runtime::new() {
        Ok(runtime) => runtime,
        Err(error) => {
            eprintln!("prd ratification failed: {error}");
            return ExitCode::FAILURE;
        }
    };
    let result = runtime.block_on(async {
        let pool = sqlx::PgPool::connect(&database_url)
            .await
            .map_err(|error| CommandFailure::new(format!("database connection failed: {error}")))?;
        let result = if reject {
            let note_file = note_file.expect("clap enforces --note-file with --reject");
            let note = fs::read_to_string(note_file)
                .map_err(|error| CommandFailure::new(format!("cannot read note file: {error}")))?;
            reject_prd_note_inner(&pool, &policy, request_id, approver, &note).await
        } else {
            approve_prd_inner(&pool, &policy, request_id, approver, asserted_digest).await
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
                "prd ratification failed for {request_id}: {}",
                failure.message
            );
            failure.code
        }
    }
}

/// One program-chain evidence record: seq plus the parsed program envelope.
/// Gate P only reasons over `program-evidence.v0` records; any other version
/// on the chain fails the whole read closed.
#[derive(Debug)]
struct ProgramRecord {
    seq: i64,
    envelope: ProgramEvidenceEnvelope,
}

fn parse_program_records(records: &[EvidenceRecord]) -> Result<Vec<ProgramRecord>, String> {
    records
        .iter()
        .map(|record| {
            let probe: EvidenceSchemaVersionProbe = serde_json::from_slice(&record.envelope)
                .map_err(|error| format!("evidence seq {}: invalid JSON: {error}", record.seq))?;
            if probe.schema_version != PROGRAM_EVIDENCE_SCHEMA_VERSION {
                return Err(format!(
                    "evidence seq {} declares schema_version {:?}; the request is not a \
                     program chain",
                    record.seq, probe.schema_version
                ));
            }
            let envelope: ProgramEvidenceEnvelope = serde_json::from_slice(&record.envelope)
                .map_err(|error| {
                    format!("evidence seq {}: invalid envelope: {error}", record.seq)
                })?;
            Ok(ProgramRecord {
                seq: record.seq,
                envelope,
            })
        })
        .collect()
}

/// Gate P eligibility: the latest record must be the pending PRD terminal
/// and no record on the chain may already carry a consumption narration
/// (a consumed grant means the PRD was already ratified).
fn prd_ratification_eligibility(history: &[ProgramRecord]) -> Result<(), String> {
    let latest = history
        .last()
        .ok_or_else(|| "request has no evidence records".to_owned())?;
    if latest.envelope.outcome.status != OutcomeStatus::Pending {
        return Err(format!(
            "latest evidence outcome is {}, expected pending",
            latest.envelope.outcome.status.as_str()
        ));
    }
    if let Some(consumed) = history.iter().find(|record| {
        record
            .envelope
            .consumptions
            .as_ref()
            .is_some_and(|consumptions| !consumptions.is_empty())
    }) {
        return Err(format!(
            "the PRD was already ratified and consumed (evidence seq {})",
            consumed.seq
        ));
    }
    Ok(())
}

/// E2-17 analog for the program chain: the digest Gate P binds comes from
/// the last PRD-producing (`pm` or `revise`) stage across the chain's own
/// history, scanning records and stages backward. That stage must carry
/// exactly one canonical artifact digest; anything else fails closed.
fn prd_digest(history: &[ProgramRecord]) -> Result<String, String> {
    for record in history.iter().rev() {
        for stage in record.envelope.stages.iter().rev() {
            if !matches!(stage.name, ProgramStageName::Pm | ProgramStageName::Revise) {
                continue;
            }
            let artifacts = stage.artifacts.as_deref().unwrap_or(&[]);
            return match artifacts {
                [digest] => Ok(digest.clone()),
                [] => Err(format!(
                    "PRD-producing stage {} at seq {} records no artifact digest",
                    stage.name.as_str(),
                    record.seq
                )),
                many => Err(format!(
                    "PRD-producing stage {} at seq {} records {} artifact digests; ambiguous",
                    stage.name.as_str(),
                    record.seq,
                    many.len()
                )),
            };
        }
    }
    Err("no PRD-producing stage (pm or revise) exists in the request history".to_owned())
}

/// The Gate P grant evidence record: a stage-less program envelope carrying
/// the digest-bound `approvals[]` entry and the accepted-on-human-verdict
/// outcome, derived from the latest record of the same chain.
fn prd_outcome_envelope(
    latest: &ProgramEvidenceEnvelope,
    outcome: EvidenceOutcome,
    approvals: Option<Vec<EvidenceApprovalV1>>,
) -> ProgramEvidenceEnvelope {
    ProgramEvidenceEnvelope {
        schema_version: PROGRAM_EVIDENCE_SCHEMA_VERSION.to_owned(),
        request_id: latest.request_id,
        provenance: latest.provenance.clone(),
        stages: Vec::new(),
        compensations: None,
        checks: None,
        policy: latest.policy.clone(),
        economics: latest.economics.clone(),
        approvals,
        consumptions: None,
        decisions: None,
        release: None,
        outcome,
    }
}

/// Grant flow, mirroring `approve plan`'s reserve-then-append shape and
/// then welding the SALSA-3-34 consume step on: locate and display the PRD
/// digest, reserve the state-machine row, append the grant evidence record,
/// and consume the approval through the blessed `consume_verified` path so
/// the ratified PRD re-enters the pipeline in one accountable command. A
/// crash between writes is detection territory (`mambo check consistency`),
/// exactly as for plans.
async fn approve_prd_inner(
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
    let history = parse_program_records(&records).map_err(CommandFailure::new)?;
    prd_ratification_eligibility(&history).map_err(CommandFailure::new)?;
    policy
        .require(approver, Action::Approve)
        .map_err(|error| CommandFailure::new(error.to_string()))?;
    let digest = prd_digest(&history).map_err(CommandFailure::new)?;
    assert_located_digest(&digest, asserted_digest).map_err(CommandFailure::new)?;

    // Everything the decomposition dispatch needs is recovered BEFORE the
    // first write: a missing envelope or missing target refs fails the
    // whole command closed with nothing reserved.
    let artifacts = ArtifactStore::new(pool.clone());
    // MAMBO-3-62: the named invariants are checked and rendered before
    // anything is reserved — a malformed section blocks Gate P, and a
    // well-formed one is displayed so the ratification visibly covers the
    // claims the layers below will re-check by name.
    let prd_text = read_prd_text(&artifacts, &digest).await?;
    refuse_malformed_invariants(&prd_text)?;
    let invariants_summary = render_named_invariants(&NamedInvariantsView::of_prd(&prd_text));
    let latest_envelope = &history
        .last()
        .expect("eligibility requires a non-empty history")
        .envelope;
    let program = recover_program_envelope(&history, &artifacts).await?;
    let target_refs = chain_target_refs(latest_envelope)?;
    let prior_model_spend_usd = chain_model_spend_usd(&history);

    let store = approvals::Approvals::new(pool.clone());
    let approval_id = store
        .reserve(
            policy,
            Action::Approve,
            request_id,
            PRD_APPROVAL_GATE,
            &digest,
            approver,
        )
        .await
        .map_err(|error| CommandFailure::new(error.to_string()))?;

    let latest = &history
        .last()
        .expect("eligibility requires a non-empty history")
        .envelope;
    let grant = prd_outcome_envelope(
        latest,
        EvidenceOutcome {
            status: OutcomeStatus::Accepted,
            acceptance_basis: Some(vec![AcceptanceBasis::HumanVerdict]),
            measures: None,
            escalation: None,
        },
        Some(vec![EvidenceApprovalV1 {
            gate: PRD_APPROVAL_GATE.to_owned(),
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

    let consumer_key = format!("program:{request_id}:prd-ratification");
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
    // The approval is fully recorded; now turn ratified intent into work.
    // A dispatch failure here is detection territory exactly like a crash
    // between writes: the command reports it, and a re-run of the dispatch
    // repeats idempotently on the `{id}--decomposition-1` run key.
    let disposition = dispatch_decomposition(
        pool,
        request_id,
        &program,
        &target_refs,
        &digest,
        prior_model_spend_usd,
    )
    .await?;
    Ok(format!(
        "prd digest: {digest}\n{invariants_summary}\napproval id: {approval_id}\n\
         ratified prd for {request_id}; grant evidence seq {seq}; consumption narration \
         seq {}; decomposition run {request_id}{DECOMPOSITION_RUN_SUFFIX} {}",
        consumed.narration.seq,
        disposition.describe()
    ))
}

/// Governed-surface entry point for accepting Gate P with the same machinery
/// as `mambo approve prd`.
pub async fn accept_prd_ratification(
    pool: &sqlx::PgPool,
    policy: &IdentityPolicy,
    request_id: &str,
    approver: &str,
    asserted_digest: Option<&str>,
) -> Result<String, String> {
    approve_prd_inner(pool, policy, request_id, approver, asserted_digest)
        .await
        .map_err(|failure| failure.message)
}

/// Governed-surface entry point for rejecting Gate P with an accountable note.
pub async fn retry_program_rework(pool: &sqlx::PgPool, request_id: &str) -> Result<String, String> {
    dag::retry_decomposition_rework(pool, request_id)
        .await
        .map_err(|failure| failure.message)
}

pub async fn reject_prd_ratification(
    pool: &sqlx::PgPool,
    policy: &IdentityPolicy,
    request_id: &str,
    approver: &str,
    note: &str,
) -> Result<String, String> {
    reject_prd_note_inner(pool, policy, request_id, approver, note)
        .await
        .map_err(|failure| failure.message)
}

/// Governed-surface entry point for accepting Gate D with the same machinery
/// as `mambo approve dag`.
pub async fn accept_dag_ratification(
    pool: &sqlx::PgPool,
    policy: &IdentityPolicy,
    request_id: &str,
    approver: &str,
    asserted_digest: Option<&str>,
) -> Result<String, String> {
    dag::accept_dag_ratification(pool, policy, request_id, approver, asserted_digest)
        .await
        .map_err(|failure| failure.message)
}

/// Governed-surface entry point for rejecting Gate D with an accountable note.
pub async fn reject_dag_ratification(
    pool: &sqlx::PgPool,
    policy: &IdentityPolicy,
    request_id: &str,
    approver: &str,
    note: &str,
) -> Result<String, String> {
    dag::reject_dag_ratification(pool, policy, request_id, approver, note)
        .await
        .map_err(|failure| failure.message)
}

/// Rejection flow (ADR-0012: one bounded rework). The accountable note is
/// content-addressed first; the rejection evidence record names it. A first
/// rejection dispatches the single rework run (`{id}--prd-retry-1`) with
/// the note as the PM stage's rejection input; any further rejection
/// escalates the chain to the operator instead of looping.
async fn reject_prd_note_inner(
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
    let history = parse_program_records(&records).map_err(CommandFailure::new)?;
    prd_ratification_eligibility(&history).map_err(CommandFailure::new)?;
    policy
        .require(approver, Action::Approve)
        .map_err(|error| CommandFailure::new(error.to_string()))?;

    let artifacts = ArtifactStore::new(pool.clone());
    let note_digest = artifacts
        .put(note.as_bytes(), "text/markdown", Provenance::Factory)
        .await
        .map_err(|error| CommandFailure::new(format!("note artifact put failed: {error}")))?;

    // Bounded rework: rejections already on the chain count against the
    // single retry the design grants, before this one is appended.
    let prior_rejections = history
        .iter()
        .filter(|record| record.envelope.outcome.status == OutcomeStatus::Rejected)
        .count();
    let latest = &history
        .last()
        .expect("eligibility requires a non-empty history")
        .envelope;

    if prior_rejections >= 1 {
        // Retry already spent: escalate to the operator, do not loop.
        let escalated = prd_outcome_envelope(
            latest,
            EvidenceOutcome {
                status: OutcomeStatus::Escalated,
                acceptance_basis: None,
                measures: None,
                escalation: Some(EscalationRecord {
                    gate: PRD_RATIFICATION_ESCALATION_GATE.to_owned(),
                    iterations: u32::try_from(prior_rejections + 1).unwrap_or(u32::MAX),
                    defects: vec![format!(
                        "prd rejected again by {approver} after the bounded rework run; \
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
             rejected prd for {request_id}; rework exhausted — escalated to the operator \
             (gate {PRD_RATIFICATION_ESCALATION_GATE}, evidence seq {seq})"
        ));
    }

    // Recover the verbatim program envelope from the chain's first
    // intake-classify stage artifact (its durable submission copy).
    let program = recover_program_envelope(&history, &artifacts).await?;
    let target_refs = chain_target_refs(latest)?;

    let rejected = prd_outcome_envelope(
        latest,
        EvidenceOutcome {
            status: OutcomeStatus::Rejected,
            acceptance_basis: None,
            measures: Some(vec![format!(
                "prd rejected by {approver}; note {note_digest}; one rework run dispatched"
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

    let disposition = dispatch_prd_retry(pool, request_id, &program, &target_refs, note).await?;
    Ok(format!(
        "rejection note: {note_digest}\n\
         rejected prd for {request_id}; rejection evidence seq {seq}; rework run \
         {request_id}{PRD_RETRY_SUFFIX} {}",
        disposition.describe()
    ))
}

/// Recovers the verbatim program envelope from the chain's first
/// intake-classify stage artifact (its durable submission copy); both Gate
/// P dispatches (rework and decomposition) start from it.
async fn recover_program_envelope(
    history: &[ProgramRecord],
    artifacts: &ArtifactStore,
) -> Result<ProgramRequestEnvelope, CommandFailure> {
    let program_ref = history
        .iter()
        .flat_map(|record| record.envelope.stages.iter())
        .find(|stage| stage.name == ProgramStageName::IntakeClassify)
        .and_then(|stage| stage.artifacts.as_ref())
        .and_then(|artifacts| artifacts.first())
        .cloned()
        .ok_or_else(|| {
            CommandFailure::new(
                "no intake-classify stage artifact on the chain; the program envelope \
                 cannot be recovered for the dispatch"
                    .to_owned(),
            )
        })?;
    let program_bytes = artifacts
        .get(&program_ref)
        .await
        .map_err(|error| CommandFailure::new(format!("program envelope read failed: {error}")))?
        .ok_or_else(|| {
            CommandFailure::new(format!(
                "program envelope artifact {program_ref} is missing"
            ))
        })?;
    serde_json::from_slice(&program_bytes.content).map_err(|error| {
        CommandFailure::new(format!("stored program envelope is invalid: {error}"))
    })
}

/// The chain's pinned target refs, from the latest record's provenance.
fn chain_target_refs(latest: &ProgramEvidenceEnvelope) -> Result<Vec<String>, CommandFailure> {
    latest
        .provenance
        .target_refs
        .clone()
        .filter(|refs| !refs.is_empty())
        .ok_or_else(|| {
            CommandFailure::new(
                "the chain's provenance records no target refs; the dispatch cannot pin \
                 the checkout"
                    .to_owned(),
            )
        })
}

/// Model spend already accrued on the chain: the sum of every recorded
/// stage invocation's metered cost. Grant and narration records carry no
/// stages, so nothing is double counted.
fn chain_model_spend_usd(history: &[ProgramRecord]) -> f64 {
    history
        .iter()
        .flat_map(|record| record.envelope.stages.iter())
        .flat_map(|stage| stage.model_invocations.as_deref().unwrap_or_default())
        .filter_map(|invocation| invocation.cost_usd)
        .sum()
}

/// The dispatch context intake also defaults: the pinned checkout ref
/// (`MAMBO_CHECKOUT_REF`, default `mambo`) and the per-stage context
/// budget (`MAMBO_CONTEXT_BUDGET_BYTES`, default 524 288 bytes).
fn dispatch_context() -> Result<(String, usize), CommandFailure> {
    let checkout_ref = std::env::var("MAMBO_CHECKOUT_REF").unwrap_or_else(|_| "mambo".to_owned());
    let context_budget_bytes = match std::env::var("MAMBO_CONTEXT_BUDGET_BYTES") {
        Ok(value) => value.parse::<usize>().map_err(|_| {
            CommandFailure::new("MAMBO_CONTEXT_BUDGET_BYTES must be a positive integer".to_owned())
        })?,
        Err(_) => 524_288,
    };
    Ok((checkout_ref, context_budget_bytes))
}

/// The decomposition run payload — exactly the JSON the engine
/// deserializes as `DurableDecompositionRequest` (the shape the Restate
/// ingress used to carry). `rejection_note` is present only on the
/// bounded decomposition rework (Gate D).
#[allow(clippy::too_many_arguments)]
pub(crate) fn decomposition_run_payload(
    program: &ProgramRequestEnvelope,
    target_refs: &[String],
    checkout_ref: &str,
    context_budget_bytes: usize,
    prd_ref: &str,
    prior_model_spend_usd: f64,
    rejection_note: Option<&str>,
) -> serde_json::Value {
    let mut request = json!({
        "request": program,
        "target_refs": target_refs,
        "checkout_ref": checkout_ref,
        "context_budget_bytes": context_budget_bytes,
        "prd_ref": prd_ref,
        "prior_model_spend_usd": prior_model_spend_usd,
        "mode": "standard",
    });
    if let Some(note) = rejection_note {
        request["rejection_note"] = json!(note);
    }
    json!({ "request": request })
}

/// The program (PRD) run payload — exactly the JSON the engine
/// deserializes as `DurableProgramRequest`, mirroring intake's admission
/// dispatch body plus the rejection note the PM stage consumes as
/// `rejection-note.v1`.
pub(crate) fn program_run_payload(
    program: &ProgramRequestEnvelope,
    target_refs: &[String],
    checkout_ref: &str,
    context_budget_bytes: usize,
    rejection_note: &str,
) -> serde_json::Value {
    json!({
        "request": {
            "request": program,
            "target_refs": target_refs,
            "checkout_ref": checkout_ref,
            "context_budget_bytes": context_budget_bytes,
            "rejection_note": rejection_note,
        }
    })
}

/// Enqueues the decomposition run for the run-state engine under the
/// `{id}--decomposition-1` key, so a repeat of this command after a crash
/// is idempotent (the admission write's uniqueness).
async fn dispatch_decomposition(
    pool: &sqlx::PgPool,
    request_id: &str,
    program: &ProgramRequestEnvelope,
    target_refs: &[String],
    prd_ref: &str,
    prior_model_spend_usd: f64,
) -> Result<run_submit::SubmitDisposition, CommandFailure> {
    let (checkout_ref, context_budget_bytes) = dispatch_context()?;
    let payload = decomposition_run_payload(
        program,
        target_refs,
        &checkout_ref,
        context_budget_bytes,
        prd_ref,
        prior_model_spend_usd,
        None,
    );
    run_submit::submit_run(
        &run_submit::store_for(pool),
        &format!("{request_id}{DECOMPOSITION_RUN_SUFFIX}"),
        run_state::WorkflowKind::ProgramDecomposition,
        &payload,
    )
    .await
}

/// Enqueues the single bounded rework run for the run-state engine under
/// the `{id}--prd-retry-1` key, so a repeat of this command after a crash
/// is idempotent (the admission write's uniqueness).
async fn dispatch_prd_retry(
    pool: &sqlx::PgPool,
    request_id: &str,
    program: &ProgramRequestEnvelope,
    target_refs: &[String],
    note: &str,
) -> Result<run_submit::SubmitDisposition, CommandFailure> {
    let (checkout_ref, context_budget_bytes) = dispatch_context()?;
    let payload = program_run_payload(
        program,
        target_refs,
        &checkout_ref,
        context_budget_bytes,
        note,
    );
    run_submit::submit_run(
        &run_submit::store_for(pool),
        &format!("{request_id}{PRD_RETRY_SUFFIX}"),
        run_state::WorkflowKind::Program,
        &payload,
    )
    .await
}

fn approve_revoke_command(approval_id: &str, by: &str) -> ExitCode {
    let database_url = match database_url() {
        Ok(url) => url,
        Err(_) => {
            eprintln!("approval revocation failed: {DATABASE_URL_ENV} is not set");
            return ExitCode::FAILURE;
        }
    };
    // Fail closed before any store is touched: no policy, no command.
    let policy = match identity_check::load_repository_policy() {
        Ok(policy) => policy,
        Err(error) => {
            eprintln!("approval revocation failed: {error}");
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
        let result = approve_revoke_inner(&pool, &policy, approval_id, by).await;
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
    policy: &IdentityPolicy,
    approval_id: &str,
    by: &str,
) -> Result<(String, i64), CommandFailure> {
    // N2: the revoke grant is checked inside the store before its CAS
    // update; a denied revocation changes no row and appends no evidence.
    let store = approvals::Approvals::new(pool.clone());
    store
        .revoke(policy, approval_id, by)
        .await
        .map_err(|error| {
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
             (mambo check consistency will report the gap): {error}"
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

// ---------------------------------------------------------------------------
// mambo escalation — human disposition of escalated plans (SALSA-2-14)
// ---------------------------------------------------------------------------

/// The immutable CAS metadata a disposition document must carry.
const DISPOSITION_MEDIA_TYPE: &str = "text/markdown";

/// The stable label for a CAS provenance in operator-facing messages.
fn provenance_label(provenance: Provenance) -> &'static str {
    match provenance {
        Provenance::Factory => "factory",
        Provenance::ImportedPostHoc => "imported-post-hoc",
        Provenance::OperatorAuthored => "operator-authored",
    }
}

/// One unresolved escalation: a request whose latest evidence record is
/// escalated. Serde field order is the stable JSON key order.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
struct PendingEscalation {
    request_id: String,
    gate: String,
    iterations: u32,
    defects: Vec<String>,
    evidence_seq: i64,
}

/// The stable top-level shape of `mambo escalation list --json`.
#[derive(Serialize)]
struct PendingEscalationsOutput<'a> {
    pending_escalations: &'a [PendingEscalation],
}

/// Whether a document is valid UTF-8 with at least one non-whitespace
/// character. Decoding is validation only: the caller stores the exact
/// original bytes. The content is never included in any error.
fn is_nonempty_document(bytes: &[u8]) -> Result<bool, CommandFailure> {
    let text = std::str::from_utf8(bytes)
        .map_err(|_| CommandFailure::new("disposition document is not valid UTF-8"))?;
    Ok(!text.trim().is_empty())
}

/// Reads and validates the disposition document, returning its exact bytes.
fn disposition_document(path: &str) -> Result<Vec<u8>, CommandFailure> {
    let bytes = fs::read(path).map_err(|error| {
        CommandFailure::new(format!(
            "disposition file {path} could not be read: {error}"
        ))
    })?;
    if !is_nonempty_document(&bytes)? {
        return Err(CommandFailure::new(format!(
            "disposition file {path} is empty after trimming Unicode whitespace"
        )));
    }
    Ok(bytes)
}

/// Scans the whole evidence chain read-only — `head()` then `get_by_seq()`
/// for every sequence, because the store deliberately has no bulk global
/// API — and derives the requests whose latest record is an unresolved
/// escalation. A missing sequence still fails the command, but a record
/// this reader cannot decode (e.g. a newer schema generation) never aborts
/// the whole listing: the affected request is skipped with an explicit
/// note, and every other escalation is still reported. Returns the pending
/// escalations plus those skip notes; nothing is silently omitted.
async fn pending_escalations(
    evidence: &EvidenceStore,
) -> Result<(Vec<PendingEscalation>, Vec<String>), CommandFailure> {
    let head = evidence
        .head()
        .await
        .map_err(|error| CommandFailure::new(error.to_string()))?;
    let mut latest_by_request: std::collections::BTreeMap<
        String,
        (i64, Result<LatestEnvelope, String>),
    > = std::collections::BTreeMap::new();
    for seq in 1..=head.last_seq {
        let record = evidence
            .get_by_seq(seq)
            .await
            .map_err(|error| CommandFailure::new(error.to_string()))?
            .ok_or_else(|| {
                CommandFailure::new(format!("evidence seq {seq} is missing from the chain"))
            })?;
        let envelope = match evidence::validate_declared(&record.envelope) {
            Ok(_) => LatestEnvelope::parse(&record.envelope),
            Err(error) => Err(error.to_string()),
        };
        latest_by_request.insert(record.request_id, (seq, envelope));
    }
    let mut pending = Vec::new();
    let mut notes = Vec::new();
    for (request_id, (seq, envelope)) in latest_by_request {
        let envelope = match envelope {
            Ok(envelope) => envelope,
            Err(error) => {
                notes.push(format!(
                    "request {request_id}: latest evidence record (seq {seq}) is unreadable: \
                     {error}; skipped"
                ));
                continue;
            }
        };
        if envelope.outcome_status() != OutcomeStatus::Escalated {
            continue;
        }
        let Some((gate, iterations, defects)) = envelope.escalation_diagnosis() else {
            return Err(CommandFailure::new(format!(
                "evidence seq {seq} is escalated but carries no escalation diagnosis"
            )));
        };
        pending.push(PendingEscalation {
            request_id,
            gate: gate.to_owned(),
            iterations,
            defects: defects.to_vec(),
            evidence_seq: seq,
        });
    }
    pending.sort_by(|a, b| {
        a.evidence_seq
            .cmp(&b.evidence_seq)
            .then_with(|| a.request_id.cmp(&b.request_id))
    });
    Ok((pending, notes))
}

fn escalation_list_command(json_output: bool) -> ExitCode {
    let database_url = match database_url() {
        Ok(url) => url,
        Err(_) => {
            eprintln!("escalation list failed: {DATABASE_URL_ENV} is not set");
            return ExitCode::FAILURE;
        }
    };
    let runtime = match tokio::runtime::Runtime::new() {
        Ok(runtime) => runtime,
        Err(error) => {
            eprintln!("escalation list failed: {error}");
            return ExitCode::FAILURE;
        }
    };
    let result = runtime.block_on(async {
        let pool = sqlx::PgPool::connect(&database_url)
            .await
            .map_err(|error| CommandFailure::new(format!("database connection failed: {error}")))?;
        let result = pending_escalations(&EvidenceStore::new(pool.clone())).await;
        pool.close().await;
        result
    });
    match result {
        Ok((pending, notes)) => {
            // Skip notes go to stderr only; the stdout JSON shape is frozen.
            for note in &notes {
                eprintln!("escalation list: {note}");
            }
            if json_output {
                println!(
                    "{}",
                    serde_json::to_string(&PendingEscalationsOutput {
                        pending_escalations: &pending,
                    })
                    .expect("pending escalations serialize")
                );
            } else {
                for entry in &pending {
                    println!(
                        "request_id={} gate={} iterations={} evidence_seq={} defects={}",
                        entry.request_id,
                        entry.gate,
                        entry.iterations,
                        entry.evidence_seq,
                        serde_json::to_string(&entry.defects).expect("defects serialize")
                    );
                }
            }
            ExitCode::SUCCESS
        }
        Err(failure) => {
            eprintln!("escalation list failed: {}", failure.message);
            failure.code
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn escalation_resolve_command(
    request_id: &str,
    decision: EscalationDecision,
    approver: &str,
    disposition_file: &str,
    summary: &str,
    grant_review_loops: Option<u32>,
    grant_review_budget: bool,
    answer_clarifications: bool,
) -> ExitCode {
    let fail = |failure: CommandFailure| {
        eprintln!(
            "escalation resolution failed for {request_id}: {}",
            failure.message
        );
        failure.code
    };
    // Validate the principal and the document before touching the database.
    if !approvals::is_principal(approver) {
        return fail(CommandFailure::new(format!(
            "approver must be a canonical principal (v1 form): {approver}"
        )));
    }
    let disposition_bytes = match disposition_document(disposition_file) {
        Ok(bytes) => bytes,
        Err(failure) => return fail(failure),
    };
    // MAMBO-8-03: the stated reason is validated here too, so a malformed
    // one costs nothing — no CAS write, no database connection.
    if let Err(reason) = contracts::validate_disposition_summary(summary) {
        return fail(CommandFailure::new(reason));
    }
    // Fail closed before any store is touched: no policy, no command.
    let policy = match identity_check::load_repository_policy() {
        Ok(policy) => policy,
        Err(error) => return fail(CommandFailure::new(error)),
    };
    let database_url = match database_url() {
        Ok(url) => url,
        Err(_) => {
            return fail(CommandFailure::new(format!(
                "{DATABASE_URL_ENV} is not set"
            )));
        }
    };
    let runtime = match tokio::runtime::Runtime::new() {
        Ok(runtime) => runtime,
        Err(error) => return fail(CommandFailure::new(error.to_string())),
    };
    let result = runtime.block_on(async {
        let pool = sqlx::PgPool::connect(&database_url)
            .await
            .map_err(|error| CommandFailure::new(format!("database connection failed: {error}")))?;
        let result = resolve_escalation_inner(
            &pool,
            &policy,
            request_id,
            decision,
            approver,
            &disposition_bytes,
            summary,
            grant_review_loops,
            grant_review_budget,
            answer_clarifications,
        )
        .await;
        pool.close().await;
        result
    });
    match result {
        Ok((digest, seq, resume)) => {
            println!(
                "resolved escalation for {request_id}; decision={} disposition digest {digest}; \
                 evidence seq {seq}",
                decision.as_str()
            );
            // MAMBO-8-03: the reason as it was recorded, echoed back so
            // the operator sees the line the evidence now carries.
            println!("recorded reason: {}", summary.trim());
            match resume {
                Some(ResumeKind::Test) => {
                    println!(
                        "submitted test-stage resume for {request_id}; watch with \
                         `mambo runs show {request_id}`"
                    );
                }
                Some(ResumeKind::Fix {
                    granted_review_loops,
                }) => {
                    println!(
                        "submitted fix-stage resume for {request_id} with \
                         {granted_review_loops} additional review loop(s); watch with \
                         `mambo runs show {request_id}`"
                    );
                }
                Some(ResumeKind::Rearm {
                    granted_review_loops,
                }) => {
                    println!(
                        "re-submitted the recorded review-loop grant of \
                         {granted_review_loops} loop(s) for {request_id}; the grant was \
                         never exercised — the prior resume died before its first model \
                         invocation; watch with `mambo runs show {request_id}`"
                    );
                }
                Some(ResumeKind::ReviewBudget) => {
                    println!(
                        "submitted review-budget resume for {request_id}; the review stage \
                         re-runs over the same pinned artifacts with its turn and wall-time \
                         caps extended by {}; watch with `mambo runs show {request_id}`",
                        orchestration::execution::resume::REVIEW_BUDGET_EXTENSION_LABEL
                    );
                }
                Some(ResumeKind::PlanRevise) => {
                    println!(
                        "submitted answer-in-place planning resume for {request_id}; the run \
                         re-enters at the revise stage against a fresh checkout pin; watch \
                         with `mambo runs show {request_id}`"
                    );
                }
                Some(ResumeKind::DecompositionRework) => {
                    println!(
                        "dispatched the one bounded decomposition rework run {}; the \
                         disposition is threaded as the rejection note; watch with \
                         `mambo runs show {request_id}`",
                        dag::decomposition_rework_run_key(request_id)
                    );
                }
                Some(ResumeKind::DecompositionReworkExhausted) => {
                    println!(
                        "the one bounded decomposition rework run {} was already spent; \
                         the resolution is recorded and nothing dispatches — resubmit the \
                         program with a revised epic",
                        dag::decomposition_rework_run_key(request_id)
                    );
                }
                None => {}
            }
            ExitCode::SUCCESS
        }
        Err(failure) => fail(failure),
    }
}

/// Which resume flavor an accept submitted: the SALSA-3-39 test-stage
/// resume, the gap #73 fix-stage resume under a review-loop grant, the
/// gap #79 re-arm of a recorded never-exercised grant, the gap #88
/// review-stage resume under a review-budget grant, or the gap #74
/// answer-in-place planning resume at the revise stage.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResumeKind {
    /// The SALSA-3-39 test-stage resume of a plain accept.
    Test,
    /// The gap #73 fix-stage resume under a fresh review-loop grant.
    Fix {
        /// The number of review loops the operator granted.
        granted_review_loops: u32,
    },
    /// The gap #79 re-arm of a recorded never-exercised grant.
    Rearm {
        /// The recorded grant the re-arm re-submits.
        granted_review_loops: u32,
    },
    /// The gap #88 review-budget resume: the SAME take re-runs its review
    /// stage over the same pinned artifacts with that stage's turn and
    /// wall-time caps extended by the fixed grant factor.
    ReviewBudget,
    /// The gap #74 answer-in-place planning resume at the revise stage.
    PlanRevise,
    /// The bounded decomposition rework run a rejected critique-gate
    /// decomposition escalation dispatches, with the disposition threaded
    /// as the rejection note (same run Gate D rejection would dispatch).
    DecompositionRework,
    /// A rejected decomposition escalation whose one bounded rework run
    /// was already spent: the resolution is recorded (the escalation is
    /// closed) but nothing dispatches — the remedy is resubmitting the
    /// program with a revised epic.
    DecompositionReworkExhausted,
}

/// Pure fail-closed validation of the grant flag (gap #73): it pairs only
/// with an accept and must be in 1..=3. Runs before any store is touched.
fn validate_grant_flag(
    decision: EscalationDecision,
    grant_review_loops: Option<u32>,
) -> Result<(), CommandFailure> {
    let Some(granted) = grant_review_loops else {
        return Ok(());
    };
    if decision != EscalationDecision::Accept {
        return Err(CommandFailure::new(
            "--grant-review-loops is valid only with --decision accept",
        ));
    }
    orchestration::execution::resume::validate_granted_review_loops(granted)
        .map_err(CommandFailure::new)
}

/// Pure fail-closed validation of the budget-grant flag (gap #88): it
/// pairs only with an accept and never rides with a review-loop grant —
/// the two grants are independently capped at one each and resume
/// DIFFERENT stages, so arming both at once has no meaning. Runs before
/// any store is touched, so AC3(d) (`--decision reject`) is refused
/// without a CAS write or an evidence append.
fn validate_budget_grant_flag(
    decision: EscalationDecision,
    grant_review_loops: Option<u32>,
    grant_review_budget: bool,
) -> Result<(), CommandFailure> {
    if !grant_review_budget {
        return Ok(());
    }
    if decision != EscalationDecision::Accept {
        return Err(CommandFailure::new(
            "--grant-review-budget is valid only with --decision accept",
        ));
    }
    if grant_review_loops.is_some() {
        return Err(CommandFailure::new(
            "--grant-review-budget and --grant-review-loops are mutually exclusive; a \
             request may receive at most one of each, and they resume different stages",
        ));
    }
    Ok(())
}

/// Pure fail-closed validation of the answer flag (gap #74): it pairs only
/// with an accept and never rides with a review-loop grant (the flavors
/// resume different workflows). Runs before any store is touched.
fn validate_answer_flag(
    decision: EscalationDecision,
    grant_review_loops: Option<u32>,
    grant_review_budget: bool,
    answer_clarifications: bool,
) -> Result<(), CommandFailure> {
    if !answer_clarifications {
        return Ok(());
    }
    if decision != EscalationDecision::Accept {
        return Err(CommandFailure::new(
            "--answer-clarifications is valid only with --decision accept",
        ));
    }
    if grant_review_loops.is_some() {
        return Err(CommandFailure::new(
            "--answer-clarifications and --grant-review-loops are mutually exclusive",
        ));
    }
    if grant_review_budget {
        return Err(CommandFailure::new(
            "--answer-clarifications and --grant-review-budget are mutually exclusive",
        ));
    }
    Ok(())
}

/// True when any declared-v2 record in the chain carries a
/// clarification-answers measure — the request already consumed its
/// one-time answer-in-place resume (gap #74).
fn clarification_answers_consumed(records: &[evidence::EvidenceRecord]) -> bool {
    records
        .iter()
        .filter_map(|record| {
            serde_json::from_slice::<EvidenceEnvelopeV2>(&record.envelope)
                .ok()
                .filter(|envelope| contracts::declares_v2_shape(&envelope.schema_version))
        })
        .any(|envelope| orchestration::plan_resume::carries_clarification_answers(&envelope))
}

/// True when the chain's one-time review-loop grant (gap #73) is spent.
/// Exercised-aware (gap #79): a grant whose latest grant-carrying terminal
/// escalated with a recorded exercise count of ZERO was never used and
/// does not count as consumed — accepting that follow-up escalation
/// re-submits the recorded grant. Fail-closed: a grant-carrying record
/// without the exercised measure (every pre-existing record), a converged
/// or exercised terminal, or a grant with no terminal yet all count as
/// consumed, exactly as today.
fn review_loop_grant_consumed(records: &[evidence::EvidenceRecord]) -> bool {
    let parsed: Vec<EvidenceEnvelopeV2> = records
        .iter()
        .filter_map(|record| {
            serde_json::from_slice::<EvidenceEnvelopeV2>(&record.envelope)
                .ok()
                .filter(|envelope| contracts::declares_v2_shape(&envelope.schema_version))
        })
        .collect();
    orchestration::execution::resume::review_loop_grant_spent(parsed.iter(), None)
}

/// True when the chain's one-time review-budget grant (gap #88) is spent.
/// Consumed by ARMING, not by use: any declared-v2 record carrying the
/// grant measure spends it, so an extended review that dies on budget
/// again is never grantable a second time. The cap is INDEPENDENT of the
/// review-loop grant's — a request may receive at most one of each, and
/// the two refusals fire on their own evidence.
fn review_budget_grant_consumed(records: &[evidence::EvidenceRecord]) -> bool {
    let parsed: Vec<EvidenceEnvelopeV2> = records
        .iter()
        .filter_map(|record| {
            serde_json::from_slice::<EvidenceEnvelopeV2>(&record.envelope)
                .ok()
                .filter(|envelope| contracts::declares_v2_shape(&envelope.schema_version))
        })
        .collect();
    orchestration::execution::resume::review_budget_grant_spent(parsed.iter(), None)
}

/// Resolve flow (SALSA-2-14): observe the latest escalated record, persist
/// the document CAS-first with operator-authored provenance, verify the
/// stored row's immutable metadata exactly, then conditionally append the v2
/// resolution record. The append re-verifies — under the global chain-head
/// lock — that the same escalation is still the request's latest record, so
/// a concurrent resolve or ordinary append makes this command fail closed
/// without a second disposition; the CAS write is at worst detectable
/// garbage. No retry is promised after commit: a replay finds the request
/// no longer escalated and fails with the same stable message — except for
/// an accept of a pre-test execution escalation (SALSA-3-39), where a
/// replay with the byte-identical document re-submits the resume instead,
/// so a crash between the append and the submission is recoverable. The
/// returned option reports which resume flavor, if any, was submitted: a
/// plain accept submits the test-stage resume, while an accept carrying a
/// review-loop grant (gap #73) submits the fix-stage resume.
#[allow(clippy::too_many_arguments)]
pub async fn resolve_escalation_inner(
    pool: &sqlx::PgPool,
    policy: &IdentityPolicy,
    request_id: &str,
    decision: EscalationDecision,
    approver: &str,
    disposition_bytes: &[u8],
    summary: &str,
    grant_review_loops: Option<u32>,
    grant_review_budget: bool,
    answer_clarifications: bool,
) -> Result<(String, i64, Option<ResumeKind>), CommandFailure> {
    // Pure validation first: a malformed grant, answer flag or stated
    // reason touches nothing. MAMBO-8-03 — the summary is checked by the
    // same shared validator the envelope and the MCP tool use, and the
    // trimmed line is what gets recorded.
    let summary = summary.trim();
    contracts::validate_disposition_summary(summary).map_err(CommandFailure::new)?;
    validate_grant_flag(decision, grant_review_loops)?;
    validate_budget_grant_flag(decision, grant_review_loops, grant_review_budget)?;
    validate_answer_flag(
        decision,
        grant_review_loops,
        grant_review_budget,
        answer_clarifications,
    )?;
    // N2: recording a disposition exercises resolve-escalation. The check
    // precedes every read and write — a refused resolution stores no CAS
    // document and appends no evidence.
    policy
        .require(approver, Action::ResolveEscalation)
        .map_err(|error| CommandFailure::new(error.to_string()))?;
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
    let status = latest.outcome_status();
    if status != OutcomeStatus::Escalated {
        // Crash-window recovery (SALSA-3-39): an accepted disposition citing
        // exactly this document that resolves a resumable pre-test execute
        // escalation means a prior run appended the resolution but may have
        // died before enqueuing the resume. Re-enqueue it (the run key is
        // derived from the request id and the disposition digest, so a
        // duplicate enqueue attaches to the existing run) instead of
        // refusing. Every other non-escalated latest record keeps the
        // stable refusal below.
        if decision == EscalationDecision::Accept
            && status == OutcomeStatus::Accepted
            && let Some(resolution) = latest.disposition()
            && resolution.artifact_digest == artifact_store::digest(disposition_bytes)
            && resumable_resolved_escalation(&records, resolution.resolves_evidence_seq)
        {
            // The durable intent wins: a grant recorded on the resolution's
            // measures re-submits the fix-stage resume; a bare resolution
            // re-submits the test-stage resume. A re-run whose flag
            // disagrees with the record fails closed.
            if answer_clarifications {
                return Err(CommandFailure::new(
                    "this escalation was resolved as an execution resume; \
                     --answer-clarifications does not apply — re-run with a matching \
                     invocation to re-submit its resume",
                ));
            }
            let recorded_grant = match &latest {
                LatestEnvelope::V2(envelope) => {
                    orchestration::execution::resume::recorded_review_loop_grant(envelope)
                }
                _ => None,
            };
            if grant_review_loops.is_some() && grant_review_loops != recorded_grant {
                return Err(CommandFailure::new(format!(
                    "this escalation was already resolved with {}; re-run with a matching \
                     invocation to re-submit its resume",
                    match recorded_grant {
                        Some(granted) => format!("--grant-review-loops {granted}"),
                        None => "no review-loop grant".to_owned(),
                    }
                )));
            }
            // Gap #88 parity: a review-budget grant is recorded on the
            // resolution's own measures, so the durable intent — not the
            // re-run's flag — decides the flavor; a disagreeing flag
            // fails closed exactly like the loop grant's.
            let recorded_budget_grant = match &latest {
                LatestEnvelope::V2(envelope) => {
                    orchestration::execution::resume::carries_review_budget_grant(envelope)
                }
                _ => false,
            };
            if grant_review_budget != recorded_budget_grant {
                return Err(CommandFailure::new(format!(
                    "this escalation was already resolved {}; re-run with a matching \
                     invocation to re-submit its resume",
                    if recorded_budget_grant {
                        "with --grant-review-budget"
                    } else {
                        "without --grant-review-budget"
                    }
                )));
            }
            let request_uuid = resume_request_uuid(request_id)?;
            // A re-arm resolution (gap #79) resolves a never-exercised
            // grant terminal: its resume runs under the deterministic
            // re-arm key. Every flavor's key is digest-scoped — in the
            // run-state table one key names one run, and the bare
            // request-id key already names the execution run itself.
            let rearm = rearm_resolved_escalation(&records, resolution.resolves_evidence_seq);
            let workflow_key = if recorded_budget_grant {
                orchestration::execution::resume::review_budget_resume_workflow_key(
                    request_uuid,
                    &resolution.artifact_digest,
                )
            } else if rearm {
                orchestration::execution::resume::rearm_resume_workflow_key(
                    request_uuid,
                    &resolution.artifact_digest,
                )
            } else {
                orchestration::execution::resume::resume_run_key(
                    request_uuid,
                    &resolution.artifact_digest,
                )
            };
            submit_resume(
                pool,
                &workflow_key,
                request_uuid,
                &resolution.artifact_digest,
                latest_record.seq,
                recorded_grant,
                recorded_budget_grant,
            )
            .await?;
            let kind = match (recorded_budget_grant, recorded_grant, rearm) {
                (true, _, _) => ResumeKind::ReviewBudget,
                (false, Some(granted), true) => ResumeKind::Rearm {
                    granted_review_loops: granted,
                },
                (false, Some(granted), false) => ResumeKind::Fix {
                    granted_review_loops: granted,
                },
                (false, None, _) => ResumeKind::Test,
            };
            return resolved_with_rearm(
                pool,
                request_id,
                resolution.artifact_digest.clone(),
                latest_record.seq,
                Some(kind),
            )
            .await;
        }
        // Crash-window recovery for the gap #74 answer-in-place resume: an
        // accepted resolution citing exactly this document, recorded with
        // the clarification-answers measure and resolving a plan-gate
        // clarification escalation, re-enqueues the planning resume (the
        // run key is derived from the request id and the answers digest,
        // so a duplicate enqueue attaches to the existing run).
        // A re-run whose answer flag disagrees with the record fails
        // closed; a plain accepted plan resolution keeps the stable
        // refusal below.
        if decision == EscalationDecision::Accept
            && status == OutcomeStatus::Accepted
            && let Some(resolution) = latest.disposition()
            && resolution.artifact_digest == artifact_store::digest(disposition_bytes)
            && clarification_resolved_escalation(&records, resolution.resolves_evidence_seq)
        {
            let recorded_answers = match &latest {
                LatestEnvelope::V2(envelope) => {
                    orchestration::plan_resume::recorded_clarification_answers(envelope).is_some()
                }
                _ => false,
            };
            if answer_clarifications != recorded_answers {
                return Err(CommandFailure::new(format!(
                    "this escalation was already resolved {}; re-run with a matching \
                     invocation to re-submit its resume",
                    if recorded_answers {
                        "with --answer-clarifications"
                    } else {
                        "without --answer-clarifications"
                    }
                )));
            }
            if recorded_answers {
                let request_uuid = resume_request_uuid(request_id)?;
                submit_plan_resume(
                    pool,
                    request_uuid,
                    &resolution.artifact_digest,
                    latest_record.seq,
                )
                .await?;
                return resolved_with_rearm(
                    pool,
                    request_id,
                    resolution.artifact_digest.clone(),
                    latest_record.seq,
                    Some(ResumeKind::PlanRevise),
                )
                .await;
            }
        }
        // Crash-window recovery for the decomposition rework: a rejected
        // resolution citing exactly this document that resolves a
        // critique-gate decomposition escalation means a prior run appended
        // the resolution but may have died before enqueuing the bounded
        // rework run. Re-enqueue it (the run key is deterministic, so a
        // duplicate enqueue attaches to the existing run) instead of
        // refusing.
        if decision == EscalationDecision::Reject
            && status == OutcomeStatus::Rejected
            && let Some(resolution) = latest.disposition()
            && resolution.artifact_digest == artifact_store::digest(disposition_bytes)
            && decomposition_resolved_escalation(&records, resolution.resolves_evidence_seq)
        {
            // A rework-exhausted resolution recorded no dispatch intent:
            // the re-run must not dispatch either (the spent run key would
            // only be attached to, never executed).
            let exhausted = match &latest {
                LatestEnvelope::V2(envelope) => {
                    envelope.outcome.measures.iter().flatten().any(|measure| {
                        measure.starts_with(DECOMPOSITION_REWORK_EXHAUSTED_MEASURE_PREFIX)
                    })
                }
                _ => false,
            };
            if exhausted {
                return resolved_with_rearm(
                    pool,
                    request_id,
                    resolution.artifact_digest.clone(),
                    latest_record.seq,
                    Some(ResumeKind::DecompositionReworkExhausted),
                )
                .await;
            }
            let inputs = dag::prepare_decomposition_rework(pool, &records).await?;
            let note = decomposition_rework_note(disposition_bytes)?;
            dag::dispatch_decomposition_rework(pool, request_id, &inputs, note).await?;
            return resolved_with_rearm(
                pool,
                request_id,
                resolution.artifact_digest.clone(),
                latest_record.seq,
                Some(ResumeKind::DecompositionRework),
            )
            .await;
        }
        return Err(CommandFailure::new(format!(
            "latest evidence outcome is {}, expected escalated; nothing to resolve",
            status.as_str()
        )));
    }

    // One grant per request (gap #73), consumed by USE (gap #79): once the
    // grant was exercised — or its exercise is uncertain — a further accept
    // (plain or granted) is refused with today's exact message. A grant
    // whose terminal records ZERO exercised loops passes through and is
    // re-armed below.
    if decision == EscalationDecision::Accept && review_loop_grant_consumed(&records) {
        return Err(CommandFailure::new(format!(
            "request {request_id} already consumed its one-time review-loop grant; a \
             further escalation is not resumable — reject and resubmit the ticket instead"
        )));
    }
    // One review-budget grant per request (gap #88), consumed by ARMING:
    // once any record carries the measure, the request has had its one
    // extended review. An extended review that dies on budget again
    // re-fires its escalation and is NOT grantable a second time. The cap
    // is independent of the review-loop grant's, so this refusal fires on
    // its own evidence and leaves a plain accept available.
    if grant_review_budget && review_budget_grant_consumed(&records) {
        return Err(CommandFailure::new(format!(
            "request {request_id} already consumed its one-time review-budget grant; a \
             further budget-terminal review is not grantable again — reject and resubmit \
             the ticket instead"
        )));
    }
    // Budget-grant eligibility (gap #88): the grant applies ONLY to an
    // escalated execute terminal at the review gate whose defects carry a
    // review-stage budget-stop marker and NOT the review-hold-exhaustion
    // marker. A review-hold exhaustion is --grant-review-loops' subject,
    // and a code- or fix-stage budget death escalates at its own gate;
    // both refuse here. Fail closed before any write.
    if grant_review_budget {
        let grantable = match &latest {
            LatestEnvelope::V2(envelope) => {
                orchestration::execution::resume::grantable_review_budget_exhaustion(envelope)
            }
            _ => false,
        };
        if !grantable {
            return Err(CommandFailure::new(
                "--grant-review-budget applies only to escalated execute terminals at the \
                 review gate whose defects carry a review-stage budget-stop marker \
                 (BudgetTurnCap or BudgetWallTimeCap)",
            ));
        }
    }
    // Re-arm of a never-exercised grant (gap #79): the escalated terminal
    // carries the grant measure and a zero exercise count, so accepting it
    // re-submits the RECORDED grant — no fresh flag is required (this is
    // not a new grant, so the review-hold-exhaustion eligibility gate for
    // new grants does not apply), and a flag that disagrees with the
    // record fails closed, mirroring the recorded-grant replay discipline.
    let rearm_grant = match (&decision, &latest) {
        (EscalationDecision::Accept, LatestEnvelope::V2(envelope))
            if orchestration::execution::resume::never_exercised_grant_terminal(envelope) =>
        {
            orchestration::execution::resume::recorded_review_loop_grant(envelope)
        }
        _ => None,
    };
    if let Some(recorded) = rearm_grant
        && let Some(flagged) = grant_review_loops
        && flagged != recorded
    {
        return Err(CommandFailure::new(format!(
            "this escalation re-arms its recorded, never-exercised review-loop grant of \
             {recorded} loop(s); --grant-review-loops {flagged} does not match — omit the \
             flag or pass the recorded value"
        )));
    }
    let effective_grant = rearm_grant.or(grant_review_loops);
    // One answer round per request (gap #74): once any record carries a
    // clarification-answers measure, the planning resume workflow instance
    // keyed by this request is spent — a further answered accept could only
    // submit a resume that attaches to it and never runs. Refuse it.
    if answer_clarifications && clarification_answers_consumed(&records) {
        return Err(CommandFailure::new(format!(
            "request {request_id} already consumed its one-time answer-in-place resume; a \
             further escalation is not answerable in place — reject and resubmit the \
             ticket instead"
        )));
    }
    // A plain accept on a plan clarification escalation records a
    // resolution that resolves nothing (gap #74): the dispatch read model
    // holds an accepted critique-gate escalation forever and no resume is
    // armed, so the member bricks silently. Fail closed before any write —
    // the operator either answers in place or rejects with guidance.
    if decision == EscalationDecision::Accept
        && !answer_clarifications
        && plain_accept_bricks_clarification(&latest)
    {
        return Err(CommandFailure::new(
            "accepting a plan clarification escalation without --answer-clarifications \
             records a resolution that resolves nothing: no resume is armed and the \
             member parks forever. Re-run with --answer-clarifications to resume the \
             plan with this document as the answers, or reject to arm a fresh take \
             briefed with it",
        ));
    }
    // Answer eligibility (gap #74): the flag applies only to escalated plan
    // terminals at the critique gate whose defects carry the
    // needs-clarification marker, and every durable fact the resume
    // reconstructs from must already exist. Fail closed before any write:
    // an accept that cannot submit its resume must not record a disposition.
    let plan_resume_context = if answer_clarifications {
        let LatestEnvelope::V0(envelope) = &latest else {
            return Err(CommandFailure::new(
                "--answer-clarifications applies only to escalated plan terminals at the \
                 critique gate whose defects carry the needs-clarification marker",
            ));
        };
        if !orchestration::plan_resume::plan_clarification_escalation(envelope) {
            return Err(CommandFailure::new(
                "--answer-clarifications applies only to escalated plan terminals at the \
                 critique gate whose defects carry the needs-clarification marker",
            ));
        }
        for durable_key in [
            orchestration::plan_resume::request_envelope_digest(envelope),
            orchestration::plan_resume::prior_plan_digest(envelope),
            orchestration::plan_resume::final_critique_output_digest(envelope),
        ] {
            if let Err(error) = durable_key {
                return Err(CommandFailure::new(format!(
                    "this escalation cannot resume in place ({error}); reject and resubmit \
                     the ticket instead"
                )));
            }
        }
        Some(resume_request_uuid(request_id)?)
    } else {
        None
    };
    // Grant eligibility (gap #73): a NEW grant applies only to escalated
    // execute terminals at the review gate carrying a review-hold-exhaustion
    // defect. Fail closed before any write. A re-arm (gap #79) is not a new
    // grant — its eligibility is the never-exercised terminal itself.
    if grant_review_loops.is_some() && rearm_grant.is_none() {
        let grantable = match &latest {
            LatestEnvelope::V2(envelope) => {
                orchestration::execution::resume::grantable_review_exhaustion(envelope)
            }
            _ => false,
        };
        if !grantable {
            return Err(CommandFailure::new(
                "--grant-review-loops applies only to escalated execute terminals at the \
                 review gate whose defects carry the review-hold-exhaustion marker",
            ));
        }
    }

    // Resume eligibility: an accept of an escalated execute terminal at a
    // pre-test gate resumes the test stage (SALSA-3-39), or the fix stage
    // when a review-loop grant rides along (gap #73). Fail closed before
    // the CAS write: the durable inputs the resume dispatches must already
    // exist, otherwise the accept would strand the request with an
    // acceptance it cannot honor — reject instead.
    let resume_gate = match (&decision, &latest) {
        (EscalationDecision::Accept, LatestEnvelope::V2(envelope)) => {
            orchestration::execution::resume::resumable_gate(envelope).map(str::to_owned)
        }
        _ => None,
    };
    let resume_context = match &resume_gate {
        Some(gate) => {
            let request_uuid = resume_request_uuid(request_id)?;
            let state =
                orchestration::execution::persistence::ExecutionStateRepo::new(pool.clone());
            let patch = state
                .latest_completed_patch(request_uuid)
                .await
                .map_err(|error| CommandFailure::new(error.to_string()))?;
            if patch.is_none() {
                return Err(CommandFailure::new(format!(
                    "accepting this escalation at gate {gate} would resume the test stage, but \
                     no completed operation records a patch for {request_id}; there is nothing \
                     to test — reject instead"
                )));
            }
            if grant_review_budget {
                // The resumed review re-reads the SAME verify report the
                // budget-dead review consumed. It is recoverable from the
                // escalated terminal's own checks ledger, so this is a
                // pure read — but an unreadable one means the resume
                // could never dispatch, and an accept must not strand the
                // request with an acceptance it cannot honor.
                let LatestEnvelope::V2(envelope) = &latest else {
                    unreachable!("budget-grant eligibility established a v2 envelope above");
                };
                if let Err(error) =
                    orchestration::execution::resume::latest_passing_verify_report(envelope)
                {
                    return Err(CommandFailure::new(format!(
                        "granting review budget would re-run the review stage, but \
                         {request_id} has no recoverable passing verify report ({error}); \
                         there is nothing for the resumed review to read — reject instead"
                    )));
                }
            }
            if effective_grant.is_some() {
                // The resumed fix consumes the latest held review's
                // findings artifact — it must already be durable.
                let LatestEnvelope::V2(envelope) = &latest else {
                    unreachable!("grant eligibility established a v2 envelope above");
                };
                let attempt =
                    orchestration::execution::resume::latest_held_review_attempt(envelope)
                        .map_err(CommandFailure::new)?;
                let attempt_i32 = i32::try_from(attempt).map_err(|_| {
                    CommandFailure::new(format!("review attempt {attempt} is out of range"))
                })?;
                let findings = state
                    .completed_operation(request_uuid, "review", attempt_i32)
                    .await
                    .map_err(|error| CommandFailure::new(error.to_string()))?
                    .is_some_and(|operation| {
                        operation.outputs.iter().any(|output| {
                            output.name
                                == orchestration::execution::resume::REVIEW_FINDINGS_ARTIFACT
                        })
                    });
                if !findings {
                    return Err(CommandFailure::new(format!(
                        "granting review loops would resume the fix stage, but no completed \
                         review attempt {attempt} records a findings artifact for \
                         {request_id}; there is nothing for the resumed fix to consume — \
                         reject instead"
                    )));
                }
            }
            Some(request_uuid)
        }
        None => None,
    };

    // A critique-gate decomposition escalation parks no DAG, so Gate D's
    // rejection verb cannot reach it. A reject here dispatches the same
    // single bounded rework run a Gate D rejection would, with the
    // disposition threaded as the rejection note; an accept has nothing to
    // resume and fails closed. Every durable input the dispatch needs is
    // recovered BEFORE the CAS write: a chain that cannot supply them must
    // refuse rather than strand a recorded rejection it cannot honor.
    let decomposition_rework_inputs = match &latest {
        LatestEnvelope::V0(envelope)
            if envelope.provenance.workflow_version
                == orchestration::decomposition::DECOMPOSITION_WORKFLOW_VERSION =>
        {
            if decision == EscalationDecision::Accept {
                return Err(CommandFailure::new(
                    "an escalated decomposition terminal has nothing to resume — reject it \
                     with a rework disposition instead (one bounded rework run follows)",
                ));
            }
            let rework_spent = dag::decomposition_rework_dispatched(&records)
                .map_err(CommandFailure::new)?
                || records.iter().any(|record| {
                    serde_json::from_slice::<EvidenceEnvelopeV2>(&record.envelope)
                        .ok()
                        .filter(|envelope| contracts::declares_v2_shape(&envelope.schema_version))
                        .and_then(|envelope| {
                            envelope
                                .outcome
                                .disposition
                                .map(|disposition| (envelope.outcome.status, disposition))
                        })
                        .is_some_and(|(status, disposition)| {
                            status == OutcomeStatus::Rejected
                                && decomposition_resolved_escalation(
                                    &records,
                                    disposition.resolves_evidence_seq,
                                )
                        })
                });
            decomposition_rework_note(disposition_bytes)?;
            if rework_spent {
                // The one bounded rework is spent: the resolution is still
                // recorded (an escalation always gets its accountable
                // disposition, mirroring Gate D's second rejection), but
                // nothing dispatches — the remedy is program resubmission.
                Some(DecompositionReworkPlan::Exhausted)
            } else {
                Some(DecompositionReworkPlan::Dispatch(Box::new(
                    dag::prepare_decomposition_rework(pool, &records).await?,
                )))
            }
        }
        _ => None,
    };

    // CAS first. The store is insert-only: identical bytes already stored
    // under a different provenance or media type keep their original row, so
    // the read-back must verify exact content, text/markdown, and
    // operator-authored provenance before any evidence cites the digest.
    let store = ArtifactStore::new(pool.clone());
    let digest = store
        .put(
            disposition_bytes,
            DISPOSITION_MEDIA_TYPE,
            Provenance::OperatorAuthored,
        )
        .await
        .map_err(|error| CommandFailure::new(error.to_string()))?;
    let stored = store
        .get(&digest)
        .await
        .map_err(|error| CommandFailure::new(error.to_string()))?
        .ok_or_else(|| {
            CommandFailure::new(format!(
                "stored disposition artifact {digest} could not be read back"
            ))
        })?;
    if stored.content != disposition_bytes
        || stored.media_type != DISPOSITION_MEDIA_TYPE
        || stored.provenance != Provenance::OperatorAuthored
    {
        return Err(CommandFailure::new(format!(
            "artifact {digest} already exists with media type {} and provenance {}; a \
             disposition must cite an {} {DISPOSITION_MEDIA_TYPE} artifact",
            stored.media_type,
            provenance_label(stored.provenance),
            provenance_label(Provenance::OperatorAuthored)
        )));
    }

    let resolves_evidence_seq = u64::try_from(latest_record.seq).map_err(|_| {
        CommandFailure::new("latest evidence seq is outside the valid linkage range")
    })?;
    let outcome = EvidenceOutcomeV2 {
        status: match decision {
            EscalationDecision::Accept => OutcomeStatus::Accepted,
            EscalationDecision::Reject => OutcomeStatus::Rejected,
        },
        acceptance_basis: (decision == EscalationDecision::Accept)
            .then(|| vec![AcceptanceBasis::HumanVerdict]),
        // A review-loop grant (gap #73), a re-armed recorded grant
        // (gap #79), or an answer round (gap #74) is recorded durably on
        // the resolution itself, so crash-window recovery re-submits the
        // same flavor; plain resolutions keep byte-identical envelopes.
        measures: if answer_clarifications {
            Some(vec![
                orchestration::plan_resume::clarification_answers_measure(&digest),
            ])
        } else if grant_review_budget {
            // Gap #88: the fixed extension is recorded on the resolution
            // itself, so the chain names the grant and the disposition
            // that authorized it before any resumed stage dispatches.
            Some(vec![
                orchestration::execution::resume::granted_review_budget_measure(),
            ])
        } else if let Some(plan) = &decomposition_rework_inputs {
            // The rework disposition is recorded on the resolution itself,
            // so the chain names what this rejection bought: the one
            // bounded run, or its exhaustion.
            Some(vec![match plan {
                DecompositionReworkPlan::Dispatch(_) => format!(
                    "decomposition rework dispatched: one bounded run {}",
                    dag::decomposition_rework_run_key(request_id)
                ),
                DecompositionReworkPlan::Exhausted => format!(
                    "{DECOMPOSITION_REWORK_EXHAUSTED_MEASURE_PREFIX}the one bounded run {} \
                     was already dispatched; resubmit the program",
                    dag::decomposition_rework_run_key(request_id)
                ),
            }])
        } else {
            effective_grant.map(|granted| {
                vec![orchestration::execution::resume::granted_review_loops_measure(granted)]
            })
        },
        escalation: None,
        disposition: Some(DispositionResolutionV2 {
            artifact_digest: digest.clone(),
            author: approver.to_owned(),
            resolves_evidence_seq,
            resolves_record_hash: latest_record.record_hash.clone(),
            // MAMBO-8-03: the author's stated reason, recorded inside the
            // hash-chained envelope beside the ruling it explains.
            summary: Some(summary.to_owned()),
        }),
    };
    let envelope = serde_json::to_vec(&latest.derived_v3(outcome)).map_err(|error| {
        CommandFailure::new(format!(
            "disposition resolution envelope could not be encoded: {error}"
        ))
    })?;
    let (seq, _) = evidence
        .append_disposition_resolution(
            request_id,
            latest_record.seq,
            &latest_record.record_hash,
            &envelope,
        )
        .await
        .map_err(|error| match error {
            EvidenceError::StaleResolution(_) => CommandFailure::new(
                "the escalation changed or was resolved concurrently; rerun \
                 mambo escalation list",
            ),
            other => CommandFailure::new(other.to_string()),
        })?;
    if let Some(request_uuid) = resume_context {
        // A re-arm resume runs under its deterministic re-arm key (gap
        // #79); a review-budget resume likewise (gap #88). Every flavor's
        // key is digest-scoped — in the run-state table one key names one
        // run, and the bare request-id key already names the execution
        // run itself.
        let workflow_key = if grant_review_budget {
            orchestration::execution::resume::review_budget_resume_workflow_key(
                request_uuid,
                &digest,
            )
        } else if rearm_grant.is_some() {
            orchestration::execution::resume::rearm_resume_workflow_key(request_uuid, &digest)
        } else {
            orchestration::execution::resume::resume_run_key(request_uuid, &digest)
        };
        submit_resume(
            pool,
            &workflow_key,
            request_uuid,
            &digest,
            seq,
            effective_grant,
            grant_review_budget,
        )
        .await?;
        let kind = match (grant_review_budget, rearm_grant, effective_grant) {
            (true, _, _) => ResumeKind::ReviewBudget,
            (false, Some(granted), _) => ResumeKind::Rearm {
                granted_review_loops: granted,
            },
            (false, None, Some(granted)) => ResumeKind::Fix {
                granted_review_loops: granted,
            },
            (false, None, None) => ResumeKind::Test,
        };
        return resolved_with_rearm(pool, request_id, digest, seq, Some(kind)).await;
    }
    if let Some(request_uuid) = plan_resume_context {
        submit_plan_resume(pool, request_uuid, &digest, seq).await?;
        return resolved_with_rearm(pool, request_id, digest, seq, Some(ResumeKind::PlanRevise))
            .await;
    }
    match &decomposition_rework_inputs {
        Some(DecompositionReworkPlan::Dispatch(inputs)) => {
            let note = decomposition_rework_note(disposition_bytes)?;
            dag::dispatch_decomposition_rework(pool, request_id, inputs, note).await?;
            return resolved_with_rearm(
                pool,
                request_id,
                digest,
                seq,
                Some(ResumeKind::DecompositionRework),
            )
            .await;
        }
        Some(DecompositionReworkPlan::Exhausted) => {
            return resolved_with_rearm(
                pool,
                request_id,
                digest,
                seq,
                Some(ResumeKind::DecompositionReworkExhausted),
            )
            .await;
        }
        None => {}
    }
    resolved_with_rearm(pool, request_id, digest, seq, None).await
}

/// Delegates the recorded escalation disposition to the shared
/// orchestration re-arm helper through `mambo-cli`. Both operator surfaces
/// — the CLI's [`resolve_escalation_inner`] and the MCP
/// `resolve_escalation` verb — call this one function, so `mcp-operator`
/// reaches the helper without importing `orchestration` or changing any
/// Cargo dependency.
pub async fn rearm_program_dispatch_after_disposition(
    pool: &sqlx::PgPool,
    request_id: &str,
) -> Result<orchestration::program_dispatch::driver::DispatchRearmOutcome, String> {
    let artifacts = ArtifactStore::new(pool.clone());
    let store = run_state::RunStateStore::Postgres(pool.clone());
    orchestration::program_dispatch::driver::rearm_program_dispatch_after_disposition(
        pool, &artifacts, &store, request_id,
    )
    .await
}

/// Finalizes a recorded disposition: re-arms the program dispatch driver
/// when the resolved request belongs to a ratified, unpaused program.
async fn resolved_with_rearm(
    pool: &sqlx::PgPool,
    request_id: &str,
    digest: String,
    seq: i64,
    resume: Option<ResumeKind>,
) -> Result<(String, i64, Option<ResumeKind>), CommandFailure> {
    rearm_program_dispatch_after_disposition(pool, request_id)
        .await
        .map_err(|error| {
            CommandFailure::new(format!(
                "escalation disposition was recorded, but program-dispatch re-arm failed: \
                 {error}"
            ))
        })?;
    Ok((digest, seq, resume))
}

/// What a rejected decomposition escalation buys: the one bounded rework
/// dispatch, or — when that run was already spent — a recorded resolution
/// with nothing to dispatch.
enum DecompositionReworkPlan {
    Dispatch(Box<dag::DecompositionReworkInputs>),
    Exhausted,
}

/// The measure prefix a rework-exhausted resolution records, read back by
/// the crash-window recovery so a re-run never re-dispatches a spent run.
const DECOMPOSITION_REWORK_EXHAUSTED_MEASURE_PREFIX: &str = "decomposition rework exhausted: ";

/// True when the record at `resolves_evidence_seq` is a declared-v0
/// escalated decomposition terminal — the crash-window recovery predicate
/// for re-submitting the bounded decomposition rework run after a reject
/// whose dispatch died between the evidence append and the enqueue.
fn decomposition_resolved_escalation(
    records: &[evidence::EvidenceRecord],
    resolves_evidence_seq: u64,
) -> bool {
    records
        .iter()
        .find(|record| u64::try_from(record.seq) == Ok(resolves_evidence_seq))
        .and_then(|record| {
            serde_json::from_slice::<EvidenceEnvelope>(&record.envelope)
                .ok()
                .filter(|envelope| envelope.schema_version == contracts::EVIDENCE_SCHEMA_VERSION)
        })
        .is_some_and(|envelope| {
            envelope.outcome.status == OutcomeStatus::Escalated
                && envelope.provenance.workflow_version
                    == orchestration::decomposition::DECOMPOSITION_WORKFLOW_VERSION
        })
}

/// The disposition document as the rework run's rejection note: the
/// tickets stage consumes it as text, so it must be UTF-8.
fn decomposition_rework_note(disposition_bytes: &[u8]) -> Result<&str, CommandFailure> {
    std::str::from_utf8(disposition_bytes).map_err(|_| {
        CommandFailure::new(
            "the disposition document must be UTF-8 text; the rework run threads it as \
             the rejection note",
        )
    })
}

/// True when the record at `resolves_evidence_seq` is a declared-v2
/// escalated execute terminal at a resumable pre-test gate — the
/// crash-window recovery predicate for re-submitting a test-stage resume.
fn resumable_resolved_escalation(
    records: &[evidence::EvidenceRecord],
    resolves_evidence_seq: u64,
) -> bool {
    records
        .iter()
        .find(|record| u64::try_from(record.seq) == Ok(resolves_evidence_seq))
        .and_then(|record| {
            serde_json::from_slice::<EvidenceEnvelopeV2>(&record.envelope)
                .ok()
                .filter(|envelope| contracts::declares_v2_shape(&envelope.schema_version))
        })
        .is_some_and(|envelope| {
            orchestration::execution::resume::resumable_gate(&envelope).is_some()
        })
}

/// True when the record at `resolves_evidence_seq` is a declared-v2
/// escalated execute terminal carrying a NEVER-EXERCISED review-loop grant
/// — the crash-window recovery predicate that routes the re-submission to
/// the deterministic re-arm workflow key (gap #79) instead of the bare
/// request-id key, whose instance already completed with that terminal.
fn rearm_resolved_escalation(
    records: &[evidence::EvidenceRecord],
    resolves_evidence_seq: u64,
) -> bool {
    records
        .iter()
        .find(|record| u64::try_from(record.seq) == Ok(resolves_evidence_seq))
        .and_then(|record| {
            serde_json::from_slice::<EvidenceEnvelopeV2>(&record.envelope)
                .ok()
                .filter(|envelope| contracts::declares_v2_shape(&envelope.schema_version))
        })
        .is_some_and(|envelope| {
            orchestration::execution::resume::never_exercised_grant_terminal(&envelope)
        })
}

/// True when the record at `resolves_evidence_seq` is a declared-v0
/// escalated plan terminal at the critique gate carrying the
/// needs-clarification marker — the crash-window recovery predicate for
/// re-submitting an answer-in-place planning resume (gap #74).
fn clarification_resolved_escalation(
    records: &[evidence::EvidenceRecord],
    resolves_evidence_seq: u64,
) -> bool {
    records
        .iter()
        .find(|record| u64::try_from(record.seq) == Ok(resolves_evidence_seq))
        .and_then(|record| {
            serde_json::from_slice::<contracts::EvidenceEnvelope>(&record.envelope)
                .ok()
                .filter(|envelope| envelope.schema_version == contracts::EVIDENCE_SCHEMA_VERSION)
        })
        .is_some_and(|envelope| {
            orchestration::plan_resume::plan_clarification_escalation(&envelope)
        })
}

/// True when the chain's latest record is a plan clarification escalation,
/// so a plain accept (no `--answer-clarifications`) would record a
/// resolution that resolves nothing: the dispatch read model holds an
/// accepted critique-gate escalation forever and no resume is armed
/// (gap #74). The resolve verb fails closed on this before any write.
fn plain_accept_bricks_clarification(latest: &LatestEnvelope) -> bool {
    match latest {
        LatestEnvelope::V0(envelope) => {
            orchestration::plan_resume::plan_clarification_escalation(envelope)
        }
        _ => false,
    }
}

/// Enqueues the durable answer-in-place planning resume (gap #74). The
/// run key is derived from the request id and the answers digest, so
/// repeated enqueues attach to the same run; a failure here leaves the
/// disposition recorded, and re-running the command with the
/// byte-identical document re-enqueues.
async fn submit_plan_resume(
    pool: &sqlx::PgPool,
    request_id: Uuid,
    disposition_digest: &str,
    disposition_seq: i64,
) -> Result<(), CommandFailure> {
    let request = orchestration::plan_resume::PlanResumeRequest {
        request_id,
        disposition_digest: disposition_digest.to_owned(),
    };
    let run_key = orchestration::plan_resume::plan_resume_run_key(request_id, disposition_digest);
    let payload = serde_json::to_value(&request).map_err(|error| {
        CommandFailure::new(format!("resume request serialization failed: {error}"))
    })?;
    let store = run_submit::store_for(pool);
    run_submit::submit_run(
        &store,
        &run_key,
        run_state::WorkflowKind::PlanResume,
        &payload,
    )
    .await
    .map_err(|failure| {
        CommandFailure::new(format!(
            "the disposition is recorded at evidence seq {disposition_seq}, but the \
             resume enqueue failed: {}; re-run this command with the same document to \
             re-submit the resume",
            failure.message
        ))
    })?;
    // MAMBO-5-05 (gap #76) carried over: a successful enqueue is not
    // success. Watch the run row for a short bounded window and report a
    // parked run legibly instead of narrating success; a still-pending run
    // keeps today's watch narration. The durable disposition record is
    // unaffected either way.
    if let Some(failure) = resume_watch::watch_for_parked_run(
        &store,
        &run_key,
        resume_watch::WATCH_WINDOW,
        resume_watch::POLL_INTERVAL,
    )
    .await
    {
        return Err(CommandFailure::new(format!(
            "the disposition is recorded at evidence seq {disposition_seq} and the resume \
             was enqueued, but run {} parked: {}; inspect the run before re-submitting",
            failure.run_key, failure.error
        )));
    }
    Ok(())
}

/// The execution request id as the UUID the resume run key derives from.
fn resume_request_uuid(request_id: &str) -> Result<Uuid, CommandFailure> {
    Uuid::parse_str(request_id).map_err(|error| {
        CommandFailure::new(format!(
            "execution request id {request_id} is not a UUID: {error}"
        ))
    })
}

/// Enqueues the durable resume for an accepted escalation: the test-stage
/// resume (SALSA-3-39), the fix-stage resume when a review-loop grant
/// rides along (gap #73), or the review-stage resume under a
/// review-budget grant (gap #88). Every flavor's run key derives from the
/// request id and the disposition digest, so repeated enqueues attach to
/// the same run; a failure here leaves the disposition recorded, and
/// re-running the command with the byte-identical document re-enqueues.
#[allow(clippy::too_many_arguments)]
async fn submit_resume(
    pool: &sqlx::PgPool,
    workflow_key: &str,
    request_id: Uuid,
    disposition_digest: &str,
    disposition_seq: i64,
    granted_review_loops: Option<u32>,
    granted_review_budget: bool,
) -> Result<(), CommandFailure> {
    let request = orchestration::execution::resume::ExecutionResumeRequest {
        request_id,
        disposition_digest: disposition_digest.to_owned(),
        granted_review_loops,
        granted_review_budget,
    };
    let payload = serde_json::to_value(&request).map_err(|error| {
        CommandFailure::new(format!("resume request serialization failed: {error}"))
    })?;
    run_submit::submit_run(
        &run_submit::store_for(pool),
        workflow_key,
        run_state::WorkflowKind::ExecutionResume,
        &payload,
    )
    .await
    .map_err(|failure| {
        CommandFailure::new(format!(
            "the disposition is recorded at evidence seq {disposition_seq}, but the \
             resume enqueue failed: {}; re-run this command with the same document to \
             re-submit the resume",
            failure.message
        ))
    })?;
    Ok(())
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

/// Approval rows as plain binding-check data (SALSA-2-08).
fn binding_approvals(rows: &[approvals::ApprovalRow]) -> Vec<BindingApproval> {
    rows.iter()
        .map(|row| BindingApproval {
            approval_id: row.approval_id.clone(),
            gate: row.gate.clone(),
            approver: row.approver.clone(),
            approved_digest: row.approved_digest.clone(),
            state: match row.state {
                approvals::ApprovalState::Reserved => BindingApprovalState::Reserved,
                approvals::ApprovalState::Consumed => BindingApprovalState::Consumed,
                approvals::ApprovalState::Revoked => BindingApprovalState::Revoked,
            },
            consumer_key: row.consumer_key.clone(),
        })
        .collect()
}

/// Verifying CAS reads for every consumed approval's digest (SALSA-2-08):
/// `true` only when the artifact resolved and its bytes re-hashed to the
/// digest; a missing or corrupt artifact maps to `false`. A store access
/// failure is a hard error, not a finding.
async fn consumed_digest_cas_map(
    rows: &[approvals::ApprovalRow],
    store: &ArtifactStore,
) -> Result<BTreeMap<String, bool>, String> {
    let mut verified = BTreeMap::new();
    for row in rows {
        if row.state != approvals::ApprovalState::Consumed
            || verified.contains_key(&row.approved_digest)
        {
            continue;
        }
        let resolved = match store.get(&row.approved_digest).await {
            Ok(artifact) => artifact.is_some(),
            Err(ArtifactStoreError::DigestMismatch) => false,
            Err(error) => return Err(format!("artifact store query failed: {error}")),
        };
        verified.insert(row.approved_digest.clone(), resolved);
    }
    Ok(verified)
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

/// `mambo publish <request-id> [--target <local|github>]` (SALSA-2-13,
/// SALSA-3-08): verifies the evidence chain at this CLI boundary, loads
/// the repository-pinned identity policy fail-closed, and hands the
/// verified envelope bytes to the publication pipeline. The default
/// `local` target (ADR-0010's golden path) pushes to the repository
/// named by MAMBO_LOCAL_PUBLISH_REPO and needs no GitHub credentials;
/// GitHub App configuration, the App private key, and the GitHub API
/// client are loaded only for the explicit `github` target.
///
/// With `--dry-run` (SALSA-3-06) every prerequisite, verification, and
/// admission step above runs identically; the pipeline call is
/// [`plan_publish`] — whose target type carries no API handle or
/// credential input — and the rendered publication intent replaces
/// execution. Refusals keep their real diagnostics and exit status.
fn publish_command(
    request_id: &str,
    target: PublishTargetArg,
    dry_run: bool,
    json_output: bool,
    write_envelope: Option<&std::path::Path>,
) -> ExitCode {
    let local_repository_raw = std::env::var(LOCAL_PUBLISH_REPO_ENV).ok();
    let local_repository = match target {
        PublishTargetArg::Local => local_repository_raw
            .as_deref()
            .map(std::path::PathBuf::from),
        PublishTargetArg::Github => None,
    };
    match publish_run_blocking(
        request_id,
        target,
        dry_run,
        database_url().ok().as_deref(),
        local_repository_raw.as_deref(),
    ) {
        Ok(PublishRunOutcome::DryRun(intent)) => {
            emit_publication_intent(json_output, &intent);
            ExitCode::SUCCESS
        }
        Ok(PublishRunOutcome::Published {
            facts,
            envelope_path,
        }) => {
            let written_path = match write_envelope {
                Some(dest) => match write_local_envelope(&facts, Some(dest)) {
                    Ok(path) => path,
                    Err(message) => {
                        emit_publication_facts(
                            json_output,
                            &facts,
                            local_repository.as_deref(),
                            None,
                        );
                        eprintln!("publish failed: {message}");
                        return ExitCode::FAILURE;
                    }
                },
                None => envelope_path,
            };
            emit_publication_facts(
                json_output,
                &facts,
                local_repository.as_deref(),
                written_path.as_deref(),
            );
            ExitCode::SUCCESS
        }
        Err(PublishRunError::Refused { message, not_found }) => {
            eprintln!("publish refused: {message}");
            if not_found {
                ExitCode::from(NOT_FOUND_EXIT_CODE)
            } else {
                ExitCode::FAILURE
            }
        }
        Err(PublishRunError::Failed { message, facts }) => {
            // A revocation failure after a completed publication still
            // surfaces the durable facts — and still exits non-success
            // (ticket N10): the credential defect is the operator's next
            // action, not a footnote.
            if let Some(facts) = &facts {
                emit_publication_facts(json_output, facts, local_repository.as_deref(), None);
            }
            eprintln!("publish failed: {message}");
            ExitCode::FAILURE
        }
    }
}

/// How a shared-library publish ended without publishing (MAMBO-5-09):
/// `Refused` carries the admission refusals the CLI prints as
/// `publish refused: …`, `Failed` everything it prints as
/// `publish failed: …` — so both operator surfaces keep the exact
/// diagnostics the CLI always had.
pub enum PublishRunError {
    /// An admission prerequisite refused before any publication step.
    Refused {
        /// The refusal diagnostic.
        message: String,
        /// `true` for the no-evidence refusal (CLI exit code 2).
        not_found: bool,
    },
    /// The pipeline (or an infrastructure step) failed.
    Failed {
        /// The failure diagnostic.
        message: String,
        /// Durable publication facts when a post-publication revocation
        /// failure still has them to surface (ticket N10).
        facts: Option<Box<PublicationFacts>>,
    },
}

/// What a shared-library publish produced.
pub enum PublishRunOutcome {
    /// The SALSA-3-06 dry-run publication intent; nothing was written.
    DryRun(PublicationIntent),
    /// The durable publication facts, plus the local envelope path when a
    /// fresh local publication delivered one.
    Published {
        /// The durable publication facts.
        facts: PublicationFacts,
        /// Where the rendered evidence envelope was written, when fresh.
        envelope_path: Option<std::path::PathBuf>,
    },
}

/// The publish verb both operator surfaces run (MAMBO-5-09 extraction of
/// `mambo publish`): every prerequisite, verification, and admission step
/// in the exact order the CLI always performed them, ending in
/// [`plan_publish`] for a dry run or [`publish`] for the real pipeline.
/// Blocking: it builds its own Tokio runtime exactly as the CLI does, so
/// the async MCP server wraps it in `spawn_blocking`.
///
/// `database_url` is the writer connection string ([`DATABASE_URL_ENV`]
/// on the CLI; the MCP server's configured writer URL) — `None` keeps
/// the CLI's exact missing-variable diagnostic. `local_repository_raw`
/// is the unvalidated local-target path ([`LOCAL_PUBLISH_REPO_ENV`] on
/// the CLI); validation stays here so both surfaces refuse identically.
pub fn publish_run_blocking(
    request_id: &str,
    target: PublishTargetArg,
    dry_run: bool,
    database_url: Option<&str>,
    local_repository_raw: Option<&str>,
) -> Result<PublishRunOutcome, PublishRunError> {
    let refused = |message: String| PublishRunError::Refused {
        message,
        not_found: false,
    };
    let failed = |message: String| PublishRunError::Failed {
        message,
        facts: None,
    };
    let request_uuid = Uuid::parse_str(request_id)
        .map_err(|error| failed(format!("invalid request id {request_id}: {error}")))?;
    // SALSA-3-08: a missing or invalid local target path fails here,
    // before any database read, credential mint, GitHub API call, or
    // git action.
    let local_repository = match target {
        PublishTargetArg::Local => {
            Some(validate_local_repository(local_repository_raw).map_err(refused)?)
        }
        PublishTargetArg::Github => None,
    };
    let database_url = database_url
        .map(str::to_owned)
        .ok_or_else(|| failed(format!("{DATABASE_URL_ENV} is not set")))?;
    // The whole-chain verification happens here, before any publication
    // step: the pipeline receives envelope bytes that are already trusted.
    match verify_chain_database_url(&database_url) {
        Ok(ChainVerification::Clean { .. }) => {}
        Ok(ChainVerification::Broken(chain_break)) => {
            return Err(refused(format!(
                "evidence chain is broken at seq {}: {}",
                chain_break.seq,
                chain_break.reason.as_str()
            )));
        }
        Err(error) => {
            return Err(failed(format!(
                "evidence chain verification failed: {error}"
            )));
        }
    }
    let records = match get_by_request_id_database_url(&database_url, request_id) {
        Ok(records) if records.is_empty() => {
            return Err(PublishRunError::Refused {
                message: format!("no evidence recorded for request {request_id}"),
                not_found: true,
            });
        }
        Ok(records) => records,
        Err(error) => return Err(failed(format!("evidence query failed: {error}"))),
    };
    let policy = identity_check::load_repository_policy()
        .map_err(|error| refused(format!("identity policy is not loadable: {error}")))?;
    let root = std::env::current_dir()
        .map_err(|error| format!("cannot resolve current directory: {error}"))
        .and_then(|cwd| identity_check::repository_root(&cwd))
        .map_err(refused)?;
    // SALSA-3-02: the pinned scanner configuration is mandatory; a host
    // without the committed policy files cannot publish.
    let scanners = ScannerConfig::resolve(&root)
        .map_err(|error| refused(format!("scanner configuration is not loadable: {error}")))?;
    // GitHub App configuration, private key, API client, and remote are
    // prerequisites of the explicit github target only (SALSA-3-08): the
    // local golden path must work with zero GitHub credentials.
    let github = match target {
        PublishTargetArg::Local => None,
        PublishTargetArg::Github => {
            let config = GitHubAppConfig::load(&root.join(GITHUB_APP_CONFIG_RELATIVE_PATH))
                .map_err(|error| refused(format!("github-app config is not loadable: {error}")))?;
            let private_key = read_private_key_pem(&root)
                .map_err(|error| refused(format!("app private key is not loadable: {error}")))?;
            let api = HttpGitHubApi::new(&config, &private_key)
                .map_err(|error| failed(error.to_string()))?;
            let remote_url = format!("https://github.com/{}.git", config.repository);
            Some((config, api, remote_url))
        }
    };
    let runtime = tokio::runtime::Runtime::new().map_err(|error| failed(error.to_string()))?;
    let evidence: Vec<Vec<u8>> = records
        .iter()
        .map(|record| record.envelope.clone())
        .collect();
    if dry_run {
        // SALSA-3-06: identical prerequisites and admission, but the
        // pipeline entry is the read-only planner. [`DryRunTarget`]
        // carries no API handle: this path cannot mint or write.
        let dry_run_target = if let Some(repository) = local_repository.as_deref() {
            DryRunTarget::Local { repository }
        } else {
            let (config, _api, remote_url) = github
                .as_ref()
                .expect("github prerequisites are loaded for the github target");
            DryRunTarget::GitHub { config, remote_url }
        };
        let outcome = runtime.block_on(async {
            let pool = sqlx::PgPool::connect(&database_url)
                .await
                .map_err(|error| format!("factory database connection failed: {error}"))?;
            let result = plan_publish(DryRunContext {
                request_id: request_uuid,
                target: dry_run_target,
                policy: &policy,
                pool: pool.clone(),
                evidence: &evidence,
                scanners: &scanners,
            })
            .await;
            pool.close().await;
            Ok::<_, String>(result)
        });
        return match outcome {
            Ok(Ok(intent)) => Ok(PublishRunOutcome::DryRun(intent)),
            // Same refusal diagnostics and exit semantics as a real
            // publication: rehearsing the failure is the point.
            Ok(Err(error)) => Err(failed(error.to_string())),
            Err(error) => Err(failed(error)),
        };
    }
    let publish_target = if let Some(repository) = local_repository.as_deref() {
        PublishTarget::Local { repository }
    } else {
        let (config, api, remote_url) = github
            .as_ref()
            .expect("github prerequisites are loaded for the github target");
        PublishTarget::GitHub {
            config,
            api,
            remote_url,
        }
    };
    let outcome = runtime.block_on(async {
        let pool = sqlx::PgPool::connect(&database_url)
            .await
            .map_err(|error| format!("factory database connection failed: {error}"))?;
        let result = publish(PublishContext {
            request_id: request_uuid,
            target: publish_target,
            policy: &policy,
            pool: pool.clone(),
            evidence: &evidence,
            scanners: &scanners,
        })
        .await;
        pool.close().await;
        Ok::<_, String>(result)
    });
    match outcome {
        Ok(Ok(facts)) => Ok(PublishRunOutcome::Published {
            facts,
            envelope_path: None,
        }),
        Ok(Err(error)) => {
            let message = error.to_string();
            let facts = match error {
                PublishError::RevocationFailure { facts, .. } => facts,
                _ => None,
            };
            Err(PublishRunError::Failed { message, facts })
        }
        Err(error) => Err(failed(error)),
    }
}

/// Resolves and validates the local publication target (SALSA-3-08):
/// MAMBO_LOCAL_PUBLISH_REPO must be set and must name an existing
/// directory — a bare repository or a working clone. The check itself
/// lives in the shared delivery crate so the CLI and the autonomous
/// delivery probe refuse identically.
pub(crate) use delivery::validate_local_repository;

/// Writes the rendered evidence envelope of a fresh local publication to
/// the caller-specified path on demand (`--write-envelope <path>`).
/// Returns `Ok(None)` when no path is requested or when the facts carry no
/// envelope (GitHub target or durable replay).
fn write_local_envelope(
    facts: &PublicationFacts,
    destination: Option<&std::path::Path>,
) -> Result<Option<std::path::PathBuf>, String> {
    let (Some(body), Some(dest)) = (facts.envelope_markdown.as_deref(), destination) else {
        return Ok(None);
    };
    std::fs::write(dest, body).map_err(|error| {
        format!(
            "evidence envelope could not be written to {}: {error}",
            dest.display()
        )
    })?;
    Ok(Some(dest.to_path_buf()))
}

/// Prints the durable publication facts, stable-JSON or human-readable.
/// Local-target output includes the review/merge instructions of the
/// golden path (ADR-0010) and the written evidence-envelope path.
fn emit_publication_facts(
    json_output: bool,
    facts: &PublicationFacts,
    local_repository: Option<&std::path::Path>,
    envelope_path: Option<&std::path::Path>,
) {
    let record = &facts.record;
    if json_output {
        println!("{}", publication_facts_json(facts, envelope_path));
        return;
    }
    let verb = if facts.reused {
        "Adopted the existing publication of"
    } else {
        "Published"
    };
    match record.target {
        PublicationTarget::Github => {
            // The PR-shaped fields are always present on github records
            // (schema CHECK publication_records_target_shape).
            println!(
                "{} request {} as draft PR #{} ({}): branch {} at {}, evidence comment {}",
                verb,
                record.request_id,
                record.pr_number.unwrap_or_default(),
                record.pr_url.as_deref().unwrap_or_default(),
                record.branch,
                record.head_sha,
                record.comment_id.unwrap_or_default()
            );
        }
        PublicationTarget::Local => {
            println!(
                "{} request {} to the local target: branch {} at {}",
                verb, record.request_id, record.branch, record.head_sha
            );
            match envelope_path {
                Some(path) => println!("Evidence envelope: {}", path.display()),
                None => {
                    println!("Evidence envelope: delivered when this request was first published")
                }
            }
            println!("Review the publication:");
            println!(
                "  inside the target repository:  git diff main...{}",
                record.branch
            );
            if let Some(repository) = local_repository {
                println!(
                    "  from another clone:            git fetch {} {} && git diff main...FETCH_HEAD",
                    repository.display(),
                    record.branch
                );
            }
            println!(
                "Merge with `mambo merge <request-id>` (evidence-gated; \
                 `--dry-run` to read the verdict first), or through your \
                 normal Git workflow (e.g. git merge --no-ff {}).",
                record.branch
            );
        }
    }
}

/// Stable JSON for durable publication facts — the `--json` document of
/// `mambo publish`, byte-identical on both operator surfaces.
#[must_use]
pub fn publication_facts_json(
    facts: &PublicationFacts,
    envelope_path: Option<&std::path::Path>,
) -> Value {
    let record = &facts.record;
    json!({
        "status": if facts.reused { "adopted" } else { "published" },
        "request_id": record.request_id.to_string(),
        "result_tree_digest": record.result_tree_digest,
        "branch": record.branch,
        "head_sha": record.head_sha,
        "target": record.target.as_str(),
        "pr_number": record.pr_number,
        "pr_url": record.pr_url,
        "comment_id": record.comment_id,
        "evidence_path": envelope_path.map(|path| path.display().to_string()),
    })
}

/// Stable JSON for a rendered publication intent (`mambo publish
/// --dry-run --json`, SALSA-3-06). Follows the publish JSON conventions;
/// `status` is always `dry-run` so output can never be mistaken for an
/// executed publication.
#[must_use]
pub fn publication_intent_json(intent: &PublicationIntent) -> Value {
    match intent {
        PublicationIntent::Replay { record } => json!({
            "status": "dry-run",
            "mode": "would-adopt",
            "request_id": record.request_id.to_string(),
            "result_tree_digest": record.result_tree_digest,
            "branch": record.branch,
            "head_sha": record.head_sha,
            "target": record.target.as_str(),
            "pr_number": record.pr_number,
            "pr_url": record.pr_url,
            "comment_id": record.comment_id,
        }),
        PublicationIntent::Fresh(fresh) => {
            let adopted_head_sha = match &fresh.action {
                BranchAction::Push => None,
                BranchAction::Adopt { head_sha } => Some(head_sha.clone()),
            };
            json!({
                "status": "dry-run",
                "mode": "would-publish",
                "request_id": fresh.request_id.to_string(),
                "target": fresh.target.as_str(),
                "target_identity": fresh.target_identity,
                "result_tree_digest": fresh.result_tree_digest,
                "branch": fresh.branch,
                "pinned_base": fresh.pinned_base,
                "branch_action": match &fresh.action {
                    BranchAction::Push => "push",
                    BranchAction::Adopt { .. } => "adopt",
                },
                "adopted_head_sha": adopted_head_sha,
                "delta": {
                    "adds": fresh.delta.adds,
                    "modifies": fresh.delta.modifies,
                    "deletes": fresh.delta.deletes,
                },
                "commit_message": fresh.commit_message,
                "pr_title": fresh.pr_title,
                "pr_body": fresh.pr_body,
                "evidence_comment": fresh.evidence_comment,
            })
        }
    }
}

/// Indents every line of a rendered multi-line block by two spaces.
fn indented_block(text: &str) -> String {
    text.lines()
        .map(|line| format!("  {line}"))
        .collect::<Vec<_>>()
        .join("\n")
}

/// Human-readable rendering of a publication intent (SALSA-3-06). Every
/// line describes what a real publish *would* do; nothing was executed.
fn publication_intent_text(intent: &PublicationIntent) -> String {
    let mut out = String::new();
    match intent {
        PublicationIntent::Replay { record } => {
            out.push_str(&format!(
                "Dry-run: request {} is already published — a real publish would adopt the \
                 existing publication and change nothing.\n",
                record.request_id
            ));
            out.push_str(&format!("Target: {}\n", record.target.as_str()));
            out.push_str(&format!(
                "Branch: {} at {}\n",
                record.branch, record.head_sha
            ));
            out.push_str(&format!("Result tree: {}\n", record.result_tree_digest));
            if let (Some(pr_number), Some(pr_url)) = (record.pr_number, record.pr_url.as_deref()) {
                out.push_str(&format!("Draft PR: #{pr_number} ({pr_url})\n"));
            }
            if let Some(comment_id) = record.comment_id {
                out.push_str(&format!("Evidence comment: {comment_id}\n"));
            }
        }
        PublicationIntent::Fresh(fresh) => {
            out.push_str(&format!(
                "Dry-run: rehearsed publication of request {} — nothing was published.\n",
                fresh.request_id
            ));
            out.push_str(&format!(
                "Target: {} ({})\n",
                fresh.target.as_str(),
                fresh.target_identity
            ));
            out.push_str(&format!(
                "Branch: {} from pinned base {}\n",
                fresh.branch, fresh.pinned_base
            ));
            match &fresh.action {
                BranchAction::Push => {
                    out.push_str("Action: would push a new commit to the branch.\n");
                }
                BranchAction::Adopt { head_sha } => out.push_str(&format!(
                    "Action: would adopt the existing identical branch at {head_sha}.\n"
                )),
            }
            out.push_str(&format!("Result tree: {}\n", fresh.result_tree_digest));
            out.push_str(&format!(
                "File delta: {} added, {} modified, {} deleted\n",
                fresh.delta.adds.len(),
                fresh.delta.modifies.len(),
                fresh.delta.deletes.len()
            ));
            for path in &fresh.delta.adds {
                out.push_str(&format!("  A {path}\n"));
            }
            for path in &fresh.delta.modifies {
                out.push_str(&format!("  M {path}\n"));
            }
            for path in &fresh.delta.deletes {
                out.push_str(&format!("  D {path} (declared)\n"));
            }
            out.push_str("Commit message:\n");
            out.push_str(&indented_block(&fresh.commit_message));
            out.push('\n');
            if let Some(pr_title) = fresh.pr_title.as_deref() {
                out.push_str(&format!("Draft PR title: {pr_title}\n"));
                out.push_str(
                    "Draft PR base: the repository default branch, resolved at publish time\n",
                );
            }
            if let Some(pr_body) = fresh.pr_body.as_deref() {
                out.push_str("Draft PR body:\n");
                out.push_str(&indented_block(pr_body));
                out.push('\n');
            }
            match fresh.target {
                PublicationTarget::Github => {
                    out.push_str("Evidence comment (posted on the draft PR):\n");
                    out.push_str(&indented_block(&fresh.evidence_comment));
                    out.push('\n');
                }
                PublicationTarget::Local => {
                    out.push_str(
                        "Evidence envelope (pass --write-envelope <path> on a real \
                         publish to save to disk):\n",
                    );
                    out.push_str(&indented_block(&fresh.evidence_comment));
                    out.push('\n');
                    out.push_str("Review the publication after a real publish:\n");
                    out.push_str(&format!(
                        "  inside the target repository:  git diff main...{}\n",
                        fresh.branch
                    ));
                    out.push_str(&format!(
                        "  from another clone:            git fetch {} {} && git diff \
                         main...FETCH_HEAD\n",
                        fresh.target_identity, fresh.branch
                    ));
                    out.push_str(&format!(
                        "Merge with `mambo merge <request-id>` (evidence-gated; \
                         `--dry-run` to read the verdict first), or through your \
                         normal Git workflow (e.g. git merge --no-ff {}).\n",
                        fresh.branch
                    ));
                }
            }
        }
    }
    out
}

/// Prints a rendered publication intent, stable-JSON or human-readable.
fn emit_publication_intent(json_output: bool, intent: &PublicationIntent) {
    if json_output {
        println!("{}", publication_intent_json(intent));
    } else {
        print!("{}", publication_intent_text(intent));
    }
}

/// `mambo gh resolve-credential` (SALSA-2-13 N10/N10a): records one
/// immutable accountable disposition for an active credential defect —
/// a revocation-failure exception or an expired-unrevoked token. It never
/// rewrites audit data and never claims the revocation succeeded.
fn gh_resolve_credential_command(mint_row_id: &str, resolver: &str, note: &str) -> ExitCode {
    let mint_id = match Uuid::parse_str(mint_row_id) {
        Ok(id) => id,
        Err(error) => {
            eprintln!("resolve-credential failed: invalid mint row id {mint_row_id}: {error}");
            return ExitCode::FAILURE;
        }
    };
    if note.trim().is_empty() {
        eprintln!("resolve-credential refused: --note must carry a non-empty account");
        return ExitCode::FAILURE;
    }
    let policy = match identity_check::load_repository_policy() {
        Ok(policy) => policy,
        Err(error) => {
            eprintln!("resolve-credential refused: identity policy is not loadable: {error}");
            return ExitCode::FAILURE;
        }
    };
    if let Err(error) = policy.require(resolver, Action::ResolveEscalation) {
        eprintln!("resolve-credential refused: {error}");
        return ExitCode::FAILURE;
    }
    let database_url = match database_url() {
        Ok(url) => url,
        Err(_) => {
            eprintln!("resolve-credential failed: {DATABASE_URL_ENV} is not set");
            return ExitCode::FAILURE;
        }
    };
    let runtime = match tokio::runtime::Runtime::new() {
        Ok(runtime) => runtime,
        Err(error) => {
            eprintln!("resolve-credential failed: {error}");
            return ExitCode::FAILURE;
        }
    };
    let outcome = runtime.block_on(async {
        let pool = sqlx::PgPool::connect(&database_url)
            .await
            .map_err(|error| format!("factory database connection failed: {error}"))?;
        let ledger = CredentialLedger::new(pool.clone());
        let row = ledger
            .audit_row(mint_id)
            .await
            .map_err(|error| format!("credential audit query failed: {error}"))?
            .ok_or_else(|| format!("no credential mint row exists for {mint_id}"))?;
        if ledger
            .disposition_for(mint_id)
            .await
            .map_err(|error| format!("disposition query failed: {error}"))?
            .is_some()
        {
            return Err(format!("mint {mint_id} already carries a disposition"));
        }
        // Defect-state membership (N10a): only a revocation-failure
        // exception or an expired-unrevoked token accepts a disposition.
        let active_defect = match (&row.revoked_at, &row.revocation_exception) {
            (Some(_), Some(_)) => {
                return Err(format!(
                    "mint {mint_id} records both a revocation and an exception; this integrity \
                     violation needs direct investigation, not a disposition"
                ));
            }
            (Some(_), None) => false,
            (None, Some(_)) => true,
            (None, None) => {
                Utc::now() > row.expires_at + chrono::Duration::seconds(TOKEN_EXPIRY_GRACE_SECONDS)
            }
        };
        if !active_defect {
            return Err(format!(
                "mint {mint_id} is not an active credential defect (it is cleanly revoked or \
                 still in flight)"
            ));
        }
        ledger
            .insert_disposition(mint_id, resolver, note)
            .await
            .map_err(|error| format!("disposition insert failed: {error}"))?;
        pool.close().await;
        Ok(())
    });
    match outcome {
        Ok(()) => {
            println!("Recorded credential disposition for mint {mint_id} by {resolver}");
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("resolve-credential failed: {error}");
            ExitCode::FAILURE
        }
    }
}

/// Gathers the `credentials` consistency section (SALSA-2-13): the whole
/// credential audit ledger, operator dispositions, and every publication
/// record joined with its request's result-tree claim and terminal-evidence
/// presence. An unloadable github-app config is an input to the pure
/// classifier, not a hard failure — it is clean only while no credential
/// was ever minted.
fn gather_credentials_report(
    runtime: &tokio::runtime::Runtime,
    database_url: &str,
) -> Result<CredentialsReport, String> {
    let config_error = std::env::current_dir()
        .map_err(|error| format!("cannot resolve current directory: {error}"))
        .and_then(|cwd| identity_check::repository_root(&cwd))
        .and_then(|root| {
            GitHubAppConfig::load(&root.join(GITHUB_APP_CONFIG_RELATIVE_PATH))
                .map(|_| ())
                .map_err(|error| error.to_string())
        })
        .err();
    let (audits, dispositions, records, claims) = runtime.block_on(async {
        let pool = sqlx::PgPool::connect(database_url)
            .await
            .map_err(|error| format!("factory database connection failed: {error}"))?;
        let ledger = CredentialLedger::new(pool.clone());
        let audits = ledger
            .audit_rows()
            .await
            .map_err(|error| format!("credential audit query failed: {error}"))?;
        let dispositions = ledger
            .dispositions()
            .await
            .map_err(|error| format!("credential disposition query failed: {error}"))?;
        let records = PublicationLedger::new(pool.clone())
            .all()
            .await
            .map_err(|error| format!("publication record query failed: {error}"))?;
        let mut claims = Vec::with_capacity(records.len());
        for record in &records {
            let claimed: Option<String> = sqlx::query_scalar(
                "SELECT digest FROM execution_claims \
                 WHERE request_id = $1::uuid AND idempotency_key = $2",
            )
            .bind(record.request_id.to_string())
            .bind(RESULT_TREE_CLAIM_KEY)
            .fetch_optional(&pool)
            .await
            .map_err(|error| format!("execution claim query failed: {error}"))?;
            claims.push(claimed);
        }
        pool.close().await;
        Ok::<_, String>((audits, dispositions, records, claims))
    })?;
    let mut observations = Vec::with_capacity(records.len());
    for (record, claimed_digest) in records.into_iter().zip(claims) {
        let evidence_records =
            get_by_request_id_database_url(database_url, &record.request_id.to_string()).map_err(
                |error| {
                    format!(
                        "evidence query failed for publication {}: {error}",
                        record.request_id
                    )
                },
            )?;
        let terminal_envelope_present = evidence_records.iter().any(|evidence_record| {
            matches!(
                LatestEnvelope::parse(&evidence_record.envelope),
                Ok(LatestEnvelope::V2(envelope))
                    if envelope.request_type == EvidenceRequestTypeV1::Execute
                        && terminal_result_tree(&envelope).is_some()
            )
        });
        observations.push(PublicationObservation {
            record,
            claimed_digest,
            terminal_envelope_present,
        });
    }
    Ok(credentials_report(
        Utc::now(),
        config_error.as_deref(),
        &audits,
        &dispositions,
        &observations,
    ))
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
    // Execution requests (SALSA-2-11) append declared-v2 `execute`
    // envelopes; they take the execution consistency leg. Dispatch is by
    // declared schema version and request type only — never shape guessing.
    if let Ok(LatestEnvelope::V2(envelope)) = LatestEnvelope::parse(&records[0].envelope)
        && envelope.request_type == EvidenceRequestTypeV1::Execute
    {
        return execution_consistency_command(
            request_id,
            json_output,
            &database_url,
            &records,
            &envelope,
        );
    }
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
    let history = match parse_request_records(&records) {
        Ok(history) => history,
        Err(error) => {
            emit_consistency_error(json_output, "invalid_evidence", &error);
            return ExitCode::FAILURE;
        }
    };
    // The identity section (SALSA-2-06) needs the repository policy; an
    // unloadable policy fails the whole check closed — identity findings
    // can never be silently skipped.
    let policy = match identity_check::load_repository_policy() {
        Ok(policy) => policy,
        Err(error) => {
            emit_consistency_error(json_output, "identity_config_invalid", &error);
            return ExitCode::FAILURE;
        }
    };
    // Database-backed approval and disposition findings are computed before
    // any telemetry query so they are reported even when Jaeger or the
    // attribution store is unavailable (SALSA-2-14).
    let (approval_rows, cas_issues, consumed_cas) = match runtime.block_on(async {
        let pool = sqlx::PgPool::connect(&database_url)
            .await
            .map_err(|error| format!("approvals database connection failed: {error}"))?;
        let store = ArtifactStore::new(pool.clone());
        let approval_rows = approvals::Approvals::new(pool.clone())
            .for_request(request_id)
            .await
            .map_err(|error| format!("approvals query failed: {error}"));
        let cas_issues = disposition_cas_issues(&history, &store).await;
        let consumed_cas = match &approval_rows {
            Ok(rows) => consumed_digest_cas_map(rows, &store).await,
            Err(_) => Ok(BTreeMap::new()),
        };
        pool.close().await;
        Ok::<_, String>((approval_rows?, cas_issues?, consumed_cas?))
    }) {
        Ok(values) => values,
        Err(error) => {
            emit_consistency_error(json_output, "live_store_error", &error);
            return ExitCode::FAILURE;
        }
    };
    let approval_issues = approval_consistency_issues(&approval_rows, &v1_envelopes);
    let mut disposition_issues = disposition_history_issues(&history);
    disposition_issues.extend(cas_issues);
    // Identity findings (SALSA-2-06 N4a): declared principals, chronology-
    // reconstructed grant actions, producer self-approval, and row
    // transition actors — computed before any telemetry query so they are
    // reported even when Jaeger or the attribution store is unavailable.
    let identity_findings = identity_check::identity_report(&policy, &history, &approval_rows);
    // The three-way digest binding (defect 8, SALSA-2-08): gate = approval
    // = consumption, computed before any telemetry query so the section is
    // reported even when Jaeger or the attribution store is unavailable. A
    // malformed record fails the whole check closed.
    let binding_records: Vec<BindingRecord<'_>> = records
        .iter()
        .map(|record| BindingRecord {
            seq: record.seq,
            envelope: &record.envelope,
        })
        .collect();
    let digest_binding = match check_digest_binding(
        &binding_records,
        &binding_approvals(&approval_rows),
        &consumed_cas,
    ) {
        Ok(report) => report,
        Err(error) => {
            emit_consistency_error(json_output, "invalid_evidence", &error);
            return ExitCode::FAILURE;
        }
    };
    // The credentials section (SALSA-2-13) is global ledger state, not
    // request state; like the approval findings it is computed before any
    // telemetry query so it survives Jaeger unavailability.
    let credentials = match gather_credentials_report(&runtime, &database_url) {
        Ok(report) => report,
        Err(error) => {
            emit_consistency_error(json_output, "live_store_error", &error);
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
            emit_consistency_degraded(
                json_output,
                reason,
                &error,
                &approval_issues,
                &disposition_issues,
                &digest_binding,
                &identity_findings,
                &credentials,
            );
            return ExitCode::FAILURE;
        }
    };
    let report = check_consistency(&envelope, &contracts, &spans, &attributions);
    let clean = report.is_clean()
        && approval_issues.is_empty()
        && disposition_issues.is_empty()
        && digest_binding.is_clean()
        && identity_findings.is_clean()
        && credentials.is_clean();
    if json_output {
        let mut value = serde_json::to_value(&report).expect("consistency report serializes");
        value["approval_issues"] =
            serde_json::to_value(&approval_issues).expect("approval issues serialize");
        value["disposition_issues"] =
            serde_json::to_value(&disposition_issues).expect("disposition issues serialize");
        value["digest_binding"] =
            serde_json::to_value(&digest_binding).expect("digest binding report serializes");
        value["identity"] =
            serde_json::to_value(&identity_findings).expect("identity report serializes");
        value["credentials"] =
            serde_json::to_value(&credentials).expect("credentials report serializes");
        if !clean {
            value["status"] = Value::String("inconsistent".to_owned());
        }
        println!(
            "{}",
            serde_json::to_string(&value).expect("consistency report serializes")
        );
    } else if clean {
        println!(
            "Consistency is clean for {}: {} stages, {} invocations, and {} approval(s) \
             checked; three-way digest binding verified; identity grants verified",
            report.request_id,
            report.stages_checked,
            report.invocations_checked,
            approval_rows.len()
        );
        for note in &digest_binding.informational {
            println!("note: {note}");
        }
        for note in &identity_findings.v0_actor_observations {
            println!("note: {note}");
        }
        for note in &credentials.informational {
            println!("note: {note}");
        }
    } else {
        println!(
            "Consistency check found {} issue(s) for {}:",
            report.issues.len()
                + approval_issues.len()
                + disposition_issues.len()
                + binding_issue_count(&digest_binding)
                + identity_findings.issues.len()
                + credentials.issues.len(),
            report.request_id
        );
        for issue in &report.issues {
            println!("- {}", issue.message());
        }
        for issue in &approval_issues {
            println!("- {issue}");
        }
        for issue in &disposition_issues {
            println!("- {issue}");
        }
        print_binding_issues(&digest_binding, |line| println!("{line}"));
        for issue in &identity_findings.issues {
            println!("- {issue}");
        }
        for issue in &credentials.issues {
            println!("- {issue}");
        }
        for note in &identity_findings.v0_actor_observations {
            println!("note: {note}");
        }
        for note in &credentials.informational {
            println!("note: {note}");
        }
    }
    if clean {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

/// The execution consistency leg (SALSA-2-11 FR12): for one completed
/// execution request, the claimed final result-tree digest must equal the
/// terminal-evidence digest and resolve through a verifying CAS read; a
/// differing successive tree digest requires a valid CAS lineage document.
/// All IO happens here; the checks are the plain-data
/// `consistency::execution` functions.
fn execution_consistency_command(
    request_id: &str,
    json_output: bool,
    database_url: &str,
    records: &[EvidenceRecord],
    envelope: &EvidenceEnvelopeV2,
) -> ExitCode {
    let runtime = match tokio::runtime::Runtime::new() {
        Ok(runtime) => runtime,
        Err(error) => {
            emit_consistency_error(json_output, "runtime_error", &error.to_string());
            return ExitCode::FAILURE;
        }
    };
    let observed = runtime.block_on(async {
        let pool = sqlx::PgPool::connect(database_url)
            .await
            .map_err(|error| format!("factory database connection failed: {error}"))?;
        let store = ArtifactStore::new(pool.clone());
        // The request-scoped final-tree claim, if the execution recorded one.
        let claimed: Option<String> = sqlx::query_scalar(
            "SELECT digest FROM execution_claims \
             WHERE request_id = $1::uuid AND idempotency_key = $2",
        )
        .bind(request_id)
        .bind(RESULT_TREE_CLAIM_KEY)
        .fetch_optional(&pool)
        .await
        .map_err(|error| format!("execution claim query failed: {error}"))?;
        // Verifying CAS read: corruption and absence are both unresolvable.
        let resolves = match &claimed {
            None => None,
            Some(digest) => Some(matches!(store.get(digest).await, Ok(Some(_)))),
        };
        // Post-finalization mutations: later records whose terminal
        // result-tree measure differs from the running predecessor. The
        // lineage candidate is a stage artifact of the mutating record
        // that parses as the three-field lineage JSON shape.
        let mut mutations = Vec::new();
        let mut predecessor = claimed.clone().or_else(|| terminal_result_tree(envelope));
        for record in records.iter().skip(1) {
            let Ok(LatestEnvelope::V2(later)) = LatestEnvelope::parse(&record.envelope) else {
                continue;
            };
            if later.request_type != EvidenceRequestTypeV1::Execute {
                continue;
            }
            let Some(tree) = terminal_result_tree(&later) else {
                continue;
            };
            if Some(&tree) == predecessor.as_ref() {
                continue;
            }
            let mut lineage: Option<Vec<u8>> = None;
            for stage in &later.stages {
                for digest in stage.artifacts.as_deref().unwrap_or_default() {
                    let Ok(Some(artifact)) = store.get(digest).await else {
                        continue;
                    };
                    let Ok(value) = serde_json::from_slice::<Value>(&artifact.content) else {
                        continue;
                    };
                    if value.get("predecessor_digest").is_some()
                        && value.get("successor_digest").is_some()
                    {
                        let matches_successor =
                            value.get("successor_digest").and_then(Value::as_str)
                                == Some(tree.as_str());
                        if lineage.is_none() || matches_successor {
                            lineage = Some(artifact.content.clone());
                        }
                    }
                }
            }
            mutations.push(ResultTreeMutation {
                digest: tree.clone(),
                lineage,
            });
            predecessor = Some(tree);
        }
        pool.close().await;
        Ok::<_, String>((claimed, resolves, mutations))
    });
    let (claimed, resolves, mutations) = match observed {
        Ok(values) => values,
        Err(error) => {
            emit_consistency_error(json_output, "live_store_error", &error);
            return ExitCode::FAILURE;
        }
    };
    let mut report = check_execution(&ExecutionObservation {
        envelope,
        claimed_result_tree: claimed,
        claimed_tree_resolves: resolves,
        mutations: &mutations,
    });
    // SALSA-3-45: a granted resume must chain verifiably. Every
    // review-budget grant in the chain must carry the ratified fixed
    // factor and cite the accepted disposition that authorized it, and
    // the one-grant cap must hold.
    let chain: Vec<EvidenceEnvelopeV2> = records
        .iter()
        .filter_map(|record| {
            serde_json::from_slice::<EvidenceEnvelopeV2>(&record.envelope)
                .ok()
                .filter(|parsed| contracts::declares_v2_shape(&parsed.schema_version))
        })
        .collect();
    report
        .issues
        .extend(consistency::execution::review_budget_grant_issues(&chain));
    if !report.issues.is_empty() {
        report.status = "fail";
    }
    // The credentials section (SALSA-2-13) rides on both consistency legs:
    // publication state is bound to execution requests, and credential
    // defects must surface wherever an operator checks consistency.
    let credentials = match gather_credentials_report(&runtime, database_url) {
        Ok(credentials) => credentials,
        Err(error) => {
            emit_consistency_error(json_output, "live_store_error", &error);
            return ExitCode::FAILURE;
        }
    };
    let clean = report.is_clean() && credentials.is_clean();
    if json_output {
        let mut value =
            serde_json::to_value(&report).expect("execution consistency report serializes");
        value["credentials"] =
            serde_json::to_value(&credentials).expect("credentials report serializes");
        if !clean {
            value["status"] = Value::String("fail".to_owned());
        }
        println!(
            "{}",
            serde_json::to_string(&value).expect("execution consistency report serializes")
        );
    } else if clean {
        println!(
            "Execution consistency is clean for {}: result-tree claim, terminal evidence, \
             and CAS artifact agree",
            report.request_id
        );
        for note in &credentials.informational {
            println!("note: {note}");
        }
    } else {
        println!(
            "Execution consistency check found {} issue(s) for {}:",
            report.issues.len() + credentials.issues.len(),
            report.request_id
        );
        for issue in &report.issues {
            println!("- {}", issue.message());
        }
        for issue in &credentials.issues {
            println!("- {issue}");
        }
        for note in &credentials.informational {
            println!("note: {note}");
        }
    }
    if clean {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

/// Telemetry stores were unreachable: the database-backed approval and
/// disposition findings are still reported alongside the live-store failure
/// classification. The command stays non-zero because complete cross-store
/// consistency could not be established.
#[allow(clippy::too_many_arguments)]
fn emit_consistency_degraded(
    json_output: bool,
    reason: &str,
    message: &str,
    approval_issues: &[String],
    disposition_issues: &[String],
    digest_binding: &DigestBindingReport,
    identity_findings: &identity_check::IdentityReport,
    credentials: &CredentialsReport,
) {
    if json_output {
        println!(
            "{}",
            json!({
                "status": "error",
                "reason": reason,
                "message": message,
                "approval_issues": approval_issues,
                "disposition_issues": disposition_issues,
                "digest_binding": digest_binding,
                "identity": identity_findings,
                "credentials": credentials,
            })
        );
    } else {
        eprintln!("consistency check failed: {message}");
        for issue in approval_issues {
            eprintln!("- {issue}");
        }
        for issue in disposition_issues {
            eprintln!("- {issue}");
        }
        print_binding_issues(digest_binding, |line| eprintln!("{line}"));
        for issue in &identity_findings.issues {
            eprintln!("- {issue}");
        }
        for issue in &credentials.issues {
            eprintln!("- {issue}");
        }
    }
}

/// The number of three-way binding divergences across all three legs.
fn binding_issue_count(report: &DigestBindingReport) -> usize {
    report.gate_issues.len() + report.approval_issues.len() + report.consumption_issues.len()
}

/// Prints every binding issue through `emit`, one `- kind: detail` line
/// each, in gate/approval/consumption leg order.
fn print_binding_issues(report: &DigestBindingReport, emit: impl Fn(String)) {
    for issue in report
        .gate_issues
        .iter()
        .chain(&report.approval_issues)
        .chain(&report.consumption_issues)
    {
        emit(format!("- {}: {}", issue.kind, issue.detail));
    }
}

/// Evidence-only disposition findings over one request's parsed history
/// (SALSA-2-14 N6): malformed linkage identity fields, a broken §4.3
/// seven-step linkage, and escalation-resolving approvals that lack a
/// preceding accepted disposition or bind a digest other than the E2-17
/// planning-history boundary digest.
fn disposition_history_issues(history: &[RequestRecord]) -> Vec<String> {
    let mut issues = Vec::new();
    for (index, record) in history.iter().enumerate() {
        let Some(disposition) = record.envelope.disposition() else {
            continue;
        };
        if !approvals::is_digest(&disposition.artifact_digest) {
            issues.push(format!(
                "disposition resolution at seq {} has a non-canonical artifact digest: {}",
                record.seq, disposition.artifact_digest
            ));
        }
        if !approvals::is_principal(&disposition.author) {
            issues.push(format!(
                "disposition resolution at seq {} has a non-canonical author: {}",
                record.seq, disposition.author
            ));
        }
        if disposition.resolves_evidence_seq == 0 {
            issues.push(format!(
                "disposition resolution at seq {} names a non-positive resolves_evidence_seq",
                record.seq
            ));
        }
        if !is_chain_record_hash(&disposition.resolves_record_hash) {
            issues.push(format!(
                "disposition resolution at seq {} names a malformed resolves_record_hash",
                record.seq
            ));
        }
        if let Err(error) = validate_disposition_linkage(history, index) {
            issues.push(error);
        }
    }
    // Escalation-resolving approvals: grant evidence whose predecessor in
    // this request's history is an escalation or a disposition resolution.
    for (index, record) in history.iter().enumerate() {
        let entries = record.envelope.approvals();
        if entries.is_empty() || index == 0 {
            continue;
        }
        let previous_index = index - 1;
        let previous = &history[previous_index];
        match previous.envelope.outcome_status() {
            OutcomeStatus::Escalated => {
                issues.push(format!(
                    "approval evidence at seq {} resolves the escalation at seq {} without any \
                     disposition resolution record",
                    record.seq, previous.seq
                ));
            }
            OutcomeStatus::Accepted | OutcomeStatus::Rejected
                if previous.envelope.disposition().is_some() =>
            {
                match validate_disposition_linkage(history, previous_index) {
                    Err(_) => issues.push(format!(
                        "approval evidence at seq {} follows the disposition resolution at seq \
                         {} whose linkage is invalid",
                        record.seq, previous.seq
                    )),
                    Ok(_) if previous.envelope.outcome_status() == OutcomeStatus::Rejected => {
                        issues.push(format!(
                            "approval evidence at seq {} follows the rejected disposition at seq \
                             {}; a rejected plan is unapprovable through escalation resolution",
                            record.seq, previous.seq
                        ));
                    }
                    Ok(escalation_index) => {
                        match plan_digest_at_or_before(history, escalation_index) {
                            Err(error) => {
                                issues.push(format!(
                                    "approval evidence at seq {}: {error}",
                                    record.seq
                                ));
                            }
                            Ok(expected) => {
                                for entry in entries {
                                    if entry.approved_digest != expected {
                                        issues.push(format!(
                                        "approval evidence at seq {} binds digest {} but the plan \
                                         digest at the resolved escalation boundary (E2-17) is \
                                         {expected}",
                                        record.seq, entry.approved_digest
                                    ));
                                    }
                                }
                            }
                        }
                    }
                }
            }
            _ => {}
        }
    }
    issues
}

/// CAS-side disposition findings: every disposition artifact must resolve in
/// the store and carry exactly `text/markdown` and operator-authored
/// metadata. A store access failure is a hard error, not an issue.
async fn disposition_cas_issues(
    history: &[RequestRecord],
    store: &ArtifactStore,
) -> Result<Vec<String>, String> {
    let mut issues = Vec::new();
    for record in history {
        let Some(disposition) = record.envelope.disposition() else {
            continue;
        };
        // A non-canonical digest is already reported by the history checks.
        if !approvals::is_digest(&disposition.artifact_digest) {
            continue;
        }
        match store
            .get(&disposition.artifact_digest)
            .await
            .map_err(|error| format!("artifact store query failed: {error}"))?
        {
            None => issues.push(format!(
                "disposition resolution at seq {} cites artifact {} which is not stored",
                record.seq, disposition.artifact_digest
            )),
            Some(artifact) => {
                if artifact.media_type != DISPOSITION_MEDIA_TYPE
                    || artifact.provenance != Provenance::OperatorAuthored
                {
                    issues.push(format!(
                        "disposition artifact {} at seq {} has media type {} and provenance {}, \
                         expected {DISPOSITION_MEDIA_TYPE} and {}",
                        disposition.artifact_digest,
                        record.seq,
                        artifact.media_type,
                        provenance_label(artifact.provenance),
                        provenance_label(Provenance::OperatorAuthored)
                    ));
                }
            }
        }
    }
    Ok(issues)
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
        StageName::Product => Some(include_bytes!("../../../contracts/stages/product.v0.json")),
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
            "no Jaeger spans found for request {request_id}; the endpoint may have run without MAMBO_OTLP_ENDPOINT, or the OpenTelemetry collector may be down"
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
    use orchestration::autonomy::{
        ApprovalPath, PLAN_APPROVAL_GATE, approval_eligibility, plan_grant_envelope,
    };

    use super::{
        ApproveCommand, ArtifactCommand, CheckCommand, Cli, Command, CoverageOutcome,
        DISPOSITION_MEDIA_TYPE, EscalationCommand, EscalationDecision, ImportOutcome,
        LatestEnvelope, PendingEscalation, PendingEscalationsOutput, ProgramCommand, RequestRecord,
        approval_consistency_issues, approve_plan_inner, approve_revoke_inner,
        assert_located_digest, binding_approvals, consumed_digest_cas_map, coverage_report,
        disposition_document, disposition_history_issues, identity_check, import_directory,
        is_artifact_hex_name, parse_request_records, pending_escalations, plan_digest_at_or_before,
        pretty_json, resolve_escalation_inner, revocation_defect, revocation_envelope,
        v1_envelopes, validate_disposition_linkage,
    };
    use super::{
        ChainVerification, execution_consistency_command, get_by_request_id_database_url,
        verify_chain_database_url,
    };
    use approvals::{ApprovalRow, ApprovalState};
    use artifact_store::{ArtifactStore, Provenance, digest};
    use chrono::{DateTime, Utc};
    use clap::{CommandFactory, Parser};
    use consistency::binding::BindingApprovalState;
    use consistency::execution::{RESULT_TREE_CLAIM_KEY, terminal_result_tree};
    use contracts::{
        AcceptanceBasis, Accounting, EvidenceEnvelopeV1, ModelInvocation, OutcomeStatus,
    };
    use evidence::EvidenceStore;
    use gh::persistence::{PublicationRecord, PublicationTarget};
    use gh::publish::{BranchAction, FileDelta, FreshIntent};
    use serde_json::json;
    use sqlx::{PgPool, postgres::PgConnectOptions};
    use std::process::ExitCode;
    use std::{path::PathBuf, str::FromStr};

    #[test]
    fn command_tree_preserves_the_public_inventory_and_alias() {
        let command = Cli::command();
        let root: Vec<_> = command
            .get_subcommands()
            .map(clap::Command::get_name)
            .filter(|name| *name != "help")
            .collect();
        assert_eq!(
            root,
            [
                "version",
                "verify-chain",
                "evidence",
                "approve",
                "execute",
                "check",
                "escalation",
                "migrate",
                "artifact",
                "publish",
                "merge",
                "gh",
                "submit",
                "program",
                "ticket",
                "kill",
                "runs",
                "status",
                "doctor",
                "watch",
            ]
        );
        let submit = command.find_subcommand("submit").unwrap();
        assert!(submit.get_visible_aliases().any(|alias| alias == "plan"));

        let expected = [
            ("approve", &["plan", "prd", "dag", "revoke", "gate"][..]),
            (
                "program",
                &[
                    "show",
                    "publish",
                    "dispatch",
                    "pause",
                    "resume",
                    "amend-edge",
                ],
            ),
            ("merge", &["approve", "review", "revert", "status"]),
            ("artifact", &["put", "get", "import", "coverage"]),
            ("escalation", &["list", "resolve"]),
            ("runs", &["show", "spend"]),
            ("check", &["consistency"]),
            ("ticket", &["lint"]),
            ("gh", &["resolve-credential"]),
        ];
        let mut total = 0;
        for (parent, children) in expected {
            let parent = command.find_subcommand(parent).unwrap();
            let actual: Vec<_> = parent
                .get_subcommands()
                .map(clap::Command::get_name)
                .filter(|name| *name != "help")
                .collect();
            assert_eq!(actual, children);
            total += actual.len();
            for child in parent
                .get_subcommands()
                .filter(|child| child.get_name() != "help")
            {
                assert!(
                    child.get_about().is_some(),
                    "{} lacks about",
                    child.get_name()
                );
                assert!(
                    child.get_long_about().is_some(),
                    "{} {} lacks long_about",
                    parent.get_name(),
                    child.get_name()
                );
            }
        }
        assert_eq!(total, 26);
    }

    #[test]
    fn mixed_mode_parents_and_behavioral_long_help_are_preserved() {
        assert!(Cli::try_parse_from(["mambo", "program", "epic.md"]).is_ok());
        assert!(Cli::try_parse_from(["mambo", "program", "show", REQUEST_ID]).is_ok());
        assert!(Cli::try_parse_from(["mambo", "merge", REQUEST_ID]).is_ok());
        assert!(Cli::try_parse_from(["mambo", "merge", "status"]).is_ok());
        assert!(Cli::try_parse_from(["mambo", "runs"]).is_ok());
        assert!(Cli::try_parse_from(["mambo", "runs", "show", REQUEST_ID]).is_ok());

        let command = Cli::command();
        let long = |parent: &str, child: &str| {
            command
                .find_subcommand(parent)
                .unwrap()
                .find_subcommand(child)
                .unwrap()
                .get_long_about()
                .unwrap()
                .to_string()
        };
        assert!(long("merge", "approve").contains("stale evidence"));
        assert!(long("program", "dispatch").contains("attaches to a driver already in flight"));
        let publish = long("program", "publish");
        assert!(publish.contains("resumes a crash-interrupted publication"));
        assert!(publish.contains("identical factory-authored commit"));
    }

    #[test]
    fn escalation_resolve_shape_and_documented_examples_parse() {
        let mut command = Cli::command();
        let resolve = command
            .find_subcommand_mut("escalation")
            .unwrap()
            .find_subcommand_mut("resolve")
            .unwrap();
        let ids: Vec<_> = resolve.get_arguments().map(clap::Arg::get_id).collect();
        for id in [
            "request_id",
            "decision",
            "approver",
            "disposition_file",
            "summary",
            "grant_review_loops",
            "grant_review_budget",
            "answer_clarifications",
        ] {
            assert!(
                ids.iter().any(|actual| actual.as_str() == id),
                "missing {id}"
            );
        }
        for id in [
            "request_id",
            "decision",
            "approver",
            "disposition_file",
            "summary",
        ] {
            assert!(
                resolve
                    .get_arguments()
                    .find(|arg| arg.get_id() == id)
                    .unwrap()
                    .is_required_set()
            );
        }

        for decision in ["accept", "reject"] {
            assert!(
                Cli::try_parse_from([
                    "mambo",
                    "escalation",
                    "resolve",
                    "123e4567-e89b-12d3-a456-426614174000",
                    "--decision",
                    decision,
                    "--approver",
                    "operator/mario-guerra",
                    "--disposition-file",
                    "./disposition.md",
                    "--summary",
                    "The evidence supports this accountable decision",
                ])
                .is_ok()
            );
        }
        assert!(
            Cli::try_parse_from([
                "mambo",
                "escalation",
                "resolve",
                REQUEST_ID,
                "--decision",
                "defer",
                "--approver",
                "operator/mario-guerra",
                "--disposition-file",
                "./disposition.md",
                "--summary",
                "The evidence supports this accountable decision",
            ])
            .is_err()
        );
    }

    #[test]
    fn publish_target_defaults_to_local_and_refuses_unknowns() {
        // SALSA-3-08: local is the default target (ADR-0010 golden path).
        let default = Cli::try_parse_from(["mambo", "publish", "an-id"]).unwrap();
        assert!(matches!(
            default.command,
            Some(Command::Publish { request_id, target: super::PublishTargetArg::Local, .. })
                if request_id == "an-id"
        ));
        // GitHub remains available by explicit opt-in only.
        let github =
            Cli::try_parse_from(["mambo", "publish", "an-id", "--target", "github"]).unwrap();
        assert!(matches!(
            github.command,
            Some(Command::Publish {
                target: super::PublishTargetArg::Github,
                ..
            })
        ));
        // Exactly one target per invocation; unknown names are refused.
        assert!(Cli::try_parse_from(["mambo", "publish", "an-id", "--target", "gitlab"]).is_err());
        assert!(
            Cli::try_parse_from([
                "mambo", "publish", "an-id", "--target", "local", "--target", "github"
            ])
            .is_err()
        );
    }

    #[test]
    fn publish_dry_run_is_opt_in_and_composes_with_target_and_json() {
        // SALSA-3-06: the default is a real publication.
        let default = Cli::try_parse_from(["mambo", "publish", "an-id"]).unwrap();
        assert!(matches!(
            default.command,
            Some(Command::Publish { dry_run: false, .. })
        ));
        let dry = Cli::try_parse_from([
            "mambo",
            "publish",
            "an-id",
            "--dry-run",
            "--target",
            "github",
            "--json",
        ])
        .unwrap();
        assert!(matches!(
            dry.command,
            Some(Command::Publish {
                dry_run: true,
                json: true,
                target: super::PublishTargetArg::Github,
                ..
            })
        ));
    }

    // -------------------------------------------------------------------
    // SALSA-3-06: the dry-run render matrix over fixed intents.
    // -------------------------------------------------------------------

    fn fresh_intent(target: PublicationTarget) -> super::PublicationIntent {
        let github = target == PublicationTarget::Github;
        super::PublicationIntent::Fresh(Box::new(FreshIntent {
            request_id: uuid::Uuid::from_u128(7),
            target,
            target_identity: if github {
                "octo/widgets".to_owned()
            } else {
                "/srv/targets/widgets.git".to_owned()
            },
            result_tree_digest: format!("sha256:{}", "a".repeat(64)),
            branch: "mambo/00000000-0000-0000-0000-000000000007".to_owned(),
            pinned_base: "b".repeat(40),
            action: BranchAction::Push,
            delta: FileDelta {
                adds: vec!["src/new.rs".to_owned()],
                modifies: vec!["README.md".to_owned()],
                deletes: vec!["old.txt".to_owned()],
            },
            commit_message: "MAMBO publication\n\nrequest: 7".to_owned(),
            pr_title: github.then(|| "TICKET-1: a title".to_owned()),
            pr_body: github.then(|| "Automated publication body".to_owned()),
            evidence_comment: "<!-- marker -->\nenvelope".to_owned(),
        }))
    }

    #[test]
    fn dry_run_json_renders_the_full_github_intent() {
        let value = super::publication_intent_json(&fresh_intent(PublicationTarget::Github));
        assert_eq!(value["status"], "dry-run");
        assert_eq!(value["mode"], "would-publish");
        assert_eq!(value["request_id"], "00000000-0000-0000-0000-000000000007");
        assert_eq!(value["target"], "github");
        assert_eq!(value["target_identity"], "octo/widgets");
        assert_eq!(
            value["result_tree_digest"],
            format!("sha256:{}", "a".repeat(64))
        );
        assert_eq!(
            value["branch"],
            "mambo/00000000-0000-0000-0000-000000000007"
        );
        assert_eq!(value["pinned_base"], "b".repeat(40));
        assert_eq!(value["branch_action"], "push");
        assert_eq!(value["adopted_head_sha"], serde_json::Value::Null);
        assert_eq!(value["delta"]["adds"], json!(["src/new.rs"]));
        assert_eq!(value["delta"]["modifies"], json!(["README.md"]));
        assert_eq!(value["delta"]["deletes"], json!(["old.txt"]));
        assert_eq!(value["commit_message"], "MAMBO publication\n\nrequest: 7");
        assert_eq!(value["pr_title"], "TICKET-1: a title");
        assert_eq!(value["pr_body"], "Automated publication body");
        assert_eq!(value["evidence_comment"], "<!-- marker -->\nenvelope");
    }

    #[test]
    fn dry_run_json_renders_local_intent_and_adoption() {
        let mut intent = fresh_intent(PublicationTarget::Local);
        if let super::PublicationIntent::Fresh(fresh) = &mut intent {
            fresh.action = BranchAction::Adopt {
                head_sha: "c".repeat(40),
            };
        }
        let value = super::publication_intent_json(&intent);
        assert_eq!(value["target"], "local");
        assert_eq!(value["target_identity"], "/srv/targets/widgets.git");
        assert_eq!(value["branch_action"], "adopt");
        assert_eq!(value["adopted_head_sha"], "c".repeat(40));
        assert_eq!(value["pr_title"], serde_json::Value::Null);
        assert_eq!(value["pr_body"], serde_json::Value::Null);
    }

    #[test]
    fn dry_run_json_renders_replay_of_the_durable_record() {
        let intent = super::PublicationIntent::Replay {
            record: PublicationRecord {
                request_id: uuid::Uuid::from_u128(7),
                result_tree_digest: format!("sha256:{}", "a".repeat(64)),
                branch: "mambo/00000000-0000-0000-0000-000000000007".to_owned(),
                head_sha: "d".repeat(40),
                target: PublicationTarget::Github,
                pr_number: Some(12),
                pr_url: Some("https://example.invalid/pr/12".to_owned()),
                comment_id: Some(99),
                created_at: Utc::now(),
            },
        };
        let value = super::publication_intent_json(&intent);
        assert_eq!(value["status"], "dry-run");
        assert_eq!(value["mode"], "would-adopt");
        assert_eq!(value["head_sha"], "d".repeat(40));
        assert_eq!(value["pr_number"], 12);
        assert_eq!(value["pr_url"], "https://example.invalid/pr/12");
        assert_eq!(value["comment_id"], 99);
    }

    #[test]
    fn dry_run_text_states_rehearsal_and_renders_every_fact() {
        let text = super::publication_intent_text(&fresh_intent(PublicationTarget::Github));
        assert!(text.starts_with("Dry-run: rehearsed publication of request"));
        assert!(text.contains("nothing was published"));
        assert!(text.contains("Target: github (octo/widgets)"));
        assert!(text.contains(&format!(
            "Branch: mambo/00000000-0000-0000-0000-000000000007 from pinned base {}",
            "b".repeat(40)
        )));
        assert!(text.contains("Action: would push a new commit"));
        assert!(text.contains(&format!("Result tree: sha256:{}", "a".repeat(64))));
        assert!(text.contains("File delta: 1 added, 1 modified, 1 deleted"));
        assert!(text.contains("  A src/new.rs"));
        assert!(text.contains("  M README.md"));
        assert!(text.contains("  D old.txt (declared)"));
        assert!(text.contains("Commit message:\n  MAMBO publication"));
        assert!(text.contains("Draft PR title: TICKET-1: a title"));
        assert!(text.contains("resolved at publish time"));
        assert!(text.contains("Evidence comment (posted on the draft PR):"));
        // GitHub intents carry no local review instructions.
        assert!(!text.contains("git merge --no-ff"));
    }

    #[test]
    fn dry_run_text_for_local_targets_includes_review_instructions() {
        let text = super::publication_intent_text(&fresh_intent(PublicationTarget::Local));
        assert!(text.contains("Target: local (/srv/targets/widgets.git)"));
        assert!(text.contains(
            "Evidence envelope (pass --write-envelope <path> on a real publish to save to disk):"
        ));
        assert!(text.contains("git diff main...mambo/00000000-0000-0000-0000-000000000007"));
        assert!(text.contains("git fetch /srv/targets/widgets.git"));
        assert!(text.contains("mambo merge <request-id>"));
        assert!(!text.contains("Draft PR"));
    }

    #[test]
    fn write_local_envelope_is_opt_in() {
        let facts = super::PublicationFacts {
            record: PublicationRecord {
                request_id: uuid::Uuid::from_u128(7),
                result_tree_digest: format!("sha256:{}", "a".repeat(64)),
                branch: "mambo/00000000-0000-0000-0000-000000000007".to_owned(),
                head_sha: "d".repeat(40),
                target: PublicationTarget::Local,
                pr_number: None,
                pr_url: None,
                comment_id: None,
                created_at: Utc::now(),
            },
            reused: false,
            envelope_markdown: Some("# Evidence\n".to_owned()),
        };
        assert_eq!(super::write_local_envelope(&facts, None).unwrap(), None);

        let dest =
            std::env::temp_dir().join(format!("mambo-envelope-opt-in-{}.md", uuid::Uuid::new_v4()));
        let written = super::write_local_envelope(&facts, Some(&dest)).unwrap();
        assert_eq!(written.as_deref(), Some(dest.as_path()));
        assert_eq!(std::fs::read_to_string(&dest).unwrap(), "# Evidence\n");
        let _ = std::fs::remove_file(&dest);
    }

    #[test]
    fn dry_run_text_for_replay_states_adoption() {
        let intent = super::PublicationIntent::Replay {
            record: PublicationRecord {
                request_id: uuid::Uuid::from_u128(7),
                result_tree_digest: format!("sha256:{}", "a".repeat(64)),
                branch: "mambo/00000000-0000-0000-0000-000000000007".to_owned(),
                head_sha: "d".repeat(40),
                target: PublicationTarget::Local,
                pr_number: None,
                pr_url: None,
                comment_id: None,
                created_at: Utc::now(),
            },
        };
        let text = super::publication_intent_text(&intent);
        assert!(text.starts_with("Dry-run: request"));
        assert!(text.contains("already published"));
        assert!(text.contains("would adopt the existing publication and change nothing"));
        assert!(text.contains(&format!(
            "Branch: mambo/00000000-0000-0000-0000-000000000007 at {}",
            "d".repeat(40)
        )));
        assert!(!text.contains("Draft PR"));
    }

    #[test]
    fn parses_artifact_import_and_coverage_commands() {
        let import = Cli::try_parse_from(["mambo", "artifact", "import", "/tmp/legacy"]).unwrap();
        assert!(matches!(
            import.command,
            Some(Command::Artifact {
                command: ArtifactCommand::Import { dir }
            }) if dir == "/tmp/legacy"
        ));
        let coverage = Cli::try_parse_from(["mambo", "artifact", "coverage"]).unwrap();
        assert!(matches!(
            coverage.command,
            Some(Command::Artifact {
                command: ArtifactCommand::Coverage
            })
        ));
        assert!(Cli::try_parse_from(["mambo", "artifact", "import"]).is_err());
    }

    #[test]
    fn kill_command_forms_are_enforced_at_parse_time() {
        let single =
            Cli::try_parse_from(["mambo", "kill", "0193e5a0-0000-7000-8000-000000000000"]).unwrap();
        assert!(matches!(
            single.command,
            Some(Command::Kill {
                request_id: Some(id),
                all: false,
                yes: false,
            }) if id == "0193e5a0-0000-7000-8000-000000000000"
        ));
        let all = Cli::try_parse_from(["mambo", "kill", "--all", "--yes"]).unwrap();
        assert!(matches!(
            all.command,
            Some(Command::Kill {
                request_id: None,
                all: true,
                yes: true,
            })
        ));
        // --all without --yes and --yes without --all parse; the runtime
        // refuses both before doing any work (boolean flags carry a default
        // value, so clap's requires/conflicts cannot police them).
        assert!(Cli::try_parse_from(["mambo", "kill", "--all"]).is_ok());
        assert!(Cli::try_parse_from(["mambo", "kill", "--yes", "some-id"]).is_ok());
        // A bare kill and a request id combined with --all are malformed.
        assert!(Cli::try_parse_from(["mambo", "kill"]).is_err());
        assert!(Cli::try_parse_from(["mambo", "kill", "some-id", "--all"]).is_err());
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
        let database = format!("mambo_cli_{label}_test_{}_{}", std::process::id(), suffix);
        let maintenance = PgPool::connect_with(isolated_options(
            "MAMBO_TEST_ADMIN_DATABASE_URL",
            "postgres",
        ))
        .await
        .unwrap();
        sqlx::raw_sql(&format!("CREATE DATABASE {database} OWNER factory_migrate"))
            .execute(&maintenance)
            .await
            .unwrap();
        let migrator = PgPool::connect_with(isolated_options(
            "MAMBO_TEST_MIGRATE_DATABASE_URL",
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
            "../../artifact-store/migrations/0002_operator_provenance.sql"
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
        sqlx::raw_sql(include_str!(
            "../../intake/migrations/0001_intake_records.sql"
        ))
        .execute(&migrator)
        .await
        .unwrap();
        sqlx::raw_sql(include_str!(
            "../../intake/migrations/0002_declared_ticket_path.sql"
        ))
        .execute(&migrator)
        .await
        .unwrap();
        sqlx::raw_sql(include_str!(
            "../../orchestration/migrations/0002_execution_dispatches.sql"
        ))
        .execute(&migrator)
        .await
        .unwrap();
        sqlx::raw_sql(include_str!(
            "../../gh/migrations/0001_credential_audit.sql"
        ))
        .execute(&migrator)
        .await
        .unwrap();
        sqlx::raw_sql(include_str!(
            "../../gh/migrations/0002_publication_target.sql"
        ))
        .execute(&migrator)
        .await
        .unwrap();
        sqlx::raw_sql(include_str!(
            "../../run-state/migrations/0001_run_state.sql"
        ))
        .execute(&migrator)
        .await
        .unwrap();
        migrator.close().await;
        let writer = PgPool::connect_with(isolated_options(
            "MAMBO_TEST_WRITER_DATABASE_URL",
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

    /// The execution consistency leg through the CLI path (SALSA-2-11
    /// AC6/M6): seeds a real evidence chain, claims table, and CAS in a
    /// disposable database, then drives `execution_consistency_command`
    /// end to end — clean when claim, terminal measure, test-stage
    /// artifact, and CAS bytes agree; non-zero when the claim is missing.
    #[test]
    #[ignore = "requires explicit disposable PostgreSQL credentials; never targets the factory database"]
    fn execution_consistency_cli_validates_result_tree_bindings_end_to_end() {
        use orchestration::execution::machine::{
            CompletedStageRecord, EnvelopeIdentity, ExecStage, NamedDigest, TerminalOutcome,
            build_terminal_envelope,
        };

        fn execution_stage(
            stage: ExecStage,
            verdict: contracts::StageVerdict,
            artifacts: Vec<NamedDigest>,
            input: &str,
        ) -> CompletedStageRecord {
            let probabilistic = stage != ExecStage::Test;
            CompletedStageRecord {
                stage,
                stage_id: uuid::Uuid::now_v7(),
                attempt: 1,
                verdict,
                started_at: DateTime::parse_from_rfc3339("2026-11-21T10:00:00Z")
                    .unwrap()
                    .with_timezone(&Utc),
                ended_at: DateTime::parse_from_rfc3339("2026-11-21T10:01:00Z")
                    .unwrap()
                    .with_timezone(&Utc),
                inputs: vec![NamedDigest::new("ticket.v1", input)],
                artifacts,
                invocations: if probabilistic {
                    vec![ModelInvocation {
                        provider: "fake-provider".to_owned(),
                        model: "fake-model".to_owned(),
                        input_tokens: 10,
                        cached_input_tokens: None,
                        output_tokens: 5,
                        cost_usd: Some(0.01),
                        accounting: Accounting::GatewayMetered,
                        imputation_method: None,
                    }]
                } else {
                    Vec::new()
                },
                performer: probabilistic.then(|| "fake-model".to_owned()),
                measures: vec![],
            }
        }

        let writer_url_env =
            std::env::var("MAMBO_TEST_WRITER_DATABASE_URL").expect("explicit writer URL");
        let database = format!(
            "mambo_cli_execution_test_{}_{}",
            std::process::id(),
            uuid::Uuid::now_v7().simple()
        );
        let (base, _) = writer_url_env
            .rsplit_once('/')
            .expect("writer URL has a database path");
        let writer_url = format!("{base}/{database}");

        let runtime = tokio::runtime::Runtime::new().unwrap();
        let clean_request = uuid::Uuid::now_v7();
        let broken_request = uuid::Uuid::now_v7();
        let seeded_digest = runtime.block_on(async {
            let maintenance = PgPool::connect_with(isolated_options(
                "MAMBO_TEST_ADMIN_DATABASE_URL",
                "postgres",
            ))
            .await
            .unwrap();
            sqlx::raw_sql(&format!("CREATE DATABASE {database} OWNER factory_migrate"))
                .execute(&maintenance)
                .await
                .unwrap();
            maintenance.close().await;
            let migrator = PgPool::connect_with(isolated_options(
                "MAMBO_TEST_MIGRATE_DATABASE_URL",
                &database,
            ))
            .await
            .unwrap();
            for migration in [
                include_str!("../../artifact-store/migrations/0001_artifact_store.sql"),
                include_str!("../../evidence/migrations/0001_evidence_store.sql"),
                include_str!("../../orchestration/migrations/0001_execution_state.sql"),
                // SALSA-2-13: the execution consistency leg now carries a
                // credentials section, which reads the credential audit
                // and publication tables (the real CLI migrates them via
                // the same registry).
                include_str!("../../gh/migrations/0001_credential_audit.sql"),
                include_str!("../../gh/migrations/0002_publication_target.sql"),
            ] {
                sqlx::raw_sql(migration).execute(&migrator).await.unwrap();
            }
            migrator.close().await;

            let writer = PgPool::connect_with(isolated_options(
                "MAMBO_TEST_WRITER_DATABASE_URL",
                &database,
            ))
            .await
            .unwrap();
            let store = ArtifactStore::new(writer.clone());
            let tree_digest = store
                .put(
                    b"canonical result tree tar bytes",
                    "application/x-tar",
                    Provenance::Factory,
                )
                .await
                .unwrap();
            let report_digest = store
                .put(
                    br#"{"schema_version":"test-report.v2"}"#,
                    "application/json",
                    Provenance::Factory,
                )
                .await
                .unwrap();
            let patch_digest = store
                .put(
                    b"patch bundle bytes",
                    "application/octet-stream",
                    Provenance::Factory,
                )
                .await
                .unwrap();
            let ticket_digest = store
                .put(b"## Ticket 0", "text/markdown", Provenance::Factory)
                .await
                .unwrap();

            let evidence = EvidenceStore::new(writer.clone());
            for (request_id, with_claim) in [(clean_request, true), (broken_request, false)] {
                let identity = EnvelopeIdentity {
                    request_id,
                    planning_request_id: uuid::Uuid::now_v7(),
                    workflow_version: "execution-workflow.v1".to_owned(),
                    policy_version: "policy.v1".to_owned(),
                    target_refs: vec![format!("mario-guerra/mambo@{}", "a".repeat(40))],
                    risk_tier: contracts::RiskTier::T2,
                    budget_usd: 15.0,
                    binding_measures: vec![
                        format!("admission.decomposition_digest={ticket_digest}"),
                        "admission.ticket_index=0".to_owned(),
                        format!("admission.ticket_digest={ticket_digest}"),
                    ],
                    consumption: None,
                };
                let stages = [
                    execution_stage(
                        ExecStage::Code,
                        contracts::StageVerdict::Report,
                        vec![NamedDigest::new("patch.v1", &patch_digest)],
                        &ticket_digest,
                    ),
                    execution_stage(
                        ExecStage::Test,
                        contracts::StageVerdict::Pass,
                        vec![
                            NamedDigest::new("test-report.v2", &report_digest),
                            NamedDigest::new("result-tree.v1", &tree_digest),
                        ],
                        &ticket_digest,
                    ),
                ];
                let envelope = build_terminal_envelope(
                    &identity,
                    &stages,
                    &TerminalOutcome::Converged {
                        result_tree_digest: tree_digest.clone(),
                    },
                );
                // The built envelope must survive the evidence store's
                // declared-v2 coded validation — the production append path.
                evidence
                    .append(&serde_json::to_vec(&envelope).unwrap())
                    .await
                    .unwrap();
                if with_claim {
                    sqlx::query(
                        "INSERT INTO execution_claims (request_id, idempotency_key, digest) \
                         VALUES ($1::uuid, $2, $3)",
                    )
                    .bind(request_id.to_string())
                    .bind(RESULT_TREE_CLAIM_KEY)
                    .bind(&tree_digest)
                    .execute(&writer)
                    .await
                    .unwrap();
                }
            }
            writer.close().await;
            tree_digest
        });

        // The appended execute records keep the evidence hash chain valid
        // (AC6's `mambo verify-chain` leg).
        match verify_chain_database_url(&writer_url).unwrap() {
            ChainVerification::Clean {
                records_checked, ..
            } => assert_eq!(records_checked, 2),
            ChainVerification::Broken(broken) => {
                panic!("chain must verify over execute records: {broken:?}")
            }
        }

        // Clean request: claim, terminal measure, test-stage artifact, and
        // CAS bytes all agree — exit success.
        let clean_id = clean_request.to_string();
        let records = get_by_request_id_database_url(&writer_url, &clean_id).unwrap();
        let LatestEnvelope::V2(envelope) = LatestEnvelope::parse(&records[0].envelope).unwrap()
        else {
            panic!("seeded record is declared v2");
        };
        assert_eq!(terminal_result_tree(&envelope), Some(seeded_digest));
        let code = execution_consistency_command(&clean_id, true, &writer_url, &records, &envelope);
        assert_eq!(format!("{code:?}"), format!("{:?}", ExitCode::SUCCESS));

        // Broken request: accepted outcome without the request-scoped
        // result-tree claim — the CLI exits non-zero.
        let broken_id = broken_request.to_string();
        let records = get_by_request_id_database_url(&writer_url, &broken_id).unwrap();
        let LatestEnvelope::V2(envelope) = LatestEnvelope::parse(&records[0].envelope).unwrap()
        else {
            panic!("seeded record is declared v2");
        };
        let code =
            execution_consistency_command(&broken_id, true, &writer_url, &records, &envelope);
        assert_eq!(format!("{code:?}"), format!("{:?}", ExitCode::FAILURE));

        runtime.block_on(async {
            let maintenance = PgPool::connect_with(isolated_options(
                "MAMBO_TEST_ADMIN_DATABASE_URL",
                "postgres",
            ))
            .await
            .unwrap();
            sqlx::raw_sql(&format!("DROP DATABASE {database} WITH (FORCE)"))
                .execute(&maintenance)
                .await
                .unwrap();
            maintenance.close().await;
        });
    }

    fn scratch_directory(label: &str) -> PathBuf {
        let suffix = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = std::env::temp_dir().join(format!(
            "mambo-cli-{label}-{}-{}",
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
        let put = Cli::try_parse_from(["mambo", "artifact", "put", "input.bin"]).unwrap();
        assert!(matches!(
            put.command,
            Some(Command::Artifact {
                command: ArtifactCommand::Put { media_type, .. }
            }) if media_type == "application/octet-stream"
        ));
        assert!(
            Cli::try_parse_from(["mambo", "artifact", "get", "sha256:abc", "-o", "output.bin"])
                .is_ok()
        );
        assert!(
            Cli::try_parse_from([
                "mambo",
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
        let path = std::env::temp_dir().join(format!("mambo-cli-test-{}", std::process::id()));
        std::fs::write(&path, b"original").unwrap();
        assert!(std::fs::File::create_new(&path).is_err());
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn parses_all_evidence_modes() {
        for mode in [None, Some("--raw"), Some("--hash"), Some("--verify")] {
            let mut arguments = vec!["mambo", "evidence", "01900000-0000-7000-8000-000000000001"];
            arguments.extend(mode);
            assert!(Cli::try_parse_from(arguments).is_ok());
        }
    }

    #[test]
    fn raw_and_hash_modes_conflict() {
        assert!(
            Cli::try_parse_from([
                "mambo",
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
            "mambo",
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
        let cli = Cli::try_parse_from(["mambo", "verify-chain", "--json"]);
        assert!(cli.is_ok());
    }

    #[test]
    fn parses_plan_approval_and_revocation() {
        let cli = Cli::try_parse_from([
            "mambo",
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
            "mambo",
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
            "mambo",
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
            Cli::try_parse_from(["mambo", "approve", "revoke", "x"]).is_err(),
            "--by is required"
        );
    }

    /// SALSA-3-24: `execute` and `approve gate` take only the planning
    /// request id (plus operator context) — no member index, digest, gate,
    /// or approval-id override is accepted.
    #[test]
    fn parses_execute_and_gate_without_identity_overrides() {
        let id = "01900000-0000-7000-8000-000000000001";
        let execute = Cli::try_parse_from(["mambo", "execute", id]).expect("execute parses");
        assert!(matches!(
            execute.command,
            Some(Command::Execute { request_id, no_watch: false, retry: false }) if request_id == id
        ));
        let no_watch = Cli::try_parse_from(["mambo", "execute", id, "--no-watch"]).unwrap();
        assert!(matches!(
            no_watch.command,
            Some(Command::Execute { no_watch: true, .. })
        ));
        let retry = Cli::try_parse_from(["mambo", "execute", id, "--retry"]).unwrap();
        assert!(matches!(
            retry.command,
            Some(Command::Execute {
                retry: true,
                no_watch: false,
                ..
            })
        ));
        for forbidden in [
            ["mambo", "execute", id, "--ticket-index", "1"].as_slice(),
            ["mambo", "execute", id, "--digest", "sha256:aa"].as_slice(),
            ["mambo", "execute", id, "--approval-id", "x"].as_slice(),
            ["mambo", "execute", id, "extra-positional"].as_slice(),
        ] {
            assert!(
                Cli::try_parse_from(forbidden.iter().copied()).is_err(),
                "override must be rejected: {forbidden:?}"
            );
        }
        let gate = Cli::try_parse_from([
            "mambo",
            "approve",
            "gate",
            id,
            "--approver",
            "operator/mario",
        ])
        .expect("gate approval parses");
        assert!(matches!(
            gate.command,
            Some(Command::Approve {
                command: ApproveCommand::Gate { request_id, approver }
            }) if request_id == id && approver == "operator/mario"
        ));
        assert!(
            Cli::try_parse_from(["mambo", "approve", "gate", id]).is_err(),
            "--approver is required"
        );
        for forbidden in [
            [
                "mambo",
                "approve",
                "gate",
                id,
                "--approver",
                "o/m",
                "--gate",
                "g",
            ]
            .as_slice(),
            [
                "mambo",
                "approve",
                "gate",
                id,
                "--approver",
                "o/m",
                "--digest",
                "d",
            ]
            .as_slice(),
        ] {
            assert!(
                Cli::try_parse_from(forbidden.iter().copied()).is_err(),
                "override must be rejected: {forbidden:?}"
            );
        }
    }

    /// The submission verb is `submit` (the command drives the full
    /// pipeline, not just planning); `plan` stays as a visible alias so
    /// existing scripts keep working, with identical arguments.
    #[test]
    fn parses_submit_with_plan_as_alias() {
        for verb in ["submit", "plan"] {
            let cli = Cli::try_parse_from([
                "mambo",
                verb,
                "docs/tickets/T.md",
                "--path",
                "docs/a.md",
                "--budget-usd",
                "2.5",
                "--no-watch",
            ])
            .expect("submission verb parses");
            assert!(matches!(
                cli.command,
                Some(Command::Submit { ticket_file, paths, budget_usd: Some(budget), no_watch: true })
                    if ticket_file == "docs/tickets/T.md"
                        && paths == vec!["docs/a.md".to_owned()]
                        && (budget - 2.5).abs() < f64::EPSILON
            ));
        }
    }

    const REQUEST_ID: &str = "01900000-0000-7000-8000-000000000001";

    /// A manufactured identity policy for tests: two operators with the
    /// full operator grant set, one approve-only operator, one
    /// revoke-and-resolve-only operator, and agents without any approval
    /// grants. Tests never depend on the live repository config.
    fn test_policy() -> identity::IdentityPolicy {
        identity::IdentityPolicy::from_toml_str(
            r#"
version = 1

[[principals]]
id = "operator/mario"
kind = "operator"
description = "test operator"
roles = ["operator"]

[[principals]]
id = "operator/sam"
kind = "operator"
description = "second test operator"
roles = ["operator"]

[[principals]]
id = "operator/approve-only"
kind = "operator"
description = "operator granted approve but not resolve-escalation"
roles = ["approver"]

[[principals]]
id = "agent/architect"
kind = "agent"
description = "plan-producing agent without approval grants"
roles = ["agent"]

[[roles]]
name = "operator"
actions = ["approve", "revoke", "resolve-escalation"]

[[roles]]
name = "approver"
actions = ["approve"]

[[roles]]
name = "agent"
actions = ["append-evidence"]
"#,
        )
        .expect("test policy loads")
    }

    fn record_hash_fixture(index: u8) -> String {
        format!("{index:x}").repeat(64)
    }

    fn history_record(seq: i64, envelope: LatestEnvelope) -> RequestRecord {
        RequestRecord {
            seq,
            record_hash: record_hash_fixture(u8::try_from(seq).unwrap()),
            envelope,
        }
    }

    fn escalated_outcome() -> String {
        r#"{"status":"escalated","escalation":{"gate":"happy-gate","iterations":3,"defects":["DEFECT: missing retry policy"]}}"#
            .to_owned()
    }

    /// A declared-v2 disposition-resolution envelope parsed as the CLI sees it.
    fn v2_resolution(
        status: &str,
        basis: &str,
        resolves_seq: u64,
        resolves_hash: &str,
    ) -> LatestEnvelope {
        let digest = plan_digest_fixture(0xf);
        let bytes = format!(
            r#"{{"schema_version":"evidence-envelope.v2","request_id":"{REQUEST_ID}","request_type":"plan","provenance":{{"workflow_version":"test","policy_version":"test"}},"stages":[],"policy":{{"risk_tier":"T0","decisions":[]}},"economics":{{"model_cost_usd":0.0,"budget_utilization":0.0}},"outcome":{{"status":"{status}",{basis}"disposition":{{"artifact_digest":"{digest}","author":"operator/mario","resolves_evidence_seq":{resolves_seq},"resolves_record_hash":"{resolves_hash}"}}}}}}"#
        );
        LatestEnvelope::parse(bytes.as_bytes()).expect("v2 fixture parses")
    }

    fn accepted_resolution(resolves_seq: u64, resolves_hash: &str) -> LatestEnvelope {
        v2_resolution(
            "accepted",
            r#""acceptance_basis":["human-verdict"],"#,
            resolves_seq,
            resolves_hash,
        )
    }

    fn rejected_resolution(resolves_seq: u64, resolves_hash: &str) -> LatestEnvelope {
        v2_resolution("rejected", "", resolves_seq, resolves_hash)
    }

    /// Planning record (architect digest A) at seq 1 then its escalation at
    /// seq 2 — the canonical pre-resolution history.
    fn escalated_history() -> Vec<RequestRecord> {
        vec![
            history_record(
                1,
                v0_latest(
                    &v0_stage(
                        1,
                        "architect",
                        &format!(r#"["{}"]"#, plan_digest_fixture(0xa)),
                    ),
                    r#"{"status":"pending"}"#,
                ),
            ),
            history_record(2, v0_latest("", &escalated_outcome())),
        ]
    }

    #[test]
    fn approval_eligibility_preserves_pending_and_gates_escalations_on_dispositions() {
        let pending = vec![history_record(1, v0_latest("", r#"{"status":"pending"}"#))];
        assert!(matches!(
            approval_eligibility(REQUEST_ID, &pending, false),
            Ok(ApprovalPath::Pending)
        ));
        assert!(matches!(
            approval_eligibility(REQUEST_ID, &pending, true),
            Ok(ApprovalPath::Pending)
        ));

        // A bare escalation is never approvable: without the flag the old
        // message is kept; with the flag the operator is pointed at the
        // resolve command.
        let escalated = escalated_history();
        let unresolved = approval_eligibility(REQUEST_ID, &escalated, false)
            .expect_err("escalation resolution must be explicit");
        assert!(unresolved.contains("expected pending"));
        let no_disposition = approval_eligibility(REQUEST_ID, &escalated, true)
            .expect_err("a bare --resolve-escalation no longer suffices");
        assert!(no_disposition.contains(&format!("mambo escalation resolve {REQUEST_ID}")));

        // An accepted, validly linked disposition resolution approves only
        // with the flag.
        let mut resolved = escalated_history();
        resolved.push(history_record(
            3,
            accepted_resolution(2, &record_hash_fixture(2)),
        ));
        assert!(matches!(
            approval_eligibility(REQUEST_ID, &resolved, true),
            Ok(ApprovalPath::ResolvedEscalation {
                escalation_index: 1
            })
        ));
        let implicit = approval_eligibility(REQUEST_ID, &resolved, false)
            .expect_err("resolved escalations still require the explicit flag");
        assert!(implicit.contains("--resolve-escalation"));

        // A rejected disposition stays unapprovable through this path.
        let mut rejected = escalated_history();
        rejected.push(history_record(
            3,
            rejected_resolution(2, &record_hash_fixture(2)),
        ));
        let error = approval_eligibility(REQUEST_ID, &rejected, true)
            .expect_err("rejected disposition is unapprovable");
        assert!(error.contains("rejected"));

        // A broken linkage fails closed even with the flag.
        let mut tampered = escalated_history();
        tampered.push(history_record(
            3,
            accepted_resolution(2, &record_hash_fixture(9)),
        ));
        let error = approval_eligibility(REQUEST_ID, &tampered, true)
            .expect_err("hash mismatch fails closed");
        assert!(error.contains("record hash"));

        // Terminal outcomes without a disposition stay unapprovable.
        for outcome in [
            r#"{"status":"accepted","acceptance_basis":["human-verdict"]}"#,
            r#"{"status":"rejected"}"#,
            r#"{"status":"abandoned"}"#,
        ] {
            let history = vec![history_record(1, v0_latest("", outcome))];
            let error = approval_eligibility(REQUEST_ID, &history, true)
                .expect_err("terminal non-escalated outcome must remain unapprovable");
            assert!(error.contains("expected pending or an accepted disposition resolution"));
        }
    }

    #[test]
    fn disposition_linkage_follows_the_seven_fail_closed_steps() {
        // Valid: accepted resolution immediately after its escalation.
        let mut history = escalated_history();
        history.push(history_record(
            3,
            accepted_resolution(2, &record_hash_fixture(2)),
        ));
        assert_eq!(validate_disposition_linkage(&history, 2), Ok(1));

        // (1) Missing resolved record.
        let mut missing = escalated_history();
        missing.push(history_record(
            3,
            accepted_resolution(9, &record_hash_fixture(2)),
        ));
        assert!(
            validate_disposition_linkage(&missing, 2)
                .unwrap_err()
                .contains("not a record of this request")
        );

        // (2) Hash mismatch.
        let mut mismatch = escalated_history();
        mismatch.push(history_record(
            3,
            accepted_resolution(2, &record_hash_fixture(7)),
        ));
        assert!(
            validate_disposition_linkage(&mismatch, 2)
                .unwrap_err()
                .contains("record hash")
        );

        // (4) Non-escalated source record.
        let mut nonescalated = vec![history_record(1, v0_latest("", r#"{"status":"pending"}"#))];
        nonescalated.push(history_record(
            2,
            accepted_resolution(1, &record_hash_fixture(1)),
        ));
        assert!(
            validate_disposition_linkage(&nonescalated, 1)
                .unwrap_err()
                .contains("rather than escalated")
        );

        // (5)+(6) Intervening record makes the disposition stale/ambiguous.
        let mut intervening = escalated_history();
        intervening.push(history_record(3, v0_latest("", r#"{"status":"pending"}"#)));
        intervening.push(history_record(
            4,
            accepted_resolution(2, &record_hash_fixture(2)),
        ));
        assert!(
            validate_disposition_linkage(&intervening, 3)
                .unwrap_err()
                .contains("immediately follow")
        );

        // (7) Verdict-shape rules: accepted must rest on a human verdict and
        // rejected must not claim one.
        let mut unbased = escalated_history();
        unbased.push(history_record(
            3,
            v2_resolution("accepted", "", 2, &record_hash_fixture(2)),
        ));
        assert!(
            validate_disposition_linkage(&unbased, 2)
                .unwrap_err()
                .contains("human verdict")
        );
        let mut contradictory = escalated_history();
        contradictory.push(history_record(
            3,
            v2_resolution(
                "rejected",
                r#""acceptance_basis":["human-verdict"],"#,
                2,
                &record_hash_fixture(2),
            ),
        ));
        assert!(
            validate_disposition_linkage(&contradictory, 2)
                .unwrap_err()
                .contains("human-verdict")
        );

        // A non-disposition record is not linkable at all.
        assert!(
            validate_disposition_linkage(&history, 1)
                .unwrap_err()
                .contains("not a disposition-resolution record")
        );
    }

    #[test]
    fn plan_digest_boundary_honors_e2_17() {
        // The last plan-producing record at or before the escalation wins.
        let architect = plan_digest_fixture(0xa);
        let revised = plan_digest_fixture(0xb);
        let history = vec![
            history_record(
                1,
                v0_latest(
                    &v0_stage(1, "architect", &format!(r#"["{architect}"]"#)),
                    r#"{"status":"pending"}"#,
                ),
            ),
            history_record(
                2,
                v0_latest(
                    &v0_stage(2, "revise", &format!(r#"["{revised}"]"#)),
                    r#"{"status":"pending"}"#,
                ),
            ),
            history_record(3, v0_latest("", &escalated_outcome())),
        ];
        assert_eq!(plan_digest_at_or_before(&history, 2).unwrap(), revised);

        // A digest appearing only after the boundary never qualifies.
        let late = vec![
            history_record(1, v0_latest("", &escalated_outcome())),
            history_record(
                2,
                v0_latest(
                    &v0_stage(1, "architect", &format!(r#"["{architect}"]"#)),
                    r#"{"status":"pending"}"#,
                ),
            ),
        ];
        assert!(
            plan_digest_at_or_before(&late, 0)
                .unwrap_err()
                .contains("no plan-producing stage")
        );

        // The qualifying stage must carry exactly one canonical digest.
        let ambiguous = vec![
            history_record(
                1,
                v0_latest(
                    &v0_stage(1, "architect", &format!(r#"["{architect}","{revised}"]"#)),
                    r#"{"status":"pending"}"#,
                ),
            ),
            history_record(2, v0_latest("", &escalated_outcome())),
        ];
        assert!(
            plan_digest_at_or_before(&ambiguous, 1)
                .unwrap_err()
                .contains("exactly one artifacts entry")
        );

        // SALSA-2-15 dogfood glue: a stage-less pending narration (such as a
        // consumption entry) on top of the terminal plan record must not hide
        // the plan digest from an ordinary re-approval scan at the latest
        // boundary.
        let narrated = vec![
            history_record(
                1,
                v0_latest(
                    &v0_stage(1, "architect", &format!(r#"["{architect}"]"#)),
                    r#"{"status":"pending"}"#,
                ),
            ),
            history_record(2, v0_latest("", r#"{"status":"pending"}"#)),
        ];
        assert_eq!(
            plan_digest_at_or_before(&narrated, narrated.len() - 1).unwrap(),
            architect
        );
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
    fn binding_approvals_carries_every_row_field_and_state() {
        let mut consumed = approval_row(ApprovalState::Consumed);
        consumed.consumer_key = Some("01900000-0000-7000-8000-000000000001/code/1".to_owned());
        let rows = [
            approval_row(ApprovalState::Reserved),
            consumed.clone(),
            approval_row(ApprovalState::Revoked),
        ];
        let mapped = binding_approvals(&rows);
        assert_eq!(mapped.len(), 3);
        assert_eq!(mapped[0].state, BindingApprovalState::Reserved);
        assert_eq!(mapped[0].consumer_key, None);
        assert_eq!(mapped[1].state, BindingApprovalState::Consumed);
        assert_eq!(mapped[1].consumer_key, consumed.consumer_key);
        assert_eq!(mapped[1].approval_id, consumed.approval_id);
        assert_eq!(mapped[1].gate, consumed.gate);
        assert_eq!(mapped[1].approver, consumed.approver);
        assert_eq!(mapped[1].approved_digest, consumed.approved_digest);
        assert_eq!(mapped[2].state, BindingApprovalState::Revoked);
    }

    #[test]
    #[ignore = "requires explicit disposable PostgreSQL credentials; never targets the factory database"]
    fn consumed_digest_cas_map_distinguishes_verified_missing_and_corrupt() {
        tokio::runtime::Runtime::new().unwrap().block_on(async {
            with_disposable_database("casmap", |writer| async move {
                let store = ArtifactStore::new(writer.clone());
                let stored = store
                    .put(b"approved plan", "text/markdown", Provenance::Factory)
                    .await
                    .unwrap();
                let corrupted = store
                    .put(b"tampered plan", "text/markdown", Provenance::Factory)
                    .await
                    .unwrap();
                // Corruption needs the owning role: the writer is
                // INSERT/SELECT-only on artifacts by design.
                let database: String = sqlx::query_scalar("SELECT current_database()")
                    .fetch_one(&writer)
                    .await
                    .unwrap();
                let owner = PgPool::connect_with(isolated_options(
                    "MAMBO_TEST_MIGRATE_DATABASE_URL",
                    &database,
                ))
                .await
                .unwrap();
                sqlx::query("UPDATE artifacts SET content = $1 WHERE digest = $2")
                    .bind(b"other bytes".as_slice())
                    .bind(&corrupted)
                    .execute(&owner)
                    .await
                    .unwrap();
                owner.close().await;

                let consumed_row = |digest: &str| {
                    let mut row = approval_row(ApprovalState::Consumed);
                    row.approved_digest = digest.to_owned();
                    row
                };
                let rows = [
                    consumed_row(&stored),
                    consumed_row(&digest(b"never stored")),
                    consumed_row(&corrupted),
                    // Only consumed rows reach the verifying read.
                    approval_row(ApprovalState::Reserved),
                    approval_row(ApprovalState::Revoked),
                ];
                let map = consumed_digest_cas_map(&rows, &store).await.unwrap();
                assert_eq!(map.len(), 3);
                assert_eq!(map.get(&stored), Some(&true));
                assert_eq!(map.get(&digest(b"never stored")), Some(&false));
                assert_eq!(map.get(&corrupted), Some(&false));
                assert!(!map.contains_key(&approval_row(ApprovalState::Reserved).approved_digest));
            })
            .await;
        });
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
                let mismatch = approve_plan_inner(&writer, &test_policy(),
                    request_id,
                    "operator/mario",
                    false,
                    Some(&plan_digest_fixture(0xe)),
                )
                .await
                .expect_err("digest mismatch fails closed");
                assert!(mismatch.message.contains("does not match asserted"));

                let seq = approve_plan_inner(&writer, &test_policy(),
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
                    approve_revoke_inner(&writer, &test_policy(), &rows[0].approval_id, "operator/sam")
                        .await
                        .expect("revocation succeeds");
                assert_eq!(digest, approved);
                assert!(revoke_seq > seq);
                let rows = store.for_request(request_id).await.unwrap();
                assert_eq!(rows[0].state, ApprovalState::Revoked);
                assert_eq!(rows[0].state_changed_by.as_deref(), Some("operator/sam"));

                let second = approve_revoke_inner(&writer, &test_policy(), &rows[0].approval_id, "operator/sam")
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

    // ---- identity checker (SALSA-2-06 N4/N4a) ----

    /// A grant evidence record appended after `source`, exactly as the
    /// approval verb writes it.
    fn grant_history_record(
        seq: i64,
        source: &LatestEnvelope,
        approver: &str,
        digest: &str,
    ) -> RequestRecord {
        let at = DateTime::parse_from_rfc3339("2026-11-20T16:05:00Z")
            .unwrap()
            .with_timezone(&Utc);
        let bytes = plan_grant_envelope(source, approver, digest, at).unwrap();
        history_record(seq, LatestEnvelope::parse(&bytes).unwrap())
    }

    fn pending_plan_record(seq: i64) -> RequestRecord {
        history_record(
            seq,
            v0_latest(
                &v0_stage(
                    1,
                    "architect",
                    &format!(r#"["{}"]"#, plan_digest_fixture(0xa)),
                ),
                r#"{"status":"pending"}"#,
            ),
        )
    }

    /// A v1 planning record whose architect stage names its accountable
    /// producer — the shape the producer-self-approval check binds on.
    fn v1_actor_plan_record(seq: i64, accountable: &str, digest: &str) -> RequestRecord {
        let bytes = format!(
            r#"{{"schema_version":"evidence-envelope.v1","request_id":"{REQUEST_ID}","request_type":"plan","provenance":{{"workflow_version":"test","policy_version":"test"}},"stages":[{{"stage_id":"01900000-0000-7000-8000-000000000002","name":"architect","kind":"deterministic","actor":{{"performer":{{"kind":"human","id":"author"}},"accountable":"{accountable}"}},"verdict_kind":"report-only","verdict":"report","started_at":"2026-11-20T12:00:00Z","ended_at":"2026-11-20T12:00:01Z","attempts":1,"artifacts":["{digest}"]}}],"policy":{{"risk_tier":"T0","decisions":[]}},"economics":{{"model_cost_usd":0.0,"budget_utilization":0.0}},"outcome":{{"status":"pending"}}}}"#
        );
        history_record(seq, LatestEnvelope::parse(bytes.as_bytes()).unwrap())
    }

    #[test]
    fn identity_report_is_clean_for_lawful_approve_and_resolve_histories() {
        let policy = test_policy();
        let digest = plan_digest_fixture(0xa);

        // Ordinary approval: grant immediately after a pending plan
        // reconstructs `approve`, which operator/mario holds.
        let pending = pending_plan_record(1);
        let grant = grant_history_record(2, &pending.envelope, "operator/mario", &digest);
        let history = vec![pending, grant];
        let report = identity_check::identity_report(&policy, &history, &[]);
        assert!(report.is_clean(), "issues: {:?}", report.issues);
        assert!(report.v0_actor_observations.is_empty());

        // Escalation path: grant after a VALID accepted disposition
        // resolution reconstructs `resolve-escalation`.
        let mut history = escalated_history();
        history.push(history_record(
            3,
            accepted_resolution(2, &record_hash_fixture(2)),
        ));
        let grant = grant_history_record(4, &history[0].envelope, "operator/mario", &digest);
        history.push(grant);
        let report = identity_check::identity_report(&policy, &history, &[]);
        assert!(report.is_clean(), "issues: {:?}", report.issues);
    }

    #[test]
    fn identity_report_flags_grants_outside_the_reconstructed_action() {
        let policy = test_policy();
        let digest = plan_digest_fixture(0xa);

        // operator/approve-only holds `approve` but not
        // `resolve-escalation`: a grant through an accepted disposition
        // exercised the latter and is a finding.
        let mut history = escalated_history();
        history.push(history_record(
            3,
            accepted_resolution(2, &record_hash_fixture(2)),
        ));
        history.push(grant_history_record(
            4,
            &history[0].envelope,
            "operator/approve-only",
            &digest,
        ));
        let report = identity_check::identity_report(&policy, &history, &[]);
        assert_eq!(report.issues.len(), 1, "issues: {:?}", report.issues);
        assert!(report.issues[0].contains("resolve-escalation"));
        assert!(report.issues[0].contains("rule action_not_granted"));

        // agent/architect is declared but holds no approval grant at all.
        let pending = pending_plan_record(1);
        let grant = grant_history_record(2, &pending.envelope, "agent/architect", &digest);
        let history = vec![pending, grant];
        let report = identity_check::identity_report(&policy, &history, &[]);
        assert_eq!(report.issues.len(), 1, "issues: {:?}", report.issues);
        assert!(report.issues[0].contains("approve"));
        assert!(report.issues[0].contains("rule action_not_granted"));
    }

    #[test]
    fn identity_report_flags_chronology_failures_and_never_softens_them() {
        let policy = test_policy();
        let digest = plan_digest_fixture(0xa);
        let source = pending_plan_record(1).envelope;

        // A grant as the first record of a request has no preceding plan.
        let history = vec![grant_history_record(1, &source, "operator/mario", &digest)];
        let report = identity_check::identity_report(&policy, &history, &[]);
        assert_eq!(report.issues.len(), 1, "issues: {:?}", report.issues);
        assert!(report.issues[0].contains("first record"));

        // A grant directly after a bare escalation is a chronology
        // failure — never an ordinary approval.
        let mut history = escalated_history();
        history.push(grant_history_record(3, &source, "operator/mario", &digest));
        let report = identity_check::identity_report(&policy, &history, &[]);
        assert_eq!(report.issues.len(), 1, "issues: {:?}", report.issues);
        assert!(report.issues[0].contains("bare escalation"));

        // A grant after a REJECTED disposition resolution is equally
        // unlawful: only an accepted resolution authorizes one.
        let mut history = escalated_history();
        history.push(history_record(
            3,
            rejected_resolution(2, &record_hash_fixture(2)),
        ));
        history.push(grant_history_record(4, &source, "operator/mario", &digest));
        let report = identity_check::identity_report(&policy, &history, &[]);
        assert_eq!(report.issues.len(), 1, "issues: {:?}", report.issues);
        assert!(report.issues[0].contains("only an accepted resolution"));
    }

    #[test]
    fn identity_report_flags_undeclared_principals() {
        let policy = test_policy();
        let digest = plan_digest_fixture(0xa);

        // Undeclared approver on a grant entry.
        let pending = pending_plan_record(1);
        let grant = grant_history_record(2, &pending.envelope, "operator/ghost", &digest);
        let history = vec![pending, grant];
        let report = identity_check::identity_report(&policy, &history, &[]);
        assert_eq!(report.issues.len(), 1, "issues: {:?}", report.issues);
        assert!(report.issues[0].contains("operator/ghost"));
        assert!(report.issues[0].contains("rule principal_not_declared"));

        // Undeclared accountable actor on a v1 stage.
        let history = vec![v1_actor_plan_record(1, "operator/ghost", &digest)];
        let report = identity_check::identity_report(&policy, &history, &[]);
        assert_eq!(report.issues.len(), 1, "issues: {:?}", report.issues);
        assert!(report.issues[0].contains("accountable principal operator/ghost"));
    }

    #[test]
    fn identity_report_flags_producer_self_approval() {
        let policy = test_policy();
        let digest = plan_digest_fixture(0xa);
        let plan = v1_actor_plan_record(1, "operator/mario", &digest);
        let grant = grant_history_record(2, &plan.envelope, "operator/mario", &digest);
        let history = vec![plan, grant];
        let report = identity_check::identity_report(&policy, &history, &[]);
        assert!(!report.is_clean());
        assert!(
            report
                .issues
                .iter()
                .all(|issue| issue.contains("rule producer_self_approval")),
            "issues: {:?}",
            report.issues
        );

        // A different declared approver with the grant is lawful.
        let plan = v1_actor_plan_record(1, "operator/mario", &digest);
        let grant = grant_history_record(2, &plan.envelope, "operator/sam", &digest);
        let history = vec![plan, grant];
        let report = identity_check::identity_report(&policy, &history, &[]);
        assert!(report.is_clean(), "issues: {:?}", report.issues);
    }

    #[test]
    fn undecodable_evidence_fails_before_any_identity_report() {
        // `mambo check consistency` parses the history (and `v1_envelopes`)
        // before the identity section is ever computed: an undecodable
        // record is a generic `invalid_evidence` pre-report error naming
        // the sequence, never an identity finding.
        let record = evidence::EvidenceRecord {
            seq: 7,
            request_id: REQUEST_ID.to_owned(),
            prev_record_hash: record_hash_fixture(1),
            record_hash: record_hash_fixture(2),
            envelope: b"not an envelope".to_vec(),
        };
        let error = match parse_request_records(std::slice::from_ref(&record)) {
            Err(error) => error,
            Ok(_) => panic!("undecodable evidence must fail the parse"),
        };
        assert!(error.contains("evidence seq 7"), "error: {error}");
        assert!(!error.contains("identity"), "error: {error}");
        let error = v1_envelopes(std::slice::from_ref(&record)).unwrap_err();
        assert!(error.contains("seq 7"), "error: {error}");
        assert!(!error.contains("identity"), "error: {error}");
    }

    #[test]
    fn identity_report_keeps_v0_approvals_informational_only() {
        let policy = test_policy();
        // The historical pre-2-06 approver string is NOT a declared
        // principal (its prefix is not a valid kind) — v0 records predate
        // identity enforcement, so this surfaces as an observation, never
        // a finding.
        let bytes = format!(
            r#"{{"schema_version":"evidence-envelope.v0","request_id":"{REQUEST_ID}","provenance":{{"workflow_version":"test","policy_version":"test"}},"stages":[],"policy":{{"risk_tier":"T0","decisions":[]}},"economics":{{"model_cost_usd":0.0,"budget_utilization":0.0}},"decisions":{{"approvals":[{{"approver":"mario-guerra/architect-delegate","surface":"plan-approval","at":"2026-11-20T12:00:00Z"}}]}},"outcome":{{"status":"pending"}}}}"#
        );
        let history = vec![history_record(
            1,
            LatestEnvelope::parse(bytes.as_bytes()).unwrap(),
        )];
        let report = identity_check::identity_report(&policy, &history, &[]);
        assert!(report.is_clean(), "issues: {:?}", report.issues);
        assert_eq!(report.v0_actor_observations.len(), 1);
        assert!(report.v0_actor_observations[0].contains("mario-guerra/architect-delegate"));
        assert!(report.v0_actor_observations[0].contains("informational"));
    }

    #[test]
    fn identity_report_validates_approval_rows_fail_closed() {
        let policy = test_policy();

        // Reserved rows validate the approver only.
        let reserved = approval_row(ApprovalState::Reserved);
        let report = identity_check::identity_report(&policy, &[], std::slice::from_ref(&reserved));
        assert!(report.is_clean(), "issues: {:?}", report.issues);
        let mut ghost = approval_row(ApprovalState::Reserved);
        ghost.approver = "operator/ghost".to_owned();
        let report = identity_check::identity_report(&policy, &[], std::slice::from_ref(&ghost));
        assert_eq!(report.issues.len(), 1);
        assert!(report.issues[0].contains("rule principal_not_declared"));

        // Revoked rows: `state_changed_by` is the revoking principal and
        // must be declared and hold `revoke`.
        let lawful = approval_row(ApprovalState::Revoked);
        let report = identity_check::identity_report(&policy, &[], std::slice::from_ref(&lawful));
        assert!(report.is_clean(), "issues: {:?}", report.issues);
        let mut missing = approval_row(ApprovalState::Revoked);
        missing.state_changed_by = None;
        let report = identity_check::identity_report(&policy, &[], std::slice::from_ref(&missing));
        assert_eq!(report.issues.len(), 1);
        assert!(report.issues[0].contains("without a recorded revoking principal"));
        let mut undeclared = approval_row(ApprovalState::Revoked);
        undeclared.state_changed_by = Some("operator/ghost".to_owned());
        let report =
            identity_check::identity_report(&policy, &[], std::slice::from_ref(&undeclared));
        assert_eq!(report.issues.len(), 1);
        assert!(report.issues[0].contains("rule principal_not_declared"));
        let mut ungranted = approval_row(ApprovalState::Revoked);
        ungranted.state_changed_by = Some("operator/approve-only".to_owned());
        let report =
            identity_check::identity_report(&policy, &[], std::slice::from_ref(&ungranted));
        assert_eq!(report.issues.len(), 1);
        assert!(report.issues[0].contains("rule action_not_granted"));

        // Consumed rows: `state_changed_by` is the durable consumer key,
        // never a principal — it must equal `consumer_key` verbatim and is
        // never identity-validated (the key is not a principal at all).
        let mut consumed = approval_row(ApprovalState::Consumed);
        let key = format!("{REQUEST_ID}/code/1");
        consumed.consumer_key = Some(key.clone());
        consumed.state_changed_by = Some(key.clone());
        let report = identity_check::identity_report(&policy, &[], std::slice::from_ref(&consumed));
        assert!(report.is_clean(), "issues: {:?}", report.issues);
        let mut mismatched = approval_row(ApprovalState::Consumed);
        mismatched.consumer_key = Some(key);
        mismatched.state_changed_by = Some("operator/mario".to_owned());
        let report =
            identity_check::identity_report(&policy, &[], std::slice::from_ref(&mismatched));
        assert_eq!(report.issues.len(), 1);
        assert!(report.issues[0].contains("durable consumer key"));
    }

    #[test]
    #[ignore = "requires explicit disposable PostgreSQL credentials; never targets the factory database"]
    fn identity_enforcement_refuses_unlawful_principals_and_writes_nothing() {
        tokio::runtime::Runtime::new().unwrap().block_on(async {
            with_disposable_database("identity", |writer| async move {
                let policy = test_policy();
                let request_id = "01900000-0000-7000-8000-000000000801";
                let approved = plan_digest_fixture(0xd);
                // v1 seed: the architect stage names operator/approve-only
                // as its accountable producer, so the producer
                // self-approval refusal is exercisable end to end.
                let seed = format!(
                    r#"{{"schema_version":"evidence-envelope.v1","request_id":"{request_id}","request_type":"plan","provenance":{{"workflow_version":"test","policy_version":"test"}},"stages":[{{"stage_id":"01900000-0000-7000-8000-000000000802","name":"architect","kind":"deterministic","actor":{{"performer":{{"kind":"human","id":"author"}},"accountable":"operator/approve-only"}},"verdict_kind":"report-only","verdict":"report","started_at":"2026-11-20T12:00:00Z","ended_at":"2026-11-20T12:00:01Z","attempts":1,"artifacts":["{approved}"]}}],"policy":{{"risk_tier":"T0","decisions":[]}},"economics":{{"model_cost_usd":0.0,"budget_utilization":0.0}},"outcome":{{"status":"pending"}}}}"#
                );
                let evidence = EvidenceStore::new(writer.clone());
                evidence.append(seed.as_bytes()).await.unwrap();

                let footprint = |expect_rows: usize, expect_records: usize| {
                    let store = approvals::Approvals::new(writer.clone());
                    let evidence = EvidenceStore::new(writer.clone());
                    async move {
                        let rows = store.for_request(request_id).await.unwrap();
                        assert_eq!(rows.len(), expect_rows, "approval row count");
                        let records = evidence.get_by_request_id(request_id).await.unwrap();
                        assert_eq!(records.len(), expect_records, "evidence record count");
                        rows
                    }
                };

                // An undeclared principal is refused and writes nothing.
                let denied =
                    approve_plan_inner(&writer, &policy, request_id, "operator/ghost", false, None)
                        .await
                        .expect_err("undeclared principal is refused");
                assert!(denied.message.contains("principal=operator/ghost"));
                assert!(denied.message.contains("rule=principal_not_declared"));
                footprint(0, 1).await;

                // A declared principal without the approve grant is refused
                // and writes nothing.
                let denied = approve_plan_inner(
                    &writer,
                    &policy,
                    request_id,
                    "agent/architect",
                    false,
                    None,
                )
                .await
                .expect_err("ungranted principal is refused");
                assert!(denied.message.contains("principal=agent/architect"));
                assert!(denied.message.contains("action=approve"));
                assert!(denied.message.contains("rule=action_not_granted"));
                footprint(0, 1).await;

                // The accountable producer of the gated plan is refused even
                // though it holds the approve grant.
                let denied = approve_plan_inner(
                    &writer,
                    &policy,
                    request_id,
                    "operator/approve-only",
                    false,
                    None,
                )
                .await
                .expect_err("producer self-approval is refused regardless of grants");
                assert!(denied.message.contains("rule=producer_self_approval"));
                footprint(0, 1).await;

                // A granted non-producer approves; a grant row and grant
                // evidence record are written.
                approve_plan_inner(&writer, &policy, request_id, "operator/mario", false, None)
                    .await
                    .expect("granted approval succeeds");
                let rows = footprint(1, 2).await;
                assert_eq!(rows[0].state, ApprovalState::Reserved);

                // Revoke without the grant (declared and undeclared) is
                // refused and the row is untouched.
                let denied = approve_revoke_inner(
                    &writer,
                    &policy,
                    &rows[0].approval_id,
                    "operator/approve-only",
                )
                .await
                .expect_err("ungranted revoke is refused");
                assert!(denied.message.contains("action=revoke"));
                assert!(denied.message.contains("rule=action_not_granted"));
                let denied =
                    approve_revoke_inner(&writer, &policy, &rows[0].approval_id, "operator/ghost")
                        .await
                        .expect_err("undeclared revoke is refused");
                assert!(denied.message.contains("rule=principal_not_declared"));
                let rows = footprint(1, 2).await;
                assert_eq!(rows[0].state, ApprovalState::Reserved);

                // A granted revoke flips the row and appends evidence.
                approve_revoke_inner(&writer, &policy, &rows[0].approval_id, "operator/sam")
                    .await
                    .expect("granted revoke succeeds");
                let rows = footprint(1, 3).await;
                assert_eq!(rows[0].state, ApprovalState::Revoked);
                assert_eq!(rows[0].state_changed_by.as_deref(), Some("operator/sam"));

                // The checker's identity section is clean over the lawful
                // history and rows.
                let records = evidence.get_by_request_id(request_id).await.unwrap();
                let history = parse_request_records(&records).unwrap();
                let report = identity_check::identity_report(&policy, &history, &rows);
                assert!(report.is_clean(), "issues: {:?}", report.issues);
                assert!(report.v0_actor_observations.is_empty());

                // Escalation resolution: a refused resolution stores no CAS
                // document and appends no evidence.
                let escalated_request = "01900000-0000-7000-8000-000000000802";
                let escalated_seed = format!(
                    r#"{{"schema_version":"evidence-envelope.v0","request_id":"{escalated_request}","provenance":{{"workflow_version":"test","policy_version":"test"}},"stages":[{{"stage_id":"01900000-0000-7000-8000-000000000803","name":"architect","kind":"deterministic","verdict_kind":"report-only","verdict":"report","started_at":"2026-11-20T12:00:00Z","ended_at":"2026-11-20T12:00:01Z","attempts":1,"artifacts":["{approved}"]}}],"policy":{{"risk_tier":"T0","decisions":[]}},"economics":{{"model_cost_usd":0.0,"budget_utilization":0.0}},"outcome":{{"status":"escalated","escalation":{{"gate":"happy-gate","iterations":3,"defects":["DEFECT: missing retry policy"]}}}}}}"#
                );
                evidence.append(escalated_seed.as_bytes()).await.unwrap();
                let document = b"# Disposition\n\nAccepted: defects addressed.\n";
                let cas_count = || {
                    let writer = writer.clone();
                    async move {
                        let count: i64 = sqlx::query_scalar("SELECT count(*) FROM artifacts")
                            .fetch_one(&writer)
                            .await
                            .unwrap();
                        count
                    }
                };
                let denied = resolve_escalation_inner(
                    &writer,
                    &policy,
                    escalated_request,
                    EscalationDecision::Accept,
                    "operator/approve-only",
                    document,
                    "the defects named in the escalation were addressed",
                    None,
                    false,
                    false,
                )
                .await
                .expect_err("ungranted resolution is refused");
                assert!(denied.message.contains("action=resolve-escalation"));
                assert!(denied.message.contains("rule=action_not_granted"));
                assert_eq!(cas_count().await, 0, "refused resolution stores no CAS");
                assert_eq!(
                    evidence
                        .get_by_request_id(escalated_request)
                        .await
                        .unwrap()
                        .len(),
                    1,
                    "refused resolution appends no evidence"
                );

                // A granted resolution writes the CAS document + v2 record.
                resolve_escalation_inner(
                    &writer,
                    &policy,
                    escalated_request,
                    EscalationDecision::Accept,
                    "operator/mario",
                    document,
                    "the defects named in the escalation were addressed",
                    None,
                    false,
                    false,
                )
                .await
                .expect("granted resolution succeeds");
                assert_eq!(cas_count().await, 1);

                // A manufactured out-of-grant fixture is caught by the
                // checker: a grant appended after the accepted resolution
                // exercised resolve-escalation, which operator/approve-only
                // does not hold.
                let records = evidence.get_by_request_id(escalated_request).await.unwrap();
                let history = parse_request_records(&records).unwrap();
                let unlawful = plan_grant_envelope(
                    &history.last().unwrap().envelope,
                    "operator/approve-only",
                    &approved,
                    Utc::now(),
                )
                .unwrap();
                evidence.append(&unlawful).await.unwrap();
                let records = evidence.get_by_request_id(escalated_request).await.unwrap();
                let history = parse_request_records(&records).unwrap();
                let report = identity_check::identity_report(&policy, &history, &[]);
                assert_eq!(report.issues.len(), 1, "issues: {:?}", report.issues);
                assert!(report.issues[0].contains("resolve-escalation"));
                assert!(report.issues[0].contains("rule action_not_granted"));
            })
            .await;
        });
    }

    #[test]
    fn parses_escalation_commands_with_no_defaults() {
        let list = Cli::try_parse_from(["mambo", "escalation", "list"]).unwrap();
        assert!(matches!(
            list.command,
            Some(Command::Escalation {
                command: EscalationCommand::List { json: false }
            })
        ));
        let json = Cli::try_parse_from(["mambo", "escalation", "list", "--json"]).unwrap();
        assert!(matches!(
            json.command,
            Some(Command::Escalation {
                command: EscalationCommand::List { json: true }
            })
        ));
        let resolve = Cli::try_parse_from([
            "mambo",
            "escalation",
            "resolve",
            REQUEST_ID,
            "--decision",
            "accept",
            "--approver",
            "operator/mario",
            "--disposition-file",
            "disposition.md",
            "--summary",
            "the revision addressed every defect the critique named",
        ])
        .unwrap();
        assert!(matches!(
            resolve.command,
            Some(Command::Escalation {
                command: EscalationCommand::Resolve {
                    request_id,
                    decision: EscalationDecision::Accept,
                    approver,
                    disposition_file,
                    summary,
                    grant_review_loops: None,
                    grant_review_budget: false,
                    answer_clarifications: false,
                }
            }) if request_id == REQUEST_ID
                && approver == "operator/mario"
                && disposition_file == "disposition.md"
                && summary == "the revision addressed every defect the critique named"
        ));
        let granted = Cli::try_parse_from([
            "mambo",
            "escalation",
            "resolve",
            REQUEST_ID,
            "--decision",
            "accept",
            "--approver",
            "operator/mario",
            "--disposition-file",
            "disposition.md",
            "--summary",
            "the fix stage gets two more loops to land the review",
            "--grant-review-loops",
            "2",
        ])
        .unwrap();
        assert!(matches!(
            granted.command,
            Some(Command::Escalation {
                command: EscalationCommand::Resolve {
                    grant_review_loops: Some(2),
                    ..
                }
            })
        ));
        let reject = Cli::try_parse_from([
            "mambo",
            "escalation",
            "resolve",
            REQUEST_ID,
            "--decision",
            "reject",
            "--approver",
            "operator/mario",
            "--disposition-file",
            "disposition.md",
            "--summary",
            "the plan repairs the chain instead of auditing it",
        ])
        .unwrap();
        assert!(matches!(
            reject.command,
            Some(Command::Escalation {
                command: EscalationCommand::Resolve {
                    decision: EscalationDecision::Reject,
                    ..
                }
            })
        ));
        // Every resolution parameter is required and the decision set is
        // closed: no default decision, approver, or disposition path.
        for missing in [
            vec!["mambo", "escalation", "resolve", REQUEST_ID],
            vec![
                "mambo",
                "escalation",
                "resolve",
                REQUEST_ID,
                "--approver",
                "operator/mario",
                "--disposition-file",
                "d.md",
            ],
            vec![
                "mambo",
                "escalation",
                "resolve",
                REQUEST_ID,
                "--decision",
                "accept",
                "--disposition-file",
                "d.md",
            ],
            vec![
                "mambo",
                "escalation",
                "resolve",
                REQUEST_ID,
                "--decision",
                "accept",
                "--approver",
                "operator/mario",
            ],
            vec![
                "mambo",
                "escalation",
                "resolve",
                REQUEST_ID,
                "--decision",
                "maybe",
                "--approver",
                "operator/mario",
                "--disposition-file",
                "d.md",
            ],
        ] {
            assert!(Cli::try_parse_from(missing).is_err());
        }
    }

    #[test]
    fn disposition_document_requires_utf8_substance_and_preserves_bytes() {
        let dir = scratch_directory("disposition");
        let valid = dir.join("valid.md");
        let content = "# Disposition\n\nAccepted: the defect list is addressed.\n";
        std::fs::write(&valid, content).unwrap();
        assert_eq!(
            disposition_document(valid.to_str().unwrap()).unwrap(),
            content.as_bytes()
        );

        let invalid_utf8 = dir.join("invalid.md");
        std::fs::write(&invalid_utf8, [0xff, 0xfe, 0x00]).unwrap();
        let error = disposition_document(invalid_utf8.to_str().unwrap())
            .expect_err("invalid UTF-8 fails closed");
        assert!(error.message.contains("not valid UTF-8"));

        let whitespace = dir.join("whitespace.md");
        std::fs::write(&whitespace, " \n\t\u{2003}\n").unwrap();
        let error = disposition_document(whitespace.to_str().unwrap())
            .expect_err("whitespace-only document fails closed");
        assert!(error.message.contains("empty after trimming"));

        let missing = dir.join("missing.md");
        let error = disposition_document(missing.to_str().unwrap())
            .expect_err("unreadable file fails closed");
        assert!(error.message.contains("could not be read"));

        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn pending_escalation_json_is_stable_and_ordered() {
        let pending = vec![
            PendingEscalation {
                request_id: "01900000-0000-7000-8000-000000000001".to_owned(),
                gate: "critique".to_owned(),
                iterations: 3,
                defects: vec!["DEFECT: missing retry policy".to_owned()],
                evidence_seq: 42,
            },
            PendingEscalation {
                request_id: "01900000-0000-7000-8000-000000000002".to_owned(),
                gate: "happy-gate".to_owned(),
                iterations: 1,
                defects: Vec::new(),
                evidence_seq: 43,
            },
        ];
        let encoded = serde_json::to_string(&PendingEscalationsOutput {
            pending_escalations: &pending,
        })
        .unwrap();
        assert_eq!(
            encoded,
            r#"{"pending_escalations":[{"request_id":"01900000-0000-7000-8000-000000000001","gate":"critique","iterations":3,"defects":["DEFECT: missing retry policy"],"evidence_seq":42},{"request_id":"01900000-0000-7000-8000-000000000002","gate":"happy-gate","iterations":1,"defects":[],"evidence_seq":43}]}"#
        );
    }

    /// The v2 resolution envelope the resolve command constructs is
    /// schema-valid under the evidence store's declared-version validation.
    #[test]
    fn derived_v3_resolution_envelope_passes_declared_validation() {
        let escalated = v0_latest("", &escalated_outcome());
        for (decision, status, basis) in [
            (
                EscalationDecision::Accept,
                OutcomeStatus::Accepted,
                Some(vec![AcceptanceBasis::HumanVerdict]),
            ),
            (EscalationDecision::Reject, OutcomeStatus::Rejected, None),
        ] {
            assert!(!decision.as_str().is_empty());
            let outcome = super::EvidenceOutcomeV2 {
                status,
                acceptance_basis: basis,
                measures: None,
                escalation: None,
                disposition: Some(super::DispositionResolutionV2 {
                    artifact_digest: plan_digest_fixture(0xe),
                    author: "operator/mario".to_owned(),
                    resolves_evidence_seq: 7,
                    resolves_record_hash: record_hash_fixture(7),
                    // MAMBO-8-03: a new resolution states its reason.
                    summary: Some("the defects the critique named are addressed".to_owned()),
                }),
            };
            let envelope = escalated.derived_v3(outcome);
            assert_eq!(envelope.schema_version, "evidence-envelope.v3");
            assert!(envelope.stages.is_empty());
            assert!(envelope.outcome.escalation.is_none());
            let bytes = serde_json::to_vec(&envelope).unwrap();
            let request_id = evidence::validate_declared(&bytes)
                .expect("constructed resolution envelope is schema-valid");
            assert_eq!(request_id, REQUEST_ID);
        }
    }

    #[test]
    fn disposition_history_issues_cover_linkage_and_resolving_approvals() {
        let architect = plan_digest_fixture(0xa);

        // A valid accepted disposition plus a boundary-bound approval yields
        // no disposition issues.
        let mut clean = escalated_history();
        clean.push(history_record(
            3,
            accepted_resolution(2, &record_hash_fixture(2)),
        ));
        clean.push(history_record(
            4,
            LatestEnvelope::parse(
                serde_json::to_vec(&plan_grant_envelope_fixture(&clean[2].envelope, &architect))
                    .unwrap()
                    .as_slice(),
            )
            .unwrap(),
        ));
        assert_eq!(disposition_history_issues(&clean), Vec::<String>::new());

        // A linkage hash mismatch is reported.
        let mut tampered = escalated_history();
        tampered.push(history_record(
            3,
            accepted_resolution(2, &record_hash_fixture(9)),
        ));
        let issues = disposition_history_issues(&tampered);
        assert!(issues.iter().any(|issue| issue.contains("record hash")));

        // An approval directly after an escalation lacks any disposition.
        let mut skipped = escalated_history();
        skipped.push(history_record(
            3,
            LatestEnvelope::parse(
                serde_json::to_vec(&plan_grant_envelope_fixture(
                    &skipped[1].envelope,
                    &architect,
                ))
                .unwrap()
                .as_slice(),
            )
            .unwrap(),
        ));
        let issues = disposition_history_issues(&skipped);
        assert!(
            issues
                .iter()
                .any(|issue| issue.contains("without any disposition resolution record"))
        );

        // An approval after a rejected disposition is reported.
        let mut rejected = escalated_history();
        rejected.push(history_record(
            3,
            rejected_resolution(2, &record_hash_fixture(2)),
        ));
        rejected.push(history_record(
            4,
            LatestEnvelope::parse(
                serde_json::to_vec(&plan_grant_envelope_fixture(
                    &rejected[2].envelope,
                    &architect,
                ))
                .unwrap()
                .as_slice(),
            )
            .unwrap(),
        ));
        let issues = disposition_history_issues(&rejected);
        assert!(
            issues
                .iter()
                .any(|issue| issue.contains("rejected disposition"))
        );

        // An approval binding a digest other than the E2-17 boundary digest
        // is reported.
        let mut wrong_digest = escalated_history();
        wrong_digest.push(history_record(
            3,
            accepted_resolution(2, &record_hash_fixture(2)),
        ));
        wrong_digest.push(history_record(
            4,
            LatestEnvelope::parse(
                serde_json::to_vec(&plan_grant_envelope_fixture(
                    &wrong_digest[2].envelope,
                    &plan_digest_fixture(0xe),
                ))
                .unwrap()
                .as_slice(),
            )
            .unwrap(),
        ));
        let issues = disposition_history_issues(&wrong_digest);
        assert!(issues.iter().any(|issue| issue.contains("E2-17")));
    }

    /// A v1 grant record derived from `source`, binding `digest`.
    fn plan_grant_envelope_fixture(
        source: &LatestEnvelope,
        digest: &str,
    ) -> contracts::EvidenceEnvelopeV1 {
        let at = DateTime::parse_from_rfc3339("2026-11-20T16:05:00Z")
            .unwrap()
            .with_timezone(&Utc);
        let bytes = plan_grant_envelope(source, "operator/mario", digest, at).unwrap();
        serde_json::from_slice(&bytes).unwrap()
    }

    #[test]
    #[ignore = "requires explicit disposable PostgreSQL credentials; never targets the factory database"]
    fn escalation_disposition_accept_path_end_to_end() {
        tokio::runtime::Runtime::new().unwrap().block_on(async {
            with_disposable_database("disposition", |writer| async move {
                let request_id = "01900000-0000-7000-8000-000000000701";
                let approved = plan_digest_fixture(0xd);
                let seed = format!(
                    r#"{{"schema_version":"evidence-envelope.v0","request_id":"{request_id}","provenance":{{"workflow_version":"test","policy_version":"test"}},"stages":[{{"stage_id":"01900000-0000-7000-8000-000000000702","name":"architect","kind":"deterministic","verdict_kind":"report-only","verdict":"report","started_at":"2026-11-20T12:00:00Z","ended_at":"2026-11-20T12:00:01Z","attempts":1,"artifacts":["{approved}"]}}],"policy":{{"risk_tier":"T0","decisions":[]}},"economics":{{"model_cost_usd":0.0,"budget_utilization":0.0}},"outcome":{{"status":"escalated","escalation":{{"gate":"happy-gate","iterations":3,"defects":["DEFECT: missing retry policy"]}}}}}}"#
                );
                let evidence = EvidenceStore::new(writer.clone());
                evidence.append(seed.as_bytes()).await.unwrap();

                // The escalation is listed as pending.
                let (pending, notes) = pending_escalations(&evidence).await.unwrap();
                assert!(notes.is_empty());
                assert_eq!(pending.len(), 1);
                assert_eq!(pending[0].request_id, request_id);
                assert_eq!(pending[0].gate, "happy-gate");
                assert_eq!(pending[0].iterations, 3);
                assert_eq!(pending[0].evidence_seq, 1);

                // Approval is blocked before a disposition exists.
                let blocked =
                    approve_plan_inner(&writer, &test_policy(), request_id, "operator/mario", true, None)
                        .await
                        .expect_err("escalation without disposition is unapprovable");
                assert!(blocked.message.contains("mambo escalation resolve"));

                // Resolve accept: CAS artifact + conditional v2 append.
                let document = b"# Disposition\n\nAccepted: defects addressed by revision.\n";
                let (digest, seq, resume) = resolve_escalation_inner(&writer, &test_policy(),
                    request_id,
                    EscalationDecision::Accept,
                    "operator/mario",
                    document,
                    "the revision addressed every defect the critique named",
                    None,
                    false,
                    false,
                )
                .await
                .expect("resolution succeeds");
                assert_eq!(seq, 2);
                assert!(resume.is_none(), "a plan escalation never submits a resume");
                let stored = ArtifactStore::new(writer.clone())
                    .get(&digest)
                    .await
                    .unwrap()
                    .expect("disposition artifact stored");
                assert_eq!(stored.content, document);
                assert_eq!(stored.media_type, DISPOSITION_MEDIA_TYPE);
                assert_eq!(stored.provenance, Provenance::OperatorAuthored);

                // The request is no longer pending.
                assert!(pending_escalations(&evidence).await.unwrap().0.is_empty());

                // A replay after commit fails closed with the stable stale
                // message: the latest record is no longer escalated.
                let replay = resolve_escalation_inner(&writer, &test_policy(),
                    request_id,
                    EscalationDecision::Accept,
                    "operator/mario",
                    document,
                    "the revision addressed every defect the critique named",
                    None,
                    false,
                    false,
                )
                .await
                .expect_err("replay after commit fails closed");
                assert!(replay.message.contains("expected escalated"));

                // Approval still requires the explicit flag, then binds the
                // E2-17 boundary digest from the planning history.
                let implicit =
                    approve_plan_inner(&writer, &test_policy(), request_id, "operator/mario", false, None)
                        .await
                        .expect_err("resolved escalation still requires the flag");
                assert!(implicit.message.contains("--resolve-escalation"));
                let grant_seq = approve_plan_inner(&writer, &test_policy(),
                    request_id,
                    "operator/mario",
                    true,
                    Some(&approved),
                )
                .await
                .expect("accepted disposition permits approval");
                assert_eq!(grant_seq, 3);
                let rows = approvals::Approvals::new(writer.clone())
                    .for_request(request_id)
                    .await
                    .unwrap();
                assert_eq!(rows.len(), 1);
                assert_eq!(rows[0].approved_digest, approved);

                // The full history is consistency-clean.
                let records = evidence.get_by_request_id(request_id).await.unwrap();
                let history = parse_request_records(&records).unwrap();
                assert_eq!(disposition_history_issues(&history), Vec::<String>::new());
                let envelopes = v1_envelopes(&records).unwrap();
                assert!(approval_consistency_issues(&rows, &envelopes).is_empty());
                let cas_issues = super::disposition_cas_issues(
                    &history,
                    &ArtifactStore::new(writer.clone()),
                )
                .await
                .unwrap();
                assert_eq!(cas_issues, Vec::<String>::new());
            })
            .await;
        });
    }

    #[test]
    #[ignore = "requires explicit disposable PostgreSQL credentials; never targets the factory database"]
    fn escalation_list_skips_unreadable_latest_records_with_a_note() {
        tokio::runtime::Runtime::new().unwrap().block_on(async {
            with_disposable_database("escalation_skip", |writer| async move {
                let evidence = EvidenceStore::new(writer.clone());
                // Request A: a readable escalated record.
                let escalated_request = "01900000-0000-7000-8000-000000000901";
                let seed = format!(
                    r#"{{"schema_version":"evidence-envelope.v0","request_id":"{escalated_request}","provenance":{{"workflow_version":"test","policy_version":"test"}},"stages":[{{"stage_id":"01900000-0000-7000-8000-000000000902","name":"architect","kind":"deterministic","verdict_kind":"report-only","verdict":"report","started_at":"2026-11-20T12:00:00Z","ended_at":"2026-11-20T12:00:01Z","attempts":1,"artifacts":["{}"]}}],"policy":{{"risk_tier":"T0","decisions":[]}},"economics":{{"model_cost_usd":0.0,"budget_utilization":0.0}},"outcome":{{"status":"escalated","escalation":{{"gate":"happy-gate","iterations":2,"defects":["DEFECT: unbounded loop"]}}}}}}"#,
                    plan_digest_fixture(0xd)
                );
                evidence.append(seed.as_bytes()).await.unwrap();
                // Request B: latest record declares a schema generation
                // this reader cannot decode (gap #63). The listing must
                // skip it with a note, never abort.
                let program_request = "01900000-0000-7000-8000-000000000903";
                let program = format!(
                    r#"{{"schema_version":"program-evidence.v0","request_id":"{program_request}","provenance":{{"workflow_version":"program.v1","policy_version":"risk-tiers.v0"}},"stages":[],"policy":{{"risk_tier":"T2","decisions":[]}},"economics":{{"model_cost_usd":0.0,"budget_utilization":0.0}},"outcome":{{"status":"pending"}}}}"#
                );
                evidence.append(program.as_bytes()).await.unwrap();

                let (pending, notes) = pending_escalations(&evidence).await.unwrap();
                assert_eq!(pending.len(), 1);
                assert_eq!(pending[0].request_id, escalated_request);
                assert_eq!(notes.len(), 1);
                assert!(notes[0].contains(program_request));
                assert!(notes[0].contains("(seq 2)"));
                assert!(notes[0].ends_with("skipped"));
            })
            .await;
        });
    }

    #[test]
    #[ignore = "requires explicit disposable PostgreSQL credentials; never targets the factory database"]
    fn escalation_disposition_reject_and_preexisting_artifact_fail_closed() {
        tokio::runtime::Runtime::new().unwrap().block_on(async {
            with_disposable_database("disposition_reject", |writer| async move {
                let evidence = EvidenceStore::new(writer.clone());
                let seed = |request_id: &str, stage_id: &str| {
                    format!(
                        r#"{{"schema_version":"evidence-envelope.v0","request_id":"{request_id}","provenance":{{"workflow_version":"test","policy_version":"test"}},"stages":[{{"stage_id":"{stage_id}","name":"architect","kind":"deterministic","verdict_kind":"report-only","verdict":"report","started_at":"2026-11-20T12:00:00Z","ended_at":"2026-11-20T12:00:01Z","attempts":1,"artifacts":["{}"]}}],"policy":{{"risk_tier":"T0","decisions":[]}},"economics":{{"model_cost_usd":0.0,"budget_utilization":0.0}},"outcome":{{"status":"escalated","escalation":{{"gate":"happy-gate","iterations":2,"defects":["DEFECT: unbounded loop"]}}}}}}"#,
                        plan_digest_fixture(0xd)
                    )
                };

                // Rejected disposition: removed from the pending list but
                // permanently unapprovable through --resolve-escalation.
                let rejected_request = "01900000-0000-7000-8000-000000000801";
                evidence
                    .append(
                        seed(rejected_request, "01900000-0000-7000-8000-000000000802").as_bytes(),
                    )
                    .await
                    .unwrap();
                resolve_escalation_inner(&writer, &test_policy(),
                    rejected_request,
                    EscalationDecision::Reject,
                    "operator/mario",
                    b"# Disposition\n\nRejected: requires a new planning run.\n",
                    "the plan needs a fresh run against the amended ticket",
                    None,
                    false,
                    false,
                )
                .await
                .expect("rejection succeeds");
                assert!(pending_escalations(&evidence).await.unwrap().0.is_empty());
                let blocked =
                    approve_plan_inner(&writer, &test_policy(), rejected_request, "operator/mario", true, None)
                        .await
                        .expect_err("rejected disposition stays unapprovable");
                assert!(blocked.message.contains("rejected"));

                // Identical bytes already stored under factory provenance:
                // the resolve fails closed before any evidence append.
                let provenance_request = "01900000-0000-7000-8000-000000000803";
                evidence
                    .append(
                        seed(provenance_request, "01900000-0000-7000-8000-000000000804")
                            .as_bytes(),
                    )
                    .await
                    .unwrap();
                let document = b"# Disposition\n\nAccepted despite reuse.\n";
                let store = ArtifactStore::new(writer.clone());
                store
                    .put(document, DISPOSITION_MEDIA_TYPE, Provenance::Factory)
                    .await
                    .unwrap();
                let records_before = evidence
                    .get_by_request_id(provenance_request)
                    .await
                    .unwrap()
                    .len();
                let failure = resolve_escalation_inner(&writer, &test_policy(),
                    provenance_request,
                    EscalationDecision::Accept,
                    "operator/mario",
                    document,
                    "the defects are addressed and the budget held",
                    None,
                    false,
                    false,
                )
                .await
                .expect_err("pre-existing non-operator provenance fails closed");
                assert!(failure.message.contains("provenance factory"));
                let records_after = evidence
                    .get_by_request_id(provenance_request)
                    .await
                    .unwrap()
                    .len();
                assert_eq!(records_before, records_after, "no evidence was appended");

                // A concurrent ordinary append between observation and
                // conditional append makes the resolver fail stale.
                let raced_request = "01900000-0000-7000-8000-000000000805";
                evidence
                    .append(seed(raced_request, "01900000-0000-7000-8000-000000000806").as_bytes())
                    .await
                    .unwrap();
                // Observe, then advance the request before resolving: the
                // conditional append names the old seq/hash and must fail.
                let observed = evidence
                    .get_by_request_id(raced_request)
                    .await
                    .unwrap()
                    .pop()
                    .unwrap();
                evidence
                    .append(seed(raced_request, "01900000-0000-7000-8000-000000000807").as_bytes())
                    .await
                    .unwrap();
                let latest = LatestEnvelope::parse(&observed.envelope).unwrap();
                let digest = store
                    .put(
                        b"# Disposition\n\nAccept the raced escalation.\n",
                        DISPOSITION_MEDIA_TYPE,
                        Provenance::OperatorAuthored,
                    )
                    .await
                    .unwrap();
                let stale_envelope =
                    serde_json::to_vec(&latest.derived_v3(super::EvidenceOutcomeV2 {
                        status: OutcomeStatus::Accepted,
                        acceptance_basis: Some(vec![AcceptanceBasis::HumanVerdict]),
                        measures: None,
                        escalation: None,
                        disposition: Some(super::DispositionResolutionV2 {
                            artifact_digest: digest,
                            author: "operator/mario".to_owned(),
                            resolves_evidence_seq: u64::try_from(observed.seq).unwrap(),
                            resolves_record_hash: observed.record_hash.clone(),
                            summary: Some(
                                "the raced escalation is accepted on its recorded evidence"
                                    .to_owned(),
                            ),
                        }),
                    }))
                    .unwrap();
                let stale = evidence
                    .append_disposition_resolution(
                        raced_request,
                        observed.seq,
                        &observed.record_hash,
                        &stale_envelope,
                    )
                    .await
                    .expect_err("advanced request fails stale");
                assert!(matches!(stale, evidence::EvidenceError::StaleResolution(_)));
            })
            .await;
        });
    }

    #[test]
    fn parses_consistency_check() {
        let cli = Cli::try_parse_from([
            "mambo",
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

    // --- SALSA-3-34: Gate P (`approve prd`) unit coverage ----------------

    fn program_terminal_json(status: &str, consumptions: Option<serde_json::Value>) -> Vec<u8> {
        let mut envelope = json!({
            "schema_version": "program-evidence.v0",
            "request_id": "01900000-0000-7000-8000-000000000411",
            "provenance": {
                "workflow_version": "program.v1",
                "policy_version": "risk-tiers.v0",
                "target_refs": ["fixture/repo@0123456789abcdef0123456789abcdef01234567"]
            },
            "stages": [
                {
                    "stage_id": "01900000-0000-7000-8000-000000000422",
                    "name": "pm",
                    "kind": "probabilistic",
                    "verdict_kind": "report-only",
                    "verdict": "report",
                    "started_at": "2026-12-02T12:00:00Z",
                    "ended_at": "2026-12-02T12:01:00Z",
                    "attempts": 1,
                    "artifacts": [format!("sha256:{}", "ab".repeat(32))]
                }
            ],
            "policy": {"risk_tier": "T1", "decisions": []},
            "economics": {"model_cost_usd": 0.5, "budget_utilization": 0.0125},
            "outcome": {"status": status}
        });
        if let Some(consumptions) = consumptions {
            envelope["consumptions"] = consumptions;
        }
        serde_json::to_vec(&envelope).expect("fixture bytes")
    }

    fn program_history(records: &[Vec<u8>]) -> Vec<super::ProgramRecord> {
        let rows: Vec<evidence::EvidenceRecord> = records
            .iter()
            .enumerate()
            .map(|(index, bytes)| evidence::EvidenceRecord {
                seq: i64::try_from(index).unwrap() + 1,
                request_id: "01900000-0000-7000-8000-000000000411".to_owned(),
                prev_record_hash: String::new(),
                record_hash: String::new(),
                envelope: bytes.clone(),
            })
            .collect();
        super::parse_program_records(&rows).expect("program records parse")
    }

    #[test]
    fn program_and_approve_prd_verbs_parse() {
        let program = Cli::try_parse_from([
            "mambo",
            "program",
            "examples/epic-sample.md",
            "--budget-usd",
            "25.0",
            "--no-watch",
        ])
        .unwrap();
        assert!(matches!(
            program.command,
            Some(Command::Program { epic_file: Some(epic_file), budget_usd: Some(budget), no_watch: true, command: None, .. })
                if epic_file == "examples/epic-sample.md"
                    && (budget - 25.0).abs() < f64::EPSILON
        ));
        let approve =
            Cli::try_parse_from(["mambo", "approve", "prd", "an-id", "--approver", "operator"])
                .unwrap();
        assert!(matches!(
            approve.command,
            Some(Command::Approve { command: ApproveCommand::Prd { request_id, reject: false, .. } })
                if request_id == "an-id"
        ));
        // A rejection without a note file is refused at parse time, and a
        // note file without --reject likewise: the pair travels together.
        assert!(
            Cli::try_parse_from([
                "mambo",
                "approve",
                "prd",
                "an-id",
                "--approver",
                "o",
                "--reject"
            ])
            .is_err()
        );
        assert!(
            Cli::try_parse_from([
                "mambo",
                "approve",
                "prd",
                "an-id",
                "--approver",
                "o",
                "--note-file",
                "note.md"
            ])
            .is_err()
        );
    }

    /// MAMBO-3-47: the Gate D verbs parse — `approve dag` mirrors
    /// `approve prd` (including the --reject/--note-file pairing) and
    /// `program show` coexists with the bare epic-file submission form.
    #[test]
    fn approve_dag_and_program_show_verbs_parse() {
        let approve =
            Cli::try_parse_from(["mambo", "approve", "dag", "an-id", "--approver", "operator"])
                .unwrap();
        assert!(matches!(
            approve.command,
            Some(Command::Approve { command: ApproveCommand::Dag { request_id, reject: false, note_file: None, digest: None, .. } })
                if request_id == "an-id"
        ));
        assert!(
            Cli::try_parse_from([
                "mambo",
                "approve",
                "dag",
                "an-id",
                "--approver",
                "o",
                "--reject"
            ])
            .is_err()
        );
        assert!(
            Cli::try_parse_from([
                "mambo",
                "approve",
                "dag",
                "an-id",
                "--approver",
                "o",
                "--note-file",
                "note.md"
            ])
            .is_err()
        );
        let show = Cli::try_parse_from(["mambo", "program", "show", "an-id", "--json"]).unwrap();
        assert!(matches!(
            show.command,
            Some(Command::Program { command: Some(ProgramCommand::Show { request_id, json: true }), .. })
                if request_id == "an-id"
        ));
    }

    #[test]
    fn prd_eligibility_requires_a_pending_unconsumed_terminal() {
        let pending = program_history(&[program_terminal_json("pending", None)]);
        super::prd_ratification_eligibility(&pending).expect("pending terminal is eligible");

        let escalated = program_history(&[program_terminal_json("escalated", None)]);
        let error = super::prd_ratification_eligibility(&escalated).unwrap_err();
        assert!(error.contains("expected pending"), "{error}");

        let consumed = program_history(&[
            program_terminal_json("pending", None),
            program_terminal_json(
                "pending",
                Some(json!([{
                    "approval_id": "01900000-0000-7000-8000-000000000433",
                    "gate": "prd",
                    "approved_digest": format!("sha256:{}", "ab".repeat(32)),
                    "consumer_key": "program:x:prd-ratification",
                    "consumed_at": "2026-12-02T12:05:00Z"
                }])),
            ),
        ]);
        let error = super::prd_ratification_eligibility(&consumed).unwrap_err();
        assert!(error.contains("already ratified"), "{error}");
    }

    #[test]
    fn prd_digest_binds_the_last_pm_or_revise_artifact_and_fails_closed() {
        let history = program_history(&[program_terminal_json("pending", None)]);
        assert_eq!(
            super::prd_digest(&history).expect("digest located"),
            format!("sha256:{}", "ab".repeat(32))
        );

        // A pm stage with no (or several) artifacts is ambiguous: refuse.
        let mut naked: serde_json::Value =
            serde_json::from_slice(&program_terminal_json("pending", None)).unwrap();
        naked["stages"][0]
            .as_object_mut()
            .unwrap()
            .remove("artifacts");
        let history = program_history(&[serde_json::to_vec(&naked).unwrap()]);
        assert!(
            super::prd_digest(&history)
                .unwrap_err()
                .contains("no artifact digest")
        );

        let mut doubled: serde_json::Value =
            serde_json::from_slice(&program_terminal_json("pending", None)).unwrap();
        doubled["stages"][0]["artifacts"] = json!([
            format!("sha256:{}", "ab".repeat(32)),
            format!("sha256:{}", "cd".repeat(32))
        ]);
        let history = program_history(&[serde_json::to_vec(&doubled).unwrap()]);
        assert!(
            super::prd_digest(&history)
                .unwrap_err()
                .contains("ambiguous")
        );
    }

    // --- MAMBO-3-62: named invariants at Gate P --------------------------

    /// A fixture PRD whose requirement text the invariant entries cite.
    fn prd_with(section: &str) -> String {
        format!(
            "## Executive Summary\nA refund service.\n\n\
             ## Problem Statement\nRefunds are manual.\n\n\
             ## User Personas\n- Operator: issues refunds.\n\n\
             ## User Journeys\n1. Operator refunds an order.\n\n\
             ## Feature Requirements\n\
             - P0: Issue refunds\n\
             - [ ] A refunded order shows a single refund record.\n\n\
             Budget envelope: $40.00 USD\n\n{section}"
        )
    }

    /// AC2 at the gate: a requirements document without the section
    /// ratifies, and the skip is stated — never silently nothing.
    #[test]
    fn gate_p_passes_a_prd_without_the_section_and_states_the_skip() {
        let prd = prd_with("");
        super::refuse_malformed_invariants(&prd).expect("absent section never blocks");
        let view = super::NamedInvariantsView::of_prd(&prd);
        assert_eq!(view, super::NamedInvariantsView::Absent);
        assert!(
            super::render_named_invariants(&view).contains(
                "(skipped: the requirements document declares no `Named invariants:` section)"
            ),
            "{}",
            super::render_named_invariants(&view)
        );
    }

    /// AC3 at the gate: the surface the operator reads while ratifying
    /// renders every claim and the requirement it came from.
    #[test]
    fn gate_p_renders_the_named_invariant_block_the_ratification_covers() {
        let prd = prd_with(
            "Named invariants:\n\
             - INV-1: A refund is never issued twice for the same order. \
             (from: P0: Issue refunds)\n",
        );
        super::refuse_malformed_invariants(&prd).expect("well-formed section never blocks");
        let rendered = super::render_named_invariants(&super::NamedInvariantsView::of_prd(&prd));
        assert_eq!(
            rendered,
            "named invariants:\n  \
             INV-1: A refund is never issued twice for the same order.\n    \
             from: P0: Issue refunds"
        );
    }

    /// A malformed section blocks the reservation outright: the refusal
    /// names the rule, the exact line, and the remedy, and nothing has
    /// been written when it fires.
    #[test]
    fn gate_p_refuses_to_reserve_against_a_malformed_section() {
        let prd = prd_with(
            "Named invariants:\n\
             - INV-2: A refund is never issued twice for the same order. \
             (from: P0: Issue refunds)\n",
        );
        let failure = super::refuse_malformed_invariants(&prd).unwrap_err();
        assert!(
            failure.message.contains("nothing was reserved"),
            "{}",
            failure.message
        );
        assert!(failure.message.contains("PRD004"), "{}", failure.message);
        assert!(
            failure.message.contains("expected INV-1"),
            "{}",
            failure.message
        );
        let line = prd
            .lines()
            .position(|line| line.contains("INV-2"))
            .expect("fixture line")
            + 1;
        assert!(
            failure.message.contains(&format!("(line {line})")),
            "{}",
            failure.message
        );
    }

    #[test]
    fn non_program_chains_are_refused_by_the_program_parser() {
        let plan_envelope = json!({"schema_version": "evidence-envelope.v0"});
        let rows = vec![evidence::EvidenceRecord {
            seq: 1,
            request_id: "an-id".to_owned(),
            prev_record_hash: String::new(),
            record_hash: String::new(),
            envelope: serde_json::to_vec(&plan_envelope).unwrap(),
        }];
        let error = super::parse_program_records(&rows).unwrap_err();
        assert!(error.contains("not a program chain"), "{error}");
    }

    #[test]
    fn prd_grant_envelope_is_stage_less_and_carries_the_approval() {
        let history = program_history(&[program_terminal_json("pending", None)]);
        let latest = &history[0].envelope;
        let digest = format!("sha256:{}", "ab".repeat(32));
        let envelope = super::prd_outcome_envelope(
            latest,
            contracts::EvidenceOutcome {
                status: OutcomeStatus::Accepted,
                acceptance_basis: Some(vec![AcceptanceBasis::HumanVerdict]),
                measures: None,
                escalation: None,
            },
            Some(vec![super::EvidenceApprovalV1 {
                gate: super::PRD_APPROVAL_GATE.to_owned(),
                approver: "operator".to_owned(),
                approved_digest: digest.clone(),
                granted_at: Utc::now(),
            }]),
        );
        assert!(envelope.stages.is_empty());
        assert_eq!(envelope.request_id, latest.request_id);
        assert_eq!(envelope.outcome.status, OutcomeStatus::Accepted);
        let approvals = envelope.approvals.as_deref().expect("approval present");
        assert_eq!(approvals.len(), 1);
        assert_eq!(approvals[0].approved_digest, digest);
        // The grant record validates under the program evidence schema.
        evidence::validate_declared(&serde_json::to_vec(&envelope).unwrap())
            .expect("grant envelope is schema-valid");
    }

    // -----------------------------------------------------------------
    // Policy auto-approval (risk-tiers.v0): T0-T2 plans are approved by
    // the policy principal and dispatched; T3 parks awaiting a human.
    // -----------------------------------------------------------------

    /// The repository identity config of record, exactly as the CLI loads
    /// it, must declare the policy principal with the approve grant (and
    /// nothing more): the auto-approval path is lawful under the same
    /// fail-closed identity policy that governs human approvers.
    #[test]
    fn repository_identity_config_declares_the_policy_principal() {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../config/identity.v1.toml");
        let repository_policy = identity::IdentityPolicy::load(&path).expect("config loads");
        assert!(repository_policy.is_declared(policy::POLICY_PRINCIPAL));
        assert!(repository_policy.is_granted(policy::POLICY_PRINCIPAL, identity::Action::Approve));
        assert!(!repository_policy.is_granted(policy::POLICY_PRINCIPAL, identity::Action::Revoke));
        assert!(!repository_policy.is_granted(
            policy::POLICY_PRINCIPAL,
            identity::Action::ResolveEscalation
        ));
    }

    /// A minimal single-member decomposition satisfying the N7a grammar.
    const AUTONOMY_PARENT_ID: &str = "SALSA-AUTO";

    fn autonomy_decomposition() -> String {
        format!(
            "# {AUTONOMY_PARENT_ID}: autonomy fixture plan\n\npreamble shared context\n\n\
             # {AUTONOMY_PARENT_ID}-A: only member\n\nbody of member A\n"
        )
    }

    /// Seeds a converged (pending) planning run at `tier`: plan,
    /// decomposition, and member ticket in CAS, the v0 planning terminal
    /// (architect + tickets stages), and the intake row execution reads
    /// its pinned targets from. Returns the planning id, the plan digest,
    /// and the sole member's ticket digest.
    async fn seed_autonomy_plan(pool: &PgPool, tier: &str) -> (uuid::Uuid, String, String) {
        let planning_id = uuid::Uuid::now_v7();
        let artifacts = ArtifactStore::new(pool.clone());
        let plan_digest = artifacts
            .put(
                b"the converged autonomy source plan",
                "text/markdown",
                Provenance::Factory,
            )
            .await
            .expect("seed: plan artifact");
        let decomposition = autonomy_decomposition();
        let decomposition_digest = artifacts
            .put(
                decomposition.as_bytes(),
                "text/markdown",
                Provenance::Factory,
            )
            .await
            .expect("seed: decomposition artifact");
        let members = orchestration::execution::tickets::members(
            AUTONOMY_PARENT_ID,
            decomposition.as_bytes(),
        )
        .expect("fixture members");
        assert_eq!(members.len(), 1, "fixture declares one member");
        let member_ticket_digest = artifacts
            .put(&members[0].bytes, "text/markdown", Provenance::Factory)
            .await
            .expect("seed: member ticket artifact");

        let stage = |name: &str, artifact: &str| {
            json!({
                "stage_id": uuid::Uuid::now_v7(),
                "name": name,
                "kind": "deterministic",
                "verdict_kind": "report-only",
                "verdict": "report",
                "started_at": "2026-01-01T00:00:00Z",
                "ended_at": "2026-01-01T00:00:01Z",
                "attempts": 1,
                "artifacts": [artifact],
            })
        };
        let terminal = json!({
            "schema_version": "evidence-envelope.v0",
            "request_id": planning_id,
            "provenance": { "workflow_version": "test", "policy_version": "test" },
            "stages": [
                stage("architect", &plan_digest),
                stage("tickets", &decomposition_digest),
            ],
            "policy": { "risk_tier": tier, "decisions": [] },
            "economics": { "model_cost_usd": 0.0, "budget_utilization": 0.0 },
            "outcome": { "status": "pending" },
        });
        EvidenceStore::new(pool.clone())
            .append(&serde_json::to_vec(&terminal).unwrap())
            .await
            .expect("seed: planning terminal");

        sqlx::query(
            "INSERT INTO intake_records (request_id, ticket_digest, requester_principal, \
             submitted_at, risk_tier, target_refs, policy_rule, policy_decision, disposition, \
             admitted_at) VALUES ($1::uuid, $2, $3, now(), $4, $5::jsonb, 'risk-tiers.v0', \
             'auto-proceed', 'admitted', now())",
        )
        .bind(planning_id.to_string())
        .bind(format!("sha256:{}", "c".repeat(64)))
        .bind("operator/mario-guerra")
        .bind(tier)
        .bind(json!([format!("example/repo@{}", "a".repeat(40))]).to_string())
        .execute(pool)
        .await
        .expect("seed: intake record");

        (planning_id, plan_digest, member_ticket_digest)
    }

    /// MAMBO-5-03 (gap #75) criterion 1: a converged T0 plan reaches
    /// execution-dispatched with NO client driver — the server-side
    /// driver (the same step the planning workflow's pending terminal
    /// runs) grants the policy-principal approval through the exact
    /// digest-bound reserve + grant path a human approval takes and
    /// prepares the member dispatch purely from durable records.
    /// Admission consumes the auto-approval exactly like a human one, and
    /// after the member is accepted the chain parks at publication (a
    /// human verb).
    #[test]
    #[ignore = "requires explicit disposable PostgreSQL credentials; never targets the factory database"]
    fn policy_auto_approval_dispatches_a_converged_t0_plan() {
        tokio::runtime::Runtime::new().unwrap().block_on(async {
            with_disposable_database("autonomy_t0", |writer| async move {
                let path =
                    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../config/identity.v1.toml");
                let repository_policy =
                    identity::IdentityPolicy::load(&path).expect("config loads");
                let (planning_id, plan_digest, member_ticket_digest) =
                    seed_autonomy_plan(&writer, "T0").await;
                let planning = planning_id.to_string();

                let step = orchestration::autonomy::plan_autonomy_step(
                    &writer,
                    &repository_policy,
                    &planning,
                )
                .await
                .expect("server autonomy step succeeds for T0");
                let orchestration::autonomy::AutonomyStep::Dispatch {
                    tier,
                    request,
                    member_id,
                    ticket_index,
                } = step
                else {
                    panic!("expected a dispatched member");
                };
                let execution_request_id = request.request_id;
                assert_eq!(tier, contracts::RiskTier::T0);
                assert_eq!(ticket_index, 0);
                assert_eq!(member_id, format!("{AUTONOMY_PARENT_ID}-A"));
                assert_eq!(request.planning_request_id, planning_id);
                assert_eq!(request.asserted_plan_digest, plan_digest);
                assert_eq!(request.ticket_index, 0);
                assert_eq!(request.parent_ticket_id, AUTONOMY_PARENT_ID);
                assert_eq!(request.retry_of, None);
                // The execution identity is a pure function of durable
                // records, so any concurrent driver converges on it.
                assert_eq!(execution_request_id.get_version_num(), 7);

                // The approval row is digest-bound and attributed to the
                // policy principal, reserved until admission consumes it.
                let approvals_store = approvals::Approvals::new(writer.clone());
                let rows = approvals_store.for_request(&planning).await.unwrap();
                assert_eq!(rows.len(), 1, "exactly one approval row");
                assert_eq!(rows[0].approver, policy::POLICY_PRINCIPAL);
                assert_eq!(rows[0].gate, PLAN_APPROVAL_GATE);
                assert_eq!(rows[0].approved_digest, plan_digest);
                assert_eq!(rows[0].state, ApprovalState::Reserved);

                // The grant evidence record has the human-approval shape:
                // digest-bound approvals[] entry, distinguishable only by
                // the approver principal.
                let evidence = EvidenceStore::new(writer.clone());
                let records = evidence.get_by_request_id(&planning).await.unwrap();
                assert_eq!(records.len(), 2, "terminal + grant");
                let grant: serde_json::Value =
                    serde_json::from_slice(&records[1].envelope).unwrap();
                assert_eq!(grant["approvals"][0]["gate"], json!(PLAN_APPROVAL_GATE));
                assert_eq!(
                    grant["approvals"][0]["approver"],
                    json!(policy::POLICY_PRINCIPAL)
                );
                assert_eq!(grant["approvals"][0]["approved_digest"], json!(plan_digest));

                // Dispatch-time visibility row exists for the execution.
                let (dispatches,): (i64,) = sqlx::query_as(
                    "SELECT count(*) FROM execution_dispatches \
                     WHERE request_id = $1::uuid AND planning_request_id = $2::uuid",
                )
                .bind(execution_request_id.to_string())
                .bind(&planning)
                .fetch_one(&writer)
                .await
                .unwrap();
                assert_eq!(dispatches, 1);

                // Idempotent re-drive: a second server step (a replay, or
                // an attached CLI racing after the fact) reconciles the
                // same reserved approval and prepares the byte-identical
                // request — duplicate dispatch is a no-op.
                let step = orchestration::autonomy::plan_autonomy_step(
                    &writer,
                    &repository_policy,
                    &planning,
                )
                .await
                .expect("second server step succeeds");
                let orchestration::autonomy::AutonomyStep::Dispatch {
                    request: replayed, ..
                } = step
                else {
                    panic!("expected the replay to converge on the dispatch");
                };
                assert_eq!(
                    serde_json::to_value(&replayed).unwrap(),
                    serde_json::to_value(&request).unwrap(),
                    "the replayed request is identical"
                );
                let rows_after = approvals_store.for_request(&planning).await.unwrap();
                assert_eq!(rows_after.len(), 1, "still exactly one approval row");

                // Admission consumes the auto-approval under the standard
                // execution consumer key: the blessed consume_verified path,
                // identical to a human-granted dispatch approval.
                let consumer_key = request.consumer_key();
                orchestration::consumption::consume_verified(
                    &approvals_store,
                    &ArtifactStore::new(writer.clone()),
                    &evidence,
                    &rows[0].approval_id,
                    &consumer_key,
                    &plan_digest,
                )
                .await
                .expect("admission consumes the policy grant");
                let rows = approvals_store.for_request(&planning).await.unwrap();
                assert_eq!(rows[0].state, ApprovalState::Consumed);
                assert_eq!(rows[0].consumer_key.as_deref(), Some(consumer_key.as_str()));

                // After the member's accepted terminal, the next policy step
                // parks at publication: an accountable operator verb, so the
                // chain stops exactly where policy requires a human.
                let accepted = json!({
                    "schema_version": "evidence-envelope.v2",
                    "request_id": execution_request_id,
                    "request_type": "execute",
                    "provenance": { "workflow_version": "test", "policy_version": "test" },
                    // A real terminal asserts work with a non-empty stage
                    // list; the live-terminal scan skips stage-less records
                    // as narrations, so the fixture must carry one stage.
                    "stages": [{
                        "stage_id": "01900000-0000-7000-8000-000000000777",
                        "name": "test",
                        "kind": "deterministic",
                        "verdict_kind": "pass-fail",
                        "verdict": "pass",
                        "started_at": "2026-11-20T12:00:00Z",
                        "ended_at": "2026-11-20T12:00:01Z",
                        "attempts": 1
                    }],
                    "policy": { "risk_tier": "T0", "decisions": [] },
                    "economics": { "model_cost_usd": 0.0, "budget_utilization": 0.0 },
                    "outcome": { "status": "accepted", "acceptance_basis": ["ci-green"],
                        "measures": [
                            format!("admission.ticket_digest={member_ticket_digest}"),
                            format!("result-tree.v1=sha256:{}", "d".repeat(64)),
                        ]},
                });
                evidence
                    .append(&serde_json::to_vec(&accepted).unwrap())
                    .await
                    .expect("accepted execution terminal");
                let step = orchestration::autonomy::plan_autonomy_step(
                    &writer,
                    &repository_policy,
                    &planning,
                )
                .await
                .expect("post-acceptance step succeeds");
                assert!(
                    matches!(
                        step,
                        orchestration::autonomy::AutonomyStep::Parked {
                            decision: orchestration::execution::closure::ClosureDecision
                                ::PublicationParked { .. }
                        }
                    ),
                    "the chain parks at the human publication verb"
                );
            })
            .await;
        });
    }

    /// A tier raised mid-flight governs the approval decision: a plan that
    /// entered at T0 but whose latest record carries T3 (tiers are never
    /// lowered) awaits a human, not the policy principal.
    #[test]
    #[ignore = "requires explicit disposable PostgreSQL credentials; never targets the factory database"]
    fn raised_tier_governs_the_auto_approval_decision() {
        tokio::runtime::Runtime::new().unwrap().block_on(async {
            with_disposable_database("autonomy_raise", |writer| async move {
                let path =
                    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../config/identity.v1.toml");
                let repository_policy =
                    identity::IdentityPolicy::load(&path).expect("config loads");
                let (planning_id, _digest, _member) = seed_autonomy_plan(&writer, "T0").await;
                let planning = planning_id.to_string();
                // A later record raises the tier to T3; the latest record is
                // authoritative for the decision.
                let raised = json!({
                    "schema_version": "evidence-envelope.v0",
                    "request_id": planning_id,
                    "provenance": { "workflow_version": "test", "policy_version": "test" },
                    "stages": [],
                    "policy": { "risk_tier": "T3", "tier_raised": true, "decisions": [] },
                    "economics": { "model_cost_usd": 0.0, "budget_utilization": 0.0 },
                    "outcome": { "status": "pending" },
                });
                EvidenceStore::new(writer.clone())
                    .append(&serde_json::to_vec(&raised).unwrap())
                    .await
                    .expect("raised-tier record");

                let step = orchestration::autonomy::plan_autonomy_step(
                    &writer,
                    &repository_policy,
                    &planning,
                )
                .await
                .expect("the raised-tier decision writes nothing");
                assert!(
                    matches!(
                        step,
                        orchestration::autonomy::AutonomyStep::AwaitingHuman {
                            tier: contracts::RiskTier::T3
                        }
                    ),
                    "the raised tier (T3) drives the decision"
                );
                assert!(
                    approvals::Approvals::new(writer.clone())
                        .for_request(&planning)
                        .await
                        .unwrap()
                        .is_empty(),
                    "no policy approval was minted"
                );
            })
            .await;
        });
    }

    /// A converged T3 plan keeps today's behavior exactly: the policy step
    /// decides human approval, writes nothing, and the human grant path
    /// still works afterwards.
    #[test]
    #[ignore = "requires explicit disposable PostgreSQL credentials; never targets the factory database"]
    fn t3_plan_parks_pending_awaiting_human_approval() {
        tokio::runtime::Runtime::new().unwrap().block_on(async {
            with_disposable_database("autonomy_t3", |writer| async move {
                let path =
                    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../config/identity.v1.toml");
                let repository_policy =
                    identity::IdentityPolicy::load(&path).expect("config loads");
                let (planning_id, plan_digest, _member) = seed_autonomy_plan(&writer, "T3").await;
                let planning = planning_id.to_string();

                let step = orchestration::autonomy::plan_autonomy_step(
                    &writer,
                    &repository_policy,
                    &planning,
                )
                .await
                .expect("the T3 decision writes nothing");
                assert!(
                    matches!(
                        step,
                        orchestration::autonomy::AutonomyStep::AwaitingHuman {
                            tier: contracts::RiskTier::T3
                        }
                    ),
                    "T3 awaits an accountable human (criterion 2: no auto-grant)"
                );

                // Nothing was written: no approval rows, no new evidence.
                let approvals_store = approvals::Approvals::new(writer.clone());
                assert!(
                    approvals_store
                        .for_request(&planning)
                        .await
                        .unwrap()
                        .is_empty()
                );
                let evidence = EvidenceStore::new(writer.clone());
                assert_eq!(
                    evidence.get_by_request_id(&planning).await.unwrap().len(),
                    1
                );

                // The accountable human path is untouched.
                approve_plan_inner(
                    &writer,
                    &repository_policy,
                    &planning,
                    "operator/mario-guerra",
                    false,
                    None,
                )
                .await
                .expect("human approval still works for T3");
                let rows = approvals_store.for_request(&planning).await.unwrap();
                assert_eq!(rows.len(), 1);
                assert_eq!(rows[0].approver, "operator/mario-guerra");
                assert_eq!(rows[0].approved_digest, plan_digest);
                assert_eq!(rows[0].state, ApprovalState::Reserved);
            })
            .await;
        });
    }

    /// MAMBO-5-03 (gap #75) criterion 3: the server-side driver and a
    /// concurrently attached CLI racing on the same converged plan mint
    /// exactly one approval and record exactly one dispatch. Both drivers
    /// run the identical shared step (criterion 4: one implementation);
    /// the per-plan advisory lock serializes the reconcile-then-grant
    /// section and the deterministic execution request id makes the
    /// loser's dispatch a byte-identical no-op. The approval is consumed
    /// exactly once: the second consumption under the same consumer key
    /// replays instead of double-spending.
    #[test]
    #[ignore = "requires explicit disposable PostgreSQL credentials; never targets the factory database"]
    fn concurrent_drivers_converge_on_one_approval_and_one_dispatch() {
        tokio::runtime::Runtime::new().unwrap().block_on(async {
            with_disposable_database("autonomy_race", |writer| async move {
                let path =
                    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../config/identity.v1.toml");
                let repository_policy =
                    identity::IdentityPolicy::load(&path).expect("config loads");
                let (planning_id, plan_digest, _member) = seed_autonomy_plan(&writer, "T0").await;
                let planning = planning_id.to_string();

                let (server, client) = tokio::join!(
                    orchestration::autonomy::plan_autonomy_step(
                        &writer,
                        &repository_policy,
                        &planning
                    ),
                    orchestration::autonomy::plan_autonomy_step(
                        &writer,
                        &repository_policy,
                        &planning
                    ),
                );
                let (
                    orchestration::autonomy::AutonomyStep::Dispatch { request: first, .. },
                    orchestration::autonomy::AutonomyStep::Dispatch {
                        request: second, ..
                    },
                ) = (
                    server.expect("server driver succeeds"),
                    client.expect("client driver succeeds"),
                )
                else {
                    panic!("both racing drivers converge on the dispatch");
                };
                assert_eq!(
                    serde_json::to_value(&first).unwrap(),
                    serde_json::to_value(&second).unwrap(),
                    "both drivers prepare the byte-identical request"
                );

                // Exactly one approval row, attributed to the policy
                // principal and bound to the plan digest.
                let approvals_store = approvals::Approvals::new(writer.clone());
                let rows = approvals_store.for_request(&planning).await.unwrap();
                assert_eq!(rows.len(), 1, "exactly one approval was minted");
                assert_eq!(rows[0].approver, policy::POLICY_PRINCIPAL);
                assert_eq!(rows[0].approved_digest, plan_digest);
                assert_eq!(rows[0].state, ApprovalState::Reserved);

                // Exactly one grant evidence record (terminal + grant).
                let evidence = EvidenceStore::new(writer.clone());
                let records = evidence.get_by_request_id(&planning).await.unwrap();
                assert_eq!(records.len(), 2, "exactly one grant record was appended");

                // Exactly one dispatch-visibility row for the shared
                // deterministic execution request id.
                let (dispatches,): (i64,) = sqlx::query_as(
                    "SELECT count(*) FROM execution_dispatches \
                     WHERE planning_request_id = $1::uuid",
                )
                .bind(&planning)
                .fetch_one(&writer)
                .await
                .unwrap();
                assert_eq!(dispatches, 1, "exactly one dispatch was recorded");

                // Exactly one consumption: admission's CAS consumes once
                // and replays the identical consumer key thereafter.
                let artifacts = ArtifactStore::new(writer.clone());
                let consumed = orchestration::consumption::consume_verified(
                    &approvals_store,
                    &artifacts,
                    &evidence,
                    &first.approval_id,
                    &first.consumer_key(),
                    &plan_digest,
                )
                .await
                .expect("first consumption succeeds");
                assert!(matches!(
                    consumed.outcome,
                    approvals::ConsumeOutcome::Consumed
                ));
                let replayed = orchestration::consumption::consume_verified(
                    &approvals_store,
                    &artifacts,
                    &evidence,
                    &first.approval_id,
                    &first.consumer_key(),
                    &plan_digest,
                )
                .await
                .expect("replayed consumption is a no-op");
                assert!(matches!(
                    replayed.outcome,
                    approvals::ConsumeOutcome::Replayed
                ));
            })
            .await;
        });
    }

    // ---------------- review-loop grant (gap #73) ----------------

    #[test]
    fn grant_flag_pairs_only_with_accept_and_a_bounded_n() {
        use super::validate_grant_flag;
        // No flag: both decisions pass through untouched.
        assert!(validate_grant_flag(EscalationDecision::Accept, None).is_ok());
        assert!(validate_grant_flag(EscalationDecision::Reject, None).is_ok());
        // The grant pairs only with an accept.
        for granted in 1..=3 {
            assert!(validate_grant_flag(EscalationDecision::Accept, Some(granted)).is_ok());
        }
        let rejected = validate_grant_flag(EscalationDecision::Reject, Some(1)).unwrap_err();
        assert!(
            rejected.message.contains("--decision accept"),
            "{}",
            rejected.message
        );
        // N is bounded to 1..=3, fail-closed.
        assert!(validate_grant_flag(EscalationDecision::Accept, Some(0)).is_err());
        assert!(validate_grant_flag(EscalationDecision::Accept, Some(4)).is_err());
    }

    fn grant_probe_record(seq: i64, measures: Option<Vec<String>>) -> evidence::EvidenceRecord {
        let envelope = contracts::EvidenceEnvelopeV2 {
            schema_version: contracts::EVIDENCE_SCHEMA_VERSION_V2.to_owned(),
            request_id: uuid::Uuid::now_v7(),
            request_type: contracts::EvidenceRequestTypeV1::Execute,
            provenance: contracts::Provenance {
                workflow_version: "wf".to_owned(),
                policy_version: "pol".to_owned(),
                skill_versions: None,
                context_sources: None,
                target_refs: None,
            },
            stages: Vec::new(),
            compensations: None,
            checks: None,
            policy: contracts::PolicyRecord {
                risk_tier: contracts::RiskTier::T2,
                tier_raised: None,
                decisions: Vec::new(),
                exceptions: None,
            },
            economics: contracts::Economics {
                model_cost_usd: 0.0,
                imputed_cost_usd: None,
                execution_seconds: None,
                human_review_seconds: None,
                budget_utilization: 0.0,
            },
            decisions: None,
            approvals: None,
            consumptions: None,
            pull_request: None,
            release: None,
            outcome: contracts::EvidenceOutcomeV2 {
                status: OutcomeStatus::Pending,
                acceptance_basis: None,
                measures,
                escalation: None,
                disposition: None,
            },
        };
        evidence::EvidenceRecord {
            seq,
            request_id: envelope.request_id.to_string(),
            prev_record_hash: "0".repeat(64),
            record_hash: "1".repeat(64),
            envelope: serde_json::to_vec(&envelope).unwrap(),
        }
    }

    #[test]
    fn a_consumed_grant_is_detected_anywhere_in_the_chain() {
        use super::review_loop_grant_consumed;
        assert!(!review_loop_grant_consumed(&[]));
        // Records without the measure — or that are not v2 at all — do not
        // count as a consumed grant.
        let plain = grant_probe_record(1, Some(vec!["resume-basis: HumanVerdict abc".to_owned()]));
        let mut garbage = grant_probe_record(2, None);
        garbage.envelope = b"not json".to_vec();
        assert!(!review_loop_grant_consumed(&[
            plain.clone(),
            garbage.clone()
        ]));
        // One grant measure anywhere in the chain marks it consumed.
        let granted = grant_probe_record(
            3,
            Some(vec![
                orchestration::execution::resume::granted_review_loops_measure(2),
            ]),
        );
        assert!(review_loop_grant_consumed(&[plain, garbage, granted]));
    }

    /// A grant-carrying escalated terminal probe at `gate` with the given
    /// outcome measures — the shape the exercised-aware consumption rule
    /// (gap #79) reads.
    fn grant_terminal_probe(
        seq: i64,
        status: OutcomeStatus,
        gate: &str,
        measures: Vec<String>,
    ) -> evidence::EvidenceRecord {
        let mut record = grant_probe_record(seq, Some(measures));
        let mut envelope: contracts::EvidenceEnvelopeV2 =
            serde_json::from_slice(&record.envelope).unwrap();
        envelope.outcome.status = status;
        if status == OutcomeStatus::Escalated {
            envelope.outcome.escalation = Some(contracts::EscalationRecordV1 {
                gate: gate.to_owned(),
                iterations: 1,
                defects: vec!["stage-failure (BudgetDailyCeiling): ceiling".to_owned()],
                disposition: None,
            });
        }
        record.envelope = serde_json::to_vec(&envelope).unwrap();
        record
    }

    /// Gap #79: consumption is decided by USE. A grant whose terminal
    /// escalated with a recorded exercise count of ZERO is not consumed —
    /// the follow-up accept re-arms it — while an exercised, converged, or
    /// legacy (measure-less) terminal, and a grant with no terminal at
    /// all, each count as consumed, fail-closed.
    #[test]
    fn grant_consumption_is_decided_by_exercise_not_by_arming() {
        use super::review_loop_grant_consumed;
        let granted = orchestration::execution::resume::granted_review_loops_measure(1);
        let arming = grant_probe_record(1, Some(vec![granted.clone()]));

        // Never exercised: the resumed run died before any model call.
        let never_exercised = grant_terminal_probe(
            2,
            OutcomeStatus::Escalated,
            "fix",
            vec![
                granted.clone(),
                orchestration::execution::resume::exercised_review_loops_measure(0),
            ],
        );
        assert!(!review_loop_grant_consumed(&[
            arming.clone(),
            never_exercised.clone()
        ]));

        // Exercised once: spent.
        let exercised = grant_terminal_probe(
            3,
            OutcomeStatus::Escalated,
            "review",
            vec![
                granted.clone(),
                orchestration::execution::resume::exercised_review_loops_measure(1),
            ],
        );
        assert!(review_loop_grant_consumed(&[arming.clone(), exercised]));

        // Legacy terminal without the measure: consumed, fail-closed.
        let legacy =
            grant_terminal_probe(4, OutcomeStatus::Escalated, "review", vec![granted.clone()]);
        assert!(review_loop_grant_consumed(&[arming.clone(), legacy]));

        // Converged terminal: the grant did its job.
        let converged = grant_terminal_probe(5, OutcomeStatus::Accepted, "", vec![granted.clone()]);
        assert!(review_loop_grant_consumed(&[arming.clone(), converged]));

        // The LATEST grant terminal governs: a re-armed grant that later
        // converged is spent even though an earlier terminal never ran.
        let converged_after = grant_terminal_probe(6, OutcomeStatus::Accepted, "", vec![granted]);
        assert!(review_loop_grant_consumed(&[
            arming.clone(),
            never_exercised,
            converged_after
        ]));

        // A grant armed with no terminal yet is in flight: consumed.
        assert!(review_loop_grant_consumed(&[arming]));
    }

    /// Gap #79: the crash-window predicate routes a re-submission to the
    /// re-arm workflow key only when the resolved record is a declared-v2
    /// never-exercised grant terminal.
    #[test]
    fn crash_window_rearm_detection_reads_the_resolved_record() {
        use super::rearm_resolved_escalation;
        let never_exercised = grant_terminal_probe(
            7,
            OutcomeStatus::Escalated,
            "fix",
            vec![
                orchestration::execution::resume::granted_review_loops_measure(1),
                orchestration::execution::resume::exercised_review_loops_measure(0),
            ],
        );
        let exhausted = grant_terminal_probe(
            8,
            OutcomeStatus::Escalated,
            "review",
            vec![
                orchestration::execution::resume::granted_review_loops_measure(1),
                orchestration::execution::resume::exercised_review_loops_measure(1),
            ],
        );
        let records = [never_exercised, exhausted];
        assert!(rearm_resolved_escalation(&records, 7));
        assert!(!rearm_resolved_escalation(&records, 8));
        assert!(!rearm_resolved_escalation(&records, 9), "absent record");
    }

    // ---------------- review-budget grant (gap #88) ----------------

    /// AC3(d) and AC4: the budget grant pairs only with an accept, and
    /// never rides with the review-loop grant or an answer round. Every
    /// refusal is pure — it fires before any store is touched, so a
    /// rejected invocation writes no CAS document and appends no evidence.
    #[test]
    fn budget_grant_flag_pairs_only_with_accept_and_never_with_another_grant() {
        use super::{validate_answer_flag, validate_budget_grant_flag};
        // No flag: everything passes through untouched.
        assert!(validate_budget_grant_flag(EscalationDecision::Accept, None, false).is_ok());
        assert!(validate_budget_grant_flag(EscalationDecision::Reject, Some(2), false).is_ok());
        assert!(validate_budget_grant_flag(EscalationDecision::Accept, None, true).is_ok());

        // AC3(d): --decision reject refuses the grant outright.
        let rejected =
            validate_budget_grant_flag(EscalationDecision::Reject, None, true).unwrap_err();
        assert!(
            rejected.message.contains("--decision accept"),
            "{}",
            rejected.message
        );

        // AC4: the two grants are independently capped and resume
        // different stages, so arming both at once is meaningless.
        let mixed =
            validate_budget_grant_flag(EscalationDecision::Accept, Some(1), true).unwrap_err();
        assert!(
            mixed.message.contains("mutually exclusive"),
            "{}",
            mixed.message
        );

        // The answer-in-place flag refuses it too.
        let answered =
            validate_answer_flag(EscalationDecision::Accept, None, true, true).unwrap_err();
        assert!(
            answered.message.contains("mutually exclusive"),
            "{}",
            answered.message
        );
    }

    /// AC3(c) and AC4: the budget grant is consumed by ARMING anywhere in
    /// the chain, and its cap is independent of the review-loop grant's —
    /// a spent loop grant leaves the budget grant available, and the
    /// reverse holds too.
    #[test]
    fn consumed_review_budget_grants_are_detected_independently_of_loop_grants() {
        use super::{review_budget_grant_consumed, review_loop_grant_consumed};
        assert!(!review_budget_grant_consumed(&[]));

        let plain = grant_probe_record(1, Some(vec!["resume-basis: HumanVerdict abc".to_owned()]));
        let mut garbage = grant_probe_record(2, None);
        garbage.envelope = b"{not json".to_vec();
        let budget = grant_probe_record(
            3,
            Some(vec![
                "resume-basis: HumanVerdict abc".to_owned(),
                "granted-review-budget: 1.5x".to_owned(),
            ]),
        );
        assert!(!review_budget_grant_consumed(&[plain.clone(), garbage]));
        assert!(review_budget_grant_consumed(&[
            plain.clone(),
            budget.clone()
        ]));
        // AC4: the budget grant does not spend the loop grant.
        assert!(!review_loop_grant_consumed(&[plain.clone(), budget]));

        // ...and a spent loop grant does not spend the budget grant.
        let loops = grant_probe_record(
            4,
            Some(vec![
                "resume-basis: HumanVerdict abc".to_owned(),
                "granted-review-loops: 2".to_owned(),
            ]),
        );
        assert!(review_loop_grant_consumed(&[plain.clone(), loops.clone()]));
        assert!(!review_budget_grant_consumed(&[plain, loops]));
    }

    /// AC6: the flag's help text documents every validity condition an
    /// operator must satisfy, so the refusal is never a surprise.
    #[test]
    fn budget_grant_help_documents_its_exact_validity_conditions() {
        use clap::CommandFactory as _;
        let help = super::Cli::command()
            .find_subcommand_mut("escalation")
            .expect("escalation subcommand exists")
            .find_subcommand_mut("resolve")
            .expect("resolve subcommand exists")
            .render_long_help()
            .to_string();
        assert!(help.contains("--grant-review-budget"), "{help}");
        for condition in [
            "--decision accept",
            "review gate",
            "BudgetTurnCap",
            "BudgetWallTimeCap",
            "review-hold-exhaustion",
            "1.5x",
            "one",
            "mutually exclusive",
            "--grant-review-loops",
            "--answer-clarifications",
            "not grantable again",
        ] {
            assert!(
                help.contains(condition),
                "help text omits {condition:?}:\n{help}"
            );
        }
    }

    // ---------------- answer-in-place resume (gap #74) ----------------

    #[test]
    fn answer_flag_pairs_only_with_accept_and_never_with_a_grant() {
        use super::validate_answer_flag;
        // No flag: everything passes through untouched.
        assert!(validate_answer_flag(EscalationDecision::Accept, None, false, false).is_ok());
        assert!(validate_answer_flag(EscalationDecision::Reject, Some(1), false, false).is_ok());
        assert!(validate_answer_flag(EscalationDecision::Accept, None, false, true).is_ok());
        let rejected =
            validate_answer_flag(EscalationDecision::Reject, None, false, true).unwrap_err();
        assert!(
            rejected.message.contains("--decision accept"),
            "{}",
            rejected.message
        );
        let mixed =
            validate_answer_flag(EscalationDecision::Accept, Some(2), false, true).unwrap_err();
        assert!(
            mixed.message.contains("mutually exclusive"),
            "{}",
            mixed.message
        );
    }

    #[test]
    fn consumed_clarification_answers_are_detected_anywhere_in_the_chain() {
        use super::clarification_answers_consumed;
        assert!(!clarification_answers_consumed(&[]));
        let plain = grant_probe_record(1, Some(vec!["resume-basis: HumanVerdict abc".to_owned()]));
        let mut garbage = grant_probe_record(2, None);
        garbage.envelope = b"not json".to_vec();
        assert!(!clarification_answers_consumed(&[
            plain.clone(),
            garbage.clone()
        ]));
        let answered = grant_probe_record(
            3,
            Some(vec![
                orchestration::plan_resume::clarification_answers_measure("sha256:abc"),
            ]),
        );
        assert!(clarification_answers_consumed(&[plain, garbage, answered]));
    }

    /// Gap #74 crash-window predicate: only a declared-v0 escalated plan
    /// terminal at the critique gate carrying the needs-clarification
    /// marker is recoverable.
    #[test]
    fn clarification_resolved_escalation_requires_a_v0_clarification_terminal() {
        use super::clarification_resolved_escalation;
        let clarification = seeded_v0_record(
            7,
            "escalated",
            Some(json!({
                "gate": "critique",
                "iterations": 4,
                "defects": ["DEFECT: needs-clarification: AC2 is ambiguous"]
            })),
        );
        assert!(clarification_resolved_escalation(
            std::slice::from_ref(&clarification),
            7
        ));
        // Wrong seq, plain critique exhaustion, and non-v0 records refuse.
        assert!(!clarification_resolved_escalation(&[clarification], 8));
        let plain = seeded_v0_record(
            7,
            "escalated",
            Some(json!({
                "gate": "critique",
                "iterations": 4,
                "defects": ["DEFECT: the plan omits rollback"]
            })),
        );
        assert!(!clarification_resolved_escalation(&[plain], 7));
        let v2 = grant_probe_record(7, None);
        assert!(!clarification_resolved_escalation(&[v2], 7));
    }

    /// Gap #74 foot-gun guard: a plain accept bricks only when the latest
    /// record is a plan clarification escalation; plain critique
    /// exhaustion and non-v0 records resolve normally.
    #[test]
    fn plain_accept_bricks_only_a_plan_clarification_escalation() {
        use super::plain_accept_bricks_clarification;
        let clarification = seeded_v0_record(
            7,
            "escalated",
            Some(json!({
                "gate": "critique",
                "iterations": 4,
                "defects": ["DEFECT: needs-clarification: AC2 is ambiguous"]
            })),
        );
        let latest = LatestEnvelope::parse(&clarification.envelope).unwrap();
        assert!(plain_accept_bricks_clarification(&latest));
        let plain = seeded_v0_record(
            7,
            "escalated",
            Some(json!({
                "gate": "critique",
                "iterations": 4,
                "defects": ["DEFECT: the plan omits rollback"]
            })),
        );
        let latest = LatestEnvelope::parse(&plain.envelope).unwrap();
        assert!(!plain_accept_bricks_clarification(&latest));
        let v2 = grant_probe_record(7, None);
        let latest = LatestEnvelope::parse(&v2.envelope).unwrap();
        assert!(!plain_accept_bricks_clarification(&latest));
    }

    /// A declared-v0 evidence record with the given outcome status and
    /// optional escalation block, shaped the way the planning workflow
    /// stores terminals.
    fn seeded_v0_record(
        seq: i64,
        status: &str,
        escalation: Option<serde_json::Value>,
    ) -> evidence::EvidenceRecord {
        let mut outcome = json!({"status": status});
        if let Some(escalation) = escalation {
            outcome["escalation"] = escalation;
        }
        let envelope = json!({
            "schema_version": "evidence-envelope.v0",
            "request_id": "01900000-0000-7000-8000-000000000901",
            "provenance": {"workflow_version": "wf", "policy_version": "pol"},
            "stages": [],
            "policy": {"risk_tier": "T1", "decisions": []},
            "economics": {"model_cost_usd": 1.0, "budget_utilization": 0.05},
            "outcome": outcome
        });
        evidence::EvidenceRecord {
            seq,
            request_id: "01900000-0000-7000-8000-000000000901".to_owned(),
            prev_record_hash: "0".repeat(64),
            record_hash: "1".repeat(64),
            envelope: serde_json::to_vec(&envelope).unwrap(),
        }
    }

    // -- run-state payload parity (ADR-0014 §S2) -----------------------------
    //
    // The hand-assembled dispatch payloads must deserialize into the exact
    // request types the engine drives (`crates/orchestration/src/engine.rs`);
    // a drift here would park every enqueued run at its first derivation.

    /// The typed program envelope every Gate P/D dispatch starts from
    /// (after `orchestration::decomposition`'s fixture).
    fn parity_program_envelope() -> contracts::ProgramRequestEnvelope {
        serde_json::from_value(json!({
            "schema_version": "program-request.v0",
            "id": "01900000-0000-7000-8000-000000000311",
            "created_at": "2026-12-02T12:00:00Z",
            "type": "program",
            "requester": {"principal": "operator", "kind": "human"},
            "purpose": "Produce a PRD",
            "targets": [{"repo": "fixture/repo", "ref": "HEAD", "paths": ["docs/epics/epic.md"]}],
            "outcome": "A ratified PRD",
            "risk": {"tier": "T1", "reversibility": "reversible"},
            "authority": {"max_credential_ttl_seconds": 300},
            "budgets": {"wall_time_seconds": 3600, "cost_usd": 40.0},
            "execution_profile": {"plane_requirements": ["linux-container"]},
            "rollout_profile": "plan-only"
        }))
        .expect("typed program envelope")
    }

    /// The decomposition dispatch payload (`{id}--decomposition-1` and the
    /// `--decomposition-retry-1` rework) is byte-for-byte what the engine
    /// deserializes as `DurableDecompositionRequest`.
    #[test]
    fn decomposition_run_payload_matches_the_engine_request_shape() {
        let program = parity_program_envelope();
        let targets = vec!["fixture/repo@0123456789abcdef0123456789abcdef01234567".to_owned()];
        let prd_ref = format!("sha256:{}", "0d".repeat(32));
        let payload = super::decomposition_run_payload(
            &program,
            &targets,
            "fixture",
            1_000_000,
            &prd_ref,
            12.5,
            Some("Split the schema ticket."),
        );
        let decoded: orchestration::DurableDecompositionRequest =
            serde_json::from_value(payload).expect("the engine deserializes the payload");
        assert_eq!(
            decoded.request.mode,
            orchestration::decomposition::DecompositionMode::Standard
        );
        assert_eq!(decoded.request.request.id, program.id);
        assert_eq!(decoded.request.target_refs, targets);
        assert_eq!(decoded.request.checkout_ref, "fixture");
        assert_eq!(decoded.request.context_budget_bytes, 1_000_000);
        assert_eq!(decoded.request.prd_ref, prd_ref);
        assert!((decoded.request.prior_model_spend_usd - 12.5).abs() < f64::EPSILON);
        assert_eq!(
            decoded.request.rejection_note.as_deref(),
            Some("Split the schema ticket.")
        );

        // The fresh (non-rework) dispatch carries no note.
        let fresh = super::decomposition_run_payload(
            &program, &targets, "fixture", 1_000_000, &prd_ref, 0.0, None,
        );
        let decoded: orchestration::DurableDecompositionRequest =
            serde_json::from_value(fresh).expect("the engine deserializes the payload");
        assert_eq!(decoded.request.rejection_note, None);
        assert_eq!(
            decoded.request.mode,
            orchestration::decomposition::DecompositionMode::Standard
        );
    }

    /// The PRD rework dispatch payload (`{id}--prd-retry-1`) is exactly
    /// the engine's `DurableProgramRequest`.
    #[test]
    fn program_run_payload_matches_the_engine_request_shape() {
        let program = parity_program_envelope();
        let targets = vec!["fixture/repo@0123456789abcdef0123456789abcdef01234567".to_owned()];
        let payload = super::program_run_payload(
            &program,
            &targets,
            "fixture",
            524_288,
            "Tighten the rollout invariants.",
        );
        let decoded: orchestration::DurableProgramRequest =
            serde_json::from_value(payload).expect("the engine deserializes the payload");
        assert_eq!(decoded.request.request.id, program.id);
        assert_eq!(decoded.request.target_refs, targets);
        assert_eq!(decoded.request.checkout_ref, "fixture");
        assert_eq!(decoded.request.context_budget_bytes, 524_288);
        assert_eq!(
            decoded.request.rejection_note.as_deref(),
            Some("Tighten the rollout invariants.")
        );
    }

    /// The resume enqueues serialize the engine's own request types, and
    /// their digest-scoped run keys match the orchestration derivations
    /// (one key names one run; the bare id names the run itself).
    #[test]
    fn resume_payloads_and_run_keys_match_the_engine_expectations() {
        let request_id = uuid::Uuid::parse_str("01900000-0000-7000-8000-000000000312").unwrap();
        let digest = format!("sha256:{}", "ab".repeat(32));

        let execution = orchestration::execution::resume::ExecutionResumeRequest {
            request_id,
            disposition_digest: digest.clone(),
            granted_review_loops: Some(2),
            granted_review_budget: false,
        };
        let round: orchestration::execution::resume::ExecutionResumeRequest =
            serde_json::from_value(serde_json::to_value(&execution).unwrap())
                .expect("the engine deserializes the payload");
        assert_eq!(round.request_id, request_id);
        assert_eq!(round.disposition_digest, digest);
        assert_eq!(
            orchestration::execution::resume::resume_run_key(request_id, &digest),
            format!("{request_id}:resume:{digest}")
        );

        let plan = orchestration::plan_resume::PlanResumeRequest {
            request_id,
            disposition_digest: digest.clone(),
        };
        let round: orchestration::plan_resume::PlanResumeRequest =
            serde_json::from_value(serde_json::to_value(&plan).unwrap())
                .expect("the engine deserializes the payload");
        assert_eq!(round.request_id, request_id);
        assert_eq!(
            orchestration::plan_resume::plan_resume_run_key(request_id, &digest),
            format!("{request_id}:plan-resume:{digest}")
        );
    }

    /// The CLI delegation reaches the shared orchestration helper: a
    /// non-UUID request id is refused by THAT helper's parser (the
    /// delegation constructs no DB work and adds no second
    /// implementation).
    #[tokio::test]
    async fn rearm_delegation_reaches_the_shared_orchestration_helper() {
        let pool = sqlx::postgres::PgPoolOptions::new()
            .connect_lazy("postgres://factory@127.0.0.1:1/factory")
            .expect("lazy pool");
        let error = super::rearm_program_dispatch_after_disposition(&pool, "not-a-uuid")
            .await
            .expect_err("the shared helper validates the request id");
        assert!(
            error.contains("disposition request id") && error.contains("is not a UUID"),
            "expected the shared helper's validation error, got: {error}"
        );
    }

    /// Every recorded-disposition return path of the CLI resolver runs
    /// through `resolved_with_rearm`, which delegates the re-arm; its
    /// failure is surfaced with the recorded-disposition context rather
    /// than swallowed.
    #[tokio::test]
    async fn resolved_with_rearm_surfaces_delegation_errors() {
        let pool = sqlx::postgres::PgPoolOptions::new()
            .connect_lazy("postgres://factory@127.0.0.1:1/factory")
            .expect("lazy pool");
        let failure =
            super::resolved_with_rearm(&pool, "not-a-uuid", "sha256:fixture".to_owned(), 1, None)
                .await
                .expect_err("delegation failure is returned");
        assert!(
            failure.message.contains("program-dispatch re-arm failed")
                && failure.message.contains("is not a UUID"),
            "unexpected failure: {}",
            failure.message
        );
    }
}
