//! Merge-outcome tripwire (SALSA-3-26 item 9, ADR-0011 §6-7).
//!
//! Autonomy the factory grants itself has to be watched by something
//! that is not the thing exercising it. This check reads the merge
//! records the engine wrote and raises two conditions:
//!
//! - `merge_reverted` — a merge the engine performed was later reverted.
//!   Under ADR-0011 that is the single loudest signal the bar is set too
//!   high: the ratchet demotes the cell on the next evaluation, and the
//!   operator should know without waiting to notice.
//! - `merge_verdict_inconsistent` — the merge record and the verdict
//!   record disagree: a merge with no verdict recorded before it, a
//!   merge naming a verdict digest no recorded verdict carries, or a
//!   verdict record that bound no usable digest at all. Each means the
//!   merge that happened is not provably the merge that was decided,
//!   which is the one thing recording the verdict first exists to
//!   prevent. (Edits to an already-written record are the chain check's
//!   job: the record hash covers every byte.)
//!
//! The check reads only what the engine recorded; it never re-derives a
//! verdict and never touches a repository. Parsing lives in
//! `merge::record`, the same code that wrote the records.

use std::collections::{BTreeMap, BTreeSet};

use evidence::EvidenceRecord;
use merge::record::{self, MergeEvent, ScannedEvent};
use serde_json::{Value, json};
use sqlx::{PgPool, Row};

use crate::state::Observation;

/// How many offending entries a condition payload carries. Bounded so a
/// pathological history cannot produce an unbounded alert body.
const DETAIL_LIMIT: usize = 10;

/// Reads the merge-bearing evidence records.
///
/// Only records carrying a merge measure are fetched — the engine stamps
/// every record it writes with `merge.event=` — so the per-cycle cost
/// tracks the number of merges, not the length of the chain.
///
/// # Errors
///
/// The formatted error on connection or query failure. The string is
/// unredacted; the caller redacts before use.
pub async fn run(pool: &PgPool) -> Result<Vec<EvidenceRecord>, String> {
    let rows = sqlx::query(
        "SELECT seq, request_id::text AS request_id, prev_record_hash, record_hash, envelope \
         FROM evidence_records \
         WHERE position(convert_to($1, 'UTF8') in envelope) > 0 ORDER BY seq",
    )
    .bind(record::measure_key_prefix("event"))
    .fetch_all(pool)
    .await
    .map_err(|error| format!("merge record query failed: {error}"))?;
    rows.into_iter()
        .map(|row| {
            Ok(EvidenceRecord {
                seq: row.try_get("seq").map_err(stringify)?,
                request_id: row.try_get("request_id").map_err(stringify)?,
                prev_record_hash: row.try_get("prev_record_hash").map_err(stringify)?,
                record_hash: row.try_get("record_hash").map_err(stringify)?,
                envelope: row.try_get("envelope").map_err(stringify)?,
            })
        })
        .collect()
}

fn stringify(error: sqlx::Error) -> String {
    format!("merge record decode failed: {error}")
}

/// Derives both merge conditions from the fetched records.
#[must_use]
pub fn conditions(records: &[EvidenceRecord]) -> Vec<(String, Observation)> {
    let events = record::scan_events(records);
    vec![
        (crate::event::MERGE_REVERTED.to_owned(), reverted(&events)),
        (
            crate::event::MERGE_VERDICT_INCONSISTENT.to_owned(),
            inconsistent(records, &events),
        ),
    ]
}

/// A revert of a merge the engine performed. Human-approved merges are
/// reported too, and labelled: the operator needs to see every revert,
/// and whether it was an autonomous merge that caused it is exactly the
/// distinction they are reading for.
fn reverted(events: &[ScannedEvent]) -> Observation {
    let autonomous: BTreeMap<&str, &ScannedEvent> = events
        .iter()
        .filter(|event| event.event == MergeEvent::Performed)
        .filter_map(|event| event.commit.as_deref().map(|commit| (commit, event)))
        .collect();
    let mut detail = Vec::new();
    let mut count = 0_usize;
    for event in events
        .iter()
        .filter(|event| event.event == MergeEvent::Reverted)
    {
        let Some(commit) = event.commit.as_deref() else {
            continue;
        };
        count += 1;
        if detail.len() >= DETAIL_LIMIT {
            continue;
        }
        let merged = autonomous.get(commit);
        detail.push(json!({
            "seq": event.seq,
            "request_id": event.request_id,
            "commit": commit,
            "autonomy": merged.and_then(|event| event.autonomy).map(|autonomy| autonomy.as_str()),
            "tier": merged.and_then(|event| event.tier).map(|tier| tier.as_str()),
            "sampled": merged.is_some_and(|event| event.sampled),
        }));
    }
    if count == 0 {
        return Observation::Inactive;
    }
    Observation::Active(json!({ "reverts": count, "detail": detail }))
}

/// Verdict/record disagreement, in the three forms that matter.
fn inconsistent(records: &[EvidenceRecord], events: &[ScannedEvent]) -> Observation {
    let mut defects: Vec<Value> = Vec::new();
    let mut count = 0_usize;
    let mut push = |defect: Value, count: &mut usize| {
        *count += 1;
        if defects.len() < DETAIL_LIMIT {
            defects.push(defect);
        }
    };

    // A verdict record that bound no usable digest: nothing a later
    // approval or merge record could honestly refer back to.
    for seq in record::undigested_verdict_seqs(records) {
        push(
            json!({ "defect": "verdict_without_digest", "seq": seq }),
            &mut count,
        );
    }

    // A merge with no verdict recorded before it, or naming a digest no
    // verdict carries.
    let mut verdicts_before: BTreeSet<String> = BTreeSet::new();
    let mut requests_with_verdict: BTreeSet<uuid::Uuid> = BTreeSet::new();
    for event in events {
        match event.event {
            MergeEvent::Verdict => {
                requests_with_verdict.insert(event.request_id);
                if let Some(digest) = event.verdict_digest.clone() {
                    verdicts_before.insert(digest);
                }
            }
            MergeEvent::Performed => {
                if !requests_with_verdict.contains(&event.request_id) {
                    push(
                        json!({
                            "defect": "merge_without_verdict",
                            "seq": event.seq,
                            "request_id": event.request_id,
                        }),
                        &mut count,
                    );
                    continue;
                }
                let names_known_verdict = event
                    .verdict_digest
                    .as_ref()
                    .is_some_and(|digest| verdicts_before.contains(digest));
                if !names_known_verdict {
                    push(
                        json!({
                            "defect": "merge_verdict_digest_unknown",
                            "seq": event.seq,
                            "request_id": event.request_id,
                            "verdict_digest": event.verdict_digest,
                        }),
                        &mut count,
                    );
                }
            }
            MergeEvent::SampledReview | MergeEvent::Reverted => {}
        }
    }

    if count == 0 {
        return Observation::Inactive;
    }
    Observation::Active(json!({ "defects": count, "detail": defects }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use merge::MergeDecision;
    use uuid::Uuid;

    fn event(seq: i64, request: Uuid, kind: MergeEvent) -> ScannedEvent {
        ScannedEvent {
            seq,
            request_id: request,
            event: kind,
            decision: Some(MergeDecision::SampleMerge),
            workflow: Some(merge::WorkflowType::ExecutionLoop),
            tier: Some(contracts::RiskTier::T1),
            autonomy: Some(merge::Autonomy::Sampled),
            verdict_digest: Some(format!("sha256:{}", "a".repeat(64))),
            sampled: true,
            policy_violation: false,
            ci_green: true,
            merged_unmodified: true,
            commit: None,
            at: None,
        }
    }

    #[test]
    fn a_history_with_no_reverts_is_inactive() {
        let request = Uuid::from_u128(1);
        let events = vec![
            event(1, request, MergeEvent::Verdict),
            ScannedEvent {
                commit: Some("abc".to_owned()),
                ..event(2, request, MergeEvent::Performed)
            },
        ];
        assert_eq!(reverted(&events), Observation::Inactive);
        assert_eq!(inconsistent(&[], &events), Observation::Inactive);
    }

    #[test]
    fn a_revert_of_an_autonomous_merge_is_active_and_labelled() {
        let request = Uuid::from_u128(2);
        let events = vec![
            event(1, request, MergeEvent::Verdict),
            ScannedEvent {
                commit: Some("abc".to_owned()),
                ..event(2, request, MergeEvent::Performed)
            },
            ScannedEvent {
                commit: Some("abc".to_owned()),
                ..event(3, request, MergeEvent::Reverted)
            },
        ];
        let Observation::Active(detail) = reverted(&events) else {
            panic!("a revert must raise the tripwire");
        };
        assert_eq!(detail["reverts"], 1);
        assert_eq!(detail["detail"][0]["commit"], "abc");
        assert_eq!(detail["detail"][0]["autonomy"], "sampled");
        assert_eq!(detail["detail"][0]["tier"], "T1");
    }

    #[test]
    fn a_merge_with_no_prior_verdict_is_a_named_defect() {
        let request = Uuid::from_u128(3);
        let events = vec![ScannedEvent {
            commit: Some("abc".to_owned()),
            ..event(1, request, MergeEvent::Performed)
        }];
        let Observation::Active(detail) = inconsistent(&[], &events) else {
            panic!("a merge with no verdict must raise the tripwire");
        };
        assert_eq!(detail["defects"], 1);
        assert_eq!(detail["detail"][0]["defect"], "merge_without_verdict");
    }

    #[test]
    fn a_merge_naming_an_unknown_verdict_is_a_named_defect() {
        let request = Uuid::from_u128(4);
        let events = vec![
            event(1, request, MergeEvent::Verdict),
            ScannedEvent {
                commit: Some("abc".to_owned()),
                verdict_digest: Some(format!("sha256:{}", "b".repeat(64))),
                ..event(2, request, MergeEvent::Performed)
            },
        ];
        let Observation::Active(detail) = inconsistent(&[], &events) else {
            panic!("an unknown verdict digest must raise the tripwire");
        };
        assert_eq!(
            detail["detail"][0]["defect"],
            "merge_verdict_digest_unknown"
        );
    }
}
