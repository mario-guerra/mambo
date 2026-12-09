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

use crate::planning_artifact;

/// Contract input name carrying the artifact (code and verify stages).
pub const INPUT_NAME: &str = "harness-spec";

/// The artifact kind's schema version, carried in its bytes.
pub const SCHEMA_VERSION: &str = "harness-spec.v1";

/// Directory beneath [`crate::adapters::INPUT_DIR`] the runner
/// materializes the shipped spec files under, mirroring their repository
/// paths. The SAME bytes are also written to their repository paths in
/// the workspace, where the test harness discovers them.
pub const SPEC_DIR: &str = "harness-spec";

/// One shipped specification file: its normalized repository-relative
/// path and its exact UTF-8 content. The shape — and its fail-closed
/// parser, canonical serialization, and content address — is shared with
/// every other file-shipping planning artifact
/// ([`crate::planning_artifact`]); what differs is the payload and what
/// the verify stage pins.
pub type SpecFile = planning_artifact::ShippedFile;

impl SpecFile {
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

/// Parse `harness-spec.v1` fail-closed ([`planning_artifact::parse`]): a
/// spec the runner cannot reproduce byte-for-byte is never partially
/// honored, and an artifact of any other kind is refused outright.
pub fn parse(bytes: &[u8]) -> Result<Vec<SpecFile>, String> {
    planning_artifact::parse(bytes, SCHEMA_VERSION)
}

/// The canonical `harness-spec.v1` bytes for `files` — one spec, one
/// content address ([`planning_artifact::to_artifact_bytes`]).
#[must_use]
pub fn to_artifact_bytes(files: &[SpecFile]) -> Vec<u8> {
    planning_artifact::to_artifact_bytes(files, SCHEMA_VERSION)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The kind id travels in the bytes: a canonical round trip parses,
    /// and anything that is not a `harness-spec.v1` is refused whole
    /// (the shape rules themselves are covered in
    /// [`crate::planning_artifact`]).
    #[test]
    fn harness_specs_round_trip_under_their_own_kind_id() {
        let files = vec![SpecFile {
            path: "crates/demo/tests/spec.rs".to_owned(),
            content: "#[test]\nfn works() {}\n".to_owned(),
        }];
        let bytes = to_artifact_bytes(&files);
        assert_eq!(parse(&bytes).expect("canonical bytes parse"), files);
        assert!(
            String::from_utf8_lossy(&bytes).contains(SCHEMA_VERSION),
            "the kind id is carried in the bytes"
        );
        assert!(
            parse(br#"{"schema_version": "skeleton.v1", "files": [{"path": "a.rs", "content": "x"}]}"#)
                .is_err(),
            "another kind's artifact is never honored as a harness spec"
        );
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
