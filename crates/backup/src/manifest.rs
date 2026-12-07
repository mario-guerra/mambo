//! The machine-readable per-attempt manifest (`salsa-backup-manifest.v1`,
//! discovery §7): append-only JSONL, one compact object per attempt,
//! produced by this crate and consumed read-only by the alerter's backup
//! check. Serde field declaration order is the stable wire key order —
//! do not reorder fields. The schema is code-owned (the `mambo-alert.v2`
//! precedent); nothing is added to the locked `contracts/schemas/`.

use std::io::Write;
use std::path::Path;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

/// The versioned schema identifier carried by every record.
pub const SCHEMA: &str = "salsa-backup-manifest.v1";

/// One attempt's terminal status.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    /// Dump produced, restored into a scratch database, and the evidence
    /// chain verified clean on the restored copy.
    Verified,
    /// `pg_dump` failed or timed out before a durable artifact existed;
    /// `filename`/`size_bytes`/`sha256` are all null.
    DumpFailed,
    /// The dump file exists (and is published) but restore or chain
    /// verification failed.
    VerificationFailed,
}

impl Status {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Verified => "verified",
            Self::DumpFailed => "dump_failed",
            Self::VerificationFailed => "verification_failed",
        }
    }
}

/// One manifest line. Field order is the frozen wire key order.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ManifestRecord {
    pub schema: String,
    pub at: DateTime<Utc>,
    pub status: Status,
    pub filename: Option<String>,
    pub size_bytes: Option<u64>,
    pub sha256: Option<String>,
    pub error: Option<String>,
}

impl ManifestRecord {
    #[must_use]
    pub fn verified(at: DateTime<Utc>, filename: String, size_bytes: u64, sha256: String) -> Self {
        Self {
            schema: SCHEMA.to_owned(),
            at,
            status: Status::Verified,
            filename: Some(filename),
            size_bytes: Some(size_bytes),
            sha256: Some(sha256),
            error: None,
        }
    }

    /// The explicit pre-artifact failure representation: no filename, no
    /// size, no digest — only the (pre-redacted) reason.
    #[must_use]
    pub fn dump_failed(at: DateTime<Utc>, error: String) -> Self {
        Self {
            schema: SCHEMA.to_owned(),
            at,
            status: Status::DumpFailed,
            filename: None,
            size_bytes: None,
            sha256: None,
            error: Some(error),
        }
    }

    #[must_use]
    pub fn verification_failed(
        at: DateTime<Utc>,
        filename: String,
        size_bytes: u64,
        sha256: String,
        error: String,
    ) -> Self {
        Self {
            schema: SCHEMA.to_owned(),
            at,
            status: Status::VerificationFailed,
            filename: Some(filename),
            size_bytes: Some(size_bytes),
            sha256: Some(sha256),
            error: Some(error),
        }
    }

    /// The compact single-line wire form.
    #[must_use]
    pub fn to_line(&self) -> String {
        serde_json::to_string(self).expect("manifest records are always serializable")
    }
}

/// Appends one record as one line: `O_APPEND` open, a single `writeln!`,
/// an explicit flush (the alerter `Journal::append` discipline). The
/// manifest is never rewritten or truncated.
///
/// # Errors
///
/// The underlying I/O error; the caller records the attempt as
/// unrecorded and retries the append on the next cycle (discovery §7.6).
pub fn append(path: &Path, record: &ManifestRecord) -> std::io::Result<()> {
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)?;
    writeln!(file, "{}", record.to_line())?;
    file.flush()
}

/// Reads every parseable record in file order. Malformed lines — torn
/// final lines included — and records carrying any schema other than
/// [`SCHEMA`] are skipped (the journal-replay discipline): they count
/// toward alerting, never toward silence.
///
/// # Errors
///
/// A missing file or a manifest with zero parseable records is
/// unreadable (discovery §7); I/O failures carry the OS error.
pub fn read(path: &Path) -> Result<Vec<ManifestRecord>, String> {
    let contents = std::fs::read_to_string(path)
        .map_err(|error| format!("backup manifest unreadable at {}: {error}", path.display()))?;
    let records: Vec<ManifestRecord> = contents
        .lines()
        .filter_map(|line| serde_json::from_str::<ManifestRecord>(line).ok())
        .filter(|record| record.schema == SCHEMA)
        .collect();
    if records.is_empty() {
        return Err(format!(
            "backup manifest at {} has zero parseable {SCHEMA} records",
            path.display()
        ));
    }
    Ok(records)
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    #[test]
    fn golden_line_and_key_order_are_stable() {
        let at = Utc.with_ymd_and_hms(2026, 11, 30, 16, 30, 0).unwrap();
        let record = ManifestRecord::verified(
            at,
            "factory-20261130T163000Z-abc.dump".to_owned(),
            123_456,
            "a".repeat(64),
        );
        assert_eq!(
            record.to_line(),
            format!(
                "{{\"schema\":\"salsa-backup-manifest.v1\",\
                 \"at\":\"2026-11-30T16:30:00Z\",\
                 \"status\":\"verified\",\
                 \"filename\":\"factory-20261130T163000Z-abc.dump\",\
                 \"size_bytes\":123456,\
                 \"sha256\":\"{}\",\
                 \"error\":null}}",
                "a".repeat(64)
            )
        );
    }

    #[test]
    fn dump_failed_carries_null_artifact_fields() {
        let at = Utc.with_ymd_and_hms(2026, 11, 30, 16, 30, 0).unwrap();
        let record = ManifestRecord::dump_failed(at, "pg_dump timed out after 1800s".to_owned());
        let line = record.to_line();
        assert!(line.contains("\"status\":\"dump_failed\""));
        assert!(line.contains("\"filename\":null"));
        assert!(line.contains("\"size_bytes\":null"));
        assert!(line.contains("\"sha256\":null"));
        let back: ManifestRecord = serde_json::from_str(&line).unwrap();
        assert_eq!(back, record);
    }

    #[test]
    fn statuses_spell_their_wire_strings() {
        assert_eq!(Status::Verified.as_str(), "verified");
        assert_eq!(Status::DumpFailed.as_str(), "dump_failed");
        assert_eq!(Status::VerificationFailed.as_str(), "verification_failed");
    }
}
