//! Deterministic citation grounding for review findings.
//!
//! Motivating incident: a reviewer fabricated a blocking finding citing
//! `.lockedfiles:19-48` with phantom content (the file is ~20 lines); the
//! fix stage burned two of three review-hold loops trying to satisfy a
//! defect about code that did not exist. Review-hold loops are the
//! pipeline's scarcest budget (exhaustion ⇒ escalation ⇒ human), and a
//! hallucinated finding is indistinguishable from a real one downstream.
//!
//! This module is harness-side post-processing of the already-validated
//! `review-findings.v1` document (`adapters::read_review_outputs`), run
//! BEFORE the verdict is reported to the routing machine. For every
//! BLOCKING finding that carries a parseable file citation, the citation
//! is verified against the actual workload tree at the reviewed commit:
//! the cited file must exist, and every cited line must be within the
//! file's actual length. A finding whose every parseable citation fails is
//! DEMOTED, not dropped:
//!
//! - it no longer counts toward the hold decision;
//! - it is not forwarded to the fix stage as a defect to satisfy (the fix
//!   instructions tell the fix agent that `ungrounded`-marked findings are
//!   evidence, not work);
//! - it IS preserved — every original key/value verbatim — in the persisted
//!   findings document under an explicit `"ungrounded"` marker, so the
//!   pathology stays observable in evidence.
//!
//! Conservative by construction: findings WITHOUT a parseable file
//! citation pass through ungated (the review contract promises reviewers
//! free-form finding objects — this gate never invents a stricter
//! contract), a citation that cannot be probed (tooling error) is treated
//! as grounded (fail-open), and a finding with ANY grounded citation is
//! kept. Non-blocking findings are never gated. Byte-identity: when no
//! finding is demoted, the original findings bytes are persisted untouched.
//!
//! ## The all-ungrounded-HOLD rule
//!
//! The routing machine (`orchestration::execution::machine`) counts EVERY
//! `Hold` toward the review budget regardless of findings content — a
//! "hold with zero blocking findings" is NOT go-equivalent in the existing
//! machinery (verified: the `AwaitReview`/`Hold` arm increments
//! `review_holds` and dispatches `fix` unconditionally). So the rule is
//! resolved HERE: when a HOLD verdict's blocking findings ALL fail
//! grounding, the stage verdict reported to the machine demotes to GO and
//! the take proceeds to the deterministic test gate, which remains the
//! fail-closed backstop. The persisted findings document keeps the
//! reviewer's literal `"verdict": "HOLD"` — evidence records what the
//! reviewer said; the demotion is the harness's gating decision, visible
//! through the per-finding `"ungrounded"` markers and the
//! `review_findings_ungrounded` lifecycle event.

use serde_json::Value;

use crate::adapters::ReviewVerdict;

/// The per-finding demotion marker key added to the persisted findings
/// document. Finding objects are free-form under the frozen
/// `review-findings.v1` top-level shape (`verdict` + `findings` only), so
/// the marker rides inside the finding without any contract change.
pub const UNGROUNDED_KEY: &str = "ungrounded";

/// What the workload tree says about one cited path at the reviewed
/// commit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileProbe {
    /// The path does not exist at the reviewed commit.
    Missing,
    /// The path exists with this many lines.
    Lines(u64),
    /// The tree could not be consulted (tooling trouble). Fail-open: the
    /// citation is treated as grounded — grounding must never fail a
    /// legitimate review on harness weather.
    Unknown,
}

/// The grounded review: possibly-annotated findings bytes, the possibly
/// demoted verdict, and the counts for observability.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GroundedReview {
    /// The findings document to persist: the ORIGINAL bytes when nothing
    /// was demoted, otherwise the same document with each demoted finding
    /// carrying the [`UNGROUNDED_KEY`] marker (all original fields intact).
    pub findings_json: Vec<u8>,
    /// The verdict to report to the routing machine (GO when an original
    /// HOLD's blocking findings were ALL demoted — see the module docs).
    pub verdict: ReviewVerdict,
    /// Blocking findings in the document (HOLD verdicts only).
    pub blocking_findings: u64,
    /// Blocking findings demoted because every parseable citation failed.
    pub ungrounded_findings: u64,
    /// True when an original HOLD was demoted to GO by the
    /// all-ungrounded rule.
    pub verdict_demoted: bool,
}

/// One parseable file citation extracted from a finding.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Citation {
    /// Repository-relative path as cited (leading `./` stripped).
    path: String,
    /// Highest cited line, when the citation carries line information.
    max_line: Option<u64>,
}

/// Lines in one committed file's bytes, counting a trailing fragment
/// without a final newline as a line (what editors and reviewers count).
#[must_use]
pub fn count_lines(bytes: &[u8]) -> u64 {
    if bytes.is_empty() {
        return 0;
    }
    let newlines = bytes.iter().filter(|&&byte| byte == b'\n').count();
    let newlines = u64::try_from(newlines).unwrap_or(u64::MAX);
    if bytes.ends_with(b"\n") {
        newlines
    } else {
        newlines.saturating_add(1)
    }
}

/// Grounds a validated `review-findings.v1` document against the reviewed
/// tree. `probe` answers for one cited repository-relative path. GO
/// verdicts and unparseable documents pass through byte-identical —
/// grounding only ever disqualifies fabricated citations on a HOLD, never
/// strengthens or reinterprets the reviewer's gate.
pub fn ground_review_findings(
    findings_json: &[u8],
    verdict: ReviewVerdict,
    probe: &mut dyn FnMut(&str) -> FileProbe,
) -> GroundedReview {
    let passthrough = |verdict: ReviewVerdict| GroundedReview {
        findings_json: findings_json.to_vec(),
        verdict,
        blocking_findings: 0,
        ungrounded_findings: 0,
        verdict_demoted: false,
    };
    if verdict == ReviewVerdict::Go {
        return passthrough(verdict);
    }
    // The document was validated upstream (`parse_review_findings`); any
    // re-parse surprise degrades to the current behavior (fail-open).
    let Ok(document) = serde_json::from_slice::<Value>(findings_json) else {
        return passthrough(verdict);
    };
    let Some(findings) = document.get("findings").and_then(Value::as_array) else {
        return passthrough(verdict);
    };

    let mut blocking_findings: u64 = 0;
    // Index → demotion reason, for the annotation pass.
    let mut demotions: Vec<(usize, String)> = Vec::new();
    for (index, finding) in findings.iter().enumerate() {
        if !is_blocking(finding) {
            continue;
        }
        blocking_findings += 1;
        let citations = finding_citations(finding);
        if citations.is_empty() {
            // No parseable citation: pass through ungated (the contract
            // never promised reviewers a machine-checkable format).
            continue;
        }
        let mut failures: Vec<String> = Vec::new();
        let mut grounded = false;
        for citation in &citations {
            match probe(&citation.path) {
                FileProbe::Unknown => grounded = true,
                FileProbe::Missing => failures.push(format!(
                    "cited file {} does not exist in the reviewed tree",
                    citation.path
                )),
                FileProbe::Lines(lines) => match citation.max_line {
                    Some(max_line) if max_line > lines => failures.push(format!(
                        "cited line {max_line} is beyond {} ({lines} lines)",
                        citation.path
                    )),
                    _ => grounded = true,
                },
            }
        }
        if !grounded {
            demotions.push((
                index,
                format!(
                    "demoted by deterministic citation grounding: {}; preserved \
                     verbatim for evidence — NOT a defect to satisfy",
                    failures.join("; ")
                ),
            ));
        }
    }

    if demotions.is_empty() {
        return GroundedReview {
            findings_json: findings_json.to_vec(),
            verdict,
            blocking_findings,
            ungrounded_findings: 0,
            verdict_demoted: false,
        };
    }

    // Annotate demoted findings in place: objects gain the marker key with
    // every original field intact; non-object findings are wrapped so the
    // original value is preserved verbatim under `finding`.
    let ungrounded_findings = u64::try_from(demotions.len()).unwrap_or(u64::MAX);
    let mut annotated = findings.clone();
    for (index, reason) in demotions {
        let original = annotated[index].take();
        annotated[index] = match original {
            Value::Object(mut map) => {
                map.insert(UNGROUNDED_KEY.to_owned(), Value::String(reason));
                Value::Object(map)
            }
            other => {
                let mut wrap = serde_json::Map::new();
                wrap.insert("finding".to_owned(), other);
                wrap.insert(UNGROUNDED_KEY.to_owned(), Value::String(reason));
                Value::Object(wrap)
            }
        };
    }
    // Re-serialize under the frozen two-key top-level shape, keeping the
    // reviewer's literal verdict string: the demotion is the harness's
    // routing decision, not a rewrite of what the reviewer said.
    let document = serde_json::json!({
        "verdict": document.get("verdict").cloned().unwrap_or(Value::Null),
        "findings": Value::Array(annotated),
    });
    let findings_json = serde_json::to_vec(&document).unwrap_or_else(|_| findings_json.to_vec());

    // The all-ungrounded-HOLD rule (module docs): every blocking finding
    // failed grounding ⇒ nothing actionable gates the candidate ⇒ report
    // GO so the machine routes to the deterministic test gate instead of
    // burning a review-hold loop on phantom defects.
    let verdict_demoted = ungrounded_findings == blocking_findings;
    GroundedReview {
        findings_json,
        verdict: if verdict_demoted {
            ReviewVerdict::Go
        } else {
            ReviewVerdict::Hold
        },
        blocking_findings,
        ungrounded_findings,
        verdict_demoted,
    }
}

/// Whether a finding gates the HOLD. Conservative: on a HOLD verdict a
/// finding is blocking unless the reviewer explicitly labeled it otherwise
/// (the review skill instructs a "clear non-blocking label" for
/// observations). Non-object findings (free-form strings) gate.
fn is_blocking(finding: &Value) -> bool {
    let Some(map) = finding.as_object() else {
        return true;
    };
    if let Some(flag) = map.get("blocking").and_then(Value::as_bool) {
        return flag;
    }
    for key in ["severity", "materiality"] {
        if let Some(label) = map.get(key).and_then(Value::as_str) {
            let label = label.trim().to_ascii_lowercase();
            if matches!(
                label.as_str(),
                "non-blocking"
                    | "non_blocking"
                    | "nonblocking"
                    | "advisory"
                    | "informational"
                    | "info"
            ) {
                return false;
            }
        }
    }
    true
}

/// Every parseable file citation a finding carries, across the citation
/// shapes observed in real review artifacts: `{"file": ..., "location"/
/// "line": ...}` objects, `"location": "path:lines"` strings (also under a
/// `locations` array), and free-form string findings containing
/// `path:lines` tokens. Anything that does not parse contributes nothing —
/// the finding then passes through ungated.
fn finding_citations(finding: &Value) -> Vec<Citation> {
    match finding {
        Value::Object(map) => {
            let mut citations = Vec::new();
            // Line information accompanying a `file` citation: a `line`
            // number/spec and any `location` value that is a PURE line
            // spec (`"19-48"`, `"lines 22-24"`, `"6,10-12"`, `27`).
            let mut file_lines: Option<u64> = None;
            let mut fold = |candidate: Option<u64>| {
                if let Some(value) = candidate {
                    file_lines = Some(file_lines.map_or(value, |max| max.max(value)));
                }
            };
            fold(map.get("line").and_then(value_linespec_max));
            for value in location_values(map) {
                fold(value_linespec_max(value));
            }
            if let Some(file) = map.get("file").and_then(Value::as_str) {
                if let Some((path, spec)) = file.split_once(':') {
                    // `"file": "path:19-48"` carries its own range.
                    if let (Some(path), Some(max)) = (normalize_path(path), linespec_max(spec)) {
                        citations.push(Citation {
                            path: path.to_owned(),
                            max_line: Some(max),
                        });
                    }
                } else if let Some(path) = normalize_path(file) {
                    citations.push(Citation {
                        path: path.to_owned(),
                        max_line: file_lines,
                    });
                }
            }
            // Standalone `path[:lines]` citations under location keys.
            for value in location_values(map) {
                if let Some(text) = value.as_str() {
                    if linespec_max(text).is_some() {
                        continue; // consumed above as the file's line info
                    }
                    citations.extend(location_citations(text));
                }
            }
            citations
        }
        Value::String(text) => string_citations(text),
        _ => Vec::new(),
    }
}

/// The `location`/`locations` values of a finding object, flattened.
fn location_values(map: &serde_json::Map<String, Value>) -> Vec<&Value> {
    let mut values = Vec::new();
    if let Some(value) = map.get("location") {
        values.push(value);
    }
    if let Some(Value::Array(items)) = map.get("locations") {
        values.extend(items.iter());
    }
    values
}

/// A location string's standalone citations: `;`-separated segments, each
/// a bare plausible path (existence check only) or `path:linespec`.
fn location_citations(text: &str) -> Vec<Citation> {
    text.split(';')
        .filter_map(|segment| {
            let segment = segment.trim();
            if let Some((path, spec)) = segment.split_once(':') {
                let path = normalize_path(path)?;
                let max = linespec_max(spec)?;
                Some(Citation {
                    path: path.to_owned(),
                    max_line: Some(max),
                })
            } else {
                let path = normalize_path(segment)?;
                Some(Citation {
                    path: path.to_owned(),
                    max_line: None,
                })
            }
        })
        .collect()
}

/// `path:linespec` tokens inside a free-form string finding (the exact
/// incident shape: `.lockedfiles:19-48`). Bare paths are NOT extracted
/// from prose — too noisy; only an explicit cited range grounds.
fn string_citations(text: &str) -> Vec<Citation> {
    text.split_whitespace()
        .filter_map(|token| {
            let token = token
                .trim_matches(|c| matches!(c, '(' | ')' | '[' | ']' | '`' | '"' | '\'' | ',' | ';'))
                .trim_end_matches('.');
            let (path, spec) = token.split_once(':')?;
            let path = normalize_path(path)?;
            let max = linespec_max(spec)?;
            Some(Citation {
                path: path.to_owned(),
                max_line: Some(max),
            })
        })
        .collect()
}

/// A line-spec value: a JSON number, or a string in the conservative
/// grammar (see [`linespec_max`]).
fn value_linespec_max(value: &Value) -> Option<u64> {
    match value {
        Value::Number(number) => number.as_u64().filter(|&line| line > 0),
        Value::String(text) => linespec_max(text),
        _ => None,
    }
}

/// Highest line referenced by a line spec. Conservative full-string
/// grammar — anything else is NOT line information: an optional
/// `line`/`lines` prefix, then comma-separated `N` or `N-M` (1-based).
/// Matches the shapes real reviews emit: `"27"`, `"19-48"`,
/// `"lines 22-24"`, `"6,10-12"`, `"341-348, 427-469"`.
fn linespec_max(spec: &str) -> Option<u64> {
    let trimmed = spec.trim();
    let trimmed = trimmed
        .strip_prefix("lines")
        .or_else(|| trimmed.strip_prefix("line"))
        .map_or(trimmed, str::trim_start);
    if trimmed.is_empty() {
        return None;
    }
    let mut max: Option<u64> = None;
    for segment in trimmed.split(',') {
        for part in segment.trim().split('-') {
            let part = part.trim();
            if part.is_empty() || part.len() > 9 || !part.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            let line: u64 = part.parse().ok()?;
            if line == 0 {
                return None;
            }
            max = Some(max.map_or(line, |current| current.max(line)));
        }
    }
    max
}

/// A plausible repository-relative file path, normalized (leading `./`
/// stripped). `None` for anything that cannot name a committed file —
/// whitespace, absolute paths, traversal, prose, pure numbers, or the
/// runner-owned stage plumbing directories (those legitimately cite
/// materialized inputs that are never in the tree).
fn normalize_path(candidate: &str) -> Option<&str> {
    let path = candidate.strip_prefix("./").unwrap_or(candidate);
    let plausible = !path.is_empty()
        && path.len() <= 512
        && !path.starts_with('/')
        && !path.ends_with('/')
        && path
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-' | b'/' | b'+'))
        && path.bytes().any(|b| b.is_ascii_alphabetic())
        && (path.contains('/') || path.contains('.'))
        && !path
            .split('/')
            .any(|segment| segment.is_empty() || segment == "..")
        && !is_stage_plumbing(path);
    plausible.then_some(path)
}

/// Runner-owned plumbing directories (and `.git`): citations under them
/// reference materialized stage inputs, not the committed tree.
fn is_stage_plumbing(path: &str) -> bool {
    matches!(
        path.split('/').next().unwrap_or(""),
        ".mambo-stage-input"
            | ".mambo-stage-output"
            | ".salsa-stage-input"
            | ".salsa-stage-output"
            | ".git"
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    /// A probe over a fixed tree: path → line count.
    fn tree(files: &[(&str, u64)]) -> BTreeMap<String, u64> {
        files
            .iter()
            .map(|(path, lines)| ((*path).to_owned(), *lines))
            .collect()
    }

    fn ground(
        findings_json: &str,
        verdict: ReviewVerdict,
        files: &BTreeMap<String, u64>,
    ) -> GroundedReview {
        ground_review_findings(findings_json.as_bytes(), verdict, &mut |path| {
            files
                .get(path)
                .copied()
                .map_or(FileProbe::Missing, FileProbe::Lines)
        })
    }

    /// A blocking finding whose citation lands inside the real file passes
    /// grounding: the HOLD stands and the document is byte-identical.
    #[test]
    fn grounded_blocking_finding_passes_and_preserves_bytes() {
        let files = tree(&[("src/lib.rs", 100)]);
        let document = r#"{"verdict": "HOLD", "findings": [{"severity": "blocking", "file": "src/lib.rs", "location": "40-52", "issue": "real"}]}"#;
        let grounded = ground(document, ReviewVerdict::Hold, &files);
        assert_eq!(grounded.verdict, ReviewVerdict::Hold);
        assert_eq!(grounded.findings_json, document.as_bytes());
        assert_eq!(grounded.blocking_findings, 1);
        assert_eq!(grounded.ungrounded_findings, 0);
        assert!(!grounded.verdict_demoted);
    }

    /// The incident shape: a blocking finding citing a file that does not
    /// exist at the reviewed commit is demoted with the marker, and — as
    /// the only blocking finding — the HOLD resolves go-equivalent.
    #[test]
    fn nonexistent_file_citation_is_demoted() {
        let files = tree(&[("src/lib.rs", 100)]);
        let document = r#"{"verdict": "HOLD", "findings": [{"severity": "blocking", "file": "phantom/module.rs", "location": "19-48", "issue": "fabricated"}]}"#;
        let grounded = ground(document, ReviewVerdict::Hold, &files);
        assert_eq!(grounded.verdict, ReviewVerdict::Go);
        assert!(grounded.verdict_demoted);
        assert_eq!(grounded.blocking_findings, 1);
        assert_eq!(grounded.ungrounded_findings, 1);
        let value: Value = serde_json::from_slice(&grounded.findings_json).unwrap();
        // The reviewer's literal verdict is preserved in evidence.
        assert_eq!(value["verdict"], "HOLD");
        let finding = &value["findings"][0];
        // Every original field is preserved verbatim beside the marker.
        assert_eq!(finding["severity"], "blocking");
        assert_eq!(finding["file"], "phantom/module.rs");
        assert_eq!(finding["issue"], "fabricated");
        let marker = finding[UNGROUNDED_KEY].as_str().unwrap();
        assert!(marker.contains("does not exist"), "{marker}");
    }

    /// A citation whose line range runs past the file's actual length
    /// (the `.lockedfiles:19-48` pathology — real file, phantom lines) is
    /// demoted.
    #[test]
    fn out_of_range_line_citation_is_demoted() {
        let files = tree(&[(".lockedfiles", 20)]);
        let document = r#"{"verdict": "HOLD", "findings": [{"severity": "blocking", "file": ".lockedfiles", "location": "19-48", "issue": "phantom lines"}]}"#;
        let grounded = ground(document, ReviewVerdict::Hold, &files);
        assert_eq!(grounded.verdict, ReviewVerdict::Go);
        assert_eq!(grounded.ungrounded_findings, 1);
        let value: Value = serde_json::from_slice(&grounded.findings_json).unwrap();
        let marker = value["findings"][0][UNGROUNDED_KEY].as_str().unwrap();
        assert!(
            marker.contains("beyond .lockedfiles (20 lines)"),
            "{marker}"
        );
    }

    /// A finding without a parseable file citation passes through ungated
    /// (the current behavior): the HOLD stands, bytes untouched. The gate
    /// never invents a stricter contract than the reviewer was promised.
    #[test]
    fn citation_less_finding_passes_through_ungated() {
        let files = tree(&[]);
        for document in [
            r#"{"verdict": "HOLD", "findings": [{"id": 1}]}"#,
            r#"{"verdict": "HOLD", "findings": [{"severity": "blocking", "location": "candidate commit range 87c971b..HEAD", "finding": "two commits"}]}"#,
            r#"{"verdict": "HOLD", "findings": ["prose without any cited range"]}"#,
        ] {
            let grounded = ground(document, ReviewVerdict::Hold, &files);
            assert_eq!(grounded.verdict, ReviewVerdict::Hold, "{document}");
            assert_eq!(grounded.findings_json, document.as_bytes());
            assert_eq!(grounded.ungrounded_findings, 0);
        }
    }

    /// A HOLD whose blocking findings are ALL ungrounded resolves
    /// go-equivalent, while a single grounded blocking finding keeps the
    /// HOLD (with the phantom sibling still demoted and marked).
    #[test]
    fn all_ungrounded_hold_resolves_go_but_one_grounded_finding_holds() {
        let files = tree(&[("src/lib.rs", 50)]);
        let all_phantom = r#"{"verdict": "HOLD", "findings": [{"severity": "blocking", "file": "gone.rs", "line": 3}, "see also missing/file.rs:1-2"]}"#;
        let grounded = ground(all_phantom, ReviewVerdict::Hold, &files);
        assert_eq!(grounded.verdict, ReviewVerdict::Go);
        assert!(grounded.verdict_demoted);
        assert_eq!(grounded.blocking_findings, 2);
        assert_eq!(grounded.ungrounded_findings, 2);
        // The free-form string finding is preserved verbatim in the wrap.
        let value: Value = serde_json::from_slice(&grounded.findings_json).unwrap();
        assert_eq!(
            value["findings"][1]["finding"],
            "see also missing/file.rs:1-2"
        );
        assert!(value["findings"][1][UNGROUNDED_KEY].is_string());

        let mixed = r#"{"verdict": "HOLD", "findings": [{"severity": "blocking", "file": "gone.rs", "line": 3}, {"severity": "blocking", "file": "src/lib.rs", "line": 10}]}"#;
        let grounded = ground(mixed, ReviewVerdict::Hold, &files);
        assert_eq!(grounded.verdict, ReviewVerdict::Hold);
        assert!(!grounded.verdict_demoted);
        assert_eq!(grounded.ungrounded_findings, 1);
        let value: Value = serde_json::from_slice(&grounded.findings_json).unwrap();
        assert!(value["findings"][0][UNGROUNDED_KEY].is_string());
        assert!(value["findings"][1].get(UNGROUNDED_KEY).is_none());
    }

    /// Non-blocking findings never gate and are never demoted; GO verdicts
    /// pass through byte-identical without probing anything.
    #[test]
    fn non_blocking_findings_and_go_verdicts_are_untouched() {
        let files = tree(&[]);
        let hold = r#"{"verdict": "HOLD", "findings": [{"severity": "non-blocking", "file": "gone.rs", "line": 9}, {"severity": "blocking", "file": "also-gone.rs", "line": 1}]}"#;
        let grounded = ground(hold, ReviewVerdict::Hold, &files);
        // Only the blocking finding counts; its demotion empties the gate.
        assert_eq!(grounded.blocking_findings, 1);
        assert_eq!(grounded.verdict, ReviewVerdict::Go);
        let value: Value = serde_json::from_slice(&grounded.findings_json).unwrap();
        assert!(value["findings"][0].get(UNGROUNDED_KEY).is_none());

        let go = r#"{"verdict": "GO", "findings": [{"severity": "non-blocking", "file": "gone.rs", "line": 9}]}"#;
        let grounded = ground(go, ReviewVerdict::Go, &files);
        assert_eq!(grounded.verdict, ReviewVerdict::Go);
        assert_eq!(grounded.findings_json, go.as_bytes());
    }

    /// Fail-open posture: an unprobeable tree (tooling trouble) grounds
    /// the citation, and stage-plumbing paths are never treated as tree
    /// citations.
    #[test]
    fn unknown_probe_and_plumbing_paths_fail_open() {
        let document = r#"{"verdict": "HOLD", "findings": [{"severity": "blocking", "file": "src/lib.rs", "line": 9999}]}"#;
        let grounded =
            ground_review_findings(document.as_bytes(), ReviewVerdict::Hold, &mut |_| {
                FileProbe::Unknown
            });
        assert_eq!(grounded.verdict, ReviewVerdict::Hold);
        assert_eq!(grounded.findings_json, document.as_bytes());

        let files = tree(&[]);
        let plumbing = r#"{"verdict": "HOLD", "findings": [{"severity": "blocking", "file": ".mambo-stage-input/ticket", "location": "final fenced block"}]}"#;
        let grounded = ground(plumbing, ReviewVerdict::Hold, &files);
        assert_eq!(grounded.verdict, ReviewVerdict::Hold);
        assert_eq!(grounded.findings_json, plumbing.as_bytes());
    }

    /// The observed real-world citation shapes parse; prose and non-path
    /// locations contribute nothing.
    #[test]
    fn citation_extraction_matches_the_observed_formats() {
        let max = |finding: &str| {
            let value: Value = serde_json::from_str(finding).unwrap();
            finding_citations(&value)
        };
        // location carries the path and ranges.
        let citations = max(r#"{"location": "crates/gh/src/scan.rs:734-737,537-539"}"#);
        assert_eq!(citations.len(), 1);
        assert_eq!(citations[0].path, "crates/gh/src/scan.rs");
        assert_eq!(citations[0].max_line, Some(737));
        // file + "lines N-M" location.
        let citations = max(r#"{"file": "docs/report.md", "location": "lines 22-24"}"#);
        assert_eq!(citations[0].max_line, Some(24));
        // file + numeric line.
        let citations = max(r#"{"file": "src/lib.rs", "line": 877}"#);
        assert_eq!(citations[0].max_line, Some(877));
        // file + symbol location: existence-only citation.
        let citations =
            max(r#"{"file": "src/facade.rs", "location": "FacadeHandle::settle_registration"}"#);
        assert_eq!(citations[0].max_line, None);
        assert_eq!(citations[0].path, "src/facade.rs");
        // Multi-citation location.
        let citations = max(r#"{"location": "a/b.md:64; c/d.md:23,49"}"#);
        assert_eq!(citations.len(), 2);
        assert_eq!(citations[1].max_line, Some(49));
        // Non-path locations and commit citations contribute nothing.
        assert!(max(r#"{"location": "commits f8fc287 and 8dc0504"}"#).is_empty());
        assert!(
            max(r#"{"file": "commit db01881d6c0e8e9696c4165f78781fae00dc427a", "line": 1}"#)
                .is_empty()
        );
        // String finding with the incident token shape.
        let citations = max(r#""BLOCKING: .lockedfiles:19-48 phantom content""#);
        assert_eq!(citations.len(), 1);
        assert_eq!(citations[0].path, ".lockedfiles");
        assert_eq!(citations[0].max_line, Some(48));
    }

    #[test]
    fn line_counting_matches_editor_semantics() {
        assert_eq!(count_lines(b""), 0);
        assert_eq!(count_lines(b"one\n"), 1);
        assert_eq!(count_lines(b"one\ntwo"), 2);
        assert_eq!(count_lines(b"one\ntwo\n"), 2);
    }
}
