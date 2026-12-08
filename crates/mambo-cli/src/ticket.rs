//! `mambo ticket lint` — validate ticket files against the normative
//! template (`docs/operations/ticket-template.md`, SALSA-3-10).
//!
//! The command is a thin IO shell over
//! [`contracts::ticket_lint::lint_ticket`]: it reads each supplied path
//! in argument order, reports read and encoding failures without
//! stopping, renders every violation to stderr, and exits zero with no
//! output only when every file is clean.

use std::{
    fs,
    process::{Command, ExitCode},
};

use contracts::ticket_lint::{Violation, check_cited_seams, lint_ticket};

/// Canonical one-line diagnostic shared by `mambo ticket lint` and the
/// `mambo plan` lint-refusal renderer (SALSA-3-11): field-based so both
/// the lint library's static `Violation`s and intake's owned response
/// diagnostics format identically, byte for byte.
pub(crate) fn render_violation(
    path: &str,
    line: usize,
    column: usize,
    rule: &str,
    message: &str,
    remedy: &str,
) -> String {
    format!("{path}:{line}:{column}: {rule}: {message} (fix: {remedy})")
}

fn render(path: &str, violation: &Violation) -> String {
    render_violation(
        path,
        violation.line,
        violation.column,
        violation.rule,
        &violation.message,
        violation.remedy,
    )
}

pub(crate) fn lint_command(paths: &[String], base: &str) -> ExitCode {
    let mut clean = true;
    for path in paths {
        let bytes = match fs::read(path) {
            Ok(bytes) => bytes,
            Err(error) => {
                eprintln!("{path}: cannot read ticket: {error}");
                clean = false;
                continue;
            }
        };
        let text = match String::from_utf8(bytes) {
            Ok(text) => text,
            Err(_) => {
                eprintln!("{path}: ticket is not valid UTF-8");
                clean = false;
                continue;
            }
        };
        for violation in lint_ticket(&text) {
            eprintln!("{}", render(path, &violation));
            clean = false;
        }
        // Seam-citation lint (MAMBO-3-57): opt-in via a `Cited seams:`
        // section; every cited path resolves at the base COMMIT via
        // `git show` — never the working tree. Tickets without the
        // section call the resolver zero times and pass unchanged.
        for violation in check_cited_seams(&text, |seam_path| read_at_base(base, seam_path)) {
            eprintln!("{}", render(path, &violation));
            clean = false;
        }
    }
    if clean {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

/// Read one repo-relative path at the base commit through
/// `git show <base>:<path>` in the current repository: `Ok(Some)` with
/// the blob content, `Ok(None)` when the path does not exist at the
/// base, `Err` when the base itself cannot be resolved or git cannot
/// run. Never reads the working tree.
fn read_at_base(base: &str, path: &str) -> Result<Option<String>, String> {
    let shown = Command::new("git")
        .args(["show", &format!("{base}:{path}")])
        .output()
        .map_err(|error| format!("cannot run git: {error}"))?;
    if shown.status.success() {
        return String::from_utf8(shown.stdout)
            .map(Some)
            .map_err(|_| format!("`{path}` at `{base}` is not valid UTF-8"));
    }
    // Distinguish a missing path from an unresolvable base commit.
    let verified = Command::new("git")
        .args([
            "rev-parse",
            "--verify",
            "--quiet",
            &format!("{base}^{{commit}}"),
        ])
        .output()
        .map_err(|error| format!("cannot run git: {error}"))?;
    if verified.status.success() {
        Ok(None)
    } else {
        Err(format!("cannot resolve base commit `{base}`"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn render_includes_path_location_rule_and_remedy() {
        let violation = Violation {
            rule: "TKT009",
            line: 40,
            column: 1,
            message: "the Out of scope section is empty".to_owned(),
            remedy: "state explicitly what is out of scope",
        };
        assert_eq!(
            render("docs/tickets/phase-3/x.md", &violation),
            "docs/tickets/phase-3/x.md:40:1: TKT009: the Out of scope section is \
             empty (fix: state explicitly what is out of scope)"
        );
    }

    /// The SALSA-3-11 consumer proof: the lint library validates ticket
    /// content through a direct in-process call — no process spawn, no
    /// filesystem, exactly how intake will invoke it.
    #[test]
    fn direct_library_call_needs_no_process() {
        let violations = lint_ticket("not a ticket");
        assert!(!violations.is_empty());
        assert!(violations.iter().all(|v| !v.remedy.is_empty()));
    }
}
