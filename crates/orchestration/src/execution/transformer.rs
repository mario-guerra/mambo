//! Deterministic test-failure transformer (SALSA-2-11, E-SALSA-2-11-06).
//!
//! On test `FAIL`, orchestration derives schema-valid `review-findings.v1`
//! bytes from the exact persisted failed `test-report.v1`. The top-level
//! shape is exactly `{"verdict":"HOLD","findings":[...]}` — the strict
//! findings parser stays strict; provenance lives INSIDE each finding:
//! `source: "deterministic-test-transformer"`, the originating
//! `test_report` and `patch` digests, and diagnostics extracted from the
//! report. Test-report bytes are never relabeled, and preceding review
//! findings are never reused as test diagnostics.

use serde::Deserialize;

pub const TRANSFORMER_SOURCE: &str = "deterministic-test-transformer";

#[derive(Debug, PartialEq, Eq)]
pub enum TransformError {
    /// The persisted test report is not a valid `test-report.v1` document.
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
    argv: Vec<String>,
    cwd: String,
    exit_code: Option<i32>,
    verdict: String,
    stdout: String,
    stderr: String,
}

/// Deterministically converts a failed `test-report.v1` into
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
    if report.schema_version != "test-report.v1" {
        return Err(TransformError::MalformedReport(format!(
            "unsupported schema_version {:?}",
            report.schema_version
        )));
    }
    if report.verdict != "fail" {
        return Err(TransformError::NotAFailure);
    }
    let exit = report
        .exit_code
        .map_or_else(|| "signal".to_owned(), |code| code.to_string());
    let finding = serde_json::json!({
        "source": TRANSFORMER_SOURCE,
        "test_report": test_report_digest,
        "patch": patch_digest,
        "summary": format!(
            "test command {:?} in {:?} failed with exit status {exit}",
            report.argv, report.cwd
        ),
        "exit_code": report.exit_code,
        "stdout_tail": tail(&report.stdout),
        "stderr_tail": tail(&report.stderr),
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
    use super::{TRANSFORMER_SOURCE, TransformError, transform_failed_test_report};

    fn failed_report() -> Vec<u8> {
        serde_json::to_vec(&serde_json::json!({
            "schema_version": "test-report.v1",
            "argv": ["cargo", "test"],
            "cwd": "crates",
            "exit_code": 101,
            "verdict": "fail",
            "stdout": "running 3 tests\ntest a ... FAILED",
            "stderr": "error: test failed",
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
            "schema_version": "test-report.v1",
            "argv": ["true"],
            "cwd": ".",
            "exit_code": 0,
            "verdict": "pass",
            "stdout": "",
            "stderr": "",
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
}
