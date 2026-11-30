//! Boot regression for the compiled `backup` binary (discovery §11,
//! following the SALSA-3-16 E3-08 precedent and the alerter boot suite):
//! the readiness marker must appear before any database contact, the
//! process must survive an unreachable database, each cycle must append
//! an honest `dump_failed` manifest record, and SIGTERM must remove the
//! marker. The marker lands under the test's `TMPDIR` — the same
//! derivation that yields `/tmp/backup-ready` in the container.
//!
//! Fully offline: loopback port 1 refuses immediately and the hermetic
//! child environment carries no `PATH`, so no database or client tool is
//! ever reached.

mod common;

use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use common::scratch_dir;

/// Placeholder admin endpoint: parses as a PostgreSQL URL but points at
/// loopback port 1, which nothing listens on. Never logged verbatim.
const UNREACHABLE_ADMIN_URL: &str = "postgresql://postgres:boot-probe@127.0.0.1:1/void";

const BOOT_DEADLINE: Duration = Duration::from_secs(30);
const POLL_INTERVAL: Duration = Duration::from_millis(50);

/// Kills and reaps the backup child on every exit path.
struct ChildGuard(Child);

impl Drop for ChildGuard {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn spawn_backup(dir: &std::path::Path, interval_secs: &str) -> ChildGuard {
    let backups = dir.join("backups");
    std::fs::create_dir_all(&backups).expect("create backup dir");
    let child = Command::new(env!("CARGO_BIN_EXE_backup"))
        .env_clear()
        .env("SALSA_BACKUP_ADMIN_DATABASE_URL", UNREACHABLE_ADMIN_URL)
        .env("SALSA_BACKUP_DIR", backups.as_os_str())
        .env("SALSA_BACKUP_INTERVAL_SECS", interval_secs)
        .env("SALSA_BACKUP_COMMAND_TIMEOUT_SECS", "5")
        // The marker derivation honors TMPDIR (the container default is
        // /tmp/backup-ready); each test isolates its own marker.
        .env("TMPDIR", dir.as_os_str())
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn the compiled backup binary");
    ChildGuard(child)
}

fn await_marker(guard: &mut ChildGuard, marker: &std::path::Path) {
    let deadline = Instant::now() + BOOT_DEADLINE;
    loop {
        if let Some(status) = guard.0.try_wait().expect("poll the backup child") {
            panic!("backup exited during startup (status: {status})");
        }
        if marker.exists() {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "backup did not write its readiness marker within {BOOT_DEADLINE:?}"
        );
        std::thread::sleep(POLL_INTERVAL);
    }
}

#[test]
fn compiled_binary_boots_offline_and_sigterm_removes_the_marker() {
    let dir = scratch_dir("backup-boot-marker");
    let marker = dir.join("backup-ready");
    // A stale marker from a previous unclean shutdown must be removed
    // before initialization and only re-created once boot completes.
    std::fs::write(&marker, b"stale\n").expect("plant a stale marker");
    // A long interval: this test proves boot and shutdown, not cycles.
    let mut guard = spawn_backup(&dir, "3600");
    let deadline = Instant::now() + BOOT_DEADLINE;
    loop {
        if let Some(status) = guard.0.try_wait().expect("poll the backup child") {
            panic!("backup exited during startup (status: {status})");
        }
        if std::fs::read(&marker).is_ok_and(|contents| contents == b"ready\n") {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "the stale marker was not replaced by the boot-written one \
             within {BOOT_DEADLINE:?}"
        );
        std::thread::sleep(POLL_INTERVAL);
    }

    // Still running after the marker appears (no database panic).
    std::thread::sleep(Duration::from_millis(200));
    assert!(
        guard.0.try_wait().expect("poll").is_none(),
        "backup must keep running with an unreachable database"
    );

    // SIGTERM: graceful exit and marker removal.
    let status = Command::new("kill")
        .arg(guard.0.id().to_string())
        .status()
        .expect("send SIGTERM");
    assert!(status.success());
    let deadline = Instant::now() + BOOT_DEADLINE;
    let exit = loop {
        if let Some(exit) = guard.0.try_wait().expect("poll") {
            break exit;
        }
        assert!(
            Instant::now() < deadline,
            "backup did not exit on SIGTERM within {BOOT_DEADLINE:?}"
        );
        std::thread::sleep(POLL_INTERVAL);
    };
    assert!(exit.success(), "SIGTERM is a graceful shutdown: {exit}");
    assert!(
        !marker.exists(),
        "graceful shutdown must remove the readiness marker"
    );
}

#[test]
fn offline_cycles_append_honest_dump_failed_manifest_records() {
    let dir = scratch_dir("backup-boot-manifest");
    let manifest_path = dir.join("backups").join("manifest.jsonl");
    // A short interval so the first cycle completes within the deadline.
    let mut guard = spawn_backup(&dir, "1");
    await_marker(&mut guard, &dir.join("backup-ready"));

    let deadline = Instant::now() + BOOT_DEADLINE;
    let record: serde_json::Value = loop {
        let contents = std::fs::read_to_string(&manifest_path).unwrap_or_default();
        if let Some(line) = contents.lines().next() {
            break serde_json::from_str(line).expect("manifest lines are complete JSON");
        }
        assert!(
            Instant::now() < deadline,
            "no manifest record appeared within {BOOT_DEADLINE:?}"
        );
        std::thread::sleep(POLL_INTERVAL);
    };
    assert_eq!(record["schema"], "salsa-backup-manifest.v1");
    assert_eq!(record["status"], "dump_failed");
    assert_eq!(record["filename"], serde_json::Value::Null);
    assert_eq!(record["size_bytes"], serde_json::Value::Null);
    assert_eq!(record["sha256"], serde_json::Value::Null);
    let error = record["error"].as_str().expect("error is set");
    assert!(
        !error.contains("boot-probe"),
        "redacted diagnostics only: {error}"
    );
    // The honest failure never falsely asserts a fresh verified backup,
    // and the process stays up (healthy) regardless.
    assert!(
        guard.0.try_wait().expect("poll").is_none(),
        "backup must keep running across failed attempts"
    );
}
