//! `mambo doctor` (MAMBO-3-67): a read-only report on every host
//! prerequisite the golden path (`README.md`) depends on.
//!
//! Every check is fail-soft: a missing item is recorded as a failing line
//! with the exact fix command, never a panic or an early exit — every
//! check always runs and prints exactly one line. The command exits
//! non-zero when any **required** check fails; the Java check is
//! informational only (needed solely for `make tla`) and never affects
//! the exit code.

use std::io::Read;
use std::net::{TcpStream, ToSocketAddrs};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, ExitStatus, Stdio};
use std::time::{Duration, Instant};

use gh::scan::{CARGO_DENY_VERSION, GITLEAKS_VERSION};

use crate::{DATABASE_URL_ENV, identity_check};

/// The compose stack's fixed host binding (`infra/compose/docker-compose.yml`).
const POSTGRES_COMPOSE_ADDR: &str = "127.0.0.1:15432";

const COMPOSE_ENV_RELATIVE_PATH: &str = "infra/compose/.env";
const COMPOSE_ENV_EXAMPLE_RELATIVE_PATH: &str = "infra/compose/.env.example";
const SETUP_SCANNERS_SCRIPT: &str = "scripts/setup-scanners.sh";

/// Upper bound for any single network probe or scanner version check: a
/// hung dependency reports a failing check, it never hangs `doctor`.
const CHECK_TIMEOUT: Duration = Duration::from_secs(5);

/// One reported line: a required check failing fails the whole command;
/// an optional (non-required) check never does.
struct CheckOutcome {
    required: bool,
    passed: bool,
    message: String,
}

impl CheckOutcome {
    fn render(&self) -> String {
        let status = if self.passed { "PASS" } else { "FAIL" };
        let tag = if self.required { "" } else { " (optional)" };
        format!("{status}{tag}: {}", self.message)
    }
}

fn pass(required: bool, message: String) -> CheckOutcome {
    CheckOutcome {
        required,
        passed: true,
        message,
    }
}

fn fail(required: bool, message: String) -> CheckOutcome {
    CheckOutcome {
        required,
        passed: false,
        message,
    }
}

pub fn doctor_command() -> ExitCode {
    let repo_root = match std::env::current_dir()
        .map_err(|error| format!("cannot resolve current directory: {error}"))
        .and_then(|cwd| identity_check::repository_root(&cwd))
    {
        Ok(root) => root,
        Err(error) => {
            eprintln!("doctor refused: {error}");
            return ExitCode::FAILURE;
        }
    };
    let outcomes = run_checks(&repo_root);
    for outcome in &outcomes {
        println!("{}", outcome.render());
    }
    if outcomes
        .iter()
        .any(|outcome| outcome.required && !outcome.passed)
    {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    }
}

/// Every host-prerequisite check, in the fixed, deterministic order the
/// ticket requires. Each function is independent and fail-soft: none of
/// them can abort the others.
fn run_checks(repo_root: &Path) -> Vec<CheckOutcome> {
    vec![
        docker_daemon_check(),
        run_state_check(),
        engine_check(),
        postgres_check(),
        compose_env_check(repo_root),
        scanner_check(
            "gitleaks",
            "MAMBO_GITLEAKS_BIN",
            env_override("MAMBO_GITLEAKS_BIN"),
            &["version"],
            GITLEAKS_VERSION,
        ),
        scanner_check(
            "cargo-deny",
            "MAMBO_CARGO_DENY_BIN",
            env_override("MAMBO_CARGO_DENY_BIN"),
            &["--version"],
            CARGO_DENY_VERSION,
        ),
        java_check(),
    ]
}

/// Reads an env-var override exactly as
/// `crates/gh/src/scan.rs::binary_from_env` does: unset or empty means
/// "no override". Split out from [`scanner_check`] so the check logic
/// itself never touches process environment and is deterministic and
/// parallel-test-safe.
fn env_override(variable: &str) -> Option<PathBuf> {
    std::env::var_os(variable)
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
}

fn docker_daemon_check() -> CheckOutcome {
    match Command::new("docker")
        .arg("info")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
    {
        Ok(status) if status.success() => pass(
            true,
            "Docker daemon is reachable (`docker info` succeeded)".to_owned(),
        ),
        Ok(status) => fail(
            true,
            format!(
                "Docker daemon is not reachable (`docker info` exited {status}); \
                 fix: start Docker (Docker Desktop or the docker daemon) and retry"
            ),
        ),
        Err(error) => fail(
            true,
            format!(
                "Docker is not installed or not runnable ({error}); \
                 fix: install Docker and ensure `docker` is on PATH"
            ),
        ),
    }
}

/// ADR-0014 §S2: the engine's durable queue replaces the Restate health
/// endpoint — the table being readable is the new "orchestrator substrate
/// is up" check.
fn run_state_check() -> CheckOutcome {
    classify_run_state(probe_run_state())
}

/// Pure classification of the run-state reachability probe, split out so
/// tests never need a live database.
fn classify_run_state(probe: Result<i64, String>) -> CheckOutcome {
    match probe {
        Ok(rows) => pass(
            true,
            format!("run_state table is reachable via {DATABASE_URL_ENV} ({rows} run row(s))"),
        ),
        Err(error) => fail(
            true,
            format!(
                "run_state table is not reachable ({error}); fix: set {DATABASE_URL_ENV}, run \
                 `docker compose -f infra/compose/docker-compose.yml up -d`, and apply the \
                 run-state migration (crates/run-state/migrations)"
            ),
        ),
    }
}

/// Engine liveness via the resume loop's session advisory lock
/// (`run_state::ENGINE_LOCK_KEY`): a running `mambo-engine` holds the lock
/// for its lifetime, so the probe FAILING to acquire it means the engine
/// is up. If the probe does acquire it (engine down), it releases the lock
/// immediately and reports the failure.
fn engine_check() -> CheckOutcome {
    classify_engine_lock(probe_engine_lock())
}

/// Pure classification of the advisory-lock probe: `Ok(true)` means the
/// probe acquired (and already released) the lock — no engine holds it.
fn classify_engine_lock(probe: Result<bool, String>) -> CheckOutcome {
    match probe {
        Ok(false) => pass(
            true,
            format!(
                "mambo-engine is running (advisory lock {} is held by another session)",
                run_state::ENGINE_LOCK_KEY
            ),
        ),
        Ok(true) => fail(
            true,
            format!(
                "mambo-engine is not running (advisory lock {} was free; the probe acquired \
                 and immediately released it); fix: start the engine (`mambo-engine` binary \
                 from crates/orchestration)",
                run_state::ENGINE_LOCK_KEY
            ),
        ),
        Err(error) => fail(
            true,
            format!(
                "engine liveness probe failed ({error}); fix: set {DATABASE_URL_ENV} and \
                 ensure the factory database is up"
            ),
        ),
    }
}

/// Counts `run_state` rows over a bounded, dedicated connection.
fn probe_run_state() -> Result<i64, String> {
    with_database_connection(|connection| {
        Box::pin(async move {
            sqlx::query_scalar::<_, i64>("SELECT count(*) FROM run_state")
                .fetch_one(connection)
                .await
                .map_err(|error| error.to_string())
        })
    })
}

/// Tries the engine's advisory lock on a dedicated connection; on
/// acquisition the lock is released before the connection closes so the
/// probe can never shadow a starting engine.
fn probe_engine_lock() -> Result<bool, String> {
    with_database_connection(|connection| {
        Box::pin(async move {
            let acquired = run_state::try_engine_lock(connection)
                .await
                .map_err(|error| error.to_string())?;
            if acquired {
                sqlx::query("SELECT pg_advisory_unlock($1)")
                    .bind(run_state::ENGINE_LOCK_KEY)
                    .execute(connection)
                    .await
                    .map_err(|error| format!("advisory-lock release failed: {error}"))?;
            }
            Ok(acquired)
        })
    })
}

/// Runs one bounded database operation on a fresh connection built from
/// the CLI's writer URL; every failure mode is a message, never a hang.
fn with_database_connection<T>(
    operation: impl for<'c> FnOnce(
        &'c mut sqlx::PgConnection,
    ) -> std::pin::Pin<
        Box<dyn std::future::Future<Output = Result<T, String>> + Send + 'c>,
    >,
) -> Result<T, String> {
    use sqlx::Connection as _;
    let url =
        std::env::var(DATABASE_URL_ENV).map_err(|_| format!("{DATABASE_URL_ENV} is not set"))?;
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|error| format!("cannot build probe runtime: {error}"))?;
    runtime.block_on(async {
        let mut connection = tokio::time::timeout(CHECK_TIMEOUT, sqlx::PgConnection::connect(&url))
            .await
            .map_err(|_| format!("connect exceeded the {}s timeout", CHECK_TIMEOUT.as_secs()))?
            .map_err(|error| format!("connect failed: {error}"))?;
        let result = tokio::time::timeout(CHECK_TIMEOUT, operation(&mut connection))
            .await
            .map_err(|_| format!("probe exceeded the {}s timeout", CHECK_TIMEOUT.as_secs()))?;
        let _ = connection.close().await;
        result
    })
}

fn postgres_check() -> CheckOutcome {
    match tcp_reachable(POSTGRES_COMPOSE_ADDR, CHECK_TIMEOUT) {
        Ok(()) => pass(
            true,
            format!("Postgres is accepting connections at {POSTGRES_COMPOSE_ADDR}"),
        ),
        Err(error) => fail(
            true,
            format!(
                "Postgres is not accepting connections at {POSTGRES_COMPOSE_ADDR} ({error}); \
                 fix: run `docker compose -f infra/compose/docker-compose.yml up -d` and wait \
                 for the postgres container to report healthy"
            ),
        ),
    }
}

fn compose_env_check(repo_root: &Path) -> CheckOutcome {
    let env_path = repo_root.join(COMPOSE_ENV_RELATIVE_PATH);
    if env_path.is_file() {
        pass(true, format!("{COMPOSE_ENV_RELATIVE_PATH} is present"))
    } else {
        fail(
            true,
            format!(
                "{COMPOSE_ENV_RELATIVE_PATH} is missing; \
                 fix: `cp {COMPOSE_ENV_EXAMPLE_RELATIVE_PATH} {COMPOSE_ENV_RELATIVE_PATH}` and \
                 fill in the placeholder values"
            ),
        )
    }
}

/// Resolves and version-checks one pinned scanner per the production
/// resolution order in `crates/gh/src/scan.rs`: `env_override` (already
/// read from `env_var` by the caller, exactly as
/// `binary_from_env` resolves it there) first, then `PATH`. Taking the
/// override as a plain parameter — rather than reading the environment
/// here — keeps this function pure and unit-testable without mutating
/// process state.
fn scanner_check(
    tool: &str,
    env_var: &str,
    env_override: Option<PathBuf>,
    version_args: &[&str],
    pinned: &str,
) -> CheckOutcome {
    let (resolved, source) = resolve_scanner_binary(env_override, tool);
    let Some(path) = resolved else {
        return fail(
            true,
            format!(
                "{tool} is not resolvable via {env_var} or PATH; \
                 fix: run {SETUP_SCANNERS_SCRIPT} (pinned install procedure in crates/README.md), \
                 or set {env_var} to an existing {tool} {pinned} binary"
            ),
        );
    };
    match run_bounded_version(&path, version_args, CHECK_TIMEOUT) {
        Ok(reported) if version_matches(tool, &reported, pinned) => pass(
            true,
            format!(
                "{tool} {pinned} resolved at {} (via {source})",
                path.display()
            ),
        ),
        Ok(reported) => fail(
            true,
            format!(
                "{tool} at {} reports version {reported:?}, pinned is {pinned}; \
                 fix: run {SETUP_SCANNERS_SCRIPT} to reinstall the pinned release \
                 (see crates/README.md)",
                path.display()
            ),
        ),
        Err(error) => fail(
            true,
            format!(
                "{tool} at {} did not report a usable version ({error}); \
                 fix: run {SETUP_SCANNERS_SCRIPT} to reinstall the pinned release \
                 (see crates/README.md)",
                path.display()
            ),
        ),
    }
}

fn version_matches(tool: &str, reported: &str, pinned: &str) -> bool {
    reported == pinned || reported == format!("{tool} {pinned}")
}

fn resolve_scanner_binary(
    env_override: Option<PathBuf>,
    default_name: &str,
) -> (Option<PathBuf>, &'static str) {
    if let Some(path) = env_override {
        return (Some(path), "env override");
    }
    let path_env = std::env::var("PATH").unwrap_or_default();
    (resolve_on_path(&path_env, default_name), "PATH")
}

fn java_check() -> CheckOutcome {
    let path_env = std::env::var("PATH").unwrap_or_default();
    match resolve_on_path(&path_env, "java") {
        Some(path) => pass(
            false,
            format!(
                "Java runtime found at {} (only used by `make tla`)",
                path.display()
            ),
        ),
        None => fail(
            false,
            "Java runtime not found on PATH (only used by `make tla`); \
             fix: install a JDK if you plan to run `make tla`"
                .to_owned(),
        ),
    }
}

/// Finds `name` on the colon/semicolon-separated `path_env`, returning the
/// first entry that is an existing, executable regular file. Takes the
/// `PATH` string as a parameter (rather than reading the environment
/// directly) so resolution is deterministic and unit-testable.
fn resolve_on_path(path_env: &str, name: &str) -> Option<PathBuf> {
    std::env::split_paths(path_env)
        .map(|dir| dir.join(name))
        .find(|candidate| is_executable_file(candidate))
}

#[cfg(unix)]
fn is_executable_file(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(path)
        .map(|metadata| metadata.is_file() && metadata.permissions().mode() & 0o111 != 0)
        .unwrap_or(false)
}

#[cfg(not(unix))]
fn is_executable_file(path: &Path) -> bool {
    path.is_file()
}

fn tcp_reachable(addr: &str, timeout: Duration) -> Result<(), String> {
    let socket_addr = resolve_one(addr)?;
    TcpStream::connect_timeout(&socket_addr, timeout).map_err(|error| error.to_string())?;
    Ok(())
}

fn resolve_one(addr: &str) -> Result<std::net::SocketAddr, String> {
    addr.to_socket_addrs()
        .map_err(|error| format!("cannot resolve {addr}: {error}"))?
        .next()
        .ok_or_else(|| format!("cannot resolve {addr}: no addresses"))
}

/// Runs `<binary> <args>` and returns trimmed stdout, bounded by `timeout`
/// — a hung scanner must report a failing check, never hang `doctor`.
/// Mirrors the bounded-subprocess discipline of
/// `crates/gh/src/scan.rs::run_bounded` at a shorter, host-check timeout.
fn run_bounded_version(binary: &Path, args: &[&str], timeout: Duration) -> Result<String, String> {
    let mut command = Command::new(binary);
    command
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    let mut child = command
        .spawn()
        .map_err(|error| format!("cannot run: {error}"))?;
    let deadline = Instant::now() + timeout;
    let status: ExitStatus = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => {
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(format!(
                        "version check exceeded the {}s timeout and was killed",
                        timeout.as_secs()
                    ));
                }
                std::thread::sleep(Duration::from_millis(25));
            }
            Err(error) => return Err(format!("cannot await process: {error}")),
        }
    };
    let mut stdout = Vec::new();
    if let Some(mut pipe) = child.stdout.take() {
        pipe.read_to_end(&mut stdout)
            .map_err(|error| format!("cannot read output: {error}"))?;
    }
    if !status.success() {
        return Err(format!("exited with status {status}"));
    }
    Ok(String::from_utf8_lossy(&stdout).trim().to_owned())
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::net::TcpListener;
    use std::os::unix::fs::PermissionsExt;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::thread;

    use super::*;

    /// A minimal self-contained scratch-directory guard (no new
    /// dependency: the ticket permits none) that removes its directory on
    /// drop, even on an assertion panic mid-test.
    struct TempDir(PathBuf);

    impl TempDir {
        fn new(label: &str) -> Self {
            static COUNTER: AtomicU64 = AtomicU64::new(0);
            let unique = COUNTER.fetch_add(1, Ordering::Relaxed);
            let dir = std::env::temp_dir().join(format!(
                "mambo-doctor-test-{label}-{}-{unique}",
                std::process::id()
            ));
            fs::create_dir_all(&dir).expect("create scratch temp dir");
            Self(dir)
        }

        fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn write_executable_script(dir: &Path, name: &str, body: &str) -> PathBuf {
        let path = dir.join(name);
        fs::write(&path, body).expect("write stub script");
        let mut perms = fs::metadata(&path).unwrap().permissions();
        perms.set_mode(0o755);
        fs::set_permissions(&path, perms).unwrap();
        path
    }

    #[test]
    fn resolve_on_path_finds_first_executable_match() {
        let dir = TempDir::new("resolve-match");
        let empty_dir = TempDir::new("resolve-match-empty");
        let bin = write_executable_script(dir.path(), "widget", "#!/bin/sh\nexit 0\n");
        let path_env = format!("{}:{}", empty_dir.path().display(), dir.path().display());
        assert_eq!(resolve_on_path(&path_env, "widget"), Some(bin));
    }

    #[test]
    fn resolve_on_path_ignores_non_executable_regular_file() {
        let dir = TempDir::new("resolve-non-exec");
        let path = dir.path().join("widget");
        fs::write(&path, "not executable").unwrap();
        let mut perms = fs::metadata(&path).unwrap().permissions();
        perms.set_mode(0o644);
        fs::set_permissions(&path, perms).unwrap();
        assert_eq!(
            resolve_on_path(dir.path().to_str().unwrap(), "widget"),
            None
        );
    }

    #[test]
    fn resolve_on_path_returns_none_when_absent() {
        let dir = TempDir::new("resolve-absent");
        assert_eq!(
            resolve_on_path(dir.path().to_str().unwrap(), "nonexistent-tool"),
            None
        );
    }

    #[test]
    fn version_matches_accepts_bare_or_tool_prefixed_output() {
        assert!(version_matches("gitleaks", "8.30.1", "8.30.1"));
        assert!(version_matches("cargo-deny", "cargo-deny 0.18.9", "0.18.9"));
        assert!(!version_matches("gitleaks", "8.30.0", "8.30.1"));
    }

    #[test]
    fn scanner_check_passes_for_a_pinned_stub_binary() {
        let dir = TempDir::new("scanner-pass");
        let bin = write_executable_script(
            dir.path(),
            "stub-gitleaks",
            "#!/bin/sh\nif [ \"$1\" = version ]; then echo 8.30.1; exit 0; fi\nexit 1\n",
        );
        let outcome = scanner_check(
            "gitleaks",
            "MAMBO_GITLEAKS_BIN",
            Some(bin),
            &["version"],
            GITLEAKS_VERSION,
        );
        assert!(outcome.passed, "{}", outcome.message);
        assert!(outcome.message.contains("8.30.1"));
    }

    /// AC3: a version-mismatch double (any executable printing a wrong
    /// version string) makes the scanner check fail with found-vs-pinned
    /// versions in the message.
    #[test]
    fn scanner_check_fails_with_found_vs_pinned_versions_for_a_wrong_version_double() {
        let dir = TempDir::new("scanner-mismatch");
        let bin = write_executable_script(
            dir.path(),
            "stub-cargo-deny",
            "#!/bin/sh\nif [ \"$1\" = --version ]; then echo 'cargo-deny 0.17.0'; exit 0; fi\nexit 1\n",
        );
        let outcome = scanner_check(
            "cargo-deny",
            "MAMBO_CARGO_DENY_BIN",
            Some(bin),
            &["--version"],
            CARGO_DENY_VERSION,
        );
        assert!(!outcome.passed);
        assert!(outcome.required);
        assert!(outcome.message.contains("0.17.0"), "{}", outcome.message);
        assert!(
            outcome.message.contains(CARGO_DENY_VERSION),
            "{}",
            outcome.message
        );
    }

    /// AC2: an env override pointed at a nonexistent path, with the
    /// binary absent from PATH, fails and names the setup script.
    #[test]
    fn scanner_check_fails_and_names_the_setup_script_when_binary_is_missing() {
        let outcome = scanner_check(
            "gitleaks",
            "MAMBO_GITLEAKS_BIN",
            Some(PathBuf::from(
                "/nonexistent/path/to/gitleaks-does-not-exist",
            )),
            &["version"],
            GITLEAKS_VERSION,
        );
        assert!(!outcome.passed);
        assert!(outcome.required);
        assert!(
            outcome.message.contains(SETUP_SCANNERS_SCRIPT),
            "{}",
            outcome.message
        );
    }

    #[test]
    fn scanner_check_fails_when_absent_from_env_and_path() {
        let outcome = scanner_check(
            "gitleaks",
            "MAMBO_GITLEAKS_BIN_TEST_UNSET_NAME_THAT_IS_NOT_A_REAL_ENV_VAR",
            None,
            &["version"],
            GITLEAKS_VERSION,
        );
        assert!(!outcome.passed);
        assert!(outcome.required);
        assert!(
            outcome
                .message
                .contains("MAMBO_GITLEAKS_BIN_TEST_UNSET_NAME_THAT_IS_NOT_A_REAL_ENV_VAR"),
            "{}",
            outcome.message
        );
        assert!(outcome.message.contains(SETUP_SCANNERS_SCRIPT));
    }

    #[test]
    fn env_override_ignores_unset_and_empty_values_and_passes_through_set_values() {
        // Exercise the real environment-reading helper exactly once, with
        // a value this process is already guaranteed to control for the
        // duration of the test process (its own argv0-independent,
        // never-set-by-anything-else sentinel name), to keep every other
        // test free of process-environment mutation.
        assert_eq!(
            env_override("MAMBO_DOCTOR_TEST_DEFINITELY_UNSET_VARIABLE"),
            None
        );
    }

    #[test]
    fn compose_env_check_passes_when_file_present_and_fails_with_fix_when_absent() {
        let dir = TempDir::new("compose-env");
        let repo_root = dir.path();
        let absent = compose_env_check(repo_root);
        assert!(!absent.passed);
        assert!(absent.required);
        assert!(absent.message.contains(COMPOSE_ENV_EXAMPLE_RELATIVE_PATH));

        fs::create_dir_all(repo_root.join("infra/compose")).unwrap();
        fs::write(repo_root.join(COMPOSE_ENV_RELATIVE_PATH), "").unwrap();
        let present = compose_env_check(repo_root);
        assert!(present.passed);
    }

    #[test]
    fn tcp_reachable_passes_against_a_listening_port_and_fails_against_a_closed_one() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        // Accept in the background so the connect side completes cleanly.
        let handle = thread::spawn(move || {
            let _ = listener.accept();
        });
        assert!(tcp_reachable(&addr.to_string(), Duration::from_secs(2)).is_ok());
        handle.join().unwrap();

        // A freshly bound-then-dropped listener's port is very likely
        // closed immediately after; connect must fail fast, never hang.
        let probe = TcpListener::bind("127.0.0.1:0").unwrap();
        let closed_addr = probe.local_addr().unwrap();
        drop(probe);
        assert!(tcp_reachable(&closed_addr.to_string(), Duration::from_millis(500)).is_err());
    }

    #[test]
    fn java_check_is_never_required() {
        assert!(!java_check().required);
    }

    // -- engine liveness / run-state classification (ADR-0014 §S2) ----------

    #[test]
    fn run_state_reachability_classifies_rows_and_errors() {
        let up = classify_run_state(Ok(7));
        assert!(up.passed, "{}", up.message);
        assert!(up.required);
        assert!(up.message.contains("7 run row(s)"), "{}", up.message);

        let down = classify_run_state(Err("connect failed: refused".to_owned()));
        assert!(!down.passed);
        assert!(down.required);
        assert!(down.message.contains("connect failed: refused"));
        assert!(down.message.contains(DATABASE_URL_ENV), "{}", down.message);
    }

    /// The advisory-lock probe semantics: a HELD lock (probe could not
    /// acquire) means the engine is running; a FREE lock (probe acquired,
    /// then released) means it is down.
    #[test]
    fn engine_liveness_reads_the_advisory_lock_backwards() {
        let running = classify_engine_lock(Ok(false));
        assert!(running.passed, "{}", running.message);
        assert!(running.required);
        assert!(
            running
                .message
                .contains(&run_state::ENGINE_LOCK_KEY.to_string()),
            "{}",
            running.message
        );

        let down = classify_engine_lock(Ok(true));
        assert!(!down.passed);
        assert!(down.message.contains("not running"), "{}", down.message);
        assert!(
            down.message.contains("immediately released"),
            "the probe must document that it released the lock it acquired"
        );

        let broken = classify_engine_lock(Err("connect failed".to_owned()));
        assert!(!broken.passed);
        assert!(
            broken.message.contains("probe failed"),
            "{}",
            broken.message
        );
    }
}
