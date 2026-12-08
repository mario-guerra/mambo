//! Deterministic test-failure transformer (SALSA-2-11, E-SALSA-2-11-06).
//!
//! On test `FAIL`, orchestration derives schema-valid `review-findings.v1`
//! bytes from the exact persisted failed `test-report.v2` (SALSA-3-43:
//! the ordered multi-command report). The top-level shape is exactly
//! `{"verdict":"HOLD","findings":[...]}` — the strict findings parser
//! stays strict; provenance lives INSIDE each finding:
//! `source: "deterministic-test-transformer"`, the originating
//! `test_report` and `patch` digests, and diagnostics extracted from the
//! failing command (the report's own `failure` detail plus that command's
//! output tails). Test-report bytes are never relabeled, and preceding
//! review findings are never reused as test diagnostics.

use serde::Deserialize;

pub const TRANSFORMER_SOURCE: &str = "deterministic-test-transformer";

/// MAMBO-3-49: the verify-FAIL sibling of [`TRANSFORMER_SOURCE`], stamped
/// into findings derived from a failed `verify-report.v1`.
pub const VERIFY_TRANSFORMER_SOURCE: &str = "deterministic-verify-transformer";

#[derive(Debug, PartialEq, Eq)]
pub enum TransformError {
    /// The persisted test report is not a valid `test-report.v2` document.
    MalformedReport(String),
    /// The transformer only runs on failed reports.
    NotAFailure,
}

impl std::fmt::Display for TransformError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::MalformedReport(detail) => {
                write!(formatter, "test report is malformed: {detail}")
            }
            Self::NotAFailure => {
                write!(formatter, "transformer requires a failed test report")
            }
        }
    }
}

impl std::error::Error for TransformError {}

#[derive(Debug, Deserialize)]
struct TestReport {
    schema_version: String,
    verdict: String,
    commands: Vec<CommandReport>,
    failure: Option<String>,
}

#[derive(Debug, Deserialize)]
struct CommandReport {
    argv: Vec<String>,
    cwd: String,
    exit_code: Option<i32>,
    verdict: String,
    stdout_tail: String,
    stderr_tail: String,
}

/// Deterministically converts a failed `test-report.v2` into
/// `review-findings.v1` bytes consumable by the fix stage's declared
/// `findings` input. Pure function of its inputs: identical report bytes
/// and digests produce identical output bytes.
pub fn transform_failed_test_report(
    report_bytes: &[u8],
    test_report_digest: &str,
    patch_digest: &str,
) -> Result<Vec<u8>, TransformError> {
    let report: TestReport = serde_json::from_slice(report_bytes)
        .map_err(|error| TransformError::MalformedReport(error.to_string()))?;
    if report.schema_version != "test-report.v2" {
        return Err(TransformError::MalformedReport(format!(
            "unsupported schema_version {:?}",
            report.schema_version
        )));
    }
    if report.verdict != "fail" {
        return Err(TransformError::NotAFailure);
    }
    // The failing command, when one ran (the declarations-precheck refusal
    // path carries no runs — its diagnostics live in `failure` alone).
    let failing = report
        .commands
        .iter()
        .find(|command| command.verdict != "pass");
    let summary = report.failure.unwrap_or_else(|| {
        "test report carries a fail verdict without a failure detail".to_owned()
    });
    let finding = serde_json::json!({
        "source": TRANSFORMER_SOURCE,
        "test_report": test_report_digest,
        "patch": patch_digest,
        "summary": summary,
        "exit_code": failing.and_then(|command| command.exit_code),
        "argv": failing.map(|command| command.argv.clone()).unwrap_or_default(),
        "cwd": failing.map(|command| command.cwd.clone()).unwrap_or_default(),
        "stdout_tail": failing.map_or_else(String::new, |command| tail(&command.stdout_tail)),
        "stderr_tail": failing.map_or_else(String::new, |command| tail(&command.stderr_tail)),
    });
    let findings = serde_json::json!({
        "verdict": "HOLD",
        "findings": [finding],
    });
    serde_json::to_vec(&findings)
        .map_err(|error| TransformError::MalformedReport(error.to_string()))
}

#[derive(Debug, Deserialize)]
struct VerifyReport {
    schema_version: String,
    verdict: String,
    commands: Vec<VerifyCommandReport>,
    failure: Option<String>,
}

#[derive(Debug, Deserialize)]
struct VerifyCommandReport {
    argv: Vec<String>,
    cwd: String,
    exit_code: Option<i32>,
    verdict: String,
    stdout: String,
    stderr: String,
}

/// MAMBO-3-49 AC2: deterministically converts a failed `verify-report.v1`
/// into `review-findings.v1` bytes consumable by the fix stage's declared
/// `findings` input — the agent fixes the CODE forward; the check is never
/// altered. Same strict top-level shape as the test transformer, with
/// provenance INSIDE the finding: `source:
/// "deterministic-verify-transformer"`, the originating `verify_report`
/// and `patch` digests, and diagnostics extracted from the failing
/// command (the report's own `failure` detail plus output tails of the
/// report's full captured output). Pure function of its inputs.
pub fn transform_failed_verify_report(
    report_bytes: &[u8],
    verify_report_digest: &str,
    patch_digest: &str,
) -> Result<Vec<u8>, TransformError> {
    let report: VerifyReport = serde_json::from_slice(report_bytes)
        .map_err(|error| TransformError::MalformedReport(error.to_string()))?;
    if report.schema_version != "verify-report.v1" {
        return Err(TransformError::MalformedReport(format!(
            "unsupported schema_version {:?}",
            report.schema_version
        )));
    }
    if report.verdict != "fail" {
        return Err(TransformError::NotAFailure);
    }
    let failing = report
        .commands
        .iter()
        .find(|command| command.verdict != "pass");
    let summary = report.failure.unwrap_or_else(|| {
        "verify report carries a fail verdict without a failure detail".to_owned()
    });
    let finding = serde_json::json!({
        "source": VERIFY_TRANSFORMER_SOURCE,
        "verify_report": verify_report_digest,
        "patch": patch_digest,
        "summary": summary,
        "exit_code": failing.and_then(|command| command.exit_code),
        "argv": failing.map(|command| command.argv.clone()).unwrap_or_default(),
        "cwd": failing.map(|command| command.cwd.clone()).unwrap_or_default(),
        "stdout_tail": failing.map_or_else(String::new, |command| tail(&command.stdout)),
        "stderr_tail": failing.map_or_else(String::new, |command| tail(&command.stderr)),
    });
    let findings = serde_json::json!({
        "verdict": "HOLD",
        "findings": [finding],
    });
    serde_json::to_vec(&findings)
        .map_err(|error| TransformError::MalformedReport(error.to_string()))
}

/// Deterministic diagnostic excerpt: the last 40 lines, at most 8 KiB.
fn tail(text: &str) -> String {
    let lines: Vec<&str> = text.lines().collect();
    let start = lines.len().saturating_sub(40);
    let mut excerpt = lines[start..].join("\n");
    if excerpt.len() > 8192 {
        let cut = excerpt.len() - 8192;
        let boundary = (cut..excerpt.len())
            .find(|index| excerpt.is_char_boundary(*index))
            .unwrap_or(excerpt.len());
        excerpt = excerpt[boundary..].to_owned();
    }
    excerpt
}

#[cfg(test)]
mod tests {
    use super::{
        TRANSFORMER_SOURCE, TransformError, VERIFY_TRANSFORMER_SOURCE,
        transform_failed_test_report, transform_failed_verify_report,
    };

    fn failed_report() -> Vec<u8> {
        serde_json::to_vec(&serde_json::json!({
            "schema_version": "test-report.v2",
            "verdict": "fail",
            "commands": [
                {
                    "argv": ["cargo", "test", "--workspace"],
                    "cwd": "crates",
                    "exit_code": 0,
                    "verdict": "pass",
                    "stdout_tail": "ok. 120 passed",
                    "stderr_tail": "",
                },
                {
                    "argv": ["npm", "test"],
                    "cwd": "products/video-call-evaluation",
                    "exit_code": 1,
                    "verdict": "fail",
                    "stdout_tail": "running 3 tests\ntest a ... FAILED",
                    "stderr_tail": "error: test failed",
                },
            ],
            "failure": "command 2 ([\"npm\", \"test\"] in \"products/video-call-evaluation\") \
                        failed with exit code 1; subsequent commands did not run",
        }))
        .unwrap()
    }

    const TEST_DIGEST: &str =
        "sha256:1111111111111111111111111111111111111111111111111111111111111111";
    const PATCH_DIGEST: &str =
        "sha256:2222222222222222222222222222222222222222222222222222222222222222";

    #[test]
    fn produces_strict_top_level_shape_with_embedded_provenance() {
        let bytes =
            transform_failed_test_report(&failed_report(), TEST_DIGEST, PATCH_DIGEST).unwrap();
        let value: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        let object = value.as_object().unwrap();
        // Top-level keys exactly {verdict, findings}: the strict runner
        // parser must accept these bytes unchanged.
        assert_eq!(object.len(), 2);
        assert_eq!(value["verdict"], "HOLD");
        let finding = &value["findings"][0];
        assert_eq!(finding["source"], TRANSFORMER_SOURCE);
        assert_eq!(finding["test_report"], TEST_DIGEST);
        assert_eq!(finding["patch"], PATCH_DIGEST);
        // Diagnostics come from the FAILING command, not the passing one,
        // and the summary carries the report's own failure identity.
        assert!(finding["summary"].as_str().unwrap().contains("command 2"));
        assert!(finding["summary"].as_str().unwrap().contains("npm"));
        assert_eq!(finding["exit_code"], 1);
        assert_eq!(finding["argv"][0], "npm");
        assert_eq!(finding["cwd"], "products/video-call-evaluation");
        assert!(
            finding["stderr_tail"]
                .as_str()
                .unwrap()
                .contains("test failed")
        );
    }

    #[test]
    fn is_deterministic_for_identical_inputs() {
        let first =
            transform_failed_test_report(&failed_report(), TEST_DIGEST, PATCH_DIGEST).unwrap();
        let second =
            transform_failed_test_report(&failed_report(), TEST_DIGEST, PATCH_DIGEST).unwrap();
        assert_eq!(first, second);
    }

    #[test]
    fn rejects_passing_reports_and_malformed_bytes() {
        let passing = serde_json::to_vec(&serde_json::json!({
            "schema_version": "test-report.v2",
            "verdict": "pass",
            "commands": [{
                "argv": ["true"],
                "cwd": ".",
                "exit_code": 0,
                "verdict": "pass",
                "stdout_tail": "",
                "stderr_tail": "",
            }],
            "failure": null,
        }))
        .unwrap();
        assert_eq!(
            transform_failed_test_report(&passing, TEST_DIGEST, PATCH_DIGEST),
            Err(TransformError::NotAFailure)
        );
        assert!(matches!(
            transform_failed_test_report(b"not json", TEST_DIGEST, PATCH_DIGEST),
            Err(TransformError::MalformedReport(_))
        ));
    }

    fn failed_verify_report() -> Vec<u8> {
        serde_json::to_vec(&serde_json::json!({
            "schema_version": "verify-report.v1",
            "profile": "rust",
            "verdict": "fail",
            "commands": [
                {
                    "argv": ["cargo", "fmt", "--check"],
                    "cwd": "crates",
                    "exit_code": 0,
                    "verdict": "pass",
                    "duration_ms": 1200,
                    "stdout": "",
                    "stderr": "",
                    "stdout_digest": "sha256:aa",
                    "stderr_digest": "sha256:bb",
                },
                {
                    "argv": ["cargo", "clippy", "--workspace", "--all-targets"],
                    "cwd": "crates",
                    "exit_code": 101,
                    "verdict": "fail",
                    "duration_ms": 90_000,
                    "stdout": "",
                    "stderr": "error: unused variable `x`\nwarning denied",
                    "stdout_digest": "sha256:cc",
                    "stderr_digest": "sha256:dd",
                },
            ],
            "failure": "command 2 ([\"cargo\", \"clippy\", \"--workspace\", \"--all-targets\"] \
                        in \"crates\") failed with exit code 101; subsequent commands did not run",
        }))
        .unwrap()
    }

    /// MAMBO-3-49 AC2: the verify transformer emits the strict
    /// `{"verdict":"HOLD","findings":[...]}` shape with verify provenance
    /// and diagnostics from the FAILING command's full captured output.
    #[test]
    fn verify_transform_produces_hold_findings_with_verify_provenance() {
        let bytes =
            transform_failed_verify_report(&failed_verify_report(), TEST_DIGEST, PATCH_DIGEST)
                .unwrap();
        let value: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        let object = value.as_object().unwrap();
        assert_eq!(object.len(), 2);
        assert_eq!(value["verdict"], "HOLD");
        let finding = &value["findings"][0];
        assert_eq!(finding["source"], VERIFY_TRANSFORMER_SOURCE);
        assert_eq!(finding["verify_report"], TEST_DIGEST);
        assert_eq!(finding["patch"], PATCH_DIGEST);
        assert!(finding["summary"].as_str().unwrap().contains("command 2"));
        assert_eq!(finding["exit_code"], 101);
        assert_eq!(finding["argv"][1], "clippy");
        assert_eq!(finding["cwd"], "crates");
        assert!(
            finding["stderr_tail"]
                .as_str()
                .unwrap()
                .contains("unused variable")
        );
        // Determinism.
        let second =
            transform_failed_verify_report(&failed_verify_report(), TEST_DIGEST, PATCH_DIGEST)
                .unwrap();
        assert_eq!(bytes, second);
    }

    #[test]
    fn verify_transform_rejects_passing_reports_and_malformed_bytes() {
        let passing = serde_json::to_vec(&serde_json::json!({
            "schema_version": "verify-report.v1",
            "profile": "rust",
            "verdict": "pass",
            "commands": [],
            "failure": null,
        }))
        .unwrap();
        assert_eq!(
            transform_failed_verify_report(&passing, TEST_DIGEST, PATCH_DIGEST),
            Err(TransformError::NotAFailure)
        );
        assert!(matches!(
            transform_failed_verify_report(b"not json", TEST_DIGEST, PATCH_DIGEST),
            Err(TransformError::MalformedReport(_))
        ));
        // A test report never masquerades as a verify report.
        assert!(matches!(
            transform_failed_verify_report(&failed_report(), TEST_DIGEST, PATCH_DIGEST),
            Err(TransformError::MalformedReport(_))
        ));
    }
}
