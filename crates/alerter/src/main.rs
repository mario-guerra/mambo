//! The alerter binary (SALSA-3-20): boot per the SALSA-3-16 lesson — the
//! Tokio runtime exists before any SQLx resource — then one scheduled
//! check cycle at a time with delayed missed ticks, a readiness marker
//! written before the first database contact, and graceful marker removal
//! on SIGINT/SIGTERM. Every log line is secret-redacted.

use std::path::Path;

use alerter::channel::{self, AlertChannel};
use alerter::checks::{self, CycleInput};
use alerter::config::{Config, redact};
use alerter::state::Engine;
use chrono::Utc;
use serde_json::json;
use sqlx::PgPool;
use tokio::signal::unix::{SignalKind, signal};
use tokio::time::MissedTickBehavior;

fn main() -> std::process::ExitCode {
    // 1. Validated configuration; failures never echo a secret.
    let config = match Config::from_env() {
        Ok(config) => config,
        Err(error) => {
            eprintln!("alerter: configuration error: {error}");
            return std::process::ExitCode::FAILURE;
        }
    };

    // 2. Runtime before any runtime-sensitive resource (E3-08):
    // `connect_lazy` spawns a pool maintenance task and panics without a
    // Tokio reactor.
    let runtime = match tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(error) => {
            eprintln!("alerter: runtime construction failed: {}", error.kind());
            return std::process::ExitCode::FAILURE;
        }
    };

    let secrets = config
        .secrets()
        .iter()
        .map(|s| (*s).to_owned())
        .collect::<Vec<_>>();
    let fail = |message: &str| {
        let borrowed: Vec<&str> = secrets.iter().map(String::as_str).collect();
        eprintln!("alerter: {}", redact(message, &borrowed));
        std::process::ExitCode::FAILURE
    };

    // 3. Remove a stale readiness marker before initialization.
    let ready_marker = config.ready_marker_path();
    if let Err(error) = remove_marker(&ready_marker) {
        return fail(&format!("stale readiness marker removal failed: {error}"));
    }

    let (pool, boxed_channel, engine) = {
        let _runtime_context = runtime.enter();

        // 4. Journal replay and runtime-owned resources.
        for path in [&config.state_path, &config.alerts_path] {
            if let Some(parent) = path.parent()
                && let Err(error) = std::fs::create_dir_all(parent)
            {
                return fail(&format!("directory creation failed: {error}"));
            }
        }
        let engine = match Engine::from_journal(&config.state_path, config.reminder_secs) {
            Ok(engine) => engine,
            Err(error) => return fail(&format!("journal replay failed: {error}")),
        };
        let boxed_channel = match channel::build(&config) {
            Ok(boxed_channel) => boxed_channel,
            Err(error) => return fail(&format!("channel construction failed: {error}")),
        };
        let pool = match alerter::read_only_pool(&config.database_url) {
            Ok(pool) => pool,
            Err(error) => return fail(&format!("database pool construction failed: {error}")),
        };
        (pool, boxed_channel, engine)
    };

    // 5. Readiness marker before the first database call: "booted and
    // scheduling" is provable fully offline.
    if let Err(error) = std::fs::write(&ready_marker, b"ready\n") {
        return fail(&format!("readiness marker write failed: {error}"));
    }

    let outcome = runtime.block_on(run_loop(&config, &pool, boxed_channel.as_ref(), engine));

    // Graceful shutdown: remove the marker where possible.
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

async fn run_loop(
    config: &Config,
    pool: &PgPool,
    channel: &dyn AlertChannel,
    mut engine: Engine,
) -> Result<(), String> {
    let secrets = config.secrets();
    if engine.tainted {
        eprintln!(
            "alerter: journal history was malformed; suppression state \
             discarded — standing conditions will re-fire once"
        );
    }

    // MAMBO-5-05: the failed-invocation check queries Restate
    // introspection over HTTP; one client is reused across cycles.
    let http_client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(10))
        .build()
        .map_err(|error| format!("http client setup failed: {error}"))?;

    let mut interval = tokio::time::interval(std::time::Duration::from_secs(config.interval_secs));
    interval.set_missed_tick_behavior(MissedTickBehavior::Delay);
    let mut sigterm =
        signal(SignalKind::terminate()).map_err(|error| format!("signal setup failed: {error}"))?;
    let mut sigint =
        signal(SignalKind::interrupt()).map_err(|error| format!("signal setup failed: {error}"))?;

    let mut cycle: u64 = 0;
    loop {
        tokio::select! {
            _ = interval.tick() => {
                cycle += 1;
                run_cycle(cycle, config, pool, &http_client, channel, &mut engine, &secrets).await;
            }
            _ = sigterm.recv() => return Ok(()),
            _ = sigint.recv() => return Ok(()),
        }
    }
}

/// One scheduled cycle: run the five independent checks, assemble
/// observations, drive the durable state machine and delivery, and emit
/// exactly one secret-redacted structured JSON log line.
async fn run_cycle(
    cycle: u64,
    config: &Config,
    pool: &PgPool,
    http_client: &reqwest::Client,
    channel: &dyn AlertChannel,
    engine: &mut Engine,
    secrets: &[&str],
) {
    let now = Utc::now();
    let routing_table_path = config.routing_table_path();
    // The five checks are independent (§12.2); running the remote checks
    // concurrently bounds the cycle by the slowest check, not the sum.
    // The backup check is filesystem-only (SALSA-3-23 §9); the
    // failed-invocation check reads Restate introspection (MAMBO-5-05).
    let (chain, queue, spend, invocations, merge) = tokio::join!(
        checks::chain::run(pool),
        checks::queue::run(pool),
        checks::spend::run(pool, &routing_table_path),
        checks::invocations::run(http_client, &config.restate_admin_url),
        checks::merge::run(pool),
    );
    let backup = checks::backup::run(&config.backup_manifest_path, now);
    let input = CycleInput {
        chain: chain.map_err(|error| redact(&error, secrets)),
        queue: queue.map_err(|error| redact(&error, secrets)),
        spend: spend.map_err(|error| redact(&error, secrets)),
        backup: backup.map_err(|error| redact(&error, secrets)),
        invocations: invocations.map_err(|error| redact(&error, secrets)),
        merge: merge.map_err(|error| redact(&error, secrets)),
    };
    let assembled = checks::assemble(config, input);
    let report = engine.process(now, assembled.observations, channel).await;

    for warning in &report.warnings {
        eprintln!("alerter: {}", redact(warning, secrets));
    }
    let line = json!({
        "cycle": cycle,
        "at": now,
        "checks": {
            "chain": assembled.chain_status.as_str(),
            "queue": assembled.queue_status.as_str(),
            "spend": assembled.spend_status.as_str(),
            "backup": assembled.backup_status.as_str(),
            "invocations": assembled.invocations_status.as_str(),
            "merge": assembled.merge_status.as_str(),
        },
        "transitions": report.transitions,
        "channel": channel.kind().as_str(),
        "delivered": report.counts.failed == 0 && report.counts.pending == 0,
        "delivery": report.counts,
    });
    println!("{}", redact(&line.to_string(), secrets));
}
