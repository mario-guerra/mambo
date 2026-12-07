//! Fail-closed secret and dependency-advisory scanning at publication
//! admission (SALSA-3-02, audit rows 1.9 and 1.13).
//!
//! Two guards run at the SALSA-3-05 admission seam, after the deterministic
//! diff guards and before any remote mutation:
//!
//! * **Secret guard** — every file the publication adds or modifies
//!   (pinned base tree → validated result tree) is scanned with the pinned
//!   gitleaks release and the committed repository ruleset
//!   (`.gitleaks.toml`). Any finding refuses publication naming only the
//!   repository-relative path and rule id — matched content is never
//!   parsed, logged, or propagated (stdout/stderr are discarded; the
//!   machine report is written `--redact`ed to a guard-private temporary
//!   directory and deleted before returning).
//! * **Dependency guard** — when the delta touches a `Cargo.toml` or
//!   `Cargo.lock`, `cargo-deny check advisories` runs against every
//!   affected Cargo root of the result tree, using the committed
//!   `deny.toml`, the pinned RustSec advisory-db snapshot (identity
//!   verified against [`ADVISORY_DB_COMMIT`] before use), and
//!   `--disable-fetch` so the network is never a policy input. Non-Rust
//!   dependency ecosystems are out of scope (W0).
//!
//! Everything is fail-closed: a missing binary, wrong tool version,
//! missing policy file, missing or mismatched advisory database, spawn
//! failure, unreadable report, or non-zero scanner status refuses
//! publication. There is no silent-skip path.

use std::collections::{BTreeMap, BTreeSet};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus, Stdio};
use std::time::{Duration, Instant};

use crate::archive::{TreeFile, ValidatedTree, materialize};

/// The pinned gitleaks release. CI installs exactly this version by
/// checksum; the guard refuses to run any other.
pub const GITLEAKS_VERSION: &str = "8.30.1";

/// The pinned cargo-deny release. CI installs exactly this version by
/// checksum; the guard refuses to run any other.
pub const CARGO_DENY_VERSION: &str = "0.18.9";

/// The pinned RustSec advisory-db commit. The operator provisions a clone
/// of <https://github.com/RustSec/advisory-db> checked out at exactly this
/// commit (see `crates/README.md`); the guard verifies the identity before
/// every advisory check. Refresh owner: operator.
pub const ADVISORY_DB_COMMIT: &str = "ea5dfbd1213db9152043a034f2838f9cbf7a2585";

/// The directory name cargo-deny 0.18.9 derives from the default advisory
/// db url, under its default `db-path` of `$CARGO_HOME/advisory-dbs`.
pub const ADVISORY_DB_DIR: &str = "advisory-db-3157b0e258782691";

/// Repository-relative path of the committed gitleaks ruleset.
pub const GITLEAKS_CONFIG_RELATIVE_PATH: &str = ".gitleaks.toml";

/// Repository-relative path of the committed cargo-deny policy.
pub const DENY_CONFIG_RELATIVE_PATH: &str = "deny.toml";

/// Exit code the guard assigns to gitleaks findings, distinguishing them
/// from gitleaks' own error exit (1).
const GITLEAKS_LEAK_EXIT_CODE: i32 = 99;

/// Upper bound for any single scanner subprocess. The wider publication
/// path has no subprocess timeout convention (`gitwork` blocks
/// indefinitely); the scanner guards bound their own subprocesses and
/// refuse fail-closed on expiry — a hung scanner never admits.
const SCANNER_TIMEOUT: Duration = Duration::from_secs(300);

/// Where the scanners and their policy inputs live for one admission run.
/// Construction is explicit so tests can inject fakes; production
/// resolution is [`ScannerConfig::resolve`].
#[derive(Debug, Clone)]
pub struct ScannerConfig {
    /// The pinned gitleaks binary (absolute path or `PATH` name).
    pub gitleaks_bin: PathBuf,
    /// Absolute path of the committed `.gitleaks.toml`.
    pub gitleaks_config: PathBuf,
    /// The pinned cargo-deny binary (absolute path or `PATH` name).
    pub cargo_deny_bin: PathBuf,
    /// Absolute path of the committed `deny.toml`.
    pub deny_config: PathBuf,
    /// The pinned advisory-db clone cargo-deny reads with fetching
    /// disabled.
    pub advisory_db: PathBuf,
    /// The commit the advisory-db clone must be checked out at. Production
    /// resolution always pins [`ADVISORY_DB_COMMIT`]; tests inject their
    /// fixture's identity.
    pub advisory_db_commit: String,
}

impl ScannerConfig {
    /// Resolves the production scanner configuration from the factory
    /// repository root: committed policy files at the root, binaries from
    /// `PATH` (overridable via `MAMBO_GITLEAKS_BIN` / `MAMBO_CARGO_DENY_BIN`
    /// for hosts that install them elsewhere), and the advisory database
    /// under cargo-deny's default `$CARGO_HOME/advisory-dbs`. Missing
    /// policy files refuse immediately; binary and advisory-db presence is
    /// verified fail-closed when the guards run.
    pub fn resolve(repo_root: &Path) -> Result<Self, String> {
        let gitleaks_config = repo_root.join(GITLEAKS_CONFIG_RELATIVE_PATH);
        let deny_config = repo_root.join(DENY_CONFIG_RELATIVE_PATH);
        for (name, path) in [
            (GITLEAKS_CONFIG_RELATIVE_PATH, &gitleaks_config),
            (DENY_CONFIG_RELATIVE_PATH, &deny_config),
        ] {
            if !path.is_file() {
                return Err(format!(
                    "secret/dependency guard configuration {name} is missing at {}",
                    path.display()
                ));
            }
        }
        let cargo_home = std::env::var_os("CARGO_HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::home_dir().map(|home| home.join(".cargo")))
            .ok_or_else(|| "cannot resolve CARGO_HOME for the advisory database".to_owned())?;
        Ok(Self {
            gitleaks_bin: binary_from_env("MAMBO_GITLEAKS_BIN", "gitleaks"),
            gitleaks_config,
            cargo_deny_bin: binary_from_env("MAMBO_CARGO_DENY_BIN", "cargo-deny"),
            deny_config,
            advisory_db: cargo_home.join("advisory-dbs").join(ADVISORY_DB_DIR),
            advisory_db_commit: ADVISORY_DB_COMMIT.to_owned(),
        })
    }
}

fn binary_from_env(variable: &str, default: &str) -> PathBuf {
    std::env::var_os(variable)
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(default))
}

/// Runs both scanning guards over the base→result delta. Allows only when
/// the secret guard admits every added/modified file and (when the delta
/// touches Cargo state) the dependency guard admits every affected Cargo
/// root. Every error is safe to display: path + rule id only, never
/// matched content or scanner output.
pub fn evaluate(
    config: &ScannerConfig,
    base: &[TreeFile],
    result: &ValidatedTree,
) -> Result<(), String> {
    let changed = changed_files(base, result);
    secret_guard(config, &changed)?;
    dependency_guard(config, base, result, &changed)
}

/// The added/modified regular files of the result tree, by comparison with
/// the pinned base. Deletions have no result-side content to scan (the
/// SALSA-3-05 deletion guards govern them); renames surface here as their
/// result-side path. Validated trees contain only canonical regular files,
/// so there is no symlink or non-UTF-8 path case to classify.
fn changed_files<'result>(
    base: &[TreeFile],
    result: &'result ValidatedTree,
) -> Vec<&'result TreeFile> {
    let before: BTreeMap<&str, &TreeFile> =
        base.iter().map(|file| (file.path.as_str(), file)).collect();
    result
        .files
        .iter()
        .filter(|file| {
            before.get(file.path.as_str()).is_none_or(|previous| {
                previous.content != file.content || previous.mode != file.mode
            })
        })
        .collect()
}

/// Scans the changed files with the pinned gitleaks and the committed
/// ruleset. Fail-closed on every infrastructure defect; findings refuse
/// with repository-relative path and rule id only.
fn secret_guard(config: &ScannerConfig, changed: &[&TreeFile]) -> Result<(), String> {
    if changed.is_empty() {
        return Ok(());
    }
    verify_tool_version(
        &config.gitleaks_bin,
        "gitleaks",
        &["version"],
        GITLEAKS_VERSION,
    )?;
    if !config.gitleaks_config.is_file() {
        return Err(format!(
            "secret guard refused: gitleaks config {} is missing",
            config.gitleaks_config.display()
        ));
    }
    let scratch = tempfile::tempdir()
        .map_err(|error| format!("secret guard refused: scratch directory: {error}"))?;
    let scan_root = scratch.path().join("tree");
    std::fs::create_dir(&scan_root)
        .map_err(|error| format!("secret guard refused: scratch directory: {error}"))?;
    let subset = ValidatedTree {
        files: changed.iter().map(|&file| file.clone()).collect(),
    };
    materialize(&subset, &scan_root)
        .map_err(|error| format!("secret guard refused: cannot stage changed files: {error}"))?;
    let report_path = scratch.path().join("report.json");

    let mut command = Command::new(&config.gitleaks_bin);
    command
        .arg("dir")
        .arg(&scan_root)
        .arg("--config")
        .arg(&config.gitleaks_config)
        .arg("--no-banner")
        .arg("--redact")
        .arg("--report-format")
        .arg("json")
        .arg("--report-path")
        .arg(&report_path)
        .arg("--exit-code")
        .arg(GITLEAKS_LEAK_EXIT_CODE.to_string())
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let (status, _) = run_bounded(&mut command, "gitleaks", SCANNER_TIMEOUT)
        .map_err(|error| format!("secret guard refused: {error}"))?;

    let outcome = match status.code() {
        Some(0) => {
            // Success still requires a readable, well-formed, empty report:
            // a scanner that cannot prove what it scanned does not admit.
            let findings = parse_gitleaks_report(&report_path, &scan_root)?;
            if findings.is_empty() {
                Ok(())
            } else {
                Err(refusal_from_findings(&findings))
            }
        }
        Some(GITLEAKS_LEAK_EXIT_CODE) => {
            let findings = parse_gitleaks_report(&report_path, &scan_root)?;
            if findings.is_empty() {
                Err(
                    "secret guard refused: gitleaks reported leaks but the report has none"
                        .to_owned(),
                )
            } else {
                Err(refusal_from_findings(&findings))
            }
        }
        other => Err(format!(
            "secret guard refused: gitleaks exited abnormally (status {other:?})"
        )),
    };
    // The redacted report and staged tree are guard-private; failing to
    // destroy them refuses even an otherwise-clean admission.
    scratch
        .close()
        .map_err(|error| format!("secret guard refused: scratch cleanup failed: {error}"))?;
    outcome
}

fn refusal_from_findings(findings: &[(String, String)]) -> String {
    let rendered: Vec<String> = findings
        .iter()
        .map(|(path, rule)| format!("{path} [rule {rule}]"))
        .collect();
    format!(
        "secret guard refused: gitleaks findings (content redacted): {}",
        rendered.join("; ")
    )
}

/// Parses only the safe fields (`File`, `RuleID`) of a gitleaks JSON
/// report, mapping the staged absolute path back to the repository-relative
/// one. Matched content is never read.
fn parse_gitleaks_report(
    report_path: &Path,
    scan_root: &Path,
) -> Result<Vec<(String, String)>, String> {
    let text = std::fs::read_to_string(report_path)
        .map_err(|error| format!("secret guard refused: report unreadable: {error}"))?;
    let entries: Vec<serde_json::Value> = serde_json::from_str(&text)
        .map_err(|error| format!("secret guard refused: report malformed: {error}"))?;
    let prefix = format!("{}/", scan_root.display());
    let mut findings = Vec::new();
    for entry in &entries {
        let file = entry
            .get("File")
            .and_then(serde_json::Value::as_str)
            .ok_or_else(|| "secret guard refused: report entry lacks File".to_owned())?;
        let rule = entry
            .get("RuleID")
            .and_then(serde_json::Value::as_str)
            .ok_or_else(|| "secret guard refused: report entry lacks RuleID".to_owned())?;
        let relative = file.strip_prefix(&prefix).unwrap_or(file);
        findings.push((relative.to_owned(), rule.to_owned()));
    }
    Ok(findings)
}

/// Runs `cargo-deny check advisories` for every Cargo root of the result
/// tree affected by a manifest or lockfile delta. No Cargo delta means no
/// cargo-deny requirement; any Cargo delta makes the pinned toolchain,
/// policy, and advisory database mandatory.
fn dependency_guard(
    config: &ScannerConfig,
    base: &[TreeFile],
    result: &ValidatedTree,
    changed: &[&TreeFile],
) -> Result<(), String> {
    let mut cargo_paths: BTreeSet<&str> = changed
        .iter()
        .filter(|file| is_cargo_path(&file.path))
        .map(|file| file.path.as_str())
        .collect();
    // Deleted manifests/lockfiles also change the dependency state the
    // surviving tree resolves to.
    let result_paths: BTreeSet<&str> = result.files.iter().map(|file| file.path.as_str()).collect();
    for before in base {
        if is_cargo_path(&before.path) && !result_paths.contains(before.path.as_str()) {
            cargo_paths.insert(before.path.as_str());
        }
    }
    if cargo_paths.is_empty() {
        return Ok(());
    }

    verify_tool_version(
        &config.cargo_deny_bin,
        "cargo-deny",
        &["--version"],
        CARGO_DENY_VERSION,
    )?;
    if !config.deny_config.is_file() {
        return Err(format!(
            "dependency guard refused: cargo-deny config {} is missing",
            config.deny_config.display()
        ));
    }
    verify_advisory_db(&config.advisory_db, &config.advisory_db_commit)?;

    let roots = resolve_cargo_roots(result, &cargo_paths)?;
    if roots.is_empty() {
        // Every Cargo delta was a deletion with no surviving manifest on
        // its lineage: the result tree holds no Rust state to check there.
        return Ok(());
    }

    let scratch = tempfile::tempdir()
        .map_err(|error| format!("dependency guard refused: scratch directory: {error}"))?;
    materialize(result, scratch.path()).map_err(|error| {
        format!("dependency guard refused: cannot stage the result tree: {error}")
    })?;
    for root in &roots {
        let manifest = scratch.path().join(root).join("Cargo.toml");
        let mut command = Command::new(&config.cargo_deny_bin);
        command
            .arg("--manifest-path")
            .arg(&manifest)
            .arg("check")
            .arg("advisories")
            .arg("--config")
            .arg(&config.deny_config)
            .arg("--disable-fetch")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        let (status, _) = run_bounded(&mut command, "cargo-deny", SCANNER_TIMEOUT)
            .map_err(|error| format!("dependency guard refused: {error}"))?;
        if !status.success() {
            return Err(format!(
                "dependency guard refused: cargo-deny advisories failed for Cargo root {:?} \
                 (status {:?}; policy {}, advisory db pinned at {})",
                if root.is_empty() { "." } else { root.as_str() },
                status.code(),
                config.deny_config.display(),
                ADVISORY_DB_COMMIT,
            ));
        }
    }
    scratch
        .close()
        .map_err(|error| format!("dependency guard refused: scratch cleanup failed: {error}"))?;
    Ok(())
}

fn is_cargo_path(path: &str) -> bool {
    let name = path.rsplit('/').next().unwrap_or(path);
    name == "Cargo.toml" || name == "Cargo.lock"
}

/// The advisory database must be a git worktree whose HEAD is exactly the
/// pinned snapshot commit. Anything else — absent, not a repository, or a
/// different commit — refuses.
fn verify_advisory_db(advisory_db: &Path, pinned_commit: &str) -> Result<(), String> {
    if !advisory_db.is_dir() {
        return Err(format!(
            "dependency guard refused: pinned advisory database is missing at {} \
             (see crates/README.md for the provisioning procedure)",
            advisory_db.display()
        ));
    }
    let mut command = Command::new("git");
    command
        .arg("-C")
        .arg(advisory_db)
        .args(["rev-parse", "HEAD"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    let (status, stdout) = run_bounded(
        &mut command,
        "advisory database verification",
        SCANNER_TIMEOUT,
    )
    .map_err(|error| {
        format!("dependency guard refused: cannot verify the advisory database: {error}")
    })?;
    if !status.success() {
        return Err(format!(
            "dependency guard refused: {} is not a git repository; the advisory database \
             identity cannot be verified",
            advisory_db.display()
        ));
    }
    let head = String::from_utf8_lossy(&stdout).trim().to_owned();
    if head != pinned_commit {
        return Err(format!(
            "dependency guard refused: advisory database at {} is commit {head}, \
             not the pinned {pinned_commit}",
            advisory_db.display()
        ));
    }
    Ok(())
}

/// Resolves the distinct result-tree Cargo roots owning the changed
/// manifest/lockfile paths. A changed `Cargo.lock` resolves to the sibling
/// manifest (its absence refuses: the lock's owner is ambiguous). A
/// changed `Cargo.toml` resolves to its outermost ancestor workspace
/// manifest, or itself when no ancestor declares `[workspace]`. Returned
/// roots are repository-relative directories ("" is the repository root).
fn resolve_cargo_roots(
    result: &ValidatedTree,
    cargo_paths: &BTreeSet<&str>,
) -> Result<BTreeSet<String>, String> {
    let manifest_dirs: BTreeSet<&str> = result
        .files
        .iter()
        .filter(|file| file.path == "Cargo.toml" || file.path.ends_with("/Cargo.toml"))
        .map(|file| parent_dir(&file.path))
        .collect();
    let manifest_declares_workspace = |dir: &str| -> Result<bool, String> {
        let path = if dir.is_empty() {
            "Cargo.toml".to_owned()
        } else {
            format!("{dir}/Cargo.toml")
        };
        let file = result
            .files
            .iter()
            .find(|file| file.path == path)
            .ok_or_else(|| format!("dependency guard refused: manifest {path:?} vanished"))?;
        let text = std::str::from_utf8(&file.content)
            .map_err(|_| format!("dependency guard refused: manifest {path:?} is not UTF-8"))?;
        let value: toml::Value = toml::from_str(text).map_err(|error| {
            format!("dependency guard refused: manifest {path:?} is not parseable: {error}")
        })?;
        Ok(value.get("workspace").is_some())
    };

    let mut roots = BTreeSet::new();
    for path in cargo_paths {
        let dir = parent_dir(path);
        let name = path.rsplit('/').next().unwrap_or(path);
        // Find the directory whose manifest governs this path: for a
        // lockfile the sibling manifest is mandatory; for a manifest the
        // changed file itself; for a deleted path the nearest surviving
        // ancestor manifest.
        let anchor = if result.files.iter().any(|file| file.path == *path) {
            if name == "Cargo.lock" {
                if !manifest_dirs.contains(dir) {
                    return Err(format!(
                        "dependency guard refused: changed lockfile {path:?} has no sibling \
                         Cargo.toml in the result tree; its owner is ambiguous"
                    ));
                }
                Some(dir)
            } else {
                Some(dir)
            }
        } else {
            // Deleted Cargo state: the nearest surviving ancestor manifest
            // (if any) now governs the remaining tree.
            ancestors(dir).find(|candidate| manifest_dirs.contains(candidate))
        };
        let Some(anchor) = anchor else {
            continue;
        };
        // The outermost ancestor (anchor included) declaring [workspace]
        // is the Cargo root; otherwise the anchor stands alone.
        let mut root = anchor;
        for candidate in ancestors(anchor) {
            if manifest_dirs.contains(candidate) && manifest_declares_workspace(candidate)? {
                root = candidate;
            }
        }
        roots.insert(root.to_owned());
    }
    Ok(roots)
}

fn parent_dir(path: &str) -> &str {
    path.rsplit_once('/').map(|(dir, _)| dir).unwrap_or("")
}

/// The directory itself, then each ancestor up to and including the
/// repository root ("").
fn ancestors(dir: &str) -> impl Iterator<Item = &str> {
    let mut current = Some(dir);
    std::iter::from_fn(move || {
        let this = current?;
        current = if this.is_empty() {
            None
        } else {
            Some(parent_dir(this))
        };
        Some(this)
    })
}

/// Runs a scanner subprocess to completion within `timeout`, returning its
/// exit status and captured stdout (empty unless the caller piped it). On
/// expiry the child is killed and the guard refuses — there is no
/// unbounded wait anywhere in the scanner path.
fn run_bounded(
    command: &mut Command,
    what: &str,
    timeout: Duration,
) -> Result<(ExitStatus, Vec<u8>), String> {
    let mut child = command
        .spawn()
        .map_err(|error| format!("cannot run {what}: {error}"))?;
    let deadline = Instant::now() + timeout;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => {
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(format!(
                        "{what} exceeded the {}s scanner timeout and was killed",
                        timeout.as_secs()
                    ));
                }
                std::thread::sleep(Duration::from_millis(25));
            }
            Err(error) => return Err(format!("cannot await {what}: {error}")),
        }
    };
    // Safe only because scanner stdout is either null or a short version /
    // rev-parse line far below the pipe buffer; bulk output goes to files.
    let mut stdout = Vec::new();
    if let Some(mut pipe) = child.stdout.take() {
        pipe.read_to_end(&mut stdout)
            .map_err(|error| format!("cannot read {what} output: {error}"))?;
    }
    Ok((status, stdout))
}

/// Runs `<binary> <args>` and requires the output to carry exactly the
/// pinned version. A missing binary, spawn failure, or any other version
/// refuses — an unpinned scanner must never admit a publication.
fn verify_tool_version(
    binary: &Path,
    tool: &str,
    args: &[&str],
    pinned: &str,
) -> Result<(), String> {
    let mut command = Command::new(binary);
    command
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    let (status, stdout) = run_bounded(
        &mut command,
        &format!("{tool} version check"),
        SCANNER_TIMEOUT,
    )
    .map_err(|error| {
        format!(
            "{tool} guard dependency is unavailable at {:?}: {error} \
                     (see crates/README.md for the pinned install procedure)",
            binary.display().to_string()
        )
    })?;
    let stdout = String::from_utf8_lossy(&stdout);
    let reported = stdout.trim();
    let matches =
        status.success() && (reported == pinned || reported == format!("{tool} {pinned}"));
    if !matches {
        return Err(format!(
            "{tool} at {:?} reports version {reported:?}, not the pinned {pinned}",
            binary.display().to_string()
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::archive::FileMode;

    fn file(path: &str, content: &str) -> TreeFile {
        TreeFile {
            path: path.to_owned(),
            mode: FileMode::Regular,
            content: content.as_bytes().to_vec(),
        }
    }
    fn tree(files: Vec<TreeFile>) -> ValidatedTree {
        ValidatedTree { files }
    }

    #[test]
    fn changed_files_classifies_added_modified_and_renamed() {
        let base = [file("keep.txt", "same"), file("old-name.txt", "moved")];
        let result = tree(vec![
            file("keep.txt", "same"),
            file("new-name.txt", "moved"),
            file("edited.txt", "v2"),
        ]);
        let changed: Vec<&str> = changed_files(&base, &result)
            .iter()
            .map(|file| file.path.as_str())
            .collect();
        // The rename's result-side path and the new file; deletions have
        // nothing to scan.
        assert_eq!(changed, vec!["new-name.txt", "edited.txt"]);

        let mode_change = tree(vec![TreeFile {
            path: "keep.txt".to_owned(),
            mode: FileMode::Executable,
            content: b"same".to_vec(),
        }]);
        assert_eq!(changed_files(&base, &mode_change).len(), 1);
    }

    #[test]
    fn cargo_delta_detection_includes_deletions_and_nested_names_only() {
        assert!(is_cargo_path("Cargo.toml"));
        assert!(is_cargo_path("crates/gh/Cargo.lock"));
        assert!(!is_cargo_path("docs/Cargo.toml.md"));
        assert!(!is_cargo_path("harness/NotCargo.lock"));
    }

    #[test]
    fn cargo_roots_resolve_members_to_their_workspace() {
        let result = tree(vec![
            file("crates/Cargo.toml", "[workspace]\nmembers = [\"a\"]\n"),
            file("crates/Cargo.lock", "# lock\n"),
            file("crates/a/Cargo.toml", "[package]\nname = \"a\"\n"),
            file("standalone/Cargo.toml", "[package]\nname = \"s\"\n"),
        ]);
        let changed: BTreeSet<&str> = ["crates/a/Cargo.toml", "standalone/Cargo.toml"]
            .into_iter()
            .collect();
        let roots = resolve_cargo_roots(&result, &changed).unwrap();
        assert_eq!(
            roots,
            BTreeSet::from(["crates".to_owned(), "standalone".to_owned()])
        );
    }

    #[test]
    fn lockfile_resolves_to_sibling_manifest_and_orphan_lock_refuses() {
        let result = tree(vec![
            file("crates/Cargo.toml", "[workspace]\n"),
            file("crates/Cargo.lock", "# lock\n"),
            file("orphan/Cargo.lock", "# lock\n"),
        ]);
        let ok: BTreeSet<&str> = ["crates/Cargo.lock"].into_iter().collect();
        assert_eq!(
            resolve_cargo_roots(&result, &ok).unwrap(),
            BTreeSet::from(["crates".to_owned()])
        );
        let orphan: BTreeSet<&str> = ["orphan/Cargo.lock"].into_iter().collect();
        let error = resolve_cargo_roots(&result, &orphan).unwrap_err();
        assert!(error.contains("ambiguous"), "{error}");
    }

    #[test]
    fn deleted_cargo_state_resolves_to_surviving_ancestor_or_nothing() {
        let result = tree(vec![file(
            "crates/Cargo.toml",
            "[workspace]\nmembers = []\n",
        )]);
        let deleted_member: BTreeSet<&str> = ["crates/gone/Cargo.toml"].into_iter().collect();
        assert_eq!(
            resolve_cargo_roots(&result, &deleted_member).unwrap(),
            BTreeSet::from(["crates".to_owned()])
        );
        let empty = tree(vec![]);
        let all_gone: BTreeSet<&str> = ["crates/gone/Cargo.toml"].into_iter().collect();
        assert!(resolve_cargo_roots(&empty, &all_gone).unwrap().is_empty());
    }

    #[test]
    fn malformed_result_manifest_refuses_resolution() {
        let result = tree(vec![
            file("crates/Cargo.toml", "not [ toml"),
            file("crates/a/Cargo.toml", "[package]\nname = \"a\"\n"),
        ]);
        let changed: BTreeSet<&str> = ["crates/a/Cargo.toml"].into_iter().collect();
        let error = resolve_cargo_roots(&result, &changed).unwrap_err();
        assert!(error.contains("not parseable"), "{error}");
    }

    fn fake_config(scratch: &Path) -> ScannerConfig {
        let gitleaks_config = scratch.join("gitleaks.toml");
        let deny_config = scratch.join("deny.toml");
        std::fs::write(&gitleaks_config, "[extend]\nuseDefault = true\n").unwrap();
        std::fs::write(&deny_config, "[advisories]\n").unwrap();
        ScannerConfig {
            gitleaks_bin: scratch.join("absent-gitleaks"),
            gitleaks_config,
            cargo_deny_bin: scratch.join("absent-cargo-deny"),
            deny_config,
            advisory_db: scratch.join("absent-advisory-db"),
            advisory_db_commit: ADVISORY_DB_COMMIT.to_owned(),
        }
    }

    #[cfg(unix)]
    fn fake_tool(path: &Path, script: &str) {
        use std::os::unix::fs::PermissionsExt;
        std::fs::write(path, script).unwrap();
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700)).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn hung_scanner_is_killed_and_refuses() {
        let _guard = crate::test_support::SUBPROCESS_MUTEX
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let scratch = tempfile::tempdir().unwrap();
        let bin = scratch.path().join("hung-tool");
        fake_tool(&bin, "#!/bin/sh\nsleep 30\n");
        let mut command = Command::new(&bin);
        command
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        let started = Instant::now();
        let error = run_bounded(&mut command, "hung tool", Duration::from_millis(200)).unwrap_err();
        assert!(error.contains("exceeded"), "{error}");
        assert!(error.contains("killed"), "{error}");
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "the bounded runner must not wait for the child's own exit"
        );
    }

    #[test]
    fn missing_gitleaks_binary_refuses_any_content_change() {
        let scratch = tempfile::tempdir().unwrap();
        let config = fake_config(scratch.path());
        let error = evaluate(&config, &[], &tree(vec![file("a.txt", "x")])).unwrap_err();
        assert!(error.contains("gitleaks"), "{error}");
        assert!(error.contains("unavailable"), "{error}");
    }

    #[test]
    fn no_change_at_all_admits_without_scanners() {
        let scratch = tempfile::tempdir().unwrap();
        let config = fake_config(scratch.path());
        let base = [file("a.txt", "x")];
        assert!(evaluate(&config, &base, &tree(vec![file("a.txt", "x")])).is_ok());
    }

    #[cfg(unix)]
    #[test]
    fn wrong_gitleaks_version_refuses() {
        let _guard = crate::test_support::SUBPROCESS_MUTEX
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let scratch = tempfile::tempdir().unwrap();
        let mut config = fake_config(scratch.path());
        let bin = scratch.path().join("gitleaks");
        fake_tool(&bin, "#!/bin/sh\necho 0.0.1\n");
        config.gitleaks_bin = bin;
        let error = evaluate(&config, &[], &tree(vec![file("a.txt", "x")])).unwrap_err();
        assert!(error.contains("not the pinned 8.30.1"), "{error}");
    }

    /// A scripted gitleaks double proves the plumbing: findings parse into
    /// path + rule id, the synthetic "secret" value never enters the
    /// refusal, and stdout/stderr are discarded.
    #[cfg(unix)]
    #[test]
    fn gitleaks_findings_refuse_with_path_and_rule_only() {
        let _guard = crate::test_support::SUBPROCESS_MUTEX
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let scratch = tempfile::tempdir().unwrap();
        let mut config = fake_config(scratch.path());
        let bin = scratch.path().join("gitleaks");
        fake_tool(
            &bin,
            concat!(
                "#!/bin/sh\n",
                "if [ \"$1\" = version ]; then echo 8.30.1; exit 0; fi\n",
                "root=$2\nreport=\"\"\n",
                "while [ $# -gt 0 ]; do\n",
                "  if [ \"$1\" = --report-path ]; then report=$2; fi\n",
                "  shift\ndone\n",
                "printf '[{\"File\":\"%s/src/leaky.rs\",\"RuleID\":\"github-pat\",",
                "\"Secret\":\"REDACTED\"}]' \"$root\" > \"$report\"\n",
                "echo SYNTHETIC-NEVER-SHOWN-STDOUT\n",
                "exit 99\n",
            ),
        );
        config.gitleaks_bin = bin;
        let result = tree(vec![file(
            "src/leaky.rs",
            "let fake = \"not-a-real-value\";",
        )]);
        let error = evaluate(&config, &[], &result).unwrap_err();
        assert!(error.contains("src/leaky.rs [rule github-pat]"), "{error}");
        assert!(!error.contains("not-a-real-value"), "{error}");
        assert!(!error.contains("SYNTHETIC-NEVER-SHOWN-STDOUT"), "{error}");
    }

    /// Exit 0 with a missing or malformed report refuses: the guard never
    /// trusts a scan it cannot verify.
    #[cfg(unix)]
    #[test]
    fn unreadable_or_malformed_report_refuses() {
        let _guard = crate::test_support::SUBPROCESS_MUTEX
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let scratch = tempfile::tempdir().unwrap();
        let mut config = fake_config(scratch.path());
        let silent = scratch.path().join("gitleaks-silent");
        fake_tool(
            &silent,
            "#!/bin/sh\nif [ \"$1\" = version ]; then echo 8.30.1; fi\nexit 0\n",
        );
        config.gitleaks_bin = silent;
        let result = tree(vec![file("a.txt", "x")]);
        let error = evaluate(&config, &[], &result).unwrap_err();
        assert!(error.contains("report unreadable"), "{error}");

        let malformed = scratch.path().join("gitleaks-malformed");
        fake_tool(
            &malformed,
            concat!(
                "#!/bin/sh\n",
                "if [ \"$1\" = version ]; then echo 8.30.1; exit 0; fi\n",
                "while [ $# -gt 0 ]; do\n",
                "  if [ \"$1\" = --report-path ]; then report=$2; fi\n",
                "  shift\ndone\n",
                "echo 'not json' > \"$report\"\nexit 0\n",
            ),
        );
        config.gitleaks_bin = malformed;
        let error = evaluate(&config, &[], &result).unwrap_err();
        assert!(error.contains("report malformed"), "{error}");
    }

    #[cfg(unix)]
    fn passing_gitleaks(scratch: &Path) -> PathBuf {
        let bin = scratch.join("gitleaks-pass");
        fake_tool(
            &bin,
            concat!(
                "#!/bin/sh\n",
                "if [ \"$1\" = version ]; then echo 8.30.1; exit 0; fi\n",
                "while [ $# -gt 0 ]; do\n",
                "  if [ \"$1\" = --report-path ]; then report=$2; fi\n",
                "  shift\ndone\n",
                "echo '[]' > \"$report\"\nexit 0\n",
            ),
        );
        bin
    }

    #[cfg(unix)]
    #[test]
    fn cargo_delta_with_missing_cargo_deny_or_advisory_db_refuses() {
        let _guard = crate::test_support::SUBPROCESS_MUTEX
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let scratch = tempfile::tempdir().unwrap();
        let mut config = fake_config(scratch.path());
        config.gitleaks_bin = passing_gitleaks(scratch.path());
        let result = tree(vec![file("Cargo.toml", "[package]\nname = \"x\"\n")]);
        let error = evaluate(&config, &[], &result).unwrap_err();
        assert!(error.contains("cargo-deny"), "{error}");
        assert!(error.contains("unavailable"), "{error}");

        // Right binary, missing advisory database: still refused.
        let deny = scratch.path().join("cargo-deny");
        fake_tool(&deny, "#!/bin/sh\necho 'cargo-deny 0.18.9'\nexit 0\n");
        config.cargo_deny_bin = deny;
        let error = evaluate(&config, &[], &result).unwrap_err();
        assert!(error.contains("advisory database is missing"), "{error}");
    }

    #[cfg(unix)]
    #[test]
    fn advisory_db_identity_mismatch_refuses() {
        let _guard = crate::test_support::SUBPROCESS_MUTEX
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let scratch = tempfile::tempdir().unwrap();
        let db = git_fixture_repo(scratch.path(), "db");
        let error = verify_advisory_db(&db, ADVISORY_DB_COMMIT).unwrap_err();
        assert!(error.contains("not the pinned"), "{error}");

        let not_a_repo = scratch.path().join("plain");
        std::fs::create_dir(&not_a_repo).unwrap();
        let error = verify_advisory_db(&not_a_repo, ADVISORY_DB_COMMIT).unwrap_err();
        assert!(error.contains("identity cannot be verified"), "{error}");

        let absent = scratch.path().join("absent");
        let error = verify_advisory_db(&absent, ADVISORY_DB_COMMIT).unwrap_err();
        assert!(error.contains("advisory database is missing"), "{error}");
    }

    /// No Cargo delta: the dependency guard never runs, proven by a
    /// cargo-deny stub that would record (and fail) any invocation.
    #[cfg(unix)]
    #[test]
    fn non_cargo_delta_never_invokes_cargo_deny() {
        let _guard = crate::test_support::SUBPROCESS_MUTEX
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let scratch = tempfile::tempdir().unwrap();
        let mut config = fake_config(scratch.path());
        config.gitleaks_bin = passing_gitleaks(scratch.path());
        let trap = scratch.path().join("cargo-deny-trap");
        fake_tool(
            &trap,
            "#!/bin/sh\ntouch \"$(dirname \"$0\")/invoked\"\nexit 1\n",
        );
        config.cargo_deny_bin = trap;
        let result = tree(vec![file("docs/notes.md", "no manifests here")]);
        assert!(evaluate(&config, &[], &result).is_ok());
        assert!(!scratch.path().join("invoked").exists());
    }

    /// Advisory failures refuse naming the Cargo root, with content-free
    /// diagnostics, and a clean advisory run admits.
    #[cfg(unix)]
    #[test]
    fn cargo_deny_outcome_maps_to_admission_decision() {
        let _guard = crate::test_support::SUBPROCESS_MUTEX
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let scratch = tempfile::tempdir().unwrap();
        let mut config = fake_config(scratch.path());
        config.gitleaks_bin = passing_gitleaks(scratch.path());
        config.advisory_db = git_fixture_repo(scratch.path(), "pinned-db");
        config.advisory_db_commit = fixture_head(&config.advisory_db);
        let result = tree(vec![file(
            "Cargo.toml",
            "[package]\nname = \"x\"\nversion = \"0.0.0\"\n",
        )]);

        let failing = scratch.path().join("cargo-deny-fail");
        fake_tool(
            &failing,
            concat!(
                "#!/bin/sh\n",
                "if [ \"$1\" = --version ]; then echo 'cargo-deny 0.18.9'; exit 0; fi\n",
                "exit 1\n",
            ),
        );
        config.cargo_deny_bin = failing;
        let error = evaluate(&config, &[], &result).unwrap_err();
        assert!(
            error.contains("advisories failed for Cargo root"),
            "{error}"
        );

        let passing = scratch.path().join("cargo-deny-pass");
        fake_tool(
            &passing,
            concat!(
                "#!/bin/sh\n",
                "if [ \"$1\" = --version ]; then echo 'cargo-deny 0.18.9'; exit 0; fi\n",
                "exit 0\n",
            ),
        );
        config.cargo_deny_bin = passing;
        assert!(evaluate(&config, &[], &result).is_ok());
    }

    /// A one-commit git repository fixture.
    #[cfg(unix)]
    fn git_fixture_repo(scratch: &Path, name: &str) -> PathBuf {
        let db = scratch.join(name);
        std::fs::create_dir(&db).unwrap();
        let git = |args: &[&str]| {
            assert!(
                Command::new("git")
                    .arg("-C")
                    .arg(&db)
                    .args(args)
                    .env("GIT_CONFIG_NOSYSTEM", "1")
                    .env("HOME", scratch)
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .status()
                    .unwrap()
                    .success()
            );
        };
        git(&["init", "-q"]);
        std::fs::write(db.join("f"), "x").unwrap();
        git(&["add", "."]);
        git(&[
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@example.invalid",
            "commit",
            "-q",
            "-m",
            "x",
        ]);
        db
    }

    #[cfg(unix)]
    fn fixture_head(repo: &Path) -> String {
        let output = Command::new("git")
            .arg("-C")
            .arg(repo)
            .args(["rev-parse", "HEAD"])
            .output()
            .unwrap();
        String::from_utf8(output.stdout).unwrap().trim().to_owned()
    }
}
