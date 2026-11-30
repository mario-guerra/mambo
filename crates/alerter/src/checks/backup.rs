//! Backup-staleness check (SALSA-3-23 discovery §9): reads the backup
//! manifest (`salsa-backup-manifest.v1`, a read-only mount of the host
//! backup directory) and derives `backup_stale` — no verified backup
//! newer than the configured maximum age — and
//! `backup_verification_failed` — the most recent attempt did not
//! verify. Filesystem-only: this check never opens a database
//! connection, and the alerter keeps writing nothing anywhere.
//!
//! The manifest is parsed with a deliberately local reader so the
//! alerter gains no dependency on the `backup` crate: the
//! `salsa-backup-manifest.v1` line format is the frozen contract between
//! the two binaries, not a shared Rust type.

use std::path::Path;

use chrono::{DateTime, Utc};
use serde::Deserialize;
use serde_json::json;

use crate::state::Observation;

/// The manifest schema this consumer understands. Lines carrying any
/// other schema are skipped (forward-compatibility discipline shared
/// with the producer).
const MANIFEST_SCHEMA: &str = "salsa-backup-manifest.v1";

/// The producer's `verified` status wire string.
const STATUS_VERIFIED: &str = "verified";

/// The local (consumer-side) manifest line reader.
#[derive(Debug, Deserialize)]
struct ManifestLine {
    schema: String,
    at: DateTime<Utc>,
    status: String,
    #[serde(default)]
    filename: Option<String>,
    #[serde(default)]
    error: Option<String>,
}

/// The newest manifest record, summarized for alert detail payloads.
#[derive(Debug, Clone, PartialEq)]
pub struct RecordSummary {
    pub at: DateTime<Utc>,
    pub status: String,
    pub filename: Option<String>,
    pub error: Option<String>,
}

/// One cycle's backup reading.
#[derive(Debug, Clone, PartialEq)]
pub struct BackupReading {
    /// The newest record of any status (manifest order: last line).
    pub newest: RecordSummary,
    /// When the newest `verified` record was written, if any exists.
    pub newest_verified_at: Option<DateTime<Utc>>,
    /// Age of that record against this cycle's clock, saturating at 0.
    pub newest_verified_age_secs: Option<u64>,
}

/// Reads the manifest and summarizes it against `now`. The returned
/// error string is unredacted — the caller redacts before use.
///
/// # Errors
///
/// A missing, unreadable, or zero-parseable manifest (all surface as
/// `check_failed:backup`: before the first backup cycle completes, the
/// absence of any manifest is itself an alertable state).
pub fn run(manifest_path: &Path, now: DateTime<Utc>) -> Result<BackupReading, String> {
    let contents = std::fs::read_to_string(manifest_path)
        .map_err(|error| format!("backup manifest unreadable: {error}"))?;
    let records: Vec<ManifestLine> = contents
        .lines()
        .filter_map(|line| serde_json::from_str::<ManifestLine>(line).ok())
        .filter(|record| record.schema == MANIFEST_SCHEMA)
        .collect();
    let newest = records
        .last()
        .ok_or_else(|| "backup manifest holds no parseable record".to_owned())?;
    let newest = RecordSummary {
        at: newest.at,
        status: newest.status.clone(),
        filename: newest.filename.clone(),
        error: newest.error.clone(),
    };
    let newest_verified_at = records
        .iter()
        .filter(|record| record.status == STATUS_VERIFIED)
        .map(|record| record.at)
        .max();
    let newest_verified_age_secs = newest_verified_at
        .map(|at| u64::try_from(now.signed_duration_since(at).num_seconds()).unwrap_or_default());
    Ok(BackupReading {
        newest,
        newest_verified_at,
        newest_verified_age_secs,
    })
}

/// Derives the two backup observations. `backup_stale` is active when no
/// verified backup exists at all or the newest one is strictly older
/// than `max_age_secs`; `backup_verification_failed` is active when the
/// most recent attempt (of any kind) did not verify.
#[must_use]
pub fn conditions(reading: &BackupReading, max_age_secs: u64) -> Vec<(String, Observation)> {
    let stale = match reading.newest_verified_age_secs {
        None => Observation::Active(json!({
            "reason": "no verified backup recorded",
            "max_age_secs": max_age_secs,
        })),
        Some(age_secs) if age_secs > max_age_secs => Observation::Active(json!({
            "newest_verified_at": reading.newest_verified_at,
            "age_secs": age_secs,
            "max_age_secs": max_age_secs,
        })),
        Some(_) => Observation::Inactive,
    };
    let verification = if reading.newest.status == STATUS_VERIFIED {
        Observation::Inactive
    } else {
        Observation::Active(json!({
            "at": reading.newest.at,
            "status": reading.newest.status,
            "filename": reading.newest.filename,
            "error": reading.newest.error,
        }))
    };
    vec![
        (crate::event::BACKUP_STALE.to_owned(), stale),
        (
            crate::event::BACKUP_VERIFICATION_FAILED.to_owned(),
            verification,
        ),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    fn at(hour: u32) -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2026, 11, 30, hour, 0, 0).unwrap()
    }

    fn verified_line(hour: u32) -> String {
        format!(
            "{{\"schema\":\"salsa-backup-manifest.v1\",\"at\":\"2026-11-30T{hour:02}:00:00Z\",\
             \"status\":\"verified\",\"filename\":\"factory-h{hour}.dump\",\"size_bytes\":10,\
             \"sha256\":\"{}\",\"error\":null}}",
            "a".repeat(64)
        )
    }

    fn failed_line(hour: u32) -> String {
        format!(
            "{{\"schema\":\"salsa-backup-manifest.v1\",\"at\":\"2026-11-30T{hour:02}:00:00Z\",\
             \"status\":\"verification_failed\",\"filename\":\"factory-h{hour}.dump\",\
             \"size_bytes\":10,\"sha256\":\"{}\",\"error\":\"pg_restore failed\"}}",
            "b".repeat(64)
        )
    }

    fn write_manifest(lines: &[String]) -> std::path::PathBuf {
        static COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../target/backup-check-tests");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(format!(
            "manifest-{}-{}.jsonl",
            std::process::id(),
            COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        std::fs::write(&path, format!("{}\n", lines.join("\n"))).unwrap();
        path
    }

    #[test]
    fn a_missing_manifest_is_a_check_error() {
        let error = run(Path::new("/nonexistent/manifest.jsonl"), at(12)).unwrap_err();
        assert!(error.contains("unreadable"), "{error}");
    }

    #[test]
    fn a_zero_parseable_manifest_is_a_check_error() {
        let path = write_manifest(&["not json".to_owned()]);
        let error = run(&path, at(12)).unwrap_err();
        assert!(error.contains("no parseable record"), "{error}");
        std::fs::remove_file(path).ok();
    }

    #[test]
    fn malformed_and_foreign_schema_lines_are_skipped() {
        let foreign = verified_line(9).replace("manifest.v1", "manifest.v2");
        let path = write_manifest(&[
            "garbage".to_owned(),
            foreign,
            verified_line(10),
            "{\"schema\":\"salsa-backup-manifest.v1\",\"at\":\"2026-11-".to_owned(),
        ]);
        let reading = run(&path, at(12)).unwrap();
        assert_eq!(reading.newest.status, "verified");
        assert_eq!(reading.newest_verified_at, Some(at(10)));
        assert_eq!(reading.newest_verified_age_secs, Some(7200));
        std::fs::remove_file(path).ok();
    }

    #[test]
    fn a_fresh_verified_backup_is_fully_quiet() {
        let reading = BackupReading {
            newest: RecordSummary {
                at: at(10),
                status: "verified".to_owned(),
                filename: Some("factory-h10.dump".to_owned()),
                error: None,
            },
            newest_verified_at: Some(at(10)),
            newest_verified_age_secs: Some(7200),
        };
        let observations = conditions(&reading, 86400);
        assert_eq!(observations.len(), 2);
        assert_eq!(observations[0].0, crate::event::BACKUP_STALE);
        assert_eq!(observations[0].1, Observation::Inactive);
        assert_eq!(observations[1].0, crate::event::BACKUP_VERIFICATION_FAILED);
        assert_eq!(observations[1].1, Observation::Inactive);
    }

    #[test]
    fn age_exactly_at_the_threshold_is_still_fresh_boundary() {
        let reading = BackupReading {
            newest: RecordSummary {
                at: at(10),
                status: "verified".to_owned(),
                filename: None,
                error: None,
            },
            newest_verified_at: Some(at(10)),
            newest_verified_age_secs: Some(86400),
        };
        // Strictly-greater semantics: age == max_age is not yet stale …
        assert_eq!(conditions(&reading, 86400)[0].1, Observation::Inactive);
        // … and one second past it is.
        let mut older = reading;
        older.newest_verified_age_secs = Some(86401);
        assert!(matches!(
            conditions(&older, 86400)[0].1,
            Observation::Active(_)
        ));
    }

    #[test]
    fn no_verified_backup_at_all_is_stale() {
        let path = write_manifest(&[failed_line(10)]);
        let reading = run(&path, at(12)).unwrap();
        assert_eq!(reading.newest_verified_at, None);
        let observations = conditions(&reading, 86400);
        let Observation::Active(detail) = &observations[0].1 else {
            panic!("expected backup_stale active");
        };
        assert_eq!(detail["reason"], "no verified backup recorded");
        std::fs::remove_file(path).ok();
    }

    #[test]
    fn a_failed_latest_attempt_fires_verification_failed_with_detail() {
        let path = write_manifest(&[verified_line(8), failed_line(10)]);
        let reading = run(&path, at(12)).unwrap();
        // The verified history keeps staleness quiet …
        assert_eq!(reading.newest_verified_at, Some(at(8)));
        let observations = conditions(&reading, 86400);
        assert_eq!(observations[0].1, Observation::Inactive);
        // … while the newest attempt's failure fires with its detail.
        let Observation::Active(detail) = &observations[1].1 else {
            panic!("expected backup_verification_failed active");
        };
        assert_eq!(detail["status"], "verification_failed");
        assert_eq!(detail["filename"], "factory-h10.dump");
        assert_eq!(detail["error"], "pg_restore failed");
        std::fs::remove_file(path).ok();
    }
}
