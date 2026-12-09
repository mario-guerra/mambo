//! The `harness-spec.v1` planning artifact kind (MAMBO-3-55): the
//! executable specification an architect ships BEFORE the builder runs.
//!
//! The harness-first posture (ADR-0013's verification surface, extended to
//! planning): the planning plane — or the operator, for lane work — emits
//! the failing tests as a first-class, content-addressed artifact at plan
//! approval. The code stage receives it as a named stage input, the runner
//! materializes it verbatim into the take's workspace before the builder's
//! first turn, and the verify stage hash-pins it. The builder's job
//! collapses to "make the shipped spec pass without modifying it".
//!
//! Everything here is pure, deterministic computation over bytes: parsing
//! is fail-closed (a malformed artifact is a stage failure, never a
//! partially honored spec), the serialization is canonical (one spec, one
//! digest — entries are strictly ordered by path), and no model runs on
//! this path (ADR-0003). The execution glue lives in [`crate::execution`];
//! the tamper guards live in [`crate::verify_guards`].

use std::collections::BTreeSet;

/// Contract input name carrying the artifact (code and verify stages).
pub const INPUT_NAME: &str = "harness-spec";

/// The artifact kind's schema version, carried in its bytes.
pub const SCHEMA_VERSION: &str = "harness-spec.v1";

/// Directory beneath [`crate::adapters::INPUT_DIR`] the runner
/// materializes the shipped spec files under, mirroring their repository
/// paths. The SAME bytes are also written to their repository paths in
/// the workspace, where the test harness discovers them.
pub const SPEC_DIR: &str = "harness-spec";

/// Runner-owned workspace directories a spec file may never target.
const RESERVED_PREFIXES: [&str; 3] = [".git", ".mambo-stage-input", ".mambo-stage-output"];

/// One shipped specification file: its normalized repository-relative
/// path and its exact UTF-8 content.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct SpecFile {
    pub path: String,
    pub content: String,
}

impl SpecFile {
    /// The content address of the shipped bytes — the value the verify
    /// stage pins the candidate's file against.
    #[must_use]
    pub fn digest(&self) -> String {
        crate::sha256_artifact_ref(self.content.as_bytes())
    }

    /// The test functions this spec file declares, by name, in source
    /// order-independent sorted form.
    ///
    /// Deliberately a lexical scan, not a parse: a line whose trimmed
    /// text is an attribute whose final path segment is `test` (`#[test]`,
    /// `#[tokio::test]`, `#[tokio::test(flavor = "multi_thread")]`) arms
    /// the next `fn`/`async fn` item, whose identifier is the test name.
    /// The names are matched against the harness's OWN listing output by
    /// the verify stage, so an unrecognized dialect under-reports (no
    /// activation claim) instead of inventing one.
    #[must_use]
    pub fn test_names(&self) -> BTreeSet<String> {
        let mut names = BTreeSet::new();
        let mut armed = false;
        for line in self.content.lines() {
            let text = line.trim();
            if is_test_attribute(text) {
                armed = true;
                continue;
            }
            if let Some(name) = function_name(text) {
                if armed {
                    names.insert(name);
                }
                armed = false;
            }
        }
        names
    }
}

/// `text` is an attribute line whose final path segment is `test`.
fn is_test_attribute(text: &str) -> bool {
    let Some(body) = text
        .strip_prefix("#[")
        .and_then(|rest| rest.strip_suffix(']'))
    else {
        return false;
    };
    let path = body.split_once('(').map_or(body, |(head, _)| head).trim();
    path.rsplit("::").next() == Some("test")
}

/// The declared identifier of a `fn` item line, if the line opens one.
fn function_name(text: &str) -> Option<String> {
    let rest = text
        .strip_prefix("pub ")
        .map_or(text, str::trim_start)
        .trim_start();
    let rest = rest.strip_prefix("async ").map_or(rest, str::trim_start);
    let rest = rest.strip_prefix("fn ")?;
    let name: String = rest
        .chars()
        .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
        .collect();
    (!name.is_empty()).then_some(name)
}

/// `path` is a normalized repository-relative path that no runner-owned
/// directory claims.
fn is_spec_path(path: &str) -> bool {
    let normalized = !path.is_empty()
        && !path.contains('\\')
        && !path.contains(char::is_whitespace)
        && path
            .split('/')
            .all(|segment| !segment.is_empty() && segment != "." && segment != "..");
    normalized
        && !RESERVED_PREFIXES
            .iter()
            .any(|reserved| path == *reserved || path.starts_with(&format!("{reserved}/")))
}

/// Parse `harness-spec.v1` fail-closed: a JSON object with exactly
/// `schema_version` (the frozen kind id) and `files` (a non-empty array of
/// objects carrying exactly `path` — a normalized repository-relative path
/// outside the runner-owned directories — and `content`, non-empty UTF-8),
/// with the entries in strictly ascending path order so one spec has
/// exactly one content address. Anything else refuses the whole artifact:
/// a spec the runner cannot reproduce byte-for-byte is never partially
/// honored.
pub fn parse(bytes: &[u8]) -> Result<Vec<SpecFile>, String> {
    let value: serde_json::Value = serde_json::from_slice(bytes)
        .map_err(|error| format!("{SCHEMA_VERSION} is not valid JSON: {error}"))?;
    let object = value
        .as_object()
        .ok_or_else(|| format!("{SCHEMA_VERSION} must be a JSON object"))?;
    for key in object.keys() {
        if key != "schema_version" && key != "files" {
            return Err(format!("{SCHEMA_VERSION} has unsupported key {key:?}"));
        }
    }
    match object
        .get("schema_version")
        .and_then(serde_json::Value::as_str)
    {
        Some(SCHEMA_VERSION) => {}
        Some(other) => {
            return Err(format!(
                "{SCHEMA_VERSION} declares schema_version {other:?}"
            ));
        }
        None => return Err(format!("{SCHEMA_VERSION} requires schema_version")),
    }
    let entries = object
        .get("files")
        .and_then(serde_json::Value::as_array)
        .ok_or_else(|| format!("{SCHEMA_VERSION} requires a files array"))?;
    if entries.is_empty() {
        return Err(format!("{SCHEMA_VERSION} ships no files"));
    }
    let mut files: Vec<SpecFile> = Vec::with_capacity(entries.len());
    for entry in entries {
        let fields = entry
            .as_object()
            .ok_or_else(|| format!("{SCHEMA_VERSION} file entry must be a JSON object"))?;
        for key in fields.keys() {
            if key != "path" && key != "content" {
                return Err(format!(
                    "{SCHEMA_VERSION} file entry has unsupported key {key:?}"
                ));
            }
        }
        let path = fields
            .get("path")
            .and_then(serde_json::Value::as_str)
            .ok_or_else(|| format!("{SCHEMA_VERSION} file entry requires a path string"))?;
        if !is_spec_path(path) {
            return Err(format!(
                "{SCHEMA_VERSION} file path {path:?} is not a normalized \
                 repository-relative path outside the runner-owned directories"
            ));
        }
        let content = fields
            .get("content")
            .and_then(serde_json::Value::as_str)
            .ok_or_else(|| {
                format!("{SCHEMA_VERSION} file entry {path:?} requires a content string")
            })?;
        if content.is_empty() {
            return Err(format!("{SCHEMA_VERSION} file {path:?} is empty"));
        }
        if let Some(previous) = files.last()
            && previous.path.as_str() >= path
        {
            return Err(format!(
                "{SCHEMA_VERSION} files are not in strictly ascending path order \
                 ({:?} then {path:?})",
                previous.path
            ));
        }
        files.push(SpecFile {
            path: path.to_owned(),
            content: content.to_owned(),
        });
    }
    Ok(files)
}

/// The canonical artifact bytes for `files`: entries sorted by path, so
/// the CAS digest is a function of the spec alone. The emitter's half of
/// [`parse`] — round-tripping is exact.
#[must_use]
pub fn to_artifact_bytes(files: &[SpecFile]) -> Vec<u8> {
    let mut sorted: Vec<&SpecFile> = files.iter().collect();
    sorted.sort_by(|a, b| a.path.cmp(&b.path));
    let entries: Vec<serde_json::Value> = sorted
        .iter()
        .map(|file| serde_json::json!({"path": file.path, "content": file.content}))
        .collect();
    serde_json::to_vec(&serde_json::json!({
        "schema_version": SCHEMA_VERSION,
        "files": entries,
    }))
    .expect("spec files serialize")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn artifact(files: &[(&str, &str)]) -> Vec<u8> {
        to_artifact_bytes(
            &files
                .iter()
                .map(|(path, content)| SpecFile {
                    path: (*path).to_owned(),
                    content: (*content).to_owned(),
                })
                .collect::<Vec<_>>(),
        )
    }

    #[test]
    fn canonical_bytes_round_trip_through_the_parser() {
        let bytes = artifact(&[
            ("crates/demo/tests/spec_b.rs", "#[test]\nfn b() {}\n"),
            ("crates/demo/tests/spec_a.rs", "#[test]\nfn a() {}\n"),
        ]);
        let files = parse(&bytes).expect("canonical bytes parse");
        assert_eq!(
            files.iter().map(|f| f.path.as_str()).collect::<Vec<_>>(),
            vec!["crates/demo/tests/spec_a.rs", "crates/demo/tests/spec_b.rs"],
            "entries are canonically ordered by path"
        );
        assert_eq!(to_artifact_bytes(&files), bytes, "serialization is stable");
    }

    #[test]
    fn digests_address_the_shipped_content_exactly() {
        let file = SpecFile {
            path: "crates/demo/tests/spec.rs".to_owned(),
            content: "#[test]\nfn works() {}\n".to_owned(),
        };
        assert_eq!(
            file.digest(),
            crate::sha256_artifact_ref(b"#[test]\nfn works() {}\n")
        );
    }

    #[test]
    fn malformed_artifacts_refuse_whole() {
        let cases: Vec<(&str, Vec<u8>)> = vec![
            ("not json", b"{".to_vec()),
            ("not an object", b"[]".to_vec()),
            (
                "unsupported key",
                br#"{"schema_version": "harness-spec.v1", "files": [], "extra": 1}"#.to_vec(),
            ),
            (
                "wrong version",
                br#"{"schema_version": "harness-spec.v2", "files": []}"#.to_vec(),
            ),
            (
                "no files",
                br#"{"schema_version": "harness-spec.v1", "files": []}"#.to_vec(),
            ),
            (
                "traversing path",
                br#"{"schema_version": "harness-spec.v1", "files": [{"path": "../escape.rs", "content": "x"}]}"#.to_vec(),
            ),
            (
                "runner-owned path",
                br#"{"schema_version": "harness-spec.v1", "files": [{"path": ".mambo-stage-output/review.md", "content": "x"}]}"#.to_vec(),
            ),
            (
                "absolute path",
                br#"{"schema_version": "harness-spec.v1", "files": [{"path": "/etc/passwd", "content": "x"}]}"#.to_vec(),
            ),
            (
                "empty content",
                br#"{"schema_version": "harness-spec.v1", "files": [{"path": "a.rs", "content": ""}]}"#.to_vec(),
            ),
            (
                "entry extra key",
                br#"{"schema_version": "harness-spec.v1", "files": [{"path": "a.rs", "content": "x", "mode": "755"}]}"#.to_vec(),
            ),
            (
                "unordered entries",
                br#"{"schema_version": "harness-spec.v1", "files": [{"path": "b.rs", "content": "x"}, {"path": "a.rs", "content": "y"}]}"#.to_vec(),
            ),
            (
                "duplicate entries",
                br#"{"schema_version": "harness-spec.v1", "files": [{"path": "a.rs", "content": "x"}, {"path": "a.rs", "content": "y"}]}"#.to_vec(),
            ),
        ];
        for (label, bytes) in cases {
            assert!(parse(&bytes).is_err(), "{label} must refuse");
        }
    }

    #[test]
    fn test_names_cover_the_harness_dialects_and_ignore_plain_functions() {
        let file = SpecFile {
            path: "crates/demo/tests/spec.rs".to_owned(),
            content: "\
fn helper() -> usize { 1 }\n\
\n\
#[test]\n\
fn rejects_empty_input() {}\n\
\n\
#[tokio::test(flavor = \"multi_thread\")]\n\
async fn awaits_the_seam() {}\n\
\n\
#[tokio::test]\n\
pub async fn public_case() {}\n\
\n\
#[allow(dead_code)]\n\
fn not_a_test() {}\n"
                .to_owned(),
        };
        assert_eq!(
            file.test_names().into_iter().collect::<Vec<_>>(),
            vec!["awaits_the_seam", "public_case", "rejects_empty_input"]
        );
    }
}
