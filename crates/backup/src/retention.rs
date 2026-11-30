//! Retention (discovery §8): keep the newest `N` verified dumps; never
//! delete the only verified dump; only manifest-recorded files are
//! deletable; failed dumps are pruned once strictly older than the
//! newest verified dump; the manifest itself is never deleted. The
//! planner is a pure function over the manifest and the directory
//! listing, enforced by the §8 invariant tests.

use std::collections::BTreeSet;

use crate::manifest::{ManifestRecord, Status};

/// Plans the deletions for one retention pass. `existing` is the set of
/// dump filenames currently present in the backup directory; `retain` is
/// the validated (≥ 1) keep count. Returns filenames to delete.
#[must_use]
pub fn plan(records: &[ManifestRecord], existing: &BTreeSet<String>, retain: u64) -> Vec<String> {
    // Verified records whose files still exist, newest-first by `at`.
    let mut verified: Vec<&ManifestRecord> = records
        .iter()
        .filter(|record| record.status == Status::Verified)
        .filter(|record| {
            record
                .filename
                .as_ref()
                .is_some_and(|name| existing.contains(name))
        })
        .collect();
    verified.sort_by_key(|record| std::cmp::Reverse(record.at));
    verified.dedup_by(|a, b| a.filename == b.filename);

    // Never delete anything verified when at most one verified dump
    // exists (§8.3: |V| > 1 is a precondition for verified deletion).
    let keep: BTreeSet<&String> = verified
        .iter()
        .take(usize::try_from(retain).unwrap_or(usize::MAX).max(1))
        .filter_map(|record| record.filename.as_ref())
        .collect();
    let newest_verified_at = verified.first().map(|record| record.at);
    let verified_names: BTreeSet<&String> = verified
        .iter()
        .filter_map(|record| record.filename.as_ref())
        .collect();

    let mut deletions = BTreeSet::new();
    for record in records {
        let Some(name) = record.filename.as_ref() else {
            continue;
        };
        if !existing.contains(name) || keep.contains(name) {
            continue;
        }
        match record.status {
            Status::Verified => {
                // Surplus verified dumps go only when more than one
                // verified dump exists; the keep set already holds the
                // newest, so anything here is strictly older.
                if verified.len() > 1 && verified_names.contains(name) {
                    deletions.insert(name.clone());
                }
            }
            Status::VerificationFailed => {
                // Failed dumps are pruned once strictly older than the
                // newest verified dump — and never counted as verified.
                if newest_verified_at.is_some_and(|newest| record.at < newest)
                    && !verified_names.contains(name)
                {
                    deletions.insert(name.clone());
                }
            }
            Status::DumpFailed => {}
        }
    }
    deletions.into_iter().collect()
}

/// One retention pass over the backup directory: reads the manifest and
/// the directory, plans, and deletes. A missing referenced file is
/// tolerated; an unreadable manifest makes the pass a no-op (an
/// unrecorded state must never trigger deletion). Returns the deleted
/// filenames plus any per-file warnings.
#[must_use]
pub fn enforce(
    backup_dir: &std::path::Path,
    manifest_path: &std::path::Path,
    retain: u64,
) -> (Vec<String>, Vec<String>) {
    let Ok(records) = crate::manifest::read(manifest_path) else {
        return (Vec::new(), Vec::new());
    };
    let existing: BTreeSet<String> = std::fs::read_dir(backup_dir)
        .map(|entries| {
            entries
                .filter_map(Result::ok)
                .filter_map(|entry| entry.file_name().into_string().ok())
                .collect()
        })
        .unwrap_or_default();
    let mut warnings = Vec::new();
    let mut deleted = Vec::new();
    for name in plan(&records, &existing, retain) {
        match std::fs::remove_file(backup_dir.join(&name)) {
            Ok(()) => deleted.push(name),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => warnings.push(format!("retention delete of {name} failed: {error}")),
        }
    }
    (deleted, warnings)
}
