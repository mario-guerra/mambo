//! Manifest-contract conformance (discovery §7/§13): reader discipline
//! over malformed, truncated, missing, wrong-schema, and empty
//! manifests; and the offline pipeline regressions — publication
//! ordering with a stubbed dump step and the bounded command timeout.

mod common;

use backup::manifest::{self, ManifestRecord, SCHEMA, Status};
use chrono::{TimeZone, Utc};
use common::{scratch_dir, test_config};

/// Parses but never connects: the pipeline tests below fail before or
/// during the scratch leg, which is the behavior under test.
const UNREACHABLE_ADMIN_URL: &str = "postgresql://postgres:pw@127.0.0.1:1/void";

fn record(hour: u32) -> ManifestRecord {
    ManifestRecord::verified(
        Utc.with_ymd_and_hms(2026, 11, 30, hour, 0, 0).unwrap(),
        format!("factory-h{hour}.dump"),
        10,
        "a".repeat(64),
    )
}

#[test]
fn append_then_read_round_trips_in_file_order() {
    let dir = scratch_dir("manifest-roundtrip");
    let path = dir.join("manifest.jsonl");
    for hour in [1, 2, 3] {
        manifest::append(&path, &record(hour)).unwrap();
    }
    let records = manifest::read(&path).unwrap();
    assert_eq!(records, vec![record(1), record(2), record(3)]);
}

#[test]
fn malformed_interior_and_truncated_final_lines_are_skipped() {
    let dir = scratch_dir("manifest-malformed");
    let path = dir.join("manifest.jsonl");
    std::fs::write(
        &path,
        format!(
            "{}\nnot json at all\n{}\n{{\"schema\":\"{SCHEMA}\",\"at\":\"2026-11-",
            record(1).to_line(),
            record(2).to_line()
        ),
    )
    .unwrap();
    let records = manifest::read(&path).unwrap();
    assert_eq!(records, vec![record(1), record(2)]);
}

#[test]
fn unsupported_schemas_are_rejected_toward_alerting() {
    let dir = scratch_dir("manifest-schema");
    let path = dir.join("manifest.jsonl");
    let mut foreign = record(1);
    foreign.schema = "salsa-backup-manifest.v2".to_owned();
    std::fs::write(
        &path,
        format!("{}\n{}\n", foreign.to_line(), record(2).to_line()),
    )
    .unwrap();
    let records = manifest::read(&path).unwrap();
    assert_eq!(records, vec![record(2)], "v2 records count as malformed");
    // A manifest holding only foreign-schema records is unreadable.
    std::fs::write(&path, format!("{}\n", foreign.to_line())).unwrap();
    assert!(manifest::read(&path).is_err());
}

#[test]
fn missing_and_zero_parseable_manifests_are_unreadable() {
    let dir = scratch_dir("manifest-unreadable");
    assert!(manifest::read(&dir.join("absent.jsonl")).is_err());
    let empty = dir.join("empty.jsonl");
    std::fs::write(&empty, "garbage\n").unwrap();
    assert!(manifest::read(&empty).is_err());
}

#[tokio::test]
async fn publication_ordering_temp_name_sha_over_bytes_manifest_after_rename() {
    let dir = scratch_dir("pipeline-ordering");
    let config = test_config(UNREACHABLE_ADMIN_URL, &dir, &[]);
    let bytes = b"stub dump artifact bytes".to_vec();
    let seen = std::sync::Arc::new(std::sync::Mutex::new(None::<std::path::PathBuf>));
    let seen_in_dump = seen.clone();
    let written = bytes.clone();
    let outcome = backup::run_attempt_with(&config, move |tmp_path| async move {
        *seen_in_dump.lock().unwrap() = Some(tmp_path.clone());
        std::fs::write(&tmp_path, &written).map_err(|error| error.to_string())
    })
    .await;

    // The dump step saw the hidden temp name, never a final name.
    let tmp_path = seen.lock().unwrap().clone().expect("dump step ran");
    let tmp_name = tmp_path.file_name().unwrap().to_string_lossy().into_owned();
    assert!(tmp_name.starts_with(".tmp-factory-"), "{tmp_name}");
    assert!(!tmp_path.exists(), "the temp file was renamed away");

    // The database is unreachable, so verification honestly failed —
    // but the artifact is published under its final name with the
    // SHA-256 of the persisted bytes.
    assert_eq!(outcome.record.status, Status::VerificationFailed);
    let filename = outcome.record.filename.clone().expect("published filename");
    assert_eq!(format!(".tmp-{filename}"), tmp_name);
    assert!(dir.join(&filename).exists(), "final file exists");
    use sha2::Digest;
    assert_eq!(
        outcome.record.sha256.as_deref(),
        Some(hex::encode(sha2::Sha256::digest(&bytes)).as_str())
    );
    assert_eq!(outcome.record.size_bytes, Some(bytes.len() as u64));

    // The manifest line exists and references the final (renamed) file.
    let records = manifest::read(&config.manifest_path()).unwrap();
    assert_eq!(records.len(), 1);
    assert_eq!(records[0], outcome.record);
    assert!(outcome.recorded);
}

#[tokio::test]
async fn a_timed_out_dump_is_recorded_as_dump_failed_with_no_artifact() {
    let dir = scratch_dir("pipeline-timeout");
    let config = test_config(
        UNREACHABLE_ADMIN_URL,
        &dir,
        &[("MAMBO_BACKUP_COMMAND_TIMEOUT_SECS", "1")],
    );
    let outcome = backup::run_attempt_with(&config, |_tmp_path| async {
        tokio::time::sleep(std::time::Duration::from_secs(3600)).await;
        Ok(())
    })
    .await;
    assert_eq!(outcome.record.status, Status::DumpFailed);
    assert_eq!(outcome.record.filename, None);
    assert!(
        outcome
            .record
            .error
            .as_deref()
            .unwrap()
            .contains("timed out"),
        "{:?}",
        outcome.record.error
    );
    // No artifact (temporary or final) survives a pre-artifact failure.
    let leftovers: Vec<_> = std::fs::read_dir(&dir)
        .unwrap()
        .filter_map(Result::ok)
        .map(|entry| entry.file_name().into_string().unwrap())
        .filter(|name| name != "manifest.jsonl")
        .collect();
    assert!(leftovers.is_empty(), "{leftovers:?}");
}
