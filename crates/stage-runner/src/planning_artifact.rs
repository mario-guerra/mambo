//! The shared shape of the FILE-SHIPPING planning artifacts: a sealed set
//! of repository files the planning plane authors BEFORE the builder runs
//! and the runner materializes verbatim into the take's workspace.
//!
//! Two kinds ride this shape today, differing only in payload and in what
//! the verify stage pins:
//!
//! - `harness-spec.v1` ([`crate::harness_spec`], MAMBO-3-55) ships the
//!   failing tests — the behavior contract — into the test tree.
//! - `skeleton.v1` ([`crate::skeleton`], MAMBO-3-58) ships a compiling
//!   skeleton — the shape contract — into the deliverable paths.
//!
//! Everything here is pure, deterministic computation over bytes: parsing
//! is fail-closed (a malformed artifact is a stage failure, never a
//! partially honored contract), the serialization is canonical (one file
//! set, one digest — entries are strictly ordered by path), and no model
//! runs on this path (ADR-0003). The kind id is carried in the bytes and
//! checked on the way in, so one kind's artifact can never be honored as
//! another's.

use crate::sha256_artifact_ref;

/// Runner-owned workspace directories a shipped file may never target.
const RESERVED_PREFIXES: [&str; 3] = [".git", ".mambo-stage-input", ".mambo-stage-output"];

/// One shipped planning file: its normalized repository-relative path and
/// its exact UTF-8 content.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct ShippedFile {
    pub path: String,
    pub content: String,
}

impl ShippedFile {
    /// The content address of the shipped bytes — the value the verify
    /// stage pins the candidate's file against.
    #[must_use]
    pub fn digest(&self) -> String {
        sha256_artifact_ref(self.content.as_bytes())
    }
}

/// `path` is a normalized repository-relative path that no runner-owned
/// directory claims.
fn is_shipped_path(path: &str) -> bool {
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

/// Parse a file-shipping planning artifact of kind `schema_version`
/// fail-closed: a JSON object with exactly `schema_version` (the frozen
/// kind id) and `files` (a non-empty array of objects carrying exactly
/// `path` — a normalized repository-relative path outside the
/// runner-owned directories — and `content`, non-empty UTF-8), with the
/// entries in strictly ascending path order so one file set has exactly
/// one content address. Anything else refuses the whole artifact: a
/// contract the runner cannot reproduce byte-for-byte is never partially
/// honored.
pub fn parse(bytes: &[u8], schema_version: &str) -> Result<Vec<ShippedFile>, String> {
    let value: serde_json::Value = serde_json::from_slice(bytes)
        .map_err(|error| format!("{schema_version} is not valid JSON: {error}"))?;
    let object = value
        .as_object()
        .ok_or_else(|| format!("{schema_version} must be a JSON object"))?;
    for key in object.keys() {
        if key != "schema_version" && key != "files" {
            return Err(format!("{schema_version} has unsupported key {key:?}"));
        }
    }
    match object
        .get("schema_version")
        .and_then(serde_json::Value::as_str)
    {
        Some(found) if found == schema_version => {}
        Some(other) => {
            return Err(format!(
                "{schema_version} declares schema_version {other:?}"
            ));
        }
        None => return Err(format!("{schema_version} requires schema_version")),
    }
    let entries = object
        .get("files")
        .and_then(serde_json::Value::as_array)
        .ok_or_else(|| format!("{schema_version} requires a files array"))?;
    if entries.is_empty() {
        return Err(format!("{schema_version} ships no files"));
    }
    let mut files: Vec<ShippedFile> = Vec::with_capacity(entries.len());
    for entry in entries {
        let fields = entry
            .as_object()
            .ok_or_else(|| format!("{schema_version} file entry must be a JSON object"))?;
        for key in fields.keys() {
            if key != "path" && key != "content" {
                return Err(format!(
                    "{schema_version} file entry has unsupported key {key:?}"
                ));
            }
        }
        let path = fields
            .get("path")
            .and_then(serde_json::Value::as_str)
            .ok_or_else(|| format!("{schema_version} file entry requires a path string"))?;
        if !is_shipped_path(path) {
            return Err(format!(
                "{schema_version} file path {path:?} is not a normalized \
                 repository-relative path outside the runner-owned directories"
            ));
        }
        let content = fields
            .get("content")
            .and_then(serde_json::Value::as_str)
            .ok_or_else(|| {
                format!("{schema_version} file entry {path:?} requires a content string")
            })?;
        if content.is_empty() {
            return Err(format!("{schema_version} file {path:?} is empty"));
        }
        if let Some(previous) = files.last()
            && previous.path.as_str() >= path
        {
            return Err(format!(
                "{schema_version} files are not in strictly ascending path order \
                 ({:?} then {path:?})",
                previous.path
            ));
        }
        files.push(ShippedFile {
            path: path.to_owned(),
            content: content.to_owned(),
        });
    }
    Ok(files)
}

/// The canonical artifact bytes for `files` under kind `schema_version`:
/// entries sorted by path, so the CAS digest is a function of the file
/// set alone. The emitter's half of [`parse`] — round-tripping is exact.
#[must_use]
pub fn to_artifact_bytes(files: &[ShippedFile], schema_version: &str) -> Vec<u8> {
    let mut sorted: Vec<&ShippedFile> = files.iter().collect();
    sorted.sort_by(|a, b| a.path.cmp(&b.path));
    let entries: Vec<serde_json::Value> = sorted
        .iter()
        .map(|file| serde_json::json!({"path": file.path, "content": file.content}))
        .collect();
    serde_json::to_vec(&serde_json::json!({
        "schema_version": schema_version,
        "files": entries,
    }))
    .expect("shipped files serialize")
}

#[cfg(test)]
mod tests {
    use super::*;

    const KIND: &str = "harness-spec.v1";

    fn artifact(files: &[(&str, &str)], kind: &str) -> Vec<u8> {
        to_artifact_bytes(
            &files
                .iter()
                .map(|(path, content)| ShippedFile {
                    path: (*path).to_owned(),
                    content: (*content).to_owned(),
                })
                .collect::<Vec<_>>(),
            kind,
        )
    }

    #[test]
    fn canonical_bytes_round_trip_through_the_parser() {
        let bytes = artifact(
            &[
                ("crates/demo/tests/spec_b.rs", "#[test]\nfn b() {}\n"),
                ("crates/demo/tests/spec_a.rs", "#[test]\nfn a() {}\n"),
            ],
            KIND,
        );
        let files = parse(&bytes, KIND).expect("canonical bytes parse");
        assert_eq!(
            files.iter().map(|f| f.path.as_str()).collect::<Vec<_>>(),
            vec!["crates/demo/tests/spec_a.rs", "crates/demo/tests/spec_b.rs"],
            "entries are canonically ordered by path"
        );
        assert_eq!(
            to_artifact_bytes(&files, KIND),
            bytes,
            "serialization is stable"
        );
    }

    #[test]
    fn digests_address_the_shipped_content_exactly() {
        let file = ShippedFile {
            path: "crates/demo/tests/spec.rs".to_owned(),
            content: "#[test]\nfn works() {}\n".to_owned(),
        };
        assert_eq!(
            file.digest(),
            crate::sha256_artifact_ref(b"#[test]\nfn works() {}\n")
        );
    }

    /// MAMBO-3-58: the kind id is carried in the bytes and checked on the
    /// way in, so a skeleton is never honored as a harness spec (or the
    /// reverse) however well-formed its shape.
    #[test]
    fn one_kinds_artifact_is_never_honored_as_another_kinds() {
        let bytes = artifact(
            &[("crates/demo/src/widget.rs", "pub fn widget() {}\n")],
            KIND,
        );
        let error = parse(&bytes, "skeleton.v1").expect_err("the kind mismatch refuses");
        assert!(error.contains("harness-spec.v1"), "{error}");
        assert!(parse(&bytes, KIND).is_ok());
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
            assert!(parse(&bytes, KIND).is_err(), "{label} must refuse");
        }
    }
}
