//! Verify-stage mutation plane (MAMBO-3-51): cargo-mutants scoped to the
//! ticket's declared `Mutation policy:`.
//!
//! Pure policy only — command construction, pinned-version verification,
//! and evidence parsing. Execution (supervision, deadlines, evidence
//! reads) lives in `execution.rs`, exactly like the MAMBO-3-50 guards.
//! The plane is profile-dispatched and only the Rust implementation
//! (cargo-mutants, pinned via the verification-profile registry) ships;
//! it runs after the MAMBO-3-49 commands and MAMBO-3-50 guards pass, and
//! any surviving mutant inside a declared scope fails verify.

use contracts::ticket_lint::MutationScope;

use crate::adapters::{MutationConfig, TestCommand};
use crate::verify_guards::GuardFinding;

/// Guard rule id: a mutant inside a declared scope survived the suite.
pub const SURVIVOR_RULE: &str = "mutant-survived";

/// Guard rule id: a scoped mutation run exceeded its declared wall-time
/// bound (the remedy is a narrower declared scope — a planning decision).
pub const BUDGET_RULE: &str = "mutation-budget-exceeded";

/// Runner-owned output root (relative to the mutation cwd) under which
/// each scope run writes its own `mutants.out` evidence directory.
pub const OUTPUT_ROOT: &str = ".mambo-mutants";

/// The pinned-version probe: `cargo mutants --version` in the registered
/// mutation cwd.
#[must_use]
pub fn version_command(config: &MutationConfig) -> TestCommand {
    TestCommand {
        argv: vec![
            "cargo".to_owned(),
            "mutants".to_owned(),
            "--version".to_owned(),
        ],
        cwd: config.cwd.to_owned(),
    }
}

/// Whether the `cargo mutants --version` output names exactly the pinned
/// version (first line `cargo-mutants <version>`).
#[must_use]
pub fn version_matches(stdout: &str, pinned: &str) -> bool {
    let mut words = stdout.lines().next().unwrap_or_default().split_whitespace();
    words.next() == Some("cargo-mutants") && words.next() == Some(pinned)
}

/// The scope's `--file` filter relative to the mutation cwd, or `None`
/// when the scope lies outside it (fail closed at the call site — the
/// run cannot honor the declared scope).
#[must_use]
pub fn scope_file_filter(cwd: &str, scope_path: &str) -> Option<String> {
    if cwd == "." {
        Some(scope_path.to_owned())
    } else {
        scope_path
            .strip_prefix(&format!("{cwd}/"))
            .map(str::to_owned)
    }
}

/// One scoped cargo-mutants run: `--file` restricted to the scope path
/// (plus `--re` on the function name when the scope names one), with a
/// per-scope output directory so no run overwrites another's evidence.
/// Since cargo-mutants 26.0.0 mutants run in deterministic source order
/// by default.
#[must_use]
pub fn scope_command(
    config: &MutationConfig,
    scope: &MutationScope,
    file_filter: &str,
    index: usize,
) -> TestCommand {
    let mut argv = vec![
        "cargo".to_owned(),
        "mutants".to_owned(),
        "--file".to_owned(),
        file_filter.to_owned(),
    ];
    if let Some(function) = &scope.function {
        argv.push("--re".to_owned());
        // Identifiers are regex-literal; word boundaries pin the exact
        // function name inside the mutant names `--re` matches against.
        argv.push(format!("\\b{function}\\b"));
    }
    argv.push("--output".to_owned());
    argv.push(format!("{OUTPUT_ROOT}/{index}"));
    TestCommand {
        argv,
        cwd: config.cwd.to_owned(),
    }
}

/// cargo-mutants exit codes that mean the run itself completed: 0 (all
/// caught), 2 (missed mutants found), 3 (some mutants timed out). The
/// evidence files decide the verdict; anything else (usage error, failing
/// baseline, internal error) is a tooling failure.
#[must_use]
pub fn run_completed(exit_code: Option<i32>) -> bool {
    matches!(exit_code, Some(0 | 2 | 3))
}

/// One surviving mutant parsed from `mutants.out/missed.txt`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MissedMutant {
    /// Source path relative to the mutation cwd.
    pub path: Option<String>,
    /// 1-based line of the mutation site.
    pub line: Option<usize>,
    /// The full mutant description (file, line, and mutation).
    pub description: String,
}

/// Parse `mutants.out/missed.txt`: one mutant per non-empty line, shaped
/// `path:line:column: <mutation>`. A line that does not parse is still
/// reported as a survivor with its full text — never silently dropped.
#[must_use]
pub fn parse_missed(missed: &str) -> Vec<MissedMutant> {
    missed
        .lines()
        .map(str::trim_end)
        .filter(|line| !line.is_empty())
        .map(|line| {
            let mut parts = line.splitn(3, ':');
            let (path, line_number) = match (parts.next(), parts.next()) {
                (Some(path), Some(number)) => match number.trim().parse::<usize>() {
                    Ok(number) if !path.is_empty() => (Some(path.to_owned()), Some(number)),
                    _ => (None, None),
                },
                _ => (None, None),
            };
            MissedMutant {
                path,
                line: line_number,
                description: line.to_owned(),
            }
        })
        .collect()
}

/// The non-empty lines of a `mutants.out` list file (`timeout.txt`,
/// `unviable.txt`): reported in the verify report, never silently dropped.
#[must_use]
pub fn evidence_lines(text: &str) -> Vec<String> {
    text.lines()
        .map(str::trim_end)
        .filter(|line| !line.is_empty())
        .map(str::to_owned)
        .collect()
}

/// Findings for every surviving mutant in one scope: rule, repo-relative
/// path (the missed path joined back under the mutation cwd), line, and
/// the mutant description.
#[must_use]
pub fn survivor_findings(cwd: &str, missed: &[MissedMutant]) -> Vec<GuardFinding> {
    missed
        .iter()
        .map(|mutant| {
            let message = format!(
                "surviving mutant: {}; the suite stayed green with this production \
                 change — strengthen the test, do not narrow the declared scope",
                mutant.description
            );
            match &mutant.path {
                Some(path) => {
                    let repo_path = if cwd == "." {
                        path.clone()
                    } else {
                        format!("{cwd}/{path}")
                    };
                    GuardFinding::at(SURVIVOR_RULE, &repo_path, mutant.line, message)
                }
                None => GuardFinding::new(SURVIVOR_RULE, message),
            }
        })
        .collect()
}

/// The budget finding for a scope run that exceeded its wall-time bound.
#[must_use]
pub fn budget_finding(scope: &MutationScope, bound_secs: u64) -> GuardFinding {
    GuardFinding::at(
        BUDGET_RULE,
        &scope.path,
        None,
        format!(
            "scoped mutation run exceeded its {bound_secs}s wall-time bound; \
             declare a narrower `Mutation policy:` scope or a larger bound \
             with provenance — a partial run is never a pass"
        ),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config() -> MutationConfig {
        MutationConfig {
            cargo_mutants_version: "27.1.0".to_owned(),
            cwd: "crates".to_owned(),
            default_wall_time_secs: None,
        }
    }

    #[test]
    fn version_probe_matches_only_the_pinned_tool_and_version() {
        let command = version_command(&config());
        assert_eq!(command.argv, vec!["cargo", "mutants", "--version"]);
        assert_eq!(command.cwd, "crates");
        assert!(version_matches("cargo-mutants 27.1.0\n", "27.1.0"));
        assert!(!version_matches("cargo-mutants 26.2.0\n", "27.1.0"));
        assert!(!version_matches("cargo 1.88.0\n", "27.1.0"));
        assert!(!version_matches("", "27.1.0"));
    }

    #[test]
    fn scope_commands_restrict_file_function_and_output_per_scope() {
        let scope = MutationScope {
            path: "crates/demo/src/lib.rs".to_owned(),
            function: Some("controller".to_owned()),
        };
        let filter = scope_file_filter("crates", &scope.path).unwrap();
        assert_eq!(filter, "demo/src/lib.rs");
        let command = scope_command(&config(), &scope, &filter, 1);
        assert_eq!(
            command.argv,
            vec![
                "cargo",
                "mutants",
                "--file",
                "demo/src/lib.rs",
                "--re",
                "\\bcontroller\\b",
                "--output",
                ".mambo-mutants/1",
            ]
        );
        assert_eq!(command.cwd, "crates");

        // Path-only scope omits the name filter; root cwd keeps the path.
        let whole_file = MutationScope {
            path: "src/lib.rs".to_owned(),
            function: None,
        };
        let filter = scope_file_filter(".", &whole_file.path).unwrap();
        let command = scope_command(
            &MutationConfig {
                cwd: ".".to_owned(),
                ..config()
            },
            &whole_file,
            &filter,
            0,
        );
        assert!(!command.argv.contains(&"--re".to_owned()));
        assert_eq!(command.argv[3], "src/lib.rs");

        // A scope outside the mutation cwd cannot be honored.
        assert_eq!(scope_file_filter("crates", "site/app.rs"), None);
    }

    #[test]
    fn completed_exit_codes_are_caught_missed_and_timeout_only() {
        assert!(run_completed(Some(0)));
        assert!(run_completed(Some(2)));
        assert!(run_completed(Some(3)));
        assert!(!run_completed(Some(1)));
        assert!(!run_completed(Some(4)));
        assert!(!run_completed(Some(70)));
        assert!(!run_completed(None));
    }

    #[test]
    fn missed_mutants_parse_file_line_and_mutation_without_dropping_odd_lines() {
        let missed = "demo/src/lib.rs:5:9: replace controller -> u32 with 0\n\
                      \n\
                      unparseable survivor record\n";
        let mutants = parse_missed(missed);
        assert_eq!(mutants.len(), 2);
        assert_eq!(mutants[0].path.as_deref(), Some("demo/src/lib.rs"));
        assert_eq!(mutants[0].line, Some(5));
        assert!(mutants[0].description.contains("replace controller"));
        assert_eq!(mutants[1].path, None, "odd lines are kept, not dropped");
        assert_eq!(mutants[1].description, "unparseable survivor record");

        let findings = survivor_findings("crates", &mutants);
        assert_eq!(findings[0].rule, SURVIVOR_RULE);
        assert_eq!(findings[0].path.as_deref(), Some("crates/demo/src/lib.rs"));
        assert_eq!(findings[0].line, Some(5));
        assert!(
            findings[0]
                .message
                .contains("replace controller -> u32 with 0")
        );
        assert_eq!(findings[1].path, None);
    }

    #[test]
    fn budget_findings_name_the_scope_and_the_bound() {
        let scope = MutationScope {
            path: "crates/demo/src/lib.rs".to_owned(),
            function: None,
        };
        let finding = budget_finding(&scope, 60);
        assert_eq!(finding.rule, BUDGET_RULE);
        assert_eq!(finding.path.as_deref(), Some("crates/demo/src/lib.rs"));
        assert!(finding.message.contains("60s"));
        assert!(finding.message.contains("never a pass"));
    }
}
