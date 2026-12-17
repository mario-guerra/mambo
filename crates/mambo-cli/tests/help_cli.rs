use std::process::{Command, Output};

fn mambo(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_mambo"))
        .args(args)
        .output()
        .expect("spawn mambo")
}

fn stdout(output: &Output) -> String {
    String::from_utf8(output.stdout.clone())
        .expect("help is UTF-8")
        .replace("\r\n", "\n")
}

fn assert_help_ok(output: &Output) -> String {
    assert_eq!(output.status.code(), Some(0));
    assert!(
        output.stderr.is_empty(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let text = stdout(output);
    assert!(!text.is_empty());
    text
}

#[test]
fn root_short_and_long_help_route_operators() {
    let short = assert_help_ok(&mambo(&["-h"]));
    assert!(short.contains("MAMBO control-plane command line"));
    assert!(short.contains("submit"));
    assert!(short.contains("doctor"));
    assert!(short.contains("Run 'mambo <command> --help'"));
    assert!(!short.contains("BudgetTurnCap"));

    let long = assert_help_ok(&mambo(&["--help"]));
    assert!(long.contains("Common flow:"));
    assert!(long.contains("mambo escalation list"));
    assert!(long.contains("before a governed or destructive action"));
}

#[test]
fn escalation_parent_help_progresses_to_the_leaf() {
    let short = assert_help_ok(&mambo(&["escalation", "-h"]));
    assert!(short.contains("list"));
    assert!(short.contains("resolve"));
    assert!(short.contains("Run the listed command with '--help'"));
    assert!(!short.contains("1.5x"));

    let long = assert_help_ok(&mambo(&["escalation", "--help"]));
    assert!(long.contains("Workflow:"));
    assert!(long.contains("mambo runs show <request-id>"));
    assert!(long.contains("identity-governed and appended to the evidence chain"));
}

#[test]
fn escalation_resolve_short_help_is_complete_and_concise() {
    let help = assert_help_ok(&mambo(&["escalation", "resolve", "-h"]));
    for required in [
        "<REQUEST_ID>",
        "--decision <DECISION>",
        "--approver <APPROVER>",
        "--disposition-file <DISPOSITION_FILE>",
        "--summary <SUMMARY>",
        "possible values: accept, reject",
        "eligible review hold at fix with 1-3 more loops",
    ] {
        assert!(help.contains(required), "missing {required:?}:\n{help}");
    }
    assert!(!help.contains("fixed 1.5x factor"));
    assert!(!help.contains("BudgetTurnCap"));
}

fn assert_resolve_long_help(help: &str) {
    for required in [
        "--decision accept",
        "review gate",
        "turn and wall-clock limits",
        "same pinned artifacts",
        "One review-budget grant",
        "mutually exclusive",
        "same take at the fix stage",
        "fresh checkout pin",
        "One clarification-answer round",
        "REQUEST_ID=123e4567-e89b-12d3-a456-426614174000",
        "mambo escalation resolve \"$REQUEST_ID\"",
        "--decision reject",
        "--decision accept",
        "--approver operator/mario-guerra",
        "--disposition-file ./disposition.md",
        "mambo runs show \"$REQUEST_ID\"",
        "mambo evidence \"$REQUEST_ID\"",
        "not immediately runnable",
        "does not authenticate the caller",
    ] {
        assert!(help.contains(required), "missing {required:?}:\n{help}");
    }
}

#[test]
fn escalation_resolve_long_and_help_path_include_safety_and_examples() {
    let long = assert_help_ok(&mambo(&["escalation", "resolve", "--help"]));
    assert_resolve_long_help(&long);

    let help_path = assert_help_ok(&mambo(&["help", "escalation", "resolve"]));
    assert_resolve_long_help(&help_path);
}

#[test]
fn help_preserves_clap_usage_errors() {
    let unknown = mambo(&["not-a-command"]);
    assert_eq!(unknown.status.code(), Some(2));
    assert!(unknown.stdout.is_empty());
    assert!(String::from_utf8_lossy(&unknown.stderr).contains("unrecognized subcommand"));

    let missing = mambo(&["escalation", "resolve"]);
    assert_eq!(missing.status.code(), Some(2));
    assert!(missing.stdout.is_empty());
    let stderr = String::from_utf8_lossy(&missing.stderr);
    assert!(stderr.contains("required arguments were not provided"));
    assert!(stderr.contains("--decision <DECISION>"));
}
