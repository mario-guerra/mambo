//! Process-level checks for `--version` and fail-closed config validation.

use std::fs;
use std::process::Command;

fn binary() -> &'static str {
    env!("CARGO_BIN_EXE_mambo-agent")
}

fn valid_args() -> Vec<&'static str> {
    vec![
        "--workspace",
        "/workspace",
        "--max-context-tokens",
        "100000",
        "--instructions",
        "do the work",
    ]
}

fn base_command(args: &[&str]) -> Command {
    let mut command = Command::new(binary());
    command.env_clear();
    command
        .env("MAMBO_GATEWAY_BASE_URL", "http://127.0.0.1:43117")
        .env("MAMBO_STAGE_TOKEN", "test-token-placeholder")
        .env("MAMBO_MODEL", "test-model")
        .env("MAMBO_REQUEST_ID", "req-1")
        .env("MAMBO_STAGE_ID", "stage-1")
        .env("MAMBO_STAGE_NAME", "code");
    for arg in args {
        command.arg(arg);
    }
    command
}

fn assert_config_failure(mut command: Command, label: &str) {
    let output = command.output().expect("run mambo-agent");
    assert!(
        !output.status.success(),
        "{label}: expected a non-zero exit"
    );
    let stdout = String::from_utf8(output.stdout).expect("utf-8 stdout");
    let lines: Vec<&str> = stdout.lines().collect();
    assert_eq!(
        lines.len(),
        1,
        "{label}: expected exactly one stdout line, got {stdout:?}"
    );
    let event: serde_json::Value = serde_json::from_str(lines[0]).expect("JSON error line");
    assert_eq!(event["type"], "error", "{label}");
    assert_eq!(event["code"], "config", "{label}");
    assert!(
        event["message"]
            .as_str()
            .is_some_and(|message| !message.is_empty()),
        "{label}: error message must be present"
    );
}

#[test]
fn version_flag_prints_the_crate_version_and_exits_zero_without_any_environment() {
    let output = Command::new(binary())
        .env_clear()
        .arg("--version")
        .output()
        .expect("run mambo-agent --version");
    assert_eq!(output.status.code(), Some(0));
    let stdout = String::from_utf8(output.stdout).expect("utf-8 stdout");
    assert!(stdout.contains("mambo-agent"), "stdout: {stdout:?}");
    assert!(
        stdout.contains(env!("CARGO_PKG_VERSION")),
        "stdout: {stdout:?}"
    );
}

#[test]
fn config_validation_failures_emit_one_config_line_and_exit_nonzero() {
    let mut command = base_command(&valid_args());
    command.env("MAMBO_GATEWAY_BASE_URL", "");
    assert_config_failure(command, "empty gateway base url");

    let mut command = base_command(&valid_args());
    command.env("MAMBO_STAGE_TOKEN", "");
    assert_config_failure(command, "empty lease token");

    let mut command = base_command(&valid_args());
    command.env("MAMBO_MODEL", "");
    assert_config_failure(command, "empty model");

    for (name, value) in [
        ("MAMBO_REQUEST_ID", ""),
        ("MAMBO_STAGE_ID", ""),
        ("MAMBO_STAGE_NAME", ""),
        ("MAMBO_REQUEST_ID", "bad\rvalue"),
        ("MAMBO_STAGE_ID", "bad\nvalue"),
        ("MAMBO_STAGE_NAME", "bad\nvalue"),
    ] {
        let mut command = base_command(&valid_args());
        command.env(name, value);
        assert_config_failure(command, &format!("{name}={value:?}"));
    }

    for flag in [
        "--max-turns",
        "--max-tool-output-bytes",
        "--compaction-threshold-pct",
        "--command-timeout-seconds",
        "--request-timeout-seconds",
    ] {
        let mut args = valid_args();
        args.extend([flag, "0"]);
        assert_config_failure(base_command(&args), &format!("{flag}=0"));
    }

    let zero_context = vec![
        "--workspace",
        "/workspace",
        "--max-context-tokens",
        "0",
        "--instructions",
        "do the work",
    ];
    assert_config_failure(base_command(&zero_context), "--max-context-tokens=0");

    let mut conflicting = valid_args();
    conflicting.extend(["--instructions-file", "/tmp/instructions.txt"]);
    assert_config_failure(base_command(&conflicting), "conflicting instructions");

    let unreadable = vec![
        "--workspace",
        "/workspace",
        "--max-context-tokens",
        "100000",
        "--instructions-file",
        "/nonexistent-mambo-agent-instructions.md",
    ];
    assert_config_failure(base_command(&unreadable), "unreadable instruction file");

    let missing_instructions = vec![
        "--workspace",
        "/workspace",
        "--max-context-tokens",
        "100000",
    ];
    assert_config_failure(base_command(&missing_instructions), "missing instructions");

    let empty_file = std::env::temp_dir().join(format!(
        "mambo-agent-empty-instructions-{}.md",
        std::process::id()
    ));
    fs::write(&empty_file, "").expect("write empty instructions file");
    let empty_file_arg = empty_file.to_str().expect("utf-8 temp path").to_owned();
    let empty_file_args = vec![
        "--workspace",
        "/workspace",
        "--max-context-tokens",
        "100000",
        "--instructions-file",
        empty_file_arg.as_str(),
    ];
    assert_config_failure(base_command(&empty_file_args), "empty instruction file");
    let _ = fs::remove_file(&empty_file);
}
