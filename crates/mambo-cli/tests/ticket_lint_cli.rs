//! End-to-end tests for `mambo ticket lint` (SALSA-3-10): real binary,
//! real exit codes, real streams. Fixtures live under Cargo's
//! per-target temporary directory inside `target/`.

use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Output},
};

const CONFORMING: &str = "\
# SALSA-9-99 — Test ticket

**Sprint:** 9 / W9 · **Priority:** P0 · **Effort:** S · **Status:**
PROPOSED

**Depends on:** none.

**Spec basis:** test fixture.

## 1. Why

Because.

## 2. Required change

Change.

## 3. Acceptance criteria

- [ ] One criterion.

## 4. Out of scope

Everything else.

## 5. Permitted new dependencies

None.

## 6. Live seams

None. This fixture stubs no external boundary.
";

fn fixture_dir(test: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(test);
    fs::create_dir_all(&dir).expect("create fixture dir");
    dir
}

fn write_fixture(dir: &Path, name: &str, bytes: &[u8]) -> String {
    let path = dir.join(name);
    fs::write(&path, bytes).expect("write fixture");
    path.to_string_lossy().into_owned()
}

fn run_lint<S: AsRef<std::ffi::OsStr>>(paths: &[S]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_mambo"))
        .arg("ticket")
        .arg("lint")
        .args(paths)
        .output()
        .expect("run mambo ticket lint")
}

fn stderr_lines(output: &Output) -> Vec<String> {
    String::from_utf8_lossy(&output.stderr)
        .lines()
        .map(ToOwned::to_owned)
        .collect()
}

#[test]
fn valid_ticket_exits_zero_with_no_output() {
    let dir = fixture_dir("valid");
    let path = write_fixture(&dir, "ok.md", CONFORMING.as_bytes());
    let output = run_lint(&[&path]);
    assert!(output.status.success(), "expected exit 0: {output:?}");
    assert!(output.stdout.is_empty(), "stdout must be silent");
    assert!(output.stderr.is_empty(), "stderr must be silent");
}

#[test]
fn invalid_ticket_exits_nonzero_reporting_every_violation() {
    let dir = fixture_dir("invalid");
    let broken = CONFORMING
        .replacen("- [ ] One criterion.", "1. One criterion.", 1)
        .replacen("Everything else.\n", "\n", 1);
    let path = write_fixture(&dir, "broken.md", broken.as_bytes());
    let output = run_lint(&[&path]);
    assert!(!output.status.success());
    assert!(output.stdout.is_empty(), "diagnostics go to stderr");
    let lines = stderr_lines(&output);
    assert_eq!(lines.len(), 2, "both violations reported: {lines:?}");
    assert!(lines[0].contains("TKT008") && lines[0].contains(&path));
    assert!(lines[1].contains("TKT009") && lines[1].contains("fix:"));
}

#[test]
fn unreadable_path_is_reported_and_later_paths_still_processed() {
    let dir = fixture_dir("unreadable");
    let ok = write_fixture(&dir, "ok.md", CONFORMING.as_bytes());
    let missing = dir.join("does-not-exist.md").to_string_lossy().into_owned();
    let broken = write_fixture(
        &dir,
        "broken.md",
        CONFORMING
            .replacen("- [ ] One criterion.", "plain text", 1)
            .as_bytes(),
    );
    let output = run_lint(&[&missing, &ok, &broken]);
    assert!(!output.status.success());
    let lines = stderr_lines(&output);
    assert!(lines[0].contains(&missing) && lines[0].contains("cannot read ticket"));
    assert!(
        lines
            .iter()
            .any(|line| line.contains("TKT008") && line.contains(&broken)),
        "later path still processed: {lines:?}"
    );
    assert!(!lines.iter().any(|line| line.contains(&ok)));
}

#[test]
fn invalid_utf8_is_reported_and_later_paths_still_processed() {
    let dir = fixture_dir("utf8");
    let binary = write_fixture(&dir, "binary.md", &[0x23, 0x20, 0xff, 0xfe, 0x0a]);
    let ok = write_fixture(&dir, "ok.md", CONFORMING.as_bytes());
    let output = run_lint(&[&binary, &ok]);
    assert!(!output.status.success());
    let lines = stderr_lines(&output);
    assert_eq!(lines.len(), 1);
    assert!(lines[0].contains(&binary) && lines[0].contains("not valid UTF-8"));
}

#[test]
fn diagnostics_follow_supplied_argument_order() {
    let dir = fixture_dir("order");
    let broken = CONFORMING.replacen("- [ ] One criterion.", "plain", 1);
    let first = write_fixture(&dir, "b-first.md", broken.as_bytes());
    let second = write_fixture(&dir, "a-second.md", broken.as_bytes());
    let lines = stderr_lines(&run_lint(&[&first, &second]));
    assert_eq!(lines.len(), 2);
    assert!(
        lines[0].contains(&first) && lines[1].contains(&second),
        "argument order preserved (not alphabetical): {lines:?}"
    );
}

#[test]
fn repeated_runs_are_byte_identical() {
    let dir = fixture_dir("determinism");
    let broken = CONFORMING
        .replacen("# SALSA-9-99 — Test ticket", "no title", 1)
        .replacen("- [ ] One criterion.", "plain", 1);
    let a = write_fixture(&dir, "a.md", broken.as_bytes());
    let b = write_fixture(&dir, "b.md", CONFORMING.as_bytes());
    let first = run_lint(&[&a, &b]);
    let second = run_lint(&[&a, &b]);
    assert_eq!(first.status.code(), second.status.code());
    assert_eq!(first.stdout, second.stdout);
    assert_eq!(first.stderr, second.stderr);
    assert!(!first.stderr.is_empty());
}

/// MAMBO-6-08: a new-phase ticket (phase at or above the TKT012 cutoff)
/// without the Live seams section is rejected with the TKT012 diagnostic
/// through the real CLI path.
#[test]
fn new_phase_ticket_without_live_seams_is_rejected_with_tkt012() {
    let dir = fixture_dir("live-seams");
    let missing = CONFORMING.replacen(
        "\n## 6. Live seams\n\nNone. This fixture stubs no external boundary.\n",
        "",
        1,
    );
    assert_ne!(missing, CONFORMING, "fixture section must be removed");
    let path = write_fixture(&dir, "no-live-seams.md", missing.as_bytes());
    let output = run_lint(&[&path]);
    assert!(!output.status.success());
    let lines = stderr_lines(&output);
    assert_eq!(lines.len(), 1, "exactly the TKT012 diagnostic: {lines:?}");
    assert!(
        lines[0].contains("TKT012") && lines[0].contains(&path) && lines[0].contains("fix:"),
        "{lines:?}"
    );
}

/// MAMBO-6-08 backward compatibility: a pre-cutoff ticket (phase 6 or
/// lower) without the Live seams section still lints clean.
#[test]
fn pre_cutoff_ticket_without_live_seams_lints_clean() {
    let dir = fixture_dir("live-seams-historical");
    let historical = CONFORMING
        .replacen("# SALSA-9-99", "# MAMBO-6-99", 1)
        .replacen(
            "\n## 6. Live seams\n\nNone. This fixture stubs no external boundary.\n",
            "",
            1,
        );
    let path = write_fixture(&dir, "historical.md", historical.as_bytes());
    let output = run_lint(&[&path]);
    assert!(output.status.success(), "expected exit 0: {output:?}");
    assert!(output.stderr.is_empty(), "stderr must be silent");
}

/// MAMBO-6-09 (the gap #99 AC9 shape): an unsourced `$5.00` session
/// ceiling in an acceptance criterion is rejected with the TKT013
/// diagnostic through the real CLI path.
#[test]
fn unsourced_spend_ceiling_is_rejected_with_tkt013() {
    let dir = fixture_dir("quant-provenance");
    let unsourced = CONFORMING.replacen(
        "- [ ] One criterion.",
        "- [ ] The session MUST stop spending at a $5.00 per-session ceiling.",
        1,
    );
    assert_ne!(unsourced, CONFORMING, "fixture criterion must be replaced");
    let path = write_fixture(&dir, "unsourced-ceiling.md", unsourced.as_bytes());
    let output = run_lint(&[&path]);
    assert!(!output.status.success());
    let lines = stderr_lines(&output);
    assert_eq!(lines.len(), 1, "exactly the TKT013 diagnostic: {lines:?}");
    assert!(
        lines[0].contains("TKT013")
            && lines[0].contains(&path)
            && lines[0].contains("$5.00")
            && lines[0].contains("fix:"),
        "{lines:?}"
    );
}

/// MAMBO-6-09 backward compatibility: a pre-cutoff ticket (phase 6 or
/// lower) keeps its untagged numbers and still lints clean.
#[test]
fn pre_cutoff_ticket_with_untagged_limits_lints_clean() {
    let dir = fixture_dir("quant-provenance-historical");
    let historical = CONFORMING
        .replacen("# SALSA-9-99", "# MAMBO-6-99", 1)
        .replacen(
            "- [ ] One criterion.",
            "- [ ] The session MUST stop spending at a $5.00 per-session ceiling.",
            1,
        );
    let path = write_fixture(&dir, "historical.md", historical.as_bytes());
    let output = run_lint(&[&path]);
    assert!(output.status.success(), "expected exit 0: {output:?}");
    assert!(output.stderr.is_empty(), "stderr must be silent");
}

#[test]
fn zero_paths_is_a_usage_error() {
    let output = run_lint::<&str>(&[]);
    assert_eq!(output.status.code(), Some(2), "clap usage error");
    assert!(!output.stderr.is_empty());
}

/// The corpus contract (SALSA-3-10 AC4): every phase-3 ticket lints
/// clean, enforced on every `cargo test` run.
#[test]
fn phase3_corpus_lints_clean() {
    let corpus_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/tickets/phase-3");
    let mut tickets: Vec<PathBuf> = fs::read_dir(&corpus_dir)
        .expect("read phase-3 ticket corpus")
        .map(|entry| entry.expect("corpus dir entry").path())
        .filter(|path| {
            path.file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.starts_with("SALSA-3-") && name.ends_with(".md"))
        })
        .collect();
    tickets.sort();
    assert!(
        tickets.len() >= 15,
        "corpus unexpectedly small: {tickets:?}"
    );
    let output = run_lint(&tickets);
    assert!(
        output.status.success() && output.stdout.is_empty() && output.stderr.is_empty(),
        "phase-3 corpus must lint clean and silent:\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
}
