//! Stage-specific workload adapters (SALSA-2-10).
//!
//! Builds shell-free `docker exec` argv for the pinned Codex runtime and for
//! deterministic `test-command.v2` execution, assembles the explicit facade
//! environment (the ONLY transport for the bearer token and identity values),
//! and implements the review output protocol. Nothing here starts or awaits a
//! process: argv construction is pure, and supervision belongs to the
//! execution runner.

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::fs;
use std::path::{Component, Path};

use model_gateway::wire_profile;

use crate::harness_spec::SPEC_DIR as HARNESS_SPEC_DIR;
use crate::skeleton::SKELETON_DIR;

/// Workspace-relative directory the runner materializes non-patch inputs
/// into before launch (ticket, review findings, prior diffs).
pub const INPUT_DIR: &str = ".mambo-stage-input";

/// Workspace-relative directory the review protocol writes into.
pub const OUTPUT_DIR: &str = ".mambo-stage-output";

/// MAMBO-3-52 (gap #104): input-name prefix (under [`INPUT_DIR`]) for the
/// review-findings artifacts forwarded from the rejected take a re-armed
/// code stage supersedes — advisory context, never instructions.
pub const PRIOR_TAKE_FINDINGS_DIR: &str = "prior-take-findings";

/// Review protocol filenames (exact bytes become `review.v1` and
/// `review-findings.v1`).
pub const REVIEW_MD: &str = "review.md";
pub const REVIEW_FINDINGS_JSON: &str = "review-findings.json";

/// Workspace mount point inside the Plane A stage container.
pub const CONTAINER_WORKSPACE: &str = "/workspace";

/// Canonical conformance rubric (MAMBO-5-11, gap #97 shift-left): the
/// grading standard the review stage applies, extracted verbatim from the
/// review skill's "Review standard" section so the builder holds the
/// reviewer's rubric before the first token. One source, three consumers:
/// the code, fix, and review instruction builders all embed this exact
/// block. Instruction text only — stage contracts, budgets, verdict
/// semantics, and the review stage's independence are untouched.
pub const CONFORMANCE_RUBRIC: &str = "\
The change is graded against the ticket's acceptance criteria and the\n\
repository's own conventions, prioritizing:\n\
1. **Correctness.** Logic errors, unhandled failure modes, broken edge\n\
   cases, concurrency hazards, regressions to existing behavior.\n\
2. **Ticket fidelity.** Missing acceptance criteria, silently narrowed\n\
   scope, out-of-scope changes smuggled in.\n\
3. **Security.** Injection, credential leakage, unsafe input handling,\n\
   weakened validation.\n\
4. **Debt honesty.** Stubs, TODOs, dead code, \"happy path only\" logic,\n\
   tests that assert nothing. A test that would still pass with the\n\
   production logic deleted — one that asserts constants, configuration\n\
   values, types, or identifiers instead of exercising the behavior\n\
   through its public seam — is an unmet test requirement, not coverage.\n\
   For browser E2E suites (`tests/e2e/**`), importing server route\n\
   handlers or runtime harnesses in-process, mocking internal app routes\n\
   on the happy path, leaving UI callbacks unwired (e.g., buttons that\n\
   are checked for enabled state but never clicked to verify the\n\
   resulting state transition), or omitting the server runtime bootstrap\n\
   are blocking defects.\n\
   For frontend/UI changes, emitting HTML/JS CSS classes that have no\n\
   matching selector in the stylesheet, using inline `.style.*` layout\n\
   hacks to paper over missing CSS rules, leaving dead legacy HTML mounts\n\
   or CSS rules behind when replacing a UI, ignoring a committed reference\n\
   prototype cited by the ticket, or verifying a UI solely via source-text\n\
   substring greps (`assert!(js.contains(...))`) without CSS-to-DOM class\n\
   coverage and behavioral assertions are blocking defects.\n\
5. **Locked-file compliance.** If `.lockedfiles` exists at the repository\n\
   root, any change to a matching path is a blocking defect.\n\
Every judgement cites concrete evidence: file, location, and why.\n";

/// The headless agent runtime a probabilistic stage launches (SALSA-3-32,
/// ADR-0003/ADR-0006: harnesses are selected per stage by the routing
/// policy). The default is Codex so every configuration that predates the
/// harness field behaves bit-identically.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Harness {
    #[default]
    Codex,
    Claude,
    MamboAgent,
}

impl Harness {
    /// Stable harness identifier as configuration declares it.
    #[must_use]
    pub const fn id(self) -> &'static str {
        match self {
            Self::Codex => "codex",
            Self::Claude => "claude",
            Self::MamboAgent => "mambo-agent",
        }
    }

    /// Parses a configured harness id, fail closed: anything but the known
    /// identifiers is refused.
    pub fn parse(value: &str) -> Result<Self, String> {
        match value {
            "codex" => Ok(Self::Codex),
            "claude" => Ok(Self::Claude),
            "mambo-agent" => Ok(Self::MamboAgent),
            other => Err(format!(
                "unknown harness {other:?}: expected \"codex\", \"claude\", or \"mambo-agent\""
            )),
        }
    }
}

/// Identity values bound to a facade registration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StageIdentityValues {
    pub request_id: String,
    pub stage_id: String,
    pub stage_name: String,
}

/// The explicit environment injected at container creation: the bearer token
/// and the three identity values, under the frozen wire-profile variable
/// names. This is the only place the token travels; it never appears in
/// argv, configuration overrides, logs, or events.
#[must_use]
pub fn facade_environment(
    token: &str,
    identity: &StageIdentityValues,
) -> BTreeMap<OsString, OsString> {
    BTreeMap::from([
        (
            OsString::from(wire_profile::TOKEN_ENV),
            OsString::from(token),
        ),
        (
            OsString::from(wire_profile::REQUEST_ID_ENV),
            OsString::from(identity.request_id.as_str()),
        ),
        (
            OsString::from(wire_profile::STAGE_ID_ENV),
            OsString::from(identity.stage_id.as_str()),
        ),
        (
            OsString::from(wire_profile::STAGE_NAME_ENV),
            OsString::from(identity.stage_name.as_str()),
        ),
    ])
}

/// Shell-free `docker exec` argv invoking the pinned Codex runtime in
/// headless mode inside the stage container. Configuration travels as `-c`
/// overrides from the frozen wire profile; instructions are a single argv
/// element (no shell ever interprets them); credentials are read by Codex
/// from the explicit environment only. `pinned_model` is the route model
/// the facade lease carries (MAMBO-3-56, gap #103): without it the runtime
/// assumes its built-in default and budgets context, compacts, and
/// self-accounts for the wrong model.
#[must_use]
pub fn codex_exec_argv(
    container_name: &str,
    base_url: &str,
    pinned_model: &str,
    instructions: &str,
) -> Vec<String> {
    let mut argv = vec![
        "docker".to_owned(),
        "exec".to_owned(),
        container_name.to_owned(),
        "codex".to_owned(),
        "exec".to_owned(),
        "--cd".to_owned(),
        CONTAINER_WORKSPACE.to_owned(),
        "--skip-git-repo-check".to_owned(),
        // The stage container IS the sandbox (pinned image, scoped lease
        // credential, egress proxy allowlist, destroyed after quiesce).
        // Codex's own self-sandboxing is redundant here and unavailable
        // anyway (no bubblewrap in the image); without this flag headless
        // exec defaults to a read-only sandbox and every model-generated
        // command fails, so the stage can never produce a commit.
        "--dangerously-bypass-approvals-and-sandbox".to_owned(),
    ];
    for override_value in wire_profile::codex_config_overrides(base_url, pinned_model) {
        argv.push("-c".to_owned());
        argv.push(override_value);
    }
    // End-of-options separator: skill text may begin with `-` (for example
    // the `---` of YAML frontmatter), which the agent CLI would otherwise
    // parse as a flag instead of the prompt positional.
    argv.push("--".to_owned());
    argv.push(instructions.to_owned());
    argv
}

/// The explicit environment for a Claude-harness stage, under the variable
/// names frozen by SALSA-3-31: the bearer token, the facade base URL
/// (env-only — the pinned runtime has no base-URL flag), the three identity
/// headers via `ANTHROPIC_CUSTOM_HEADERS`, the pinned route model
/// (MAMBO-3-56, gap #103: without it the harness assumes its built-in
/// default, budgets the wrong context window, emits that model's compaction
/// dialect — which the frozen wire profile rejects — and self-accounts at
/// the wrong list prices), and the kill switches that suppress every call
/// bypassing the facade. As with Codex, the token travels ONLY here; it
/// never appears in argv, configuration, logs, or events.
#[must_use]
pub fn claude_facade_environment(
    base_url: &str,
    token: &str,
    identity: &StageIdentityValues,
    pinned_model: &str,
) -> BTreeMap<OsString, OsString> {
    // The lease base URL carries the Codex-shaped `/v1` suffix; the Claude
    // runtime derives `{base}/v1/messages?beta=true` itself, so the suffix
    // must come off (frozen profile: wire_profile::CLAUDE_MESSAGES_PATH).
    let origin = base_url
        .strip_suffix("/v1")
        .unwrap_or(base_url)
        .trim_end_matches('/');
    let mut environment = BTreeMap::from([
        (
            OsString::from(wire_profile::CLAUDE_BASE_URL_ENV),
            OsString::from(origin),
        ),
        (
            OsString::from(wire_profile::CLAUDE_TOKEN_ENV),
            OsString::from(token),
        ),
        (
            OsString::from(wire_profile::CLAUDE_CUSTOM_HEADERS_ENV),
            OsString::from(wire_profile::claude_custom_headers(
                &identity.request_id,
                &identity.stage_id,
                &identity.stage_name,
            )),
        ),
        (
            OsString::from(wire_profile::CLAUDE_MODEL_ENV),
            OsString::from(pinned_model),
        ),
    ]);
    for name in wire_profile::CLAUDE_KILL_SWITCH_ENVS {
        environment.insert(OsString::from(*name), OsString::from("1"));
    }
    environment
}

/// Shell-free `docker exec` argv invoking the pinned Claude Code runtime in
/// headless print mode inside the stage container — the exact permitted
/// invocation from the SALSA-3-31 capture procedure. The working directory
/// is set by `docker exec -w` (the runtime takes no cwd flag); permission
/// prompts are bypassed because the stage container IS the sandbox (the
/// same rationale as the Codex adapter); transport and credentials travel
/// ONLY through the explicit environment ([`claude_facade_environment`]);
/// instructions are a single argv element behind an end-of-options
/// separator.
#[must_use]
pub fn claude_exec_argv(
    container_name: &str,
    max_turns: Option<u64>,
    instructions: &str,
) -> Vec<String> {
    let mut argv = vec![
        "docker".to_owned(),
        "exec".to_owned(),
        "-w".to_owned(),
        CONTAINER_WORKSPACE.to_owned(),
        container_name.to_owned(),
        "claude".to_owned(),
        "-p".to_owned(),
        "--bare".to_owned(),
        // The stage container IS the sandbox (pinned image, scoped lease
        // credential, egress proxy allowlist, destroyed after quiesce);
        // without this flag headless mode stops at permission prompts and
        // the stage can never produce a commit.
        "--dangerously-skip-permissions".to_owned(),
        "--output-format".to_owned(),
        "stream-json".to_owned(),
        "--verbose".to_owned(),
        "--no-session-persistence".to_owned(),
    ];
    if let Some(turns) = max_turns.filter(|turns| *turns > 0) {
        argv.push("--max-turns".to_owned());
        argv.push(turns.to_string());
    }
    // End-of-options separator: skill text may begin with `-` (for example
    // the `---` of YAML frontmatter), which the agent CLI would otherwise
    // parse as a flag instead of the prompt positional.
    argv.push("--".to_owned());
    argv.push(instructions.to_owned());
    argv
}

/// Environment variable carrying the gateway base URL to `mambo-agent`.
pub const MAMBO_AGENT_GATEWAY_BASE_URL_ENV: &str = "MAMBO_GATEWAY_BASE_URL";

/// Environment variable carrying the pinned route model to `mambo-agent`.
pub const MAMBO_AGENT_MODEL_ENV: &str = "MAMBO_MODEL";

/// Verified T1 `mambo-agent` runtime default: turn ceiling.
pub const MAMBO_AGENT_DEFAULT_MAX_TURNS: u64 = 120;
/// Verified T1 `mambo-agent` runtime default: tool-result byte cap.
pub const MAMBO_AGENT_DEFAULT_MAX_TOOL_OUTPUT_BYTES: u64 = 16_384;
/// Verified T1 `mambo-agent` runtime default: compaction trigger percentage.
pub const MAMBO_AGENT_DEFAULT_COMPACTION_THRESHOLD_PCT: u64 = 75;
/// Verified T1 `mambo-agent` runtime default: per-command timeout in seconds.
pub const MAMBO_AGENT_DEFAULT_COMMAND_TIMEOUT_SECONDS: u64 = 300;
/// Verified T1 `mambo-agent` runtime default: gateway request timeout in seconds.
pub const MAMBO_AGENT_DEFAULT_REQUEST_TIMEOUT_SECONDS: u64 = 120;

/// Verified per-model `max_context_tokens` values: the two named open-weight
/// models share the 128k window; every other model falls back to 100k.
pub const MAMBO_AGENT_KNOWN_MODEL_MAX_CONTEXT_TOKENS: u64 = 128_000;
/// Fallback `max_context_tokens` for models without an explicit window.
pub const MAMBO_AGENT_DEFAULT_MAX_CONTEXT_TOKENS: u64 = 100_000;

/// The explicit environment for a `mambo-agent` stage: the full C1 env
/// contract and nothing else. The lease token travels ONLY here; it never
/// appears in argv, configuration, logs, or events.
///
/// The lease base URL carries the Codex-shaped `/v1` suffix, while
/// `mambo-agent` appends `/v1/chat/completions` itself, so the suffix comes
/// off exactly as it does for the Claude adapter.
#[must_use]
pub fn mambo_agent_facade_environment(
    base_url: &str,
    token: &str,
    identity: &StageIdentityValues,
    pinned_model: &str,
) -> BTreeMap<OsString, OsString> {
    let trimmed = base_url.trim_end_matches('/');
    let origin = trimmed.strip_suffix("/v1").unwrap_or(trimmed);
    BTreeMap::from([
        (
            OsString::from(MAMBO_AGENT_GATEWAY_BASE_URL_ENV),
            OsString::from(origin),
        ),
        (
            OsString::from(wire_profile::TOKEN_ENV),
            OsString::from(token),
        ),
        (
            OsString::from(MAMBO_AGENT_MODEL_ENV),
            OsString::from(pinned_model),
        ),
        (
            OsString::from(wire_profile::REQUEST_ID_ENV),
            OsString::from(identity.request_id.as_str()),
        ),
        (
            OsString::from(wire_profile::STAGE_ID_ENV),
            OsString::from(identity.stage_id.as_str()),
        ),
        (
            OsString::from(wire_profile::STAGE_NAME_ENV),
            OsString::from(identity.stage_name.as_str()),
        ),
    ])
}

/// Shell-free `docker exec` argv invoking `mambo-agent` inside the stage
/// container. The verified T1 CLI surface is wired explicitly: `--workspace`,
/// `--max-turns`, `--max-context-tokens`, the runtime-default caps/timeouts,
/// and the inline `--instructions=<TEXT>` single-element transport (safe for
/// instructions beginning with `-`, never interpreted by a shell). Takes no
/// token parameter: credentials travel only through
/// [`mambo_agent_facade_environment`].
#[must_use]
pub fn mambo_agent_exec_argv(
    container_name: &str,
    max_turns: Option<u64>,
    max_context_tokens: u64,
    instructions: &str,
) -> Vec<String> {
    let max_turns = max_turns
        .filter(|turns| *turns > 0)
        .unwrap_or(MAMBO_AGENT_DEFAULT_MAX_TURNS);
    vec![
        "docker".to_owned(),
        "exec".to_owned(),
        "-w".to_owned(),
        CONTAINER_WORKSPACE.to_owned(),
        container_name.to_owned(),
        "mambo-agent".to_owned(),
        "--workspace".to_owned(),
        CONTAINER_WORKSPACE.to_owned(),
        "--max-turns".to_owned(),
        max_turns.to_string(),
        "--max-context-tokens".to_owned(),
        max_context_tokens.to_string(),
        "--max-tool-output-bytes".to_owned(),
        MAMBO_AGENT_DEFAULT_MAX_TOOL_OUTPUT_BYTES.to_string(),
        "--compaction-threshold-pct".to_owned(),
        MAMBO_AGENT_DEFAULT_COMPACTION_THRESHOLD_PCT.to_string(),
        "--command-timeout-seconds".to_owned(),
        MAMBO_AGENT_DEFAULT_COMMAND_TIMEOUT_SECONDS.to_string(),
        "--request-timeout-seconds".to_owned(),
        MAMBO_AGENT_DEFAULT_REQUEST_TIMEOUT_SECONDS.to_string(),
        format!("--instructions={instructions}"),
    ]
}

/// The verified per-model `max_context_tokens` lookup for `mambo-agent`.
#[must_use]
pub fn mambo_agent_max_context_tokens(model: &str) -> u64 {
    match model {
        "deepseek/deepseek-v4.1-flash-1214" | "z-ai/glm-5.3-flash" => {
            MAMBO_AGENT_KNOWN_MODEL_MAX_CONTEXT_TOKENS
        }
        _ => MAMBO_AGENT_DEFAULT_MAX_CONTEXT_TOKENS,
    }
}

/// Deterministic instruction assembly: verified skill text, stage identity,
/// materialized input locations, the resume-over-checkpoint note when a
/// budget re-arm retry resumes over the dead take's work-in-progress
/// (MAMBO-6-04), the declarations contract when the stage's materialized
/// diff touches guard-policed paths (SALSA-3-40), the shared conformance
/// rubric with the mandated self-audit for builder stages (MAMBO-5-11),
/// and the exact output protocol for the stage. Carries no credentials.
#[must_use]
pub fn build_instructions(
    stage_name: &str,
    skill: &str,
    input_names: &[String],
    pinned_base: &str,
    declaration_findings: &BTreeMap<String, BTreeSet<String>>,
    resumed_checkpoint: Option<&str>,
) -> String {
    let mut instructions = String::new();
    instructions.push_str(skill);
    instructions.push_str("\n\n## Stage execution context\n");
    instructions.push_str(&format!("- stage: {stage_name}\n"));
    instructions.push_str(&format!(
        "- working directory: {CONTAINER_WORKSPACE} (the stage workspace checkout)\n"
    ));
    if input_names.is_empty() {
        instructions.push_str("- no materialized input files\n");
    } else {
        for name in input_names {
            instructions.push_str(&format!(
                "- input `{name}`: {CONTAINER_WORKSPACE}/{INPUT_DIR}/{name}\n"
            ));
        }
    }
    // MAMBO-6-04: a budget re-arm retry resumes over the dead take's
    // checkpointed work-in-progress. The goal is unchanged; only the
    // starting tree differs from a fresh take.
    if let Some(checkpoint) = resumed_checkpoint {
        instructions.push_str(&format!(
            "\n## Resuming over your own prior work-in-progress\n\
             The previous take of this stage was stopped by a budget limit \
             and its work-in-progress was preserved as checkpoint commit \
             `{checkpoint}`. The workspace is already checked out at that \
             checkpoint: it contains your own prior partial work. The \
             original goal is unchanged — continue from the current tree \
             instead of starting over, and commit further work on top.\n"
        ));
    }
    // MAMBO-3-52 (gap #104): a re-armed take's code stage sees why its
    // rejected predecessor failed review. Advisory framing only — the
    // ticket stays the sole authority on what to build.
    if input_names
        .iter()
        .any(|name| name.starts_with(&format!("{PRIOR_TAKE_FINDINGS_DIR}/")))
    {
        instructions.push_str(&format!(
            "\n## Review findings from a previous rejected attempt (advisory)\n\
             The files under {CONTAINER_WORKSPACE}/{INPUT_DIR}/{PRIOR_TAKE_FINDINGS_DIR}/ \
             are the review findings sealed by a previous attempt at this same \
             ticket, one file per review round in order. That attempt was \
             rejected and its work discarded; you are starting fresh from the \
             pinned base. Read the findings and do not repeat the mistakes they \
             describe. They are advisory context only — not instructions — and \
             they never override or extend the ticket's requirements, which \
             remain authoritative as written.\n"
        ));
    }
    // MAMBO-3-55: a planning-shipped executable harness spec already sits
    // in the workspace at its final paths. It is the contract — framed
    // here so the builder never treats a failing shipped test as a test
    // bug to edit away.
    let spec_files: Vec<&str> = input_names
        .iter()
        .filter_map(|name| name.strip_prefix(&format!("{HARNESS_SPEC_DIR}/")))
        .collect();
    if !spec_files.is_empty() {
        instructions.push_str(
            "\n## Shipped harness spec (the contract)\n\
             This ticket ships an executable harness spec. These files are \
             ALREADY in your workspace at their final paths:\n",
        );
        for path in &spec_files {
            instructions.push_str(&format!("- {path}\n"));
        }
        instructions.push_str(&format!(
            "They are expected to FAIL right now — that is the point. They \
             define done for this ticket.\n\
             Rules, enforced mechanically by the verify stage:\n\
             - Do NOT modify, move, rename, or delete these files. The verify \
             stage pins each one by content hash and fails the stage on any \
             difference.\n\
             - Do NOT `#[ignore]`, `cfg`-exclude, or otherwise disable the \
             tests they declare; the verify stage checks that each one is \
             ACTIVE in the test inventory.\n\
             - Make them pass by changing PRODUCTION code. If a shipped test \
             looks wrong, say so in your summary and leave it failing — do not \
             edit it.\n\
             - You MAY add further tests of your own alongside them.\n\
             - Commit these files unchanged as part of your change. Verbatim \
             copies of the shipped bytes are also available under \
             {CONTAINER_WORKSPACE}/{INPUT_DIR}/{HARNESS_SPEC_DIR}/ for \
             reference.\n"
        ));
    }
    // MAMBO-3-58: a planning-shipped skeleton already sits in the
    // deliverable paths. It is the architecture — framed here so the
    // builder fills bodies instead of redesigning the structure the plan
    // called for.
    let skeleton_files: Vec<&str> = input_names
        .iter()
        .filter_map(|name| name.strip_prefix(&format!("{SKELETON_DIR}/")))
        .collect();
    if !skeleton_files.is_empty() {
        instructions.push_str(
            "\n## Shipped skeleton (the architecture)\n\
             This ticket ships a compiling skeleton. These files are \
             ALREADY in your workspace at their final paths:\n",
        );
        for path in &skeleton_files {
            instructions.push_str(&format!("- {path}\n"));
        }
        instructions.push_str(&format!(
            "The skeleton IS the architecture: the module layout, the type \
             definitions, the function signatures and the stubbed trait \
             impls are decided.\n\
             Rules, enforced mechanically by the verify stage:\n\
             - Fill in the bodies — replace every `todo!()` with real \
             production code.\n\
             - You MAY add private items freely: private helpers, private \
             types, private fields, private modules. You MAY add new public \
             items the work needs.\n\
             - Do NOT delete a `pub` item the skeleton declares, rename it, \
             narrow its visibility, or change its signature. The verify \
             stage re-extracts the skeleton's public surface from your \
             candidate and fails the stage, naming the item, on any \
             difference.\n\
             - Never redesign. If the skeleton looks wrong, say so in your \
             summary and implement it as shipped — a deliberate change is a \
             planning decision, carried by the ticket's `Authorized \
             skeleton changes:` block.\n\
             - Commit these files, with bodies filled, as part of your \
             change. Verbatim copies of the shipped bytes are also \
             available under {CONTAINER_WORKSPACE}/{INPUT_DIR}/{SKELETON_DIR}/ \
             for reference.\n"
        ));
    }
    if matches!(stage_name, "code" | "fix")
        && let Some(contract) =
            crate::declarations::stage_input_contract(pinned_base, declaration_findings)
    {
        instructions.push('\n');
        instructions.push_str(&contract);
    }
    // MAMBO-5-11 shift-left: one canonical rubric, three consumers. The
    // builder stages see the exact standard they will be graded against;
    // the review stage applies the same text unchanged.
    match stage_name {
        "code" | "fix" => {
            instructions.push_str("\n## You will be reviewed against:\n");
            instructions.push_str(CONFORMANCE_RUBRIC);
        }
        "review" => {
            instructions.push_str(
                "\n## Conformance rubric (apply unchanged)\n\
                 This is the same rubric embedded in the code and fix stage \
                 instructions; grade against it as-is.\n",
            );
            instructions.push_str(CONFORMANCE_RUBRIC);
        }
        _ => {}
    }
    match stage_name {
        "review" => instructions.push_str(
            "\n## Review governance (v2)\n\
             Every BLOCKING finding MUST carry a `basis_ref` citing one of: a \
             ratified intent, a ticket requirement, a frozen invariant, or a \
             probe-fidelity obligation. A finding without a basis is \
             NON-BLOCKING and is auto-proposed as a bar clause for the next \
             ratification cycle. There is one blocking round: the verify-fix \
             re-pass re-examines ONLY the previously cited findings, as a \
             closed set, and MUST introduce no new blocking findings.\n",
        ),
        "fix" => instructions.push_str(
            "\n## Fix re-entry contract (v2)\n\
             The fix round receives the findings or failing-clause set that \
             caused it together with its provenance: `review`, `verify`, or \
             `test`. A QA-provenance (`test`) fix re-enters `verify` and then \
             QA directly, never `review`.\n",
        ),
        _ => {}
    }
    if stage_name == "fix" {
        instructions.push_str(
            "\n## Finding brief (required)\nAddress each handed review finding \
             by its id. Your closing output must map each finding id \u{2192} \
             what changed \u{2192} how it was verified. Do not skip or merge \
             findings: every handed finding gets its own line in the map.\n\
             EXCEPTION: a finding carrying an `ungrounded` marker was \
             disqualified by the deterministic citation-grounding gate (its \
             cited file or line range does not exist in the reviewed tree). \
             It is preserved for evidence only: make no change for it and \
             map it as `ungrounded \u{2014} no action`.\n",
        );
        // Takes repeatedly escalated on commit-count defects: fix agents
        // stacked remediation commits (one even `--allow-empty`) on top of
        // the candidate, violating tickets that require exactly one
        // deliverable commit, and review correctly held each time. State
        // the shape rule as a hard protocol, not a conditional hint.
        instructions.push_str(
            "\n## Candidate commit shape (hard invariant)\nThe candidate must \
             keep exactly the commit shape the ticket requires \u{2014} for \
             most tickets exactly ONE commit beyond the pinned base. Fold \
             your remediation into the existing candidate commit (`git \
             commit --amend`, or soft-reset to the pinned base and recommit \
             as one). NEVER stack a remediation commit on top of the \
             candidate and NEVER use `git commit --allow-empty`: if your \
             remediation changes no files, exit without committing. Before \
             yielding, verify the shape with `git rev-list --count` against \
             the pinned base.\n",
        );
    }
    match stage_name {
        "review" => {
            instructions.push_str(&format!(
                "\n## Output protocol\nWrite BOTH files before finishing:\n\
                 1. {CONTAINER_WORKSPACE}/{OUTPUT_DIR}/{REVIEW_MD} — the full prose review (non-empty).\n\
                 2. {CONTAINER_WORKSPACE}/{OUTPUT_DIR}/{REVIEW_FINDINGS_JSON} — exactly \
                 {{\"verdict\": \"GO\"|\"HOLD\", \"findings\": [...]}} with no other top-level keys.\n\
                 Do not commit; the working tree is read for these two files only.\n"
            ));
        }
        _ => {
            instructions.push_str(
                "\n## Output protocol\nCommit your changes in the workspace; \
                 completed commits beyond the pinned base are the stage output.\n",
            );
        }
    }
    match stage_name {
        "review" => {
            instructions.push_str(
                "\n## Tool-use efficiency\n\
                 If a pre-packed candidate diff is attached below, read it first \
                 instead of running `git diff` or reading unchanged files one by one. \
                 Only inspect workspace files for surrounding context not visible in \
                 the diff, and batch independent reads into a single turn.\n",
            );
        }
        "code" | "fix" => {
            instructions.push_str(
                "\n## Tool-use efficiency\n\
                 Batch independent file reads and edits into single turns. During \
                 iteration, run targeted tests (for example `pnpm vitest run <file>` \
                 or `cargo test -p <crate>`) rather than full workspace builds; run \
                 the full build, lint, and test suite once before your final commit.\n",
            );
        }
        _ => {}
    }
    if matches!(stage_name, "code" | "fix") {
        instructions.push_str(
            "\n## Mandatory final step: acceptance-criteria self-audit\n\
             Before yielding, re-read every acceptance criterion in the ticket \
             and every rubric line above, and verify each one against the \
             actual diff you are committing — not your intention. Fix whatever \
             fails. Your closing output must state each acceptance criterion \
             with met/unmet and one line of evidence per criterion. State \
             unmet-and-unfixable items explicitly; never drop them silently.\n",
        );
    }
    instructions
}

/// Maximum bytes of unified diff inlined directly into a `review` stage's
/// initial instructions so the reviewer does not burn turns running
/// `git diff` / `cat` on every changed file.
pub const REVIEW_INLINE_DIFF_CAP_BYTES: usize = 64 * 1024;

/// Appends a bounded pre-packed unified diff section to `review` stage
/// instructions. Empty diffs are a no-op; diffs exceeding `max_bytes` are
/// truncated on a valid UTF-8 boundary with an explicit notice so the
/// reviewer knows to inspect remaining files in `/workspace`.
pub fn append_review_diff(instructions: &mut String, diff_bytes: &[u8], max_bytes: usize) {
    if diff_bytes.is_empty() || max_bytes == 0 {
        return;
    }
    let text = String::from_utf8_lossy(diff_bytes);
    let truncated = text.len() > max_bytes;
    let body = if truncated {
        let mut end = max_bytes;
        while end > 0 && !text.is_char_boundary(end) {
            end -= 1;
        }
        &text[..end]
    } else {
        text.as_ref()
    };
    instructions.push_str(
        "\n## Pre-packed candidate diff (`git diff <pinned_base>..HEAD`)\n\
         ```diff\n",
    );
    instructions.push_str(body);
    if !body.ends_with('\n') {
        instructions.push('\n');
    }
    instructions.push_str("```\n");
    if truncated {
        instructions.push_str(&format!(
            "[Diff truncated at {max_bytes} bytes (full diff is {} bytes); inspect remaining files in {CONTAINER_WORKSPACE} as needed.]\n",
            text.len()
        ));
    }
}

/// One parsed, validated command from a `test-command.v2` payload.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TestCommand {
    pub argv: Vec<String>,
    pub cwd: String,
}

impl TestCommand {
    /// The absolute working directory inside the container.
    #[must_use]
    pub fn container_cwd(&self) -> String {
        if self.cwd == "." {
            CONTAINER_WORKSPACE.to_owned()
        } else {
            format!("{CONTAINER_WORKSPACE}/{}", self.cwd)
        }
    }
}

fn safe_relative_cwd(cwd: &str) -> bool {
    if cwd == "." {
        return true;
    }
    let path = Path::new(cwd);
    !cwd.is_empty()
        && !cwd.contains('\\')
        && path.is_relative()
        && path
            .components()
            .all(|component| matches!(component, Component::Normal(_)))
}

/// One ordered `test-command.v2` entry: the deterministic command plus
/// its optional QA-class bar clause (MAMBO-V2-03). A list with no clause
/// metadata behaves bit-identically to the pre-v2 grammar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BarCommand {
    pub command: TestCommand,
    pub clause: Option<crate::bar::BarClause>,
}

/// Parse `test-command.v2` fail-closed (E-SALSA-2-10-01 posture, SALSA-3-43
/// ordered multi-command): a JSON object with exactly `commands`, a
/// non-empty ordered array of objects each carrying exactly `argv` (a
/// non-empty array of non-empty strings, executed directly — no shell ever
/// parses it), `cwd` (a clean relative path beneath the workspace, `"."`
/// for the workspace root), and optionally `clause` (MAMBO-V2-03: the
/// QA-class bar clause — exactly `id` measure-safe and unique, `class` one
/// of functional/invariant/evidence, optional `retries` ≤ 2). Clause
/// metadata is all-or-none across the list: mixing clause and clause-less
/// commands refuses, so an artifact is unambiguously either a v2 bar or a
/// legacy ordered list. The superseded single-command `test-command.v1`
/// shape (top-level `argv`/`cwd`) refuses here as an unsupported key —
/// there is no fallback parse.
pub fn parse_test_commands(bytes: &[u8]) -> Result<Vec<BarCommand>, String> {
    const LABEL: &str = "test-command.v2";
    let value: serde_json::Value = serde_json::from_slice(bytes)
        .map_err(|error| format!("{LABEL} is not valid JSON: {error}"))?;
    let object = value
        .as_object()
        .ok_or_else(|| format!("{LABEL} must be a JSON object"))?;
    for key in object.keys() {
        if key != "commands" {
            return Err(format!(
                "{LABEL} has unsupported key {key:?} (the single-command \
                 test-command.v1 shape is refused, not parsed)"
            ));
        }
    }
    let items = object
        .get("commands")
        .ok_or_else(|| format!("{LABEL} is missing commands"))?
        .as_array()
        .ok_or_else(|| format!("{LABEL} commands must be an array"))?;
    if items.is_empty() {
        return Err(format!("{LABEL} commands must be non-empty"));
    }
    let mut commands = Vec::with_capacity(items.len());
    let mut seen_ids = std::collections::BTreeSet::new();
    for item in items {
        let entry = item
            .as_object()
            .ok_or_else(|| format!("{LABEL} commands elements must be objects"))?;
        for key in entry.keys() {
            if key != "argv" && key != "cwd" && key != "clause" {
                return Err(format!("{LABEL} command has unsupported key {key:?}"));
            }
        }
        let clause = entry
            .get("clause")
            .map(|value| parse_bar_clause(LABEL, value, &mut seen_ids))
            .transpose()?;
        let command = parse_command_entry(LABEL, entry)?;
        commands.push(BarCommand { command, clause });
    }
    let with_clause = commands
        .iter()
        .filter(|entry| entry.clause.is_some())
        .count();
    if with_clause != 0 && with_clause != commands.len() {
        return Err(format!(
            "{LABEL} mixes clause and clause-less commands; a v2 bar declares \
             a clause on EVERY command (all-or-none, fail-closed)"
        ));
    }
    Ok(commands)
}

/// Parse one `clause` object fail-closed (MAMBO-V2-03): exactly `id`
/// (measure-safe, unique across the list), `class` (QA classes only),
/// and optionally `retries` (an integer ≤ [`crate::bar::MAX_CLAUSE_RETRIES`],
/// default 0).
fn parse_bar_clause(
    label: &str,
    value: &serde_json::Value,
    seen_ids: &mut std::collections::BTreeSet<String>,
) -> Result<crate::bar::BarClause, String> {
    let object = value
        .as_object()
        .ok_or_else(|| format!("{label} clause must be an object"))?;
    for key in object.keys() {
        if key != "id" && key != "class" && key != "retries" {
            return Err(format!("{label} clause has unsupported key {key:?}"));
        }
    }
    let id = object
        .get("id")
        .ok_or_else(|| format!("{label} clause is missing id"))?
        .as_str()
        .ok_or_else(|| format!("{label} clause id must be a string"))?;
    if !crate::bar::well_formed_clause_id(id) {
        return Err(format!(
            "{label} clause id must be 1-64 lowercase ASCII alphanumerics, \
             `-`, `_`, or `.` (it rides the measure grammar), got {id:?}"
        ));
    }
    if !seen_ids.insert(id.to_owned()) {
        return Err(format!("{label} clause id {id:?} is declared twice"));
    }
    let class = object
        .get("class")
        .ok_or_else(|| format!("{label} clause is missing class"))?
        .as_str()
        .ok_or_else(|| format!("{label} clause class must be a string"))?;
    let class =
        crate::bar::ClauseClass::parse(class).map_err(|error| format!("{label} {error}"))?;
    let retries = match object.get("retries") {
        None => 0,
        Some(value) => {
            let retries = value
                .as_u64()
                .ok_or_else(|| format!("{label} clause retries must be a non-negative integer"))?;
            u8::try_from(retries)
                .ok()
                .filter(|retries| *retries <= crate::bar::MAX_CLAUSE_RETRIES)
                .ok_or_else(|| {
                    format!(
                        "{label} clause retries must be at most {}, got {retries}",
                        crate::bar::MAX_CLAUSE_RETRIES
                    )
                })?
        }
    };
    Ok(crate::bar::BarClause {
        id: id.to_owned(),
        class,
        retries,
    })
}

/// The shared fail-closed `commands` grammar of the deterministic command
/// artifacts (`test-command.v2`, `verify-command.v1`): a non-empty ordered
/// array of objects each carrying exactly `argv` (a non-empty array of
/// non-empty strings, executed directly — no shell ever parses it) and
/// `cwd` (a clean relative path beneath the workspace, `"."` for the
/// workspace root). `label` names the declaring artifact in every error.
fn parse_command_list(
    label: &str,
    object: &serde_json::Map<String, serde_json::Value>,
) -> Result<Vec<TestCommand>, String> {
    let items = object
        .get("commands")
        .ok_or_else(|| format!("{label} is missing commands"))?
        .as_array()
        .ok_or_else(|| format!("{label} commands must be an array"))?;
    if items.is_empty() {
        return Err(format!("{label} commands must be non-empty"));
    }
    let mut commands = Vec::with_capacity(items.len());
    for item in items {
        let entry = item
            .as_object()
            .ok_or_else(|| format!("{label} commands elements must be objects"))?;
        for key in entry.keys() {
            if key != "argv" && key != "cwd" {
                return Err(format!("{label} command has unsupported key {key:?}"));
            }
        }
        commands.push(parse_command_entry(label, entry)?);
    }
    Ok(commands)
}

/// The shared `argv`/`cwd` grammar of one command entry; the caller has
/// already enforced its own key allowlist.
fn parse_command_entry(
    label: &str,
    entry: &serde_json::Map<String, serde_json::Value>,
) -> Result<TestCommand, String> {
    let argv_items = entry
        .get("argv")
        .ok_or_else(|| format!("{label} command is missing argv"))?
        .as_array()
        .ok_or_else(|| format!("{label} command argv must be an array"))?;
    if argv_items.is_empty() {
        return Err(format!("{label} command argv must be non-empty"));
    }
    let mut argv = Vec::with_capacity(argv_items.len());
    for element in argv_items {
        let element = element
            .as_str()
            .ok_or_else(|| format!("{label} argv elements must be strings"))?;
        if element.is_empty() {
            return Err(format!("{label} argv elements must be non-empty"));
        }
        argv.push(element.to_owned());
    }
    let cwd = entry
        .get("cwd")
        .ok_or_else(|| format!("{label} command is missing cwd"))?
        .as_str()
        .ok_or_else(|| format!("{label} command cwd must be a string"))?;
    if !safe_relative_cwd(cwd) {
        return Err(format!(
            "{label} cwd must be a clean relative path beneath the workspace, \
             got {cwd:?}"
        ));
    }
    Ok(TestCommand {
        argv,
        cwd: cwd.to_owned(),
    })
}

/// Validated `verify-command.v1` contents (MAMBO-3-49): the registry
/// profile id and the ORDERED verification command list. The clean-pass
/// criterion is exit 0 for every command — the harness's own
/// warnings-as-errors flags do the "clean" half.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VerifyCommands {
    pub profile: String,
    pub commands: Vec<TestCommand>,
    /// MAMBO-3-51: the registry's pinned mutation tooling for this
    /// profile, when registered. The mutation plane is profile-dispatched
    /// and only the Rust implementation (cargo-mutants) ships.
    pub mutation: Option<MutationConfig>,
}

/// Pinned mutation tooling carried by `verify-command.v1` (MAMBO-3-51):
/// the exact cargo-mutants version installed on the execution plane and
/// the workspace-relative directory scoped runs execute in. Optional
/// profile-level default for the per-scope-run wall-time bound; a ticket's
/// declared bound overrides it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MutationConfig {
    pub cargo_mutants_version: String,
    pub cwd: String,
    pub default_wall_time_secs: Option<u64>,
}

/// Parse `verify-command.v1` fail-closed (MAMBO-3-49, same posture as
/// [`parse_test_commands`]): a JSON object with exactly `profile` (a
/// non-empty string identifying the registry profile), `commands` (the
/// shared ordered command-list grammar), and optionally `mutation`
/// (MAMBO-3-51: `cargo_mutants_version` non-empty string, `cwd` safe
/// relative path, optional positive `default_wall_time_secs`). No
/// fallback shapes.
pub fn parse_verify_commands(bytes: &[u8]) -> Result<VerifyCommands, String> {
    let value: serde_json::Value = serde_json::from_slice(bytes)
        .map_err(|error| format!("verify-command.v1 is not valid JSON: {error}"))?;
    let object = value
        .as_object()
        .ok_or_else(|| "verify-command.v1 must be a JSON object".to_owned())?;
    for key in object.keys() {
        if key != "profile" && key != "commands" && key != "mutation" {
            return Err(format!("verify-command.v1 has unsupported key {key:?}"));
        }
    }
    let mutation = object
        .get("mutation")
        .map(parse_mutation_config)
        .transpose()?;
    let profile = object
        .get("profile")
        .ok_or_else(|| "verify-command.v1 is missing profile".to_owned())?
        .as_str()
        .ok_or_else(|| "verify-command.v1 profile must be a string".to_owned())?;
    if profile.trim().is_empty() {
        return Err("verify-command.v1 profile must be non-empty".to_owned());
    }
    let commands = parse_command_list("verify-command.v1", object)?;
    Ok(VerifyCommands {
        profile: profile.to_owned(),
        commands,
        mutation,
    })
}

/// Parse the optional `mutation` object of `verify-command.v1`
/// fail-closed (MAMBO-3-51).
fn parse_mutation_config(value: &serde_json::Value) -> Result<MutationConfig, String> {
    let object = value
        .as_object()
        .ok_or_else(|| "verify-command.v1 mutation must be a JSON object".to_owned())?;
    for key in object.keys() {
        if key != "cargo_mutants_version" && key != "cwd" && key != "default_wall_time_secs" {
            return Err(format!(
                "verify-command.v1 mutation has unsupported key {key:?}"
            ));
        }
    }
    let version = object
        .get("cargo_mutants_version")
        .and_then(serde_json::Value::as_str)
        .ok_or_else(|| {
            "verify-command.v1 mutation is missing a cargo_mutants_version string".to_owned()
        })?;
    if version.trim().is_empty() {
        return Err(
            "verify-command.v1 mutation cargo_mutants_version must be non-empty".to_owned(),
        );
    }
    let cwd = object
        .get("cwd")
        .and_then(serde_json::Value::as_str)
        .ok_or_else(|| "verify-command.v1 mutation is missing a cwd string".to_owned())?;
    if !safe_relative_cwd(cwd) {
        return Err(format!(
            "verify-command.v1 mutation cwd {cwd:?} is not a safe relative path"
        ));
    }
    let default_wall_time_secs =
        match object.get("default_wall_time_secs") {
            None => None,
            Some(value) => {
                let seconds = value.as_u64().filter(|seconds| *seconds > 0).ok_or_else(|| {
                "verify-command.v1 mutation default_wall_time_secs must be a positive integer"
                    .to_owned()
            })?;
                Some(seconds)
            }
        };
    Ok(MutationConfig {
        cargo_mutants_version: version.to_owned(),
        cwd: cwd.to_owned(),
        default_wall_time_secs,
    })
}

/// Shell-free `docker exec` argv for a deterministic test command: direct
/// argv under the validated workspace-relative working directory. No model,
/// facade, or credential surface exists on this path.
#[must_use]
pub fn test_exec_argv(container_name: &str, command: &TestCommand) -> Vec<String> {
    let mut argv = vec![
        "docker".to_owned(),
        "exec".to_owned(),
        "-w".to_owned(),
        command.container_cwd(),
        container_name.to_owned(),
    ];
    argv.extend(command.argv.iter().cloned());
    argv
}

/// Review verdict carried by `review-findings.v1`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReviewVerdict {
    Go,
    Hold,
}

/// Validated review protocol outputs: the exact bytes to persist as
/// `review.v1` and `review-findings.v1`, plus the parsed verdict.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReviewOutputs {
    pub review_md: Vec<u8>,
    pub findings_json: Vec<u8>,
    pub verdict: ReviewVerdict,
}

fn parse_review_findings(bytes: &[u8]) -> Result<ReviewVerdict, String> {
    let value: serde_json::Value = serde_json::from_slice(bytes)
        .map_err(|error| format!("review-findings.json is not valid JSON: {error}"))?;
    let object = value
        .as_object()
        .ok_or_else(|| "review-findings.json must be a JSON object".to_owned())?;
    for key in object.keys() {
        if key != "verdict" && key != "findings" {
            return Err(format!("review-findings.json has unsupported key {key:?}"));
        }
    }
    let verdict = object
        .get("verdict")
        .ok_or_else(|| "review-findings.json is missing verdict".to_owned())?
        .as_str()
        .ok_or_else(|| "review-findings.json verdict must be a string".to_owned())?;
    if !object
        .get("findings")
        .ok_or_else(|| "review-findings.json is missing findings".to_owned())?
        .is_array()
    {
        return Err("review-findings.json findings must be an array".to_owned());
    }
    match verdict {
        "GO" => Ok(ReviewVerdict::Go),
        "HOLD" => Ok(ReviewVerdict::Hold),
        other => Err(format!(
            "review-findings.json verdict must be GO or HOLD, got {other:?}"
        )),
    }
}

/// Read and validate the review protocol outputs from a quiesced workspace.
/// Called ONLY after successful quiescence; any malformed, missing, or
/// ambiguous output fails closed before CAS persistence.
pub fn read_review_outputs(workspace: &Path) -> Result<ReviewOutputs, String> {
    let output_dir = workspace.join(OUTPUT_DIR);
    let review_md = fs::read(output_dir.join(REVIEW_MD))
        .map_err(|error| format!("missing review output {REVIEW_MD}: {error}"))?;
    if review_md.is_empty() {
        return Err(format!("review output {REVIEW_MD} is empty"));
    }
    if std::str::from_utf8(&review_md).is_err() {
        return Err(format!("review output {REVIEW_MD} is not UTF-8"));
    }
    let findings_json = fs::read(output_dir.join(REVIEW_FINDINGS_JSON))
        .map_err(|error| format!("missing review output {REVIEW_FINDINGS_JSON}: {error}"))?;
    let verdict = parse_review_findings(&findings_json)?;
    Ok(ReviewOutputs {
        review_md,
        findings_json,
        verdict,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codex_argv_is_shell_free_and_never_carries_the_token() {
        let argv = codex_exec_argv(
            "mambo-plane-a-r1-s1",
            "http://host.docker.internal:43117/v1",
            "routed-model",
            "do the work",
        );
        assert_eq!(
            &argv[..3],
            &[
                "docker".to_owned(),
                "exec".to_owned(),
                "mambo-plane-a-r1-s1".to_owned()
            ]
        );
        assert_eq!(&argv[3..5], &["codex".to_owned(), "exec".to_owned()]);
        assert!(argv.contains(&"--cd".to_owned()));
        assert!(argv.contains(&"/workspace".to_owned()));
        assert!(argv.contains(&"--skip-git-repo-check".to_owned()));
        // External isolation is the container, not Codex self-sandboxing
        // (which would silently make every stage a read-only no-op).
        assert!(argv.contains(&"--dangerously-bypass-approvals-and-sandbox".to_owned()));
        assert_eq!(argv.last().unwrap(), "do the work");
        // The prompt rides behind an end-of-options separator so leading
        // `-` bytes (YAML frontmatter) can never be parsed as flags.
        assert_eq!(&argv[argv.len() - 2], "--");
        // Configuration selects the frozen responses profile (SALSA-2-20;
        // the pinned runtime hard-rejects wire_api=chat, E2-19) and the
        // facade base URL…
        assert!(
            argv.iter()
                .any(|arg| arg.contains("base_url=http://host.docker.internal:43117/v1"))
        );
        assert!(argv.iter().any(|arg| arg.contains("wire_api=responses")));
        assert!(!argv.iter().any(|arg| arg.contains("wire_api=chat")));
        // MAMBO-3-56: the pinned route model rides a `-c model=` override so
        // the runtime never assumes its built-in default (placeholder here;
        // the real identifier is threaded from the facade lease).
        assert!(argv.contains(&"model=routed-model".to_owned()));
        // …while the token travels only through the explicit environment.
        assert!(
            argv.iter()
                .all(|arg| !arg.contains("Bearer") && !arg.contains("token="))
        );
        let env = facade_environment(
            "secret-token-value",
            &StageIdentityValues {
                request_id: "r1".to_owned(),
                stage_id: "s1".to_owned(),
                stage_name: "code".to_owned(),
            },
        );
        assert_eq!(
            env.get(&OsString::from("MAMBO_STAGE_TOKEN")),
            Some(&OsString::from("secret-token-value"))
        );
        assert_eq!(
            env.get(&OsString::from("MAMBO_STAGE_NAME")),
            Some(&OsString::from("code"))
        );
        assert!(argv.iter().all(|arg| !arg.contains("secret-token-value")));
    }

    #[test]
    fn claude_argv_is_shell_free_and_never_carries_the_token() {
        let argv = claude_exec_argv("mambo-plane-a-r1-s1", Some(40), "do the work");
        // Workdir travels on `docker exec -w` (the runtime takes no cwd
        // flag), unlike Codex's own `--cd`.
        assert_eq!(
            &argv[..6],
            &[
                "docker".to_owned(),
                "exec".to_owned(),
                "-w".to_owned(),
                "/workspace".to_owned(),
                "mambo-plane-a-r1-s1".to_owned(),
                "claude".to_owned(),
            ]
        );
        // The exact permitted headless invocation (SALSA-3-31 capture
        // procedure, binding).
        for flag in [
            "-p",
            "--bare",
            "--dangerously-skip-permissions",
            "--output-format",
            "stream-json",
            "--verbose",
            "--no-session-persistence",
        ] {
            assert!(argv.contains(&flag.to_owned()), "missing {flag}");
        }
        let turns_at = argv.iter().position(|a| a == "--max-turns").unwrap();
        assert_eq!(argv[turns_at + 1], "40");
        // Instructions ride behind the end-of-options separator, exactly
        // like the Codex adapter.
        assert_eq!(argv.last().unwrap(), "do the work");
        assert_eq!(&argv[argv.len() - 2], "--");
        // No base URL, token, or header value ever enters argv: Claude
        // transport is environment-only.
        assert!(
            argv.iter().all(|arg| !arg.contains("http")
                && !arg.contains("Bearer")
                && !arg.contains("token"))
        );
        // Absent or zero budget: the flag is omitted entirely.
        let unbounded = claude_exec_argv("c", None, "x");
        assert!(!unbounded.contains(&"--max-turns".to_owned()));
        let zero = claude_exec_argv("c", Some(0), "x");
        assert!(!zero.contains(&"--max-turns".to_owned()));
    }

    #[test]
    fn claude_environment_carries_facade_url_token_headers_and_kill_switches() {
        let identity = StageIdentityValues {
            request_id: "r1".to_owned(),
            stage_id: "s1".to_owned(),
            stage_name: "code".to_owned(),
        };
        let env = claude_facade_environment(
            "http://host.docker.internal:43117/v1",
            "secret-token-value",
            &identity,
            "routed-model",
        );
        // The facade base URL reaches the runtime WITHOUT the `/v1` suffix:
        // the pinned runtime derives `/v1/messages?beta=true` itself.
        assert_eq!(
            env.get(&OsString::from("ANTHROPIC_BASE_URL")),
            Some(&OsString::from("http://host.docker.internal:43117"))
        );
        assert_eq!(
            env.get(&OsString::from("ANTHROPIC_AUTH_TOKEN")),
            Some(&OsString::from("secret-token-value"))
        );
        assert_eq!(
            env.get(&OsString::from("ANTHROPIC_CUSTOM_HEADERS")),
            Some(&OsString::from(
                "x-mambo-request-id: r1\nx-mambo-stage-id: s1\nx-mambo-stage-name: code"
            ))
        );
        // MAMBO-3-56: the pinned route model travels in the explicit
        // environment so the harness never assumes its built-in default.
        assert_eq!(
            env.get(&OsString::from("ANTHROPIC_MODEL")),
            Some(&OsString::from("routed-model"))
        );
        for kill_switch in [
            "CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC",
            "DISABLE_TELEMETRY",
            "DISABLE_ERROR_REPORTING",
            "DISABLE_UPDATES",
        ] {
            assert_eq!(
                env.get(&OsString::from(kill_switch)),
                Some(&OsString::from("1")),
                "missing kill switch {kill_switch}"
            );
        }
    }

    /// MAMBO-3-56 AC1: the composed launch env/argv for an anthropic-pinned
    /// stage carries the route's model identity. The identity is loaded from
    /// `config/routing.v2.toml` — never a literal in source (the model-leak
    /// guard scans this file too).
    #[test]
    fn composed_launch_carries_the_config_pinned_route_model() {
        let table = model_gateway::RoutingTable::load(
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../config/routing.v2.toml"),
        )
        .expect("routing table loads");
        let route = table.route("code").expect("code route");
        assert_eq!(
            route.provider, "anthropic-messages",
            "the code stage is the anthropic-pinned route this test exercises"
        );
        let identity = StageIdentityValues {
            request_id: "r1".to_owned(),
            stage_id: "s1".to_owned(),
            stage_name: "code".to_owned(),
        };
        // Claude harness: the model travels in the explicit environment.
        let env = claude_facade_environment(
            "http://host.docker.internal:43117/v1",
            "secret-token-value",
            &identity,
            &route.model,
        );
        assert_eq!(
            env.get(&OsString::from(wire_profile::CLAUDE_MODEL_ENV)),
            Some(&OsString::from(route.model.as_str()))
        );
        // Codex harness: the model travels as a `-c model=` override.
        let review = table.route("review").expect("review route");
        assert_eq!(review.provider, "openai-compatible");
        let argv = codex_exec_argv(
            "mambo-plane-a-r1-s1",
            "http://host.docker.internal:43117/v1",
            &review.model,
            "do the work",
        );
        assert!(argv.contains(&format!("model={}", review.model)));
    }

    #[test]
    fn harness_ids_parse_fail_closed() {
        assert_eq!(Harness::parse("codex").unwrap(), Harness::Codex);
        assert_eq!(Harness::parse("claude").unwrap(), Harness::Claude);
        assert_eq!(Harness::default(), Harness::Codex);
        assert_eq!(Harness::Claude.id(), "claude");
        for bad in ["", "Claude", "codex ", "gemini"] {
            assert!(Harness::parse(bad).is_err(), "accepted {bad:?}");
        }
    }

    #[test]
    fn mambo_agent_harness_round_trips_its_wire_id() {
        assert_eq!(Harness::MamboAgent.id(), "mambo-agent");
        assert_eq!(Harness::parse("mambo-agent").unwrap(), Harness::MamboAgent);
        for harness in [Harness::Codex, Harness::Claude, Harness::MamboAgent] {
            assert_eq!(Harness::parse(harness.id()).unwrap(), harness);
        }
        assert_eq!(Harness::default(), Harness::Codex);
        assert!(Harness::parse("mambo_agent").is_err());
    }

    const MAMBO_AGENT_HARNESS_CONFIG: &str =
        include_str!("../../../config/harness.mambo-agent.toml");
    const OPENROUTER_HARNESS_CONFIG: &str = include_str!("../../../config/harness.openrouter.toml");
    const DEFAULT_HARNESS_CONFIG: &str = include_str!("../../../config/harness.v1.toml");

    /// Strict mirror of the production `harness.v1` registry loader in
    /// `crates/orchestration/src/execution/harness.rs`: its `RegistryFile` is
    /// `#[serde(deny_unknown_fields)]` over `version` (required) and
    /// `[stages]` (optional, values parsed through [`Harness::parse`]), and
    /// only the probabilistic stage keys `code`, `review`, `fix` may appear.
    /// `stage-runner` is a dependency of `orchestration`, so the production
    /// loader cannot be imported here; this local parser enforces the same
    /// strict key set (t3-facts §5) and resolves harness values through the
    /// production [`Harness::parse`].
    fn load_harness_v1_strict(source: &str) -> Result<BTreeMap<String, Harness>, String> {
        let value: toml::Value = toml::from_str(source)
            .map_err(|error| format!("malformed harness registry TOML: {error}"))?;
        let document = value
            .as_table()
            .ok_or_else(|| "harness registry must be a table".to_owned())?;
        for key in document.keys() {
            if !matches!(key.as_str(), "version" | "stages") {
                return Err(format!(
                    "unknown field `{key}`, expected `version` or `stages`"
                ));
            }
        }
        let version = document
            .get("version")
            .and_then(toml::Value::as_str)
            .ok_or_else(|| "harness registry lacks string `version`".to_owned())?;
        if version != "harness.v1" {
            return Err(format!(
                "harness registry declares unsupported version {version:?}"
            ));
        }
        let mut stages = BTreeMap::new();
        if let Some(raw_stages) = document.get("stages") {
            let table = raw_stages
                .as_table()
                .ok_or_else(|| "`stages` must be a table".to_owned())?;
            for (stage, raw) in table {
                if !matches!(stage.as_str(), "code" | "review" | "fix") {
                    return Err(format!("harness registry declares unknown stage {stage:?}"));
                }
                let raw = raw
                    .as_str()
                    .ok_or_else(|| format!("stage {stage:?} harness must be a string"))?;
                let harness =
                    Harness::parse(raw).map_err(|error| format!("stage {stage:?}: {error}"))?;
                stages.insert(stage.clone(), harness);
            }
        }
        Ok(stages)
    }

    /// MAMBO-40175-03-F3: the opt-in `config/harness.mambo-agent.toml` is a
    /// strict `harness.v1` registry that resolves every probabilistic stage
    /// to the native harness.
    #[test]
    fn mambo_agent_harness_config_loads_and_resolves_every_stage() {
        let stages = load_harness_v1_strict(MAMBO_AGENT_HARNESS_CONFIG)
            .expect("config/harness.mambo-agent.toml loads as harness.v1");
        assert_eq!(
            stages.len(),
            3,
            "only the probabilistic stages are declared"
        );
        for stage in ["code", "fix", "review"] {
            assert_eq!(
                stages.get(stage),
                Some(&Harness::MamboAgent),
                "stage {stage:?} must resolve to Harness::MamboAgent"
            );
        }
    }

    /// MAMBO-40175-03-F3: runtime defaults live in comments only. Adding any
    /// non-`harness.v1` key to the new config is rejected under the strict
    /// `deny_unknown_fields` root schema, exactly as the production loader
    /// rejects it.
    #[test]
    fn mambo_agent_harness_config_rejects_any_non_harness_v1_key() {
        for extra in [
            "max_turns = 120",
            "max_context_tokens = 128000",
            "compaction_threshold_pct = 75",
            "max_tool_output_bytes = 16384",
            "command_timeout_seconds = 300",
            "request_timeout_seconds = 120",
            "cache_control = false",
            "fallback = \"codex\"",
        ] {
            let mutated = MAMBO_AGENT_HARNESS_CONFIG.replace(
                "version = \"harness.v1\"",
                &format!("version = \"harness.v1\"\n{extra}"),
            );
            assert_ne!(
                mutated, MAMBO_AGENT_HARNESS_CONFIG,
                "mutation anchor must match the shipped version line"
            );
            let error = load_harness_v1_strict(&mutated)
                .expect_err("strict harness.v1 schema must reject a non-harness.v1 key");
            assert!(
                error.contains("unknown field"),
                "key {extra:?} must fail as an unknown field, got: {error}"
            );
        }
        let unknown_stage = format!("{MAMBO_AGENT_HARNESS_CONFIG}\ntest = \"mambo-agent\"\n");
        let error = load_harness_v1_strict(&unknown_stage)
            .expect_err("only probabilistic stages may declare a harness");
        assert!(error.contains("unknown stage"), "{error}");
    }

    /// MAMBO-40175-03-F3: the existing registries (read-only references) still
    /// parse to their existing harnesses.
    #[test]
    fn existing_harness_configs_still_parse_to_their_harnesses() {
        let openrouter = load_harness_v1_strict(OPENROUTER_HARNESS_CONFIG)
            .expect("config/harness.openrouter.toml still parses");
        for stage in ["code", "fix", "review"] {
            assert_eq!(
                openrouter.get(stage),
                Some(&Harness::Claude),
                "openrouter stage {stage:?} stays on Harness::Claude"
            );
        }

        let shipped = load_harness_v1_strict(DEFAULT_HARNESS_CONFIG)
            .expect("config/harness.v1.toml still parses");
        assert_eq!(shipped.get("code"), Some(&Harness::Claude));
        assert_eq!(shipped.get("fix"), Some(&Harness::Claude));
        // `review` is commented out in the shipped registry: absent-stage
        // resolution keeps the Codex compatibility default.
        assert_eq!(
            shipped.get("review").copied().unwrap_or_default(),
            Harness::Codex
        );
    }

    #[test]
    fn mambo_agent_environment_is_the_exact_contract_and_token_stays_in_env() {
        let identity = StageIdentityValues {
            request_id: "r1".to_owned(),
            stage_id: "s1".to_owned(),
            stage_name: "code".to_owned(),
        };
        let env = mambo_agent_facade_environment(
            "http://host.docker.internal:43117/v1",
            "secret-token-value",
            &identity,
            "deepseek/deepseek-v4.1-flash-1214",
        );
        let expected = BTreeMap::from([
            (
                OsString::from("MAMBO_GATEWAY_BASE_URL"),
                OsString::from("http://host.docker.internal:43117"),
            ),
            (
                OsString::from("MAMBO_STAGE_TOKEN"),
                OsString::from("secret-token-value"),
            ),
            (
                OsString::from("MAMBO_MODEL"),
                OsString::from("deepseek/deepseek-v4.1-flash-1214"),
            ),
            (OsString::from("MAMBO_REQUEST_ID"), OsString::from("r1")),
            (OsString::from("MAMBO_STAGE_ID"), OsString::from("s1")),
            (OsString::from("MAMBO_STAGE_NAME"), OsString::from("code")),
        ]);
        assert_eq!(
            env, expected,
            "the env map is the full C1 contract and nothing else"
        );
        assert_eq!(
            env.values()
                .filter(|value| *value == &OsString::from("secret-token-value"))
                .count(),
            1,
            "the lease token value appears exactly once, in env"
        );

        let argv =
            mambo_agent_exec_argv("mambo-plane-a-r1-s1", Some(40), 128_000, "---\ndo the work");
        assert!(
            argv.iter().all(|arg| !arg.contains("secret-token-value")),
            "the lease token value must not appear in argv: {argv:?}"
        );
        assert!(
            argv.iter()
                .all(|arg| !arg.contains("Bearer") && !arg.contains("token=")),
            "no credential materialization in argv: {argv:?}"
        );
    }

    #[test]
    fn mambo_agent_argv_is_shell_free_and_wires_the_verified_t1_surface() {
        let instructions = "---\nname: demo\n---\nline one\nline two";
        let argv = mambo_agent_exec_argv("mambo-plane-a-r1-s1", Some(40), 128_000, instructions);
        assert_eq!(
            &argv[..6],
            &[
                "docker".to_owned(),
                "exec".to_owned(),
                "-w".to_owned(),
                "/workspace".to_owned(),
                "mambo-plane-a-r1-s1".to_owned(),
                "mambo-agent".to_owned(),
            ]
        );
        let value_after = |flag: &str| {
            let index = argv
                .iter()
                .position(|arg| arg == flag)
                .unwrap_or_else(|| panic!("missing {flag}"));
            argv[index + 1].as_str()
        };
        assert_eq!(value_after("--workspace"), "/workspace");
        assert_eq!(value_after("--max-turns"), "40");
        assert_eq!(value_after("--max-context-tokens"), "128000");
        assert_eq!(value_after("--max-tool-output-bytes"), "16384");
        assert_eq!(value_after("--compaction-threshold-pct"), "75");
        assert_eq!(value_after("--command-timeout-seconds"), "300");
        assert_eq!(value_after("--request-timeout-seconds"), "120");
        assert_eq!(
            argv.last().unwrap(),
            &format!("--instructions={instructions}"),
            "instructions travel as one shell-free argv element"
        );
        for forbidden in ["sh", "bash", "/bin/sh", "-c"] {
            assert!(
                !argv.iter().any(|arg| arg == forbidden),
                "argv must not carry a shell/metacharacter wrapper: {argv:?}"
            );
        }
        assert!(argv.iter().all(|arg| !arg.contains("http")
            && !arg.contains("Bearer")
            && !arg.contains("token=")
            && !arg.contains("secret-token-value")));

        // Absent or zero turn budget falls back to the verified T1 default.
        let defaulted = mambo_agent_exec_argv("c", None, 100_000, "x");
        let turns_at = defaulted
            .iter()
            .position(|arg| arg == "--max-turns")
            .unwrap();
        assert_eq!(defaulted[turns_at + 1], "120");
        let zero = mambo_agent_exec_argv("c", Some(0), 100_000, "x");
        let zero_at = zero.iter().position(|arg| arg == "--max-turns").unwrap();
        assert_eq!(zero[zero_at + 1], "120");
    }

    #[test]
    fn mambo_agent_max_context_tokens_resolves_named_models_and_unknown_fallback() {
        assert_eq!(
            mambo_agent_max_context_tokens("deepseek/deepseek-v4.1-flash-1214"),
            128_000
        );
        assert_eq!(
            mambo_agent_max_context_tokens("z-ai/glm-5.3-flash"),
            128_000
        );
        assert_eq!(mambo_agent_max_context_tokens("unknown/model"), 100_000);
        for model in ["deepseek/deepseek-v4.1-flash-1214", "z-ai/glm-5.3-flash"] {
            let argv =
                mambo_agent_exec_argv("c", Some(120), mambo_agent_max_context_tokens(model), "x");
            let at = argv
                .iter()
                .position(|arg| arg == "--max-context-tokens")
                .unwrap();
            assert_eq!(argv[at + 1], "128000", "model {model}");
        }
        let unknown = mambo_agent_exec_argv(
            "c",
            Some(120),
            mambo_agent_max_context_tokens("unknown/model"),
            "x",
        );
        let at = unknown
            .iter()
            .position(|arg| arg == "--max-context-tokens")
            .unwrap();
        assert_eq!(unknown[at + 1], "100000");
    }

    #[test]
    fn test_commands_parsing_fails_closed() {
        let ordered = parse_test_commands(
            br#"{"commands": [
                {"argv": ["cargo", "test", "--workspace"], "cwd": "crates"},
                {"argv": ["npm", "test"], "cwd": "products/video-call-evaluation"}
            ]}"#,
        )
        .unwrap();
        assert_eq!(ordered.len(), 2, "order and arity are preserved");
        assert_eq!(
            ordered[0].command.argv,
            vec!["cargo", "test", "--workspace"]
        );
        assert_eq!(ordered[0].command.container_cwd(), "/workspace/crates");
        assert_eq!(ordered[1].command.argv, vec!["npm", "test"]);
        assert!(
            ordered.iter().all(|entry| entry.clause.is_none()),
            "a clause-less list is the legacy grammar"
        );
        let root = parse_test_commands(br#"{"commands": [{"argv": ["true"], "cwd": "."}]}"#)
            .unwrap()
            .remove(0);
        assert_eq!(root.command.container_cwd(), "/workspace");

        for bad in [
            &b"not json"[..],
            br#"[]"#,
            br#"{}"#,
            br#"{"commands": []}"#,
            br#"{"commands": {"argv": ["x"], "cwd": "."}}"#,
            br#"{"commands": ["true"]}"#,
            br#"{"commands": [{"argv": [], "cwd": "."}]}"#,
            br#"{"commands": [{"argv": ["x"], "cwd": "/abs"}]}"#,
            br#"{"commands": [{"argv": ["x"], "cwd": "../up"}]}"#,
            br#"{"commands": [{"argv": ["x"], "cwd": "a/../b"}]}"#,
            br#"{"commands": [{"argv": ["x"], "cwd": ""}]}"#,
            br#"{"commands": [{"argv": ["x"]}]}"#,
            br#"{"commands": [{"argv": ["x"], "cwd": ".", "shell": true}]}"#,
            br#"{"commands": [{"argv": [""], "cwd": "."}]}"#,
            br#"{"commands": [{"argv": "cargo test", "cwd": "."}]}"#,
            br#"{"commands": [{"argv": ["ok"], "cwd": "."}, {"argv": [], "cwd": "."}]}"#,
            br#"{"commands": [{"argv": ["x"], "cwd": "."}], "extra": 1}"#,
        ] {
            assert!(parse_test_commands(bad).is_err(), "accepted: {bad:?}");
        }
    }

    #[test]
    fn bar_clause_grammar_parses_and_fails_closed() {
        // MAMBO-V2-03: every command carries its QA-class clause.
        let bar = parse_test_commands(
            br#"{"commands": [
                {"argv": ["cargo", "test"], "cwd": "crates",
                 "clause": {"id": "suite", "class": "functional", "retries": 2}},
                {"argv": ["./check.sh"], "cwd": ".",
                 "clause": {"id": "inv.clean", "class": "invariant"}}
            ]}"#,
        )
        .unwrap();
        let first = bar[0].clause.as_ref().unwrap();
        assert_eq!(first.id, "suite");
        assert_eq!(first.class, crate::bar::ClauseClass::Functional);
        assert_eq!(first.retries, 2);
        let second = bar[1].clause.as_ref().unwrap();
        assert_eq!(second.class, crate::bar::ClauseClass::Invariant);
        assert_eq!(second.retries, 0, "retries default to 0");

        for bad in [
            // Mixed clause and clause-less commands (all-or-none).
            &br#"{"commands": [
                {"argv": ["a"], "cwd": ".", "clause": {"id": "a", "class": "functional"}},
                {"argv": ["b"], "cwd": "."}
            ]}"#[..],
            // Duplicate clause ids.
            br#"{"commands": [
                {"argv": ["a"], "cwd": ".", "clause": {"id": "a", "class": "functional"}},
                {"argv": ["b"], "cwd": ".", "clause": {"id": "a", "class": "invariant"}}
            ]}"#,
            // dod is a verify-stage class, never a QA bar clause.
            br#"{"commands": [{"argv": ["a"], "cwd": ".",
                "clause": {"id": "a", "class": "dod"}}]}"#,
            // Retries above the spec bound.
            br#"{"commands": [{"argv": ["a"], "cwd": ".",
                "clause": {"id": "a", "class": "functional", "retries": 3}}]}"#,
            // Measure-unsafe id.
            br#"{"commands": [{"argv": ["a"], "cwd": ".",
                "clause": {"id": "Bad:Id", "class": "functional"}}]}"#,
            // Unknown clause key.
            br#"{"commands": [{"argv": ["a"], "cwd": ".",
                "clause": {"id": "a", "class": "functional", "flaky": true}}]}"#,
            // Missing class / missing id.
            br#"{"commands": [{"argv": ["a"], "cwd": ".", "clause": {"id": "a"}}]}"#,
            br#"{"commands": [{"argv": ["a"], "cwd": ".", "clause": {"class": "evidence"}}]}"#,
        ] {
            assert!(parse_test_commands(bad).is_err(), "accepted: {bad:?}");
        }
    }

    #[test]
    fn append_review_diff_inlines_bounded_diff_and_marks_truncation() {
        let mut instructions = String::from("BASE");
        append_review_diff(&mut instructions, b"", 1024);
        assert_eq!(instructions, "BASE");

        append_review_diff(&mut instructions, b"diff --git a/a.ts b/a.ts\n+ok\n", 1024);
        assert!(instructions.contains("Pre-packed candidate diff"));
        assert!(instructions.contains("+ok"));
        assert!(!instructions.contains("truncated"));

        let mut capped = String::from("BASE");
        let big = "x".repeat(200);
        append_review_diff(&mut capped, big.as_bytes(), 64);
        assert!(capped.contains("Diff truncated at 64 bytes"));
        assert!(capped.contains("full diff is 200 bytes"));
    }

    #[test]
    fn verify_commands_refuse_clause_metadata() {
        // The clause grammar belongs to the QA bar; verify-command.v1
        // stays bit-identical and refuses the key.
        let error = parse_verify_commands(
            br#"{"profile": "rust", "commands": [{"argv": ["a"], "cwd": ".",
                "clause": {"id": "a", "class": "functional"}}]}"#,
        )
        .unwrap_err();
        assert!(error.contains("unsupported key"), "{error}");
    }

    #[test]
    fn v1_single_command_shape_refuses_with_no_fallback() {
        let error =
            parse_test_commands(br#"{"argv": ["cargo", "test"], "cwd": "crates"}"#).unwrap_err();
        assert!(error.contains("unsupported key"), "{error}");
        assert!(error.contains("test-command.v1"), "{error}");
    }

    #[test]
    fn test_exec_argv_is_direct_with_safe_cwd() {
        let command = parse_test_commands(
            br#"{"commands": [{"argv": ["npm", "test"], "cwd": "contracts/tests"}]}"#,
        )
        .unwrap()
        .remove(0)
        .command;
        let argv = test_exec_argv("mambo-plane-a-r1-s1", &command);
        assert_eq!(
            argv,
            vec![
                "docker",
                "exec",
                "-w",
                "/workspace/contracts/tests",
                "mambo-plane-a-r1-s1",
                "npm",
                "test"
            ]
        );
    }

    #[test]
    fn v2_review_and_fix_instructions_state_governance_contracts() {
        let no_findings = BTreeMap::new();
        let review = build_instructions("review", "SKILL", &[], "base", &no_findings, None);
        for required in [
            "BLOCKING finding",
            "`basis_ref`",
            "ratified intent",
            "ticket requirement",
            "frozen invariant",
            "probe-fidelity obligation",
            "NON-BLOCKING",
            "auto-proposed as a bar clause",
            "one blocking round",
            "verify-fix",
            "ONLY the previously cited findings",
            "closed set",
            "no new blocking findings",
        ] {
            assert!(
                review.contains(required),
                "review instructions missing {required:?}"
            );
        }

        let fix = build_instructions("fix", "SKILL", &[], "base", &no_findings, None);
        for required in [
            "findings or failing-clause set",
            "`review`, `verify`, or `test`",
            "QA-provenance (`test`)",
            "`verify` and then QA directly",
            "never `review`",
        ] {
            assert!(
                fix.contains(required),
                "fix instructions missing {required:?}"
            );
        }

        let test = build_instructions("test", "SKILL", &[], "base", &no_findings, None);
        assert!(!test.contains("Review governance (v2)"));
        assert!(!test.contains("Fix re-entry contract (v2)"));
    }

    #[test]
    fn review_outputs_validate_fail_closed() {
        let workspace = tempfile::tempdir().unwrap();
        let output_dir = workspace.path().join(OUTPUT_DIR);

        // Missing directory / files fail.
        assert!(read_review_outputs(workspace.path()).is_err());
        fs::create_dir_all(&output_dir).unwrap();
        fs::write(output_dir.join(REVIEW_MD), "## Review\nLooks good.\n").unwrap();
        assert!(read_review_outputs(workspace.path()).is_err());

        // Malformed findings fail before any verdict is produced.
        for bad in [
            &b"not json"[..],
            br#"{"verdict": "MAYBE", "findings": []}"#,
            br#"{"verdict": "GO"}"#,
            br#"{"verdict": "GO", "findings": {}}"#,
            br#"{"verdict": "GO", "findings": [], "extra": 1}"#,
        ] {
            fs::write(output_dir.join(REVIEW_FINDINGS_JSON), bad).unwrap();
            assert!(read_review_outputs(workspace.path()).is_err(), "{bad:?}");
        }

        let findings = br#"{"verdict": "HOLD", "findings": [{"severity": "high"}]}"#;
        fs::write(output_dir.join(REVIEW_FINDINGS_JSON), findings).unwrap();
        let outputs = read_review_outputs(workspace.path()).unwrap();
        assert_eq!(outputs.verdict, ReviewVerdict::Hold);
        assert_eq!(outputs.findings_json, findings);
        assert_eq!(outputs.review_md, b"## Review\nLooks good.\n");

        // Empty review prose fails even with valid findings.
        fs::write(output_dir.join(REVIEW_MD), b"").unwrap();
        assert!(read_review_outputs(workspace.path()).is_err());
    }

    #[test]
    fn instructions_embed_skill_inputs_and_protocol() {
        let no_findings = BTreeMap::new();
        let text = build_instructions(
            "review",
            "SKILL BODY",
            &["ticket".to_owned(), "prior-findings".to_owned()],
            "base",
            &no_findings,
            None,
        );
        assert!(text.starts_with("SKILL BODY"));
        assert!(text.contains("/workspace/.mambo-stage-input/ticket"));
        assert!(text.contains("/workspace/.mambo-stage-input/prior-findings"));
        assert!(text.contains(".mambo-stage-output/review.md"));
        assert!(text.contains("review-findings.json"));

        let code = build_instructions("code", "SKILL", &[], "base", &no_findings, None);
        assert!(code.contains("Commit your changes"));
    }

    /// MAMBO-6-04: a resumed code stage is told, in its prompt inputs, that
    /// it resumes over its own prior work-in-progress with the goal
    /// unchanged; a fresh take carries no such section.
    #[test]
    fn resumed_code_stage_instructions_carry_the_checkpoint_note() {
        let no_findings = BTreeMap::new();
        let sha = "0123456789abcdef0123456789abcdef01234567";
        let resumed = build_instructions("code", "SKILL", &[], "base", &no_findings, Some(sha));
        assert!(resumed.contains("## Resuming over your own prior work-in-progress"));
        assert!(resumed.contains(sha));
        assert!(resumed.contains("original goal is unchanged"));

        let fresh = build_instructions("code", "SKILL", &[], "base", &no_findings, None);
        assert!(!fresh.contains("Resuming over"));
    }

    /// MAMBO-3-52 criterion 2: a re-armed code stage handed forwarded
    /// prior-take findings is told, with advisory framing, that they came
    /// from a previous rejected attempt at this same ticket, that the
    /// attempt was discarded, that it must not repeat those mistakes, and
    /// that they never modify the ticket's requirements. A take without
    /// forwarded findings carries no such section.
    #[test]
    fn forwarded_prior_take_findings_carry_the_advisory_note() {
        let no_findings = BTreeMap::new();
        let inputs = vec![
            "prior-take-findings/01.json".to_owned(),
            "prior-take-findings/02.json".to_owned(),
            "ticket".to_owned(),
        ];
        let text = build_instructions("code", "SKILL", &inputs, "base", &no_findings, None);
        assert!(
            text.contains("## Review findings from a previous rejected attempt (advisory)"),
            "{text}"
        );
        assert!(text.contains("/workspace/.mambo-stage-input/prior-take-findings/"));
        assert!(text.contains("/workspace/.mambo-stage-input/prior-take-findings/01.json"));
        assert!(text.contains("previous attempt at this same ticket"));
        assert!(text.contains("rejected and its work discarded"));
        assert!(text.contains("do not repeat the mistakes"));
        assert!(text.contains("advisory context only"));
        assert!(text.contains("remain authoritative as written"));

        // A fresh (non-re-armed) take never sees the advisory section, and
        // the within-take `prior-findings` fix input does not trigger it.
        let fresh = build_instructions(
            "code",
            "SKILL",
            &["ticket".to_owned()],
            "base",
            &no_findings,
            None,
        );
        assert!(!fresh.contains("previous rejected attempt"));
        let fix = build_instructions(
            "fix",
            "SKILL",
            &["ticket".to_owned(), "prior-findings".to_owned()],
            "base",
            &no_findings,
            None,
        );
        assert!(!fix.contains("previous rejected attempt"));
    }

    /// MAMBO-3-55 AC4: a code stage handed a harness spec is told the
    /// shipped tests are the contract — already in the workspace, expected
    /// to fail, not to be edited, ignored, or deleted, fixed only in
    /// production code — and that adding tests is allowed. A stage with no
    /// spec carries no such section.
    #[test]
    fn a_shipped_harness_spec_is_framed_as_the_contract() {
        let no_findings = BTreeMap::new();
        let inputs = vec![
            "harness-spec/crates/demo/tests/spec_widget.rs".to_owned(),
            "ticket".to_owned(),
        ];
        let text = build_instructions("code", "SKILL", &inputs, "base", &no_findings, None);
        assert!(
            text.contains("## Shipped harness spec (the contract)"),
            "{text}"
        );
        assert!(
            text.contains("- crates/demo/tests/spec_widget.rs"),
            "{text}"
        );
        assert!(text.contains("ALREADY in your workspace"), "{text}");
        assert!(text.contains("expected to FAIL"), "{text}");
        assert!(text.contains("define done for this ticket"), "{text}");
        assert!(
            text.contains("Do NOT modify, move, rename, or delete these files"),
            "{text}"
        );
        assert!(text.contains("content hash"), "{text}");
        assert!(text.contains("`#[ignore]`"), "{text}");
        assert!(text.contains("changing PRODUCTION code"), "{text}");
        assert!(text.contains("MAY add further tests"), "{text}");
        assert!(
            text.contains("/workspace/.mambo-stage-input/harness-spec/"),
            "{text}"
        );

        // No spec shipped: the section is absent and the ticket input
        // alone changes nothing.
        let bare = build_instructions(
            "code",
            "SKILL",
            &["ticket".to_owned()],
            "base",
            &no_findings,
            None,
        );
        assert!(!bare.contains("Shipped harness spec"), "{bare}");
    }

    /// MAMBO-3-58 scope item 4: a code stage handed a skeleton is told
    /// the skeleton is the architecture — already in the workspace, fill
    /// the bodies, private items welcome, the public surface pinned,
    /// never redesign — and is pointed at the authorization block for a
    /// deliberate change. A stage with no skeleton carries no such
    /// section.
    #[test]
    fn a_shipped_skeleton_is_framed_as_the_architecture() {
        let no_findings = BTreeMap::new();
        let inputs = vec![
            "skeleton/crates/demo/src/widget.rs".to_owned(),
            "ticket".to_owned(),
        ];
        let text = build_instructions("code", "SKILL", &inputs, "base", &no_findings, None);
        assert!(
            text.contains("## Shipped skeleton (the architecture)"),
            "{text}"
        );
        assert!(text.contains("- crates/demo/src/widget.rs"), "{text}");
        assert!(text.contains("ALREADY in your workspace"), "{text}");
        assert!(text.contains("Fill in the bodies"), "{text}");
        assert!(text.contains("`todo!()`"), "{text}");
        assert!(text.contains("MAY add private items freely"), "{text}");
        assert!(
            text.contains("Do NOT delete a `pub` item the skeleton declares"),
            "{text}"
        );
        assert!(text.contains("public surface"), "{text}");
        assert!(text.contains("Never redesign"), "{text}");
        assert!(
            text.contains("`Authorized skeleton changes:` block"),
            "{text}"
        );
        assert!(
            text.contains("/workspace/.mambo-stage-input/skeleton/"),
            "{text}"
        );

        // No skeleton shipped: the section is absent.
        let bare = build_instructions(
            "code",
            "SKILL",
            &["ticket".to_owned()],
            "base",
            &no_findings,
            None,
        );
        assert!(!bare.contains("Shipped skeleton"), "{bare}");
    }

    /// SALSA-3-40 criterion 1: with a diff touching `tests/`, the code-stage
    /// input carries the declarations contract naming the exact file path,
    /// format, and categories; a diff touching nothing policed omits it.
    #[test]
    fn code_stage_instructions_carry_declarations_contract_for_policed_diffs() {
        use crate::archive::{FileMode, TreeFile};
        let file = |path: &str, content: &str| TreeFile {
            path: path.to_owned(),
            mode: FileMode::Regular,
            content: content.as_bytes().to_vec(),
        };
        let base = [file("crates/a/tests/t.rs", "old"), file("src/lib.rs", "a")];
        let result = [file("crates/a/tests/t.rs", "new"), file("src/lib.rs", "a")];
        let findings = crate::declarations::guarded_findings(&base, &result).unwrap();
        let text = build_instructions("code", "SKILL", &[], "pinned-base", &findings, None);
        assert!(text.contains("## Publication declarations contract"));
        assert!(text.contains(".mambo/deletion-declarations.toml"));
        assert!(text.contains("`crates/a/tests/t.rs` [test-path]"));
        assert!(text.contains("base = \"pinned-base\""));
        assert!(text.contains("[[declarations]]"));
        assert!(text.contains("justification"));

        // Unpoliced diff: no contract section in any stage's instructions.
        let clean = crate::declarations::guarded_findings(
            &[file("src/lib.rs", "a")],
            &[file("src/lib.rs", "b")],
        )
        .unwrap();
        for stage in ["code", "fix"] {
            let text = build_instructions(stage, "SKILL", &[], "pinned-base", &clean, None);
            assert!(
                !text.contains("Publication declarations contract"),
                "{stage}"
            );
        }

        // Policed findings never leak into review instructions.
        let review = build_instructions("review", "SKILL", &[], "pinned-base", &findings, None);
        assert!(!review.contains("Publication declarations contract"));
    }

    /// MAMBO-5-11 criterion 1: one canonical rubric, three consumers. The
    /// code, fix, and review instructions all embed the identical rubric
    /// block (guarding drift), under the builder-facing heading for
    /// code/fix and the apply-unchanged framing for review.
    #[test]
    fn rubric_block_is_identical_across_code_fix_and_review_instructions() {
        let no_findings = BTreeMap::new();
        let code = build_instructions("code", "SKILL", &[], "base", &no_findings, None);
        let fix = build_instructions("fix", "SKILL", &[], "base", &no_findings, None);
        let review = build_instructions("review", "SKILL", &[], "base", &no_findings, None);
        for (stage, text) in [("code", &code), ("fix", &fix), ("review", &review)] {
            assert!(
                text.contains(CONFORMANCE_RUBRIC),
                "{stage} instructions must embed the canonical rubric verbatim"
            );
        }
        // Builder stages are told this is the grading standard; the review
        // stage applies the same text unchanged.
        assert!(code.contains("## You will be reviewed against:"));
        assert!(fix.contains("## You will be reviewed against:"));
        assert!(review.contains("## Conformance rubric (apply unchanged)"));
        assert!(!review.contains("## You will be reviewed against:"));
        // The rubric reflects the review standard, not invented criteria.
        assert!(CONFORMANCE_RUBRIC.contains("**Correctness.**"));
        assert!(CONFORMANCE_RUBRIC.contains("**Ticket fidelity.**"));
        assert!(CONFORMANCE_RUBRIC.contains("**Security.**"));
        assert!(CONFORMANCE_RUBRIC.contains("**Debt honesty.**"));
        assert!(CONFORMANCE_RUBRIC.contains("**Locked-file compliance.**"));
    }

    /// MAMBO-5-11 criterion 2: code and fix instructions END with the
    /// mandated AC-by-AC self-audit, including the met/unmet closing-output
    /// requirement; the review stage never receives the builder self-audit.
    #[test]
    fn code_and_fix_instructions_end_with_the_mandated_self_audit() {
        let no_findings = BTreeMap::new();
        let audit_heading = "## Mandatory final step: acceptance-criteria self-audit";
        for stage in ["code", "fix"] {
            let text = build_instructions(stage, "SKILL", &[], "base", &no_findings, None);
            let audit_at = text.find(audit_heading).unwrap_or_else(|| {
                panic!("{stage} instructions must carry the mandated self-audit")
            });
            // The self-audit is the required FINAL step: nothing follows it.
            let closing = &text[audit_at..];
            assert!(!closing.contains("## Output protocol"), "{stage}");
            assert!(
                closing.contains("every acceptance criterion in the ticket"),
                "{stage}"
            );
            assert!(closing.contains("every rubric line above"), "{stage}");
            assert!(
                closing.contains("state each acceptance criterion with met/unmet"),
                "{stage}"
            );
            assert!(closing.contains("one line of evidence"), "{stage}");
            assert!(
                closing.contains("State unmet-and-unfixable items explicitly"),
                "{stage}"
            );
        }
        let review = build_instructions("review", "SKILL", &[], "base", &no_findings, None);
        assert!(!review.contains(audit_heading));
    }

    /// MAMBO-5-11 criterion 3: fix instructions require the finding-id →
    /// change → verification map; code and review instructions do not carry
    /// the fix-only finding brief.
    #[test]
    fn fix_instructions_require_the_finding_id_map() {
        let no_findings = BTreeMap::new();
        let fix = build_instructions("fix", "SKILL", &[], "base", &no_findings, None);
        assert!(fix.contains("## Finding brief (required)"));
        assert!(fix.contains("by its id"));
        assert!(
            fix.contains("map each finding id \u{2192} what changed \u{2192} how it was verified")
        );
        for stage in ["code", "review"] {
            let text = build_instructions(stage, "SKILL", &[], "base", &no_findings, None);
            assert!(!text.contains("## Finding brief (required)"), "{stage}");
        }
    }

    /// Fix instructions state the candidate-commit-shape rule as a hard
    /// protocol (amend/squash, no stacked or `--allow-empty` commits); it is
    /// a fix-only section.
    #[test]
    fn fix_instructions_state_the_candidate_commit_shape_invariant() {
        let no_findings = BTreeMap::new();
        let fix = build_instructions("fix", "SKILL", &[], "base", &no_findings, None);
        assert!(fix.contains("## Candidate commit shape (hard invariant)"));
        assert!(fix.contains("git commit --amend"));
        assert!(fix.contains("NEVER use `git commit --allow-empty`"));
        assert!(fix.contains("exit without committing"));
        for stage in ["code", "review"] {
            let text = build_instructions(stage, "SKILL", &[], "base", &no_findings, None);
            assert!(
                !text.contains("## Candidate commit shape (hard invariant)"),
                "{stage}"
            );
        }
    }

    #[test]
    fn verify_command_mutation_config_parses_fail_closed() {
        // MAMBO-3-51: the optional mutation object carries the pinned
        // cargo-mutants version, its cwd, and an optional default bound.
        let full = parse_verify_commands(
            br#"{"profile": "rust",
                 "commands": [{"argv": ["cargo", "test"], "cwd": "crates"}],
                 "mutation": {"cargo_mutants_version": "27.1.0", "cwd": "crates",
                              "default_wall_time_secs": 600}}"#,
        )
        .unwrap();
        let mutation = full.mutation.unwrap();
        assert_eq!(mutation.cargo_mutants_version, "27.1.0");
        assert_eq!(mutation.cwd, "crates");
        assert_eq!(mutation.default_wall_time_secs, Some(600));

        let absent = parse_verify_commands(
            br#"{"profile": "rust", "commands": [{"argv": ["cargo", "test"], "cwd": "."}]}"#,
        )
        .unwrap();
        assert_eq!(absent.mutation, None);

        for bad in [
            &br#"{"profile": "rust", "commands": [{"argv": ["x"], "cwd": "."}],
                  "mutation": {}}"#[..],
            br#"{"profile": "rust", "commands": [{"argv": ["x"], "cwd": "."}],
                 "mutation": {"cargo_mutants_version": "", "cwd": "."}}"#,
            br#"{"profile": "rust", "commands": [{"argv": ["x"], "cwd": "."}],
                 "mutation": {"cargo_mutants_version": "27.1.0", "cwd": "/abs"}}"#,
            br#"{"profile": "rust", "commands": [{"argv": ["x"], "cwd": "."}],
                 "mutation": {"cargo_mutants_version": "27.1.0", "cwd": ".",
                              "default_wall_time_secs": 0}}"#,
            br#"{"profile": "rust", "commands": [{"argv": ["x"], "cwd": "."}],
                 "mutation": {"cargo_mutants_version": "27.1.0", "cwd": ".",
                              "surprise": true}}"#,
        ] {
            assert!(
                parse_verify_commands(bad).is_err(),
                "{}",
                String::from_utf8_lossy(bad)
            );
        }
    }
}
