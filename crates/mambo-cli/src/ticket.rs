//! `mambo ticket lint` — validate ticket files against the normative
//! template (`docs/operations/ticket-template.md`, SALSA-3-10).
//!
//! The command is a thin IO shell over
//! [`contracts::ticket_lint::lint_ticket`]: it reads each supplied path
//! in argument order, reports read and encoding failures without
//! stopping, renders every violation to stderr, and exits zero with no
//! output only when every file is clean.

use std::{fs, process::ExitCode};

use contracts::ticket_lint::{Violation, lint_ticket};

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

pub(crate) fn lint_command(paths: &[String]) -> ExitCode {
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
    }
    if clean {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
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
