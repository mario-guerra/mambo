//! Boot regression for the compiled `alerter` binary (discovery §12.7,
//! following the SALSA-3-16 E3-08 precedent): the Tokio runtime must
//! exist before the lazily-connected read-only pool, the readiness
//! marker must appear before any database contact, SIGTERM must remove
//! it, and with the default local channel an unreachable database must
//! produce fired `check_failed:*` alert lines in `alerts.jsonl`.
//!
//! Fully offline: `connect_lazy` never dials at construction and
//! loopback port 1 refuses immediately, so no database is ever touched.

mod common;

use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use common::scratch_dir;

/// Placeholder database endpoint: parses as a PostgreSQL URL but points
/// at loopback port 1, which nothing listens on. Never logged verbatim.
const UNREACHABLE_DATABASE_URL: &str = "postgres://factory_boot_probe@127.0.0.1:1/void";

const BOOT_DEADLINE: Duration = Duration::from_secs(30);
const POLL_INTERVAL: Duration = Duration::from_millis(50);

/// Kills and reaps the alerter child on every exit path.
struct ChildGuard(Child);

impl Drop for ChildGuard {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn spawn_alerter(dir: &std::path::Path, interval_secs: &str) -> ChildGuard {
    let repository_root = concat!(env!("CARGO_MANIFEST_DIR"), "/../..");
    let child = Command::new(env!("CARGO_BIN_EXE_alerter"))
        .env_clear()
        .env("FACTORY_WRITER_DATABASE_URL", UNREACHABLE_DATABASE_URL)
        .env(
            "SALSA_ALERTER_ALERTS_PATH",
            dir.join("alerts.jsonl").as_os_str(),
        )
        .env(
            "SALSA_ALERTER_STATE_PATH",
            dir.join("state.jsonl").as_os_str(),
        )
        .env("SALSA_ALERTER_INTERVAL_SECS", interval_secs)
        .env("SALSA_ALERTER_CONFIG_ROOT", repository_root)
        // An absent manifest: the backup check deterministically fails
        // with check_failed:backup, keeping this suite fully offline.
        .env(
            "SALSA_ALERTER_BACKUP_MANIFEST_PATH",
            dir.join("backups/manifest.jsonl").as_os_str(),
        )
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn the compiled alerter binary");
    ChildGuard(child)
}

fn await_marker(guard: &mut ChildGuard, marker: &std::path::Path) {
    let deadline = Instant::now() + BOOT_DEADLINE;
    loop {
        if let Some(status) = guard.0.try_wait().expect("poll the alerter child") {
            panic!("alerter exited during startup (status: {status})");
        }
        if marker.exists() {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "alerter did not write its readiness marker within {BOOT_DEADLINE:?}"
        );
        std::thread::sleep(POLL_INTERVAL);
    }
}

#[test]
fn compiled_binary_boots_offline_and_sigterm_removes_the_marker() {
    let dir = scratch_dir("boot-marker");
    let marker = dir.join("alerter-ready");
    // A stale marker from a previous unclean shutdown must be removed
    // before initialization and only re-created once boot completes.
    std::fs::write(&marker, b"stale\n").expect("plant a stale marker");
    // A long interval: this test proves boot and shutdown, not cycles.
    let mut guard = spawn_alerter(&dir, "3600");
    // Poll for the boot-written contents: the stale marker is removed
    // before initialization and only re-created once boot completes.
    let deadline = Instant::now() + BOOT_DEADLINE;
    loop {
        if let Some(status) = guard.0.try_wait().expect("poll the alerter child") {
            panic!("alerter exited during startup (status: {status})");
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

    // Still running after the marker appears (lazy pool, no panic).
    std::thread::sleep(Duration::from_millis(200));
    assert!(
        guard.0.try_wait().expect("poll").is_none(),
        "alerter must keep running with an unreachable database"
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
            "alerter did not exit on SIGTERM within {BOOT_DEADLINE:?}"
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
fn local_default_channel_fires_check_failed_alerts_when_the_database_is_down() {
    let dir = scratch_dir("boot-local-fired");
    let alerts_path = dir.join("alerts.jsonl");
    // A short interval so the first cycles complete within the deadline.
    let mut guard = spawn_alerter(&dir, "1");
    await_marker(&mut guard, &dir.join("alerter-ready"));

    // All four checks fail — three against the unreachable database, the
    // backup check against its absent manifest — so the default local
    // channel must receive fired check_failed:* events.
    let deadline = Instant::now() + BOOT_DEADLINE;
    let lines: Vec<serde_json::Value> = loop {
        let contents = std::fs::read_to_string(&alerts_path).unwrap_or_default();
        let parsed: Vec<serde_json::Value> = contents
            .lines()
            .map(|line| serde_json::from_str(line).expect("sink lines are complete JSON"))
            .collect();
        if parsed.len() >= 4 {
            break parsed;
        }
        assert!(
            Instant::now() < deadline,
            "expected 4 fired alerts within {BOOT_DEADLINE:?}, saw {}",
            parsed.len()
        );
        std::thread::sleep(POLL_INTERVAL);
    };

    for check in ["chain", "queue", "spend", "backup"] {
        let event = lines
            .iter()
            .find(|line| line["condition"] == format!("check_failed:{check}"))
            .unwrap_or_else(|| panic!("missing fired check_failed:{check}"));
        assert_eq!(event["schema"], "salsa-alert.v1");
        assert_eq!(event["kind"], "fired");
        assert_eq!(event["check"], check);
        let error = event["detail"]["error"].as_str().expect("detail.error");
        assert!(
            !error.contains("127.0.0.1") && !error.contains("factory_boot_probe"),
            "redacted diagnostics only: {error}"
        );
    }

    // The journal records the same events as pending (and the sink's
    // acceptance acks them): the state/sink split of §12.4.
    let journal = std::fs::read_to_string(dir.join("state.jsonl")).unwrap();
    assert!(journal.contains("\"journal\":\"pending\""));
    assert!(journal.contains("\"journal\":\"ack\""));
}
