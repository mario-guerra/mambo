//! The backup binary (SALSA-3-23): boot per the SALSA-3-16 lesson — the
//! Tokio runtime exists before any SQLx resource — then one backup
//! attempt per interval tick with delayed missed ticks, a readiness
//! marker written before the first database contact, and graceful marker
//! removal on SIGINT/SIGTERM. The marker means "booted and scheduling",
//! never "a fresh verified backup exists" — freshness is asserted by the
//! alerter's backup check, not by this healthcheck. Every log line is
//! secret-redacted.

use std::path::Path;

use backup::config::{Config, redact};
use backup::manifest::ManifestRecord;
use chrono::Utc;
use serde_json::json;
use tokio::signal::unix::{SignalKind, signal};
use tokio::time::MissedTickBehavior;

fn main() -> std::process::ExitCode {
    // 1. Validated configuration; failures never echo a secret.
    let config = match Config::from_env() {
        Ok(config) => config,
        Err(error) => {
            eprintln!("backup: configuration error: {error}");
            return std::process::ExitCode::FAILURE;
        }
    };

    // 2. Runtime before any runtime-sensitive resource (E3-08).
    let runtime = match tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(error) => {
            eprintln!("backup: runtime construction failed: {}", error.kind());
            return std::process::ExitCode::FAILURE;
        }
    };

    let secrets = config.secrets();
    let fail = |message: &str| {
        eprintln!("backup: {}", redact(message, &secrets));
        std::process::ExitCode::FAILURE
    };

    // 3. Remove a stale readiness marker before initialization.
    let ready_marker = config.ready_marker_path();
    if let Err(error) = remove_marker(&ready_marker) {
        return fail(&format!("stale readiness marker removal failed: {error}"));
    }

    // 4. The backup directory (the host bind mount) must be writable.
    if let Err(error) = std::fs::create_dir_all(&config.backup_dir) {
        return fail(&format!("backup directory creation failed: {error}"));
    }

    // 5. Readiness marker before the first database call: "booted and
    // scheduling" is provable fully offline.
    if let Err(error) = std::fs::write(&ready_marker, b"ready\n") {
        return fail(&format!("readiness marker write failed: {error}"));
    }

    let outcome = runtime.block_on(run_loop(&config));

    if let Err(error) = remove_marker(&ready_marker) {
        return fail(&format!("readiness marker removal failed: {error}"));
    }
    match outcome {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(message) => fail(&message),
    }
}

fn remove_marker(path: &Path) -> std::io::Result<()> {
    match std::fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error),
    }
}

async fn run_loop(config: &Config) -> Result<(), String> {
    let secrets = config.secrets();
    let mut interval = tokio::time::interval(std::time::Duration::from_secs(config.interval_secs));
    interval.set_missed_tick_behavior(MissedTickBehavior::Delay);
    let mut sigterm =
        signal(SignalKind::terminate()).map_err(|error| format!("signal setup failed: {error}"))?;
    let mut sigint =
        signal(SignalKind::interrupt()).map_err(|error| format!("signal setup failed: {error}"))?;

    // Attempts whose manifest append failed, re-recorded next cycle
    // (discovery §7.6): retention only ever counts recorded attempts.
    let mut unrecorded: Vec<ManifestRecord> = Vec::new();
    let mut cycle: u64 = 0;
    loop {
        tokio::select! {
            _ = interval.tick() => {
                cycle += 1;
                run_cycle(cycle, config, &mut unrecorded, &secrets).await;
            }
            _ = sigterm.recv() => return Ok(()),
            _ = sigint.recv() => return Ok(()),
        }
    }
}

/// One scheduled cycle: flush any unrecorded manifest lines, run one
/// attempt, and emit exactly one secret-redacted structured JSON line.
async fn run_cycle(
    cycle: u64,
    config: &Config,
    unrecorded: &mut Vec<ManifestRecord>,
    secrets: &[String],
) {
    let manifest_path = config.manifest_path();
    while let Some(record) = unrecorded.first() {
        if backup::manifest::append(&manifest_path, record).is_ok() {
            unrecorded.remove(0);
        } else {
            break;
        }
    }

    let outcome = backup::run_attempt(config).await;
    for warning in &outcome.warnings {
        eprintln!("backup: {}", redact(warning, secrets));
    }
    let line = json!({
        "cycle": cycle,
        "at": Utc::now(),
        "status": outcome.record.status.as_str(),
        "filename": outcome.record.filename,
        "size_bytes": outcome.record.size_bytes,
        "error": outcome.record.error,
        "recorded": outcome.recorded,
        "retention_deleted": outcome.deleted,
    });
    println!("{}", redact(&line.to_string(), secrets));
    if !outcome.recorded {
        unrecorded.push(outcome.record);
    }
}
