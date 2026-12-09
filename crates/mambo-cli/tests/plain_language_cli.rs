//! MAMBO-3-59 AC3 — `mambo approve dag --help` and `mambo program show
//! --help` use the plain-language labels the ticket requires ("ticket plan
//! (DAG)", "plan review (Gate D)"), not the bare internal acronyms alone.
//! Offline: `--help` never touches a database, so these run unconditionally
//! under `cargo test --workspace` (no `#[ignore]`, no scratch database).

use std::process::{Command, Output};

fn mambo(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_mambo"))
        .args(args)
        .output()
        .expect("spawn mambo")
}

#[test]
fn approve_dag_help_uses_the_plain_language_labels() {
    let output = mambo(&["approve", "dag", "--help"]);
    assert_eq!(output.status.code(), Some(0), "--help exits 0");
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        stdout.contains("Plan review (Gate D)"),
        "must label Gate D as \"Plan review (Gate D)\": {stdout}"
    );
    assert!(
        stdout.contains("ticket plan (DAG)"),
        "must label the DAG as \"ticket plan (DAG)\": {stdout}"
    );
}

#[test]
fn approve_prd_help_uses_the_plain_language_labels() {
    let output = mambo(&["approve", "prd", "--help"]);
    assert_eq!(output.status.code(), Some(0));
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        stdout.contains("Requirements review (Gate P)"),
        "must label Gate P as \"Requirements review (Gate P)\": {stdout}"
    );
    assert!(
        stdout.contains("requirements document (PRD)"),
        "must label the PRD as \"requirements document (PRD)\": {stdout}"
    );
}

#[test]
fn program_show_help_uses_the_plain_language_labels() {
    let output = mambo(&["program", "show", "--help"]);
    assert_eq!(output.status.code(), Some(0));
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        stdout.contains("ticket plan (DAG)"),
        "must label the DAG as \"ticket plan (DAG)\": {stdout}"
    );
    assert!(
        stdout.contains("plan review (Gate D)"),
        "must label Gate D as \"plan review (Gate D)\": {stdout}"
    );
}
