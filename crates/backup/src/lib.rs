//! Off-VM database backups with verified restore (SALSA-3-23): an
//! interval `pg_dump --format=custom` of the single `factory` database
//! (which holds every factory store, CAS artifacts included), restored
//! into a prefix-scoped scratch database and verified through the
//! `evidence::verify_chain` library seam before publication, with an
//! append-only `salsa-backup-manifest.v1` manifest consumed by the
//! alerter's backup-staleness check.
//!
//! Binding specification: `docs/reports/phase-3/SALSA-3-23-discovery.md`
//! §§4–13, architect-approved. The binary is read-only toward every
//! factory store: its only DDL targets are `salsa_backup_verify_*`
//! scratch databases behind a code-level guard.

pub mod config;
pub mod dump;
pub mod manifest;
pub mod retention;
pub mod scratch;

use std::future::Future;
use std::io::Read;
use std::path::{Path, PathBuf};

use chrono::Utc;
use sha2::{Digest, Sha256};
use uuid::Uuid;

use crate::config::Config;
use crate::manifest::ManifestRecord;

/// One attempt's result: the record (written to the manifest unless
/// `recorded` is false), retention deletions, and redactable warnings.
#[derive(Debug)]
pub struct AttemptOutcome {
    pub record: ManifestRecord,
    pub recorded: bool,
    pub deleted: Vec<String>,
    pub warnings: Vec<String>,
}

/// Streams SHA-256 over the persisted file bytes (discovery §7.2) and
/// returns `(hex digest, size)`.
///
/// # Errors
///
/// The underlying I/O error.
pub fn sha256_and_size(path: &Path) -> std::io::Result<(String, u64)> {
    let mut file = std::fs::File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0u8; 64 * 1024];
    let mut size: u64 = 0;
    loop {
        let read = file.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        size += read as u64;
        hasher.update(&buffer[..read]);
    }
    Ok((hex::encode(hasher.finalize()), size))
}

/// One full backup attempt with the production `pg_dump` step.
pub async fn run_attempt(config: &Config) -> AttemptOutcome {
    let params = match config.pg_params() {
        Ok(params) => params,
        Err(error) => {
            // Unreachable after Config validation; recorded honestly.
            return record_outcome(
                config,
                ManifestRecord::dump_failed(Utc::now(), format!("admin URL unusable: {error}")),
                Vec::new(),
            );
        }
    };
    run_attempt_with(config, |tmp_path: PathBuf| async move {
        dump::pg_dump(&params, &tmp_path).await
    })
    .await
}

/// The attempt pipeline with an injectable dump step (the production
/// path and the publication-ordering/corruption tests share everything
/// after the dump). Ordering per discovery §7: temp file → SHA-256 over
/// persisted bytes → scratch restore + verify → atomic rename → manifest
/// append → retention.
pub async fn run_attempt_with<D, F>(config: &Config, dumper: D) -> AttemptOutcome
where
    D: FnOnce(PathBuf) -> F,
    F: Future<Output = Result<(), String>>,
{
    let mut warnings = Vec::new();
    let command_timeout = std::time::Duration::from_secs(config.command_timeout_secs);

    // Crash-safe self-healing: drop any scratch database a previous
    // crash left behind. Failure here is a warning, not an attempt
    // failure — with the server down the dump leg fails honestly below.
    match scratch::admin_pool(&config.admin_database_url) {
        Ok(admin) => {
            match scratch::sweep(&admin).await {
                Ok(swept) if !swept.is_empty() => {
                    warnings.push(format!("swept leftover scratch databases: {swept:?}"));
                }
                Ok(_) => {}
                Err(error) => warnings.push(format!("scratch sweep failed: {error}")),
            }
            admin.close().await;
        }
        Err(error) => warnings.push(format!("scratch sweep skipped: {error}")),
    }

    let now = Utc::now();
    let final_name = format!(
        "factory-{}-{}.dump",
        now.format("%Y%m%dT%H%M%SZ"),
        Uuid::now_v7().simple()
    );
    let tmp_path = config.backup_dir.join(format!(".tmp-{final_name}"));

    // Dump leg, bounded; an elapsed timeout drops the future and the
    // kill_on_drop child with it.
    let dump_result = match tokio::time::timeout(command_timeout, dumper(tmp_path.clone())).await {
        Ok(result) => result,
        Err(_) => Err(format!(
            "pg_dump timed out after {}s",
            config.command_timeout_secs
        )),
    };
    if let Err(error) = dump_result {
        let _ = std::fs::remove_file(&tmp_path);
        return record_outcome(
            config,
            ManifestRecord::dump_failed(Utc::now(), error),
            warnings,
        );
    }

    // Digest and size from the persisted temp-file bytes.
    let (sha256, size_bytes) = match sha256_and_size(&tmp_path) {
        Ok(digest) => digest,
        Err(error) => {
            let _ = std::fs::remove_file(&tmp_path);
            return record_outcome(
                config,
                ManifestRecord::dump_failed(
                    Utc::now(),
                    format!("dump artifact unreadable: {error}"),
                ),
                warnings,
            );
        }
    };

    // Verification leg against the temp file.
    let verification = verify_dump(config, &tmp_path, command_timeout, &mut warnings).await;

    // Atomic publication: a file carrying a final name is complete.
    let final_path = config.backup_dir.join(&final_name);
    if let Err(error) = std::fs::rename(&tmp_path, &final_path) {
        let _ = std::fs::remove_file(&tmp_path);
        return record_outcome(
            config,
            ManifestRecord::dump_failed(Utc::now(), format!("dump publication failed: {error}")),
            warnings,
        );
    }

    let record = match verification {
        Ok(()) => ManifestRecord::verified(Utc::now(), final_name, size_bytes, sha256),
        Err(error) => {
            ManifestRecord::verification_failed(Utc::now(), final_name, size_bytes, sha256, error)
        }
    };
    record_outcome(config, record, warnings)
}

/// Scratch create → `pg_restore --exit-on-error` → `verify_chain` →
/// drop. The drop always runs; its failure is a warning (the next
/// cycle's sweep self-heals).
async fn verify_dump(
    config: &Config,
    dump_path: &Path,
    command_timeout: std::time::Duration,
    warnings: &mut Vec<String>,
) -> Result<(), String> {
    let name = scratch::scratch_name();
    let admin = scratch::admin_pool(&config.admin_database_url)
        .map_err(|error| format!("scratch admin pool failed: {error}"))?;
    if let Err(error) = scratch::create(&admin, &name).await {
        admin.close().await;
        return Err(error);
    }

    let params = config.pg_params().map_err(|error| error.to_string());
    let result = async {
        let params = params?;
        match tokio::time::timeout(command_timeout, dump::pg_restore(&params, &name, dump_path))
            .await
        {
            Ok(result) => result?,
            Err(_) => {
                return Err(format!(
                    "pg_restore timed out after {}s",
                    config.command_timeout_secs
                ));
            }
        }
        let scratch_url = scratch::retarget(&config.admin_database_url, &name)?;
        let pool = scratch::verification_pool(&scratch_url)?;
        let verdict = evidence::verify_chain(&pool)
            .await
            .map_err(|error| format!("chain verification failed on the restored copy: {error}"));
        pool.close().await;
        match verdict? {
            evidence::ChainVerification::Clean { .. } => Ok(()),
            evidence::ChainVerification::Broken(chain_break) => Err(format!(
                "restored copy has a broken evidence chain: seq {} {}",
                chain_break.seq,
                chain_break.reason.as_str()
            )),
        }
    }
    .await;

    if let Err(error) = scratch::drop(&admin, &name).await {
        warnings.push(format!("scratch drop failed (sweep will retry): {error}"));
    }
    admin.close().await;
    result
}

/// Appends the record (discovery §7.5/§7.6) and runs the retention pass
/// only when the record is durably recorded.
fn record_outcome(
    config: &Config,
    record: ManifestRecord,
    mut warnings: Vec<String>,
) -> AttemptOutcome {
    let manifest_path = config.manifest_path();
    let recorded = match manifest::append(&manifest_path, &record) {
        Ok(()) => true,
        Err(error) => {
            warnings.push(format!(
                "manifest append failed (will retry next cycle): {error}"
            ));
            false
        }
    };
    let deleted = if recorded {
        let (deleted, retention_warnings) =
            retention::enforce(&config.backup_dir, &manifest_path, config.retain_verified);
        warnings.extend(retention_warnings);
        deleted
    } else {
        Vec::new()
    };
    AttemptOutcome {
        record,
        recorded,
        deleted,
        warnings,
    }
}
