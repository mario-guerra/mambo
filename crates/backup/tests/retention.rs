//! Retention-invariant tests (discovery §8/§13): keep the newest `N`
//! verified dumps; never delete the only verified dump; only
//! manifest-recorded files are deletable; failed dumps are pruned once
//! strictly older than the newest verified dump; the manifest itself is
//! never deleted.

mod common;

use std::collections::BTreeSet;

use backup::manifest::{self, ManifestRecord};
use backup::retention::{enforce, plan};
use chrono::{TimeZone, Utc};
use common::scratch_dir;

fn at(hour: u32) -> chrono::DateTime<Utc> {
    Utc.with_ymd_and_hms(2026, 11, 30, hour, 0, 0).unwrap()
}

fn verified(hour: u32, name: &str) -> ManifestRecord {
    ManifestRecord::verified(at(hour), name.to_owned(), 1, "a".repeat(64))
}

fn failed(hour: u32, name: &str) -> ManifestRecord {
    ManifestRecord::verification_failed(
        at(hour),
        name.to_owned(),
        1,
        "b".repeat(64),
        "restore failed".to_owned(),
    )
}

fn names(records: &[ManifestRecord]) -> BTreeSet<String> {
    records
        .iter()
        .filter_map(|record| record.filename.clone())
        .collect()
}

#[test]
fn zero_verified_is_a_no_op_and_dump_failures_are_ignored() {
    let records = vec![
        ManifestRecord::dump_failed(at(1), "down".to_owned()),
        failed(2, "f2.dump"),
    ];
    // No verified dump exists: nothing is deleted, not even failures.
    assert!(plan(&records, &names(&records), 1).is_empty());
}

#[test]
fn the_only_verified_dump_is_never_deleted_for_any_retain() {
    let records = vec![verified(1, "v1.dump")];
    for retain in [1, 7] {
        assert!(plan(&records, &names(&records), retain).is_empty());
    }
}

#[test]
fn retain_one_keeps_only_the_newest_verified() {
    let records = vec![
        verified(1, "v1.dump"),
        verified(2, "v2.dump"),
        verified(3, "v3.dump"),
    ];
    assert_eq!(
        plan(&records, &names(&records), 1),
        vec!["v1.dump".to_owned(), "v2.dump".to_owned()]
    );
}

#[test]
fn interleaved_failures_prune_only_older_than_newest_verified() {
    let records = vec![
        failed(1, "f1.dump"),
        verified(2, "v2.dump"),
        failed(3, "f3.dump"),
    ];
    // f1 is older than the newest verified (v2) and goes; f3 is newer
    // and stays; v2 is the only verified and stays.
    assert_eq!(
        plan(&records, &names(&records), 7),
        vec!["f1.dump".to_owned()]
    );
}

#[test]
fn unrecorded_files_are_untouchable_and_missing_files_tolerated() {
    let records = vec![verified(1, "v1.dump"), verified(2, "v2.dump")];
    let mut existing = names(&records);
    existing.insert(".tmp-in-flight.dump".to_owned());
    existing.insert("manifest.jsonl".to_owned());
    let deletions = plan(&records, &existing, 1);
    assert_eq!(deletions, vec!["v1.dump".to_owned()]);
    // A referenced file that no longer exists is simply skipped.
    let existing = BTreeSet::from(["v2.dump".to_owned()]);
    assert!(plan(&records, &existing, 1).is_empty());
}

#[test]
fn invariant_newest_verified_always_survives() {
    let records = vec![
        verified(1, "v1.dump"),
        failed(2, "f2.dump"),
        verified(3, "v3.dump"),
        verified(4, "v4.dump"),
    ];
    for retain in [1, 2, 7] {
        let deletions = plan(&records, &names(&records), retain);
        assert!(
            !deletions.contains(&"v4.dump".to_owned()),
            "retain={retain}: the newest verified dump was deleted"
        );
    }
}

#[test]
fn enforce_deletes_planned_files_and_spares_the_manifest() {
    let dir = scratch_dir("retention-enforce");
    let manifest_path = dir.join("manifest.jsonl");
    for record in [
        verified(1, "v1.dump"),
        verified(2, "v2.dump"),
        failed(0, "f0.dump"),
    ] {
        manifest::append(&manifest_path, &record).unwrap();
    }
    for name in ["v1.dump", "v2.dump", "f0.dump"] {
        std::fs::write(dir.join(name), b"bytes").unwrap();
    }
    let (deleted, warnings) = enforce(&dir, &manifest_path, 1);
    assert!(warnings.is_empty(), "{warnings:?}");
    assert_eq!(deleted, vec!["f0.dump".to_owned(), "v1.dump".to_owned()]);
    assert!(dir.join("v2.dump").exists());
    assert!(manifest_path.exists(), "the manifest is never deleted");
}

#[test]
fn an_unreadable_manifest_makes_enforcement_a_no_op() {
    let dir = scratch_dir("retention-unreadable");
    std::fs::write(dir.join("v1.dump"), b"bytes").unwrap();
    let (deleted, warnings) = enforce(&dir, &dir.join("absent.jsonl"), 1);
    assert!(deleted.is_empty() && warnings.is_empty());
    assert!(dir.join("v1.dump").exists());
}
