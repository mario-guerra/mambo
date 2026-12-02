//! Deterministic, tree-to-tree publication admission guards.
//!
//! The implementation lives in `stage_runner::declarations` (SALSA-3-40) so
//! the test-stage pre-check and the code/fix stage-input contract render
//! from the SAME rules this publish-admission path enforces: an undeclared
//! guarded change fails cheaply at the test stage, and publication keeps
//! evaluating independently as the fail-closed backstop. This module
//! re-exports it verbatim; every existing `gh::admission::…` path and all
//! refusal semantics are unchanged.

pub use stage_runner::declarations::*;

#[cfg(test)]
mod tests {
    use stage_runner::archive::{FileMode, TreeFile, ValidatedTree};

    fn file(path: &str, content: &str) -> TreeFile {
        TreeFile {
            path: path.to_owned(),
            mode: FileMode::Regular,
            content: content.as_bytes().to_vec(),
        }
    }

    /// The publish guard and the shared declarations module must stay one
    /// implementation: identical verdicts (and refusal text) over guarded
    /// deletions, test-path edits, declared changes, and clean trees.
    #[test]
    fn publish_admission_matches_shared_declarations_guard_verbatim() {
        let declared = "base = \"base\"\n\n[[declarations]]\npath = \"crates/a/tests/x.rs\"\n\
             categories = [\"test-path\"]\njustification = \"covered elsewhere\"\n";
        let cases: Vec<(Vec<TreeFile>, Vec<TreeFile>)> = vec![
            (vec![file("a.txt", "a")], vec![]),
            (
                vec![file("crates/a/tests/x.rs", "x")],
                vec![file("crates/a/tests/x.rs", "y")],
            ),
            (
                vec![file("crates/a/tests/x.rs", "x")],
                vec![
                    file("crates/a/tests/x.rs", "y"),
                    file(crate::admission::DECLARATIONS_PATH, declared),
                ],
            ),
            (vec![file("doc.md", "d")], vec![file("doc.md", "e")]),
        ];
        for (base, result) in cases {
            let tree = ValidatedTree {
                files: result.clone(),
            };
            assert_eq!(
                crate::admission::evaluate("base", &base, &tree),
                stage_runner::declarations::evaluate("base", &base, &tree),
                "guard verdicts diverged for base {base:?}"
            );
        }
    }
}
