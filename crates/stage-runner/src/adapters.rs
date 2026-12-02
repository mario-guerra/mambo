//! Stage-specific workload adapters (SALSA-2-10).
//!
//! Builds shell-free `docker exec` argv for the pinned Codex runtime and for
//! deterministic `test-command.v1` execution, assembles the explicit facade
//! environment (the ONLY transport for the bearer token and identity values),
//! and implements the review output protocol. Nothing here starts or awaits a
//! process: argv construction is pure, and supervision belongs to the
//! execution runner.

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::fs;
use std::path::{Component, Path};

use model_gateway::wire_profile;

/// Workspace-relative directory the runner materializes non-patch inputs
/// into before launch (ticket, review findings, prior diffs).
pub const INPUT_DIR: &str = ".salsa-stage-input";

/// Workspace-relative directory the review protocol writes into.
pub const OUTPUT_DIR: &str = ".salsa-stage-output";

/// Review protocol filenames (exact bytes become `review.v1` and
/// `review-findings.v1`).
pub const REVIEW_MD: &str = "review.md";
pub const REVIEW_FINDINGS_JSON: &str = "review-findings.json";

/// Workspace mount point inside the Plane A stage container.
pub const CONTAINER_WORKSPACE: &str = "/workspace";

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
/// from the explicit environment only.
#[must_use]
pub fn codex_exec_argv(container_name: &str, base_url: &str, instructions: &str) -> Vec<String> {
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
    for override_value in wire_profile::codex_config_overrides(base_url) {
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

/// Deterministic instruction assembly: verified skill text, stage identity,
/// materialized input locations, the declarations contract when the stage's
/// materialized diff touches guard-policed paths (SALSA-3-40), and the
/// exact output protocol for the stage. Carries no credentials.
#[must_use]
pub fn build_instructions(
    stage_name: &str,
    skill: &str,
    input_names: &[String],
    pinned_base: &str,
    declaration_findings: &BTreeMap<String, BTreeSet<String>>,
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
    if matches!(stage_name, "code" | "fix")
        && let Some(contract) =
            crate::declarations::stage_input_contract(pinned_base, declaration_findings)
    {
        instructions.push('\n');
        instructions.push_str(&contract);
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
    instructions
}

/// A parsed, validated `test-command.v1` payload.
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

/// Parse `test-command.v1` fail-closed (E-SALSA-2-10-01): a JSON object with
/// exactly `argv` (non-empty array of non-empty strings, executed directly —
/// no shell ever parses it) and `cwd` (a clean relative path beneath the
/// workspace, `"."` for the workspace root).
pub fn parse_test_command(bytes: &[u8]) -> Result<TestCommand, String> {
    let value: serde_json::Value = serde_json::from_slice(bytes)
        .map_err(|error| format!("test-command.v1 is not valid JSON: {error}"))?;
    let object = value
        .as_object()
        .ok_or_else(|| "test-command.v1 must be a JSON object".to_owned())?;
    for key in object.keys() {
        if key != "argv" && key != "cwd" {
            return Err(format!("test-command.v1 has unsupported key {key:?}"));
        }
    }
    let argv_value = object
        .get("argv")
        .ok_or_else(|| "test-command.v1 is missing argv".to_owned())?;
    let argv_items = argv_value
        .as_array()
        .ok_or_else(|| "test-command.v1 argv must be an array".to_owned())?;
    if argv_items.is_empty() {
        return Err("test-command.v1 argv must be non-empty".to_owned());
    }
    let mut argv = Vec::with_capacity(argv_items.len());
    for item in argv_items {
        let element = item
            .as_str()
            .ok_or_else(|| "test-command.v1 argv elements must be strings".to_owned())?;
        if element.is_empty() {
            return Err("test-command.v1 argv elements must be non-empty".to_owned());
        }
        argv.push(element.to_owned());
    }
    let cwd = object
        .get("cwd")
        .ok_or_else(|| "test-command.v1 is missing cwd".to_owned())?
        .as_str()
        .ok_or_else(|| "test-command.v1 cwd must be a string".to_owned())?;
    if !safe_relative_cwd(cwd) {
        return Err(format!(
            "test-command.v1 cwd must be a clean relative path beneath the workspace, got {cwd:?}"
        ));
    }
    Ok(TestCommand {
        argv,
        cwd: cwd.to_owned(),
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
            "salsa-plane-a-r1-s1",
            "http://host.docker.internal:43117/v1",
            "do the work",
        );
        assert_eq!(
            &argv[..3],
            &[
                "docker".to_owned(),
                "exec".to_owned(),
                "salsa-plane-a-r1-s1".to_owned()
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
            env.get(&OsString::from("SALSA_STAGE_TOKEN")),
            Some(&OsString::from("secret-token-value"))
        );
        assert_eq!(
            env.get(&OsString::from("SALSA_STAGE_NAME")),
            Some(&OsString::from("code"))
        );
        assert!(argv.iter().all(|arg| !arg.contains("secret-token-value")));
    }

    #[test]
    fn test_command_parsing_fails_closed() {
        let ok =
            parse_test_command(br#"{"argv": ["cargo", "test", "--workspace"], "cwd": "crates"}"#)
                .unwrap();
        assert_eq!(ok.argv, vec!["cargo", "test", "--workspace"]);
        assert_eq!(ok.container_cwd(), "/workspace/crates");
        let root = parse_test_command(br#"{"argv": ["true"], "cwd": "."}"#).unwrap();
        assert_eq!(root.container_cwd(), "/workspace");

        for bad in [
            &b"not json"[..],
            br#"[]"#,
            br#"{"argv": [], "cwd": "."}"#,
            br#"{"argv": ["x"], "cwd": "/abs"}"#,
            br#"{"argv": ["x"], "cwd": "../up"}"#,
            br#"{"argv": ["x"], "cwd": "a/../b"}"#,
            br#"{"argv": ["x"], "cwd": ""}"#,
            br#"{"argv": ["x"]}"#,
            br#"{"argv": ["x"], "cwd": ".", "shell": true}"#,
            br#"{"argv": [""], "cwd": "."}"#,
            br#"{"argv": "cargo test", "cwd": "."}"#,
        ] {
            assert!(parse_test_command(bad).is_err(), "accepted: {bad:?}");
        }
    }

    #[test]
    fn test_exec_argv_is_direct_with_safe_cwd() {
        let command =
            parse_test_command(br#"{"argv": ["npm", "test"], "cwd": "contracts/tests"}"#).unwrap();
        let argv = test_exec_argv("salsa-plane-a-r1-s1", &command);
        assert_eq!(
            argv,
            vec![
                "docker",
                "exec",
                "-w",
                "/workspace/contracts/tests",
                "salsa-plane-a-r1-s1",
                "npm",
                "test"
            ]
        );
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
        );
        assert!(text.starts_with("SKILL BODY"));
        assert!(text.contains("/workspace/.salsa-stage-input/ticket"));
        assert!(text.contains("/workspace/.salsa-stage-input/prior-findings"));
        assert!(text.contains(".salsa-stage-output/review.md"));
        assert!(text.contains("review-findings.json"));

        let code = build_instructions("code", "SKILL", &[], "base", &no_findings);
        assert!(code.contains("Commit your changes"));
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
        let text = build_instructions("code", "SKILL", &[], "pinned-base", &findings);
        assert!(text.contains("## Publication declarations contract"));
        assert!(text.contains(".salsa/deletion-declarations.toml"));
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
            let text = build_instructions(stage, "SKILL", &[], "pinned-base", &clean);
            assert!(
                !text.contains("Publication declarations contract"),
                "{stage}"
            );
        }

        // Policed findings never leak into review instructions.
        let review = build_instructions("review", "SKILL", &[], "pinned-base", &findings);
        assert!(!review.contains("Publication declarations contract"));
    }
}
