//! The defect-8 three-way digest binding check (SALSA-2-08):
//! gate = approval = consumption.
//!
//! Pure evaluation over one request's evidence history, its approval rows,
//! and precomputed verifying-CAS results — shared by `salsa check
//! consistency` and the conformance tests so the CLI and the walkthrough
//! exercise the same verifier. Three legs:
//!
//! 1. **Gate leg**: recompute the gated plan digest from the chain — the
//!    last plan-producing stage (`architect` or `revise`) in chain order,
//!    carrying exactly one canonical digest artifact. If that latest
//!    producer is malformed the leg fails closed (`gate_producer_invalid`);
//!    it never falls back to an earlier valid producer. Each live approval
//!    row's `approved_digest` must equal the located digest; revoked rows
//!    are terminal and no longer assert a binding against the current gate.
//! 2. **Approval leg**: approval rows and digest-bound approval evidence
//!    entries (v1/v2 `approvals[]`) must agree on `(gate, approver,
//!    digest)`. Frozen v1 approval evidence has no `approval_id`, so
//!    matching is set-based over unique tuples; equal duplicates on either
//!    side are reported as multiplicity ambiguity, never silently paired.
//! 3. **Consumption leg**: every consumed row must still resolve through a
//!    verifying CAS read, and must be narrated by exactly one `consumptions`
//!    entry (keyed by `approval_id`, E2-18) agreeing on gate, digest, and
//!    consumer key; a narration without a matching consumed row is equally
//!    a divergence.
//!
//! Every issue always carries `approval_id`, `expected_digest`, and
//! `actual_digest` — unavailable values serialize as JSON `null`, never
//! omitted (FR-9).

use std::collections::BTreeMap;

use contracts::{
    EVIDENCE_SCHEMA_VERSION, EVIDENCE_SCHEMA_VERSION_V1, EVIDENCE_SCHEMA_VERSION_V2,
    EvidenceApprovalV1, EvidenceConsumptionV2, EvidenceEnvelope, EvidenceEnvelopeV1,
    EvidenceEnvelopeV2, EvidenceSchemaVersionProbe, StageName, StageNameV1, StageRecordV1,
};
use serde::Serialize;

/// One evidence record of the request, oldest first, as stored bytes.
#[derive(Debug, Clone, Copy)]
pub struct BindingRecord<'a> {
    pub seq: i64,
    pub envelope: &'a [u8],
}

/// The lifecycle state of one approval row, as recorded by the approvals
/// state machine (plain data: this crate performs no database access).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BindingApprovalState {
    Reserved,
    Consumed,
    Revoked,
}

/// One approval row as plain data.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BindingApproval {
    pub approval_id: String,
    pub gate: String,
    pub approver: String,
    pub approved_digest: String,
    pub state: BindingApprovalState,
    pub consumer_key: Option<String>,
}

/// One machine-readable binding issue (FR-9): `kind` is stable vocabulary;
/// `approval_id`, `expected_digest`, and `actual_digest` are always present
/// and `null` when unavailable.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct BindingIssue {
    pub kind: &'static str,
    pub approval_id: Option<String>,
    pub expected_digest: Option<String>,
    pub actual_digest: Option<String>,
    pub detail: String,
}

/// The three-way digest-binding section of a consistency report.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DigestBindingReport {
    pub approvals_checked: usize,
    pub gate_issues: Vec<BindingIssue>,
    pub approval_issues: Vec<BindingIssue>,
    pub consumption_issues: Vec<BindingIssue>,
    pub informational: Vec<String>,
}

impl DigestBindingReport {
    #[must_use]
    pub fn is_clean(&self) -> bool {
        self.gate_issues.is_empty()
            && self.approval_issues.is_empty()
            && self.consumption_issues.is_empty()
    }
}

/// The binding-relevant content of one parsed record.
struct ParsedRecord {
    seq: i64,
    /// The last plan-producing stage of this record, when any exists:
    /// stage name plus its artifacts list.
    producer: Option<(String, Vec<String>)>,
    approvals: Vec<EvidenceApprovalV1>,
    consumptions: Vec<EvidenceConsumptionV2>,
}

/// Evaluates the three-way digest binding for one request.
///
/// `records` is the request's full evidence history, oldest first;
/// `approvals` its approval rows; `cas_verified` maps each consumed row's
/// `approved_digest` to the outcome of a verifying CAS read (`true` only
/// when the bytes were retrieved AND re-hashed to the digest). Digests
/// absent from the map are treated as unresolved.
///
/// Returns `Err` only when a record is malformed or declares an unsupported
/// schema version — the caller fails the whole check closed, mirroring
/// every other declared-version read path.
pub fn check_digest_binding(
    records: &[BindingRecord<'_>],
    approvals: &[BindingApproval],
    cas_verified: &BTreeMap<String, bool>,
) -> Result<DigestBindingReport, String> {
    let parsed = records
        .iter()
        .map(|record| parse_record(record.seq, record.envelope))
        .collect::<Result<Vec<_>, String>>()?;

    let mut report = DigestBindingReport {
        approvals_checked: approvals.len(),
        gate_issues: Vec::new(),
        approval_issues: Vec::new(),
        consumption_issues: Vec::new(),
        informational: Vec::new(),
    };

    check_gate_leg(&parsed, approvals, &mut report);
    check_approval_leg(&parsed, approvals, &mut report);
    check_consumption_leg(&parsed, approvals, cas_verified, &mut report);

    if !approvals.is_empty()
        && !approvals
            .iter()
            .any(|row| row.state == BindingApprovalState::Consumed)
    {
        report.informational.push(
            "no approval row is consumed; the consumption leg is not applicable yet (FR-10)"
                .to_owned(),
        );
    }

    Ok(report)
}

/// Gate leg (FR-6): locate the gated plan digest from the chain — the last
/// producer record's last plan-producing stage with exactly one canonical
/// digest artifact — and compare every live (non-revoked) approval row
/// against it. A malformed latest producer fails the leg closed for every
/// live row; the locator never falls back to an earlier producer.
fn check_gate_leg(
    parsed: &[ParsedRecord],
    approvals: &[BindingApproval],
    report: &mut DigestBindingReport,
) {
    let live_rows: Vec<&BindingApproval> = approvals
        .iter()
        .filter(|row| row.state != BindingApprovalState::Revoked)
        .collect();
    if live_rows.is_empty() {
        return;
    }
    let located: Result<String, String> =
        match parsed.iter().rev().find(|record| record.producer.is_some()) {
            None => Err(
                "no plan-producing stage (architect or revise) exists in the request's \
             evidence history"
                    .to_owned(),
            ),
            Some(record) => {
                let (name, artifacts) = record.producer.as_ref().expect("filtered on producer");
                if let [digest] = artifacts.as_slice() {
                    if is_digest(digest) {
                        Ok(digest.clone())
                    } else {
                        Err(format!(
                            "latest plan-producing stage {name} (seq {}) artifact is not a sha256 \
                         digest reference: {digest}",
                            record.seq
                        ))
                    }
                } else {
                    Err(format!(
                        "latest plan-producing stage {name} (seq {}) must carry exactly one \
                     artifacts entry, found {}",
                        record.seq,
                        artifacts.len()
                    ))
                }
            }
        };
    match located {
        Ok(gate_digest) => {
            for row in live_rows {
                if row.approved_digest != gate_digest {
                    report.gate_issues.push(BindingIssue {
                        kind: "gate_digest_mismatch",
                        approval_id: Some(row.approval_id.clone()),
                        expected_digest: Some(gate_digest.clone()),
                        actual_digest: Some(row.approved_digest.clone()),
                        detail: format!(
                            "approval {} (gate {:?}) binds a digest that is not the gated plan \
                             digest recomputed from the evidence chain",
                            row.approval_id, row.gate
                        ),
                    });
                }
            }
        }
        Err(reason) => {
            // Fail closed: every live row is unverifiable, never skipped.
            for row in live_rows {
                report.gate_issues.push(BindingIssue {
                    kind: "gate_producer_invalid",
                    approval_id: Some(row.approval_id.clone()),
                    expected_digest: None,
                    actual_digest: Some(row.approved_digest.clone()),
                    detail: format!(
                        "approval {} cannot be gate-verified: {reason}",
                        row.approval_id
                    ),
                });
            }
        }
    }
}

/// Approval leg (FR-7): set-based agreement between approval rows and
/// digest-bound approval evidence entries over `(gate, approver, digest)`
/// tuples. Equal duplicates on either side are multiplicity ambiguity.
fn check_approval_leg(
    parsed: &[ParsedRecord],
    approvals: &[BindingApproval],
    report: &mut DigestBindingReport,
) {
    type Tuple = (String, String, String);
    let mut row_tuples: BTreeMap<Tuple, Vec<&BindingApproval>> = BTreeMap::new();
    for row in approvals {
        row_tuples
            .entry((
                row.gate.clone(),
                row.approver.clone(),
                row.approved_digest.clone(),
            ))
            .or_default()
            .push(row);
    }
    let mut evidence_tuples: BTreeMap<Tuple, usize> = BTreeMap::new();
    for record in parsed {
        for entry in &record.approvals {
            *evidence_tuples
                .entry((
                    entry.gate.clone(),
                    entry.approver.clone(),
                    entry.approved_digest.clone(),
                ))
                .or_default() += 1;
        }
    }

    for ((gate, approver, digest), rows) in &row_tuples {
        let evidence_count = evidence_tuples.get(&(gate.clone(), approver.clone(), digest.clone()));
        if rows.len() > 1 || evidence_count.copied().unwrap_or_default() > 1 {
            report.approval_issues.push(BindingIssue {
                kind: "approval_evidence_multiplicity_ambiguous",
                approval_id: (rows.len() == 1).then(|| rows[0].approval_id.clone()),
                expected_digest: Some(digest.clone()),
                actual_digest: Some(digest.clone()),
                detail: format!(
                    "tuple (gate {gate:?}, approver {approver:?}, digest {digest}) appears {} \
                     time(s) in approval rows and {} time(s) in approval evidence; equal \
                     duplicates cannot be verified one-to-one (frozen v1 approval evidence \
                     carries no approval_id)",
                    rows.len(),
                    evidence_count.copied().unwrap_or_default()
                ),
            });
            continue;
        }
        if evidence_count.is_none() {
            report.approval_issues.push(BindingIssue {
                kind: "approval_evidence_mismatch",
                approval_id: Some(rows[0].approval_id.clone()),
                expected_digest: Some(digest.clone()),
                actual_digest: None,
                detail: format!(
                    "approval row {} (gate {gate:?}, approver {approver:?}, digest {digest}) \
                     has no matching digest-bound approval evidence entry",
                    rows[0].approval_id
                ),
            });
        }
    }
    for ((gate, approver, digest), count) in &evidence_tuples {
        let row_entry = row_tuples.get(&(gate.clone(), approver.clone(), digest.clone()));
        match row_entry {
            // Duplicates were already reported from the row side.
            Some(rows) if rows.len() > 1 || *count > 1 => {}
            Some(_) => {}
            None if *count > 1 => {
                report.approval_issues.push(BindingIssue {
                    kind: "approval_evidence_multiplicity_ambiguous",
                    approval_id: None,
                    expected_digest: Some(digest.clone()),
                    actual_digest: Some(digest.clone()),
                    detail: format!(
                        "approval evidence tuple (gate {gate:?}, approver {approver:?}, digest \
                         {digest}) appears {count} times and matches no approval row",
                    ),
                });
            }
            None => {
                report.approval_issues.push(BindingIssue {
                    kind: "approval_evidence_mismatch",
                    approval_id: None,
                    expected_digest: None,
                    actual_digest: Some(digest.clone()),
                    detail: format!(
                        "approval evidence entry (gate {gate:?}, approver {approver:?}, digest \
                         {digest}) has no matching approval row",
                    ),
                });
            }
        }
    }
}

/// Consumption leg (FR-8/FR-10): each consumed row resolves through the
/// verifying CAS and is narrated by exactly one matching `consumptions`
/// entry; orphan or duplicate narrations are divergences.
fn check_consumption_leg(
    parsed: &[ParsedRecord],
    approvals: &[BindingApproval],
    cas_verified: &BTreeMap<String, bool>,
    report: &mut DigestBindingReport,
) {
    let mut narrations: BTreeMap<String, Vec<(i64, &EvidenceConsumptionV2)>> = BTreeMap::new();
    for record in parsed {
        for entry in &record.consumptions {
            narrations
                .entry(entry.approval_id.to_string())
                .or_default()
                .push((record.seq, entry));
        }
    }

    for row in approvals {
        if row.state != BindingApprovalState::Consumed {
            continue;
        }
        // CAS: the approved digest must still resolve through a verifying
        // read — consumption released these exact bytes.
        if cas_verified.get(&row.approved_digest) != Some(&true) {
            report.consumption_issues.push(BindingIssue {
                kind: "cas_artifact_missing",
                approval_id: Some(row.approval_id.clone()),
                expected_digest: Some(row.approved_digest.clone()),
                actual_digest: None,
                detail: format!(
                    "consumed approval {}: approved digest does not resolve through a \
                     verifying CAS read (absent or corrupted)",
                    row.approval_id
                ),
            });
        }
        // Narration: exactly one semantic entry keyed by approval_id.
        match narrations.remove(&row.approval_id).as_deref() {
            None => report.consumption_issues.push(BindingIssue {
                kind: "consumption_evidence_missing",
                approval_id: Some(row.approval_id.clone()),
                expected_digest: Some(row.approved_digest.clone()),
                actual_digest: None,
                detail: format!(
                    "consumed approval {} has no consumption narration entry",
                    row.approval_id
                ),
            }),
            Some([(seq, entry)]) => {
                let row_key = row.consumer_key.clone().unwrap_or_default();
                if entry.gate != row.gate
                    || entry.approved_digest != row.approved_digest
                    || entry.consumer_key != row_key
                {
                    report.consumption_issues.push(BindingIssue {
                        kind: "consumption_evidence_mismatch",
                        approval_id: Some(row.approval_id.clone()),
                        expected_digest: Some(row.approved_digest.clone()),
                        actual_digest: Some(entry.approved_digest.clone()),
                        detail: format!(
                            "consumed approval {}: narration at seq {seq} disagrees with the \
                             row (row gate {:?} / digest {} / consumer key {:?}; narration \
                             gate {:?} / digest {} / consumer key {:?})",
                            row.approval_id,
                            row.gate,
                            row.approved_digest,
                            row_key,
                            entry.gate,
                            entry.approved_digest,
                            entry.consumer_key
                        ),
                    });
                }
            }
            Some(entries) => report.consumption_issues.push(BindingIssue {
                kind: "consumption_evidence_mismatch",
                approval_id: Some(row.approval_id.clone()),
                expected_digest: Some(row.approved_digest.clone()),
                actual_digest: None,
                detail: format!(
                    "consumed approval {} is narrated {} times (seqs {:?}); exactly one \
                     semantic narration must exist per approval_id",
                    row.approval_id,
                    entries.len(),
                    entries.iter().map(|(seq, _)| *seq).collect::<Vec<_>>()
                ),
            }),
        }
    }

    // Orphans: narrations whose approval_id matches no consumed row.
    for (approval_id, entries) in narrations {
        let row = approvals.iter().find(|row| row.approval_id == approval_id);
        for (seq, entry) in entries {
            report.consumption_issues.push(BindingIssue {
                kind: "consumption_evidence_mismatch",
                approval_id: Some(approval_id.clone()),
                expected_digest: None,
                actual_digest: Some(entry.approved_digest.clone()),
                detail: match row {
                    Some(row) => format!(
                        "narration at seq {seq} claims consumption of approval {approval_id}, \
                         but its row records state {:?}",
                        row.state
                    ),
                    None => format!(
                        "narration at seq {seq} claims consumption of approval {approval_id}, \
                         but no such approval row exists"
                    ),
                },
            });
        }
    }
}

/// Parses one stored record by its declared schema version only, mirroring
/// every other read path: no shape inference, fail closed on anything
/// malformed or undeclared. Consumption entries are read exclusively from
/// declared-v2 records; approval entries from declared v1/v2.
fn parse_record(seq: i64, envelope_bytes: &[u8]) -> Result<ParsedRecord, String> {
    let error = |error: &dyn std::fmt::Display| format!("evidence record seq {seq}: {error}");
    let probe: EvidenceSchemaVersionProbe =
        serde_json::from_slice(envelope_bytes).map_err(|e| error(&e))?;
    if probe.schema_version == EVIDENCE_SCHEMA_VERSION {
        let envelope: EvidenceEnvelope =
            serde_json::from_slice(envelope_bytes).map_err(|e| error(&e))?;
        let producer = envelope
            .stages
            .iter()
            .rfind(|stage| matches!(stage.name, StageName::Architect | StageName::Revise))
            .map(|stage| {
                (
                    stage.name.as_str().to_owned(),
                    stage.artifacts.clone().unwrap_or_default(),
                )
            });
        Ok(ParsedRecord {
            seq,
            producer,
            approvals: Vec::new(),
            consumptions: Vec::new(),
        })
    } else if probe.schema_version == EVIDENCE_SCHEMA_VERSION_V1 {
        let envelope: EvidenceEnvelopeV1 =
            serde_json::from_slice(envelope_bytes).map_err(|e| error(&e))?;
        Ok(ParsedRecord {
            seq,
            producer: producer_v1(&envelope.stages),
            approvals: envelope.approvals.unwrap_or_default(),
            consumptions: Vec::new(),
        })
    } else if probe.schema_version == EVIDENCE_SCHEMA_VERSION_V2 {
        let envelope: EvidenceEnvelopeV2 =
            serde_json::from_slice(envelope_bytes).map_err(|e| error(&e))?;
        Ok(ParsedRecord {
            seq,
            producer: producer_v1(&envelope.stages),
            approvals: envelope.approvals.unwrap_or_default(),
            consumptions: envelope.consumptions.unwrap_or_default(),
        })
    } else {
        Err(format!(
            "evidence record seq {seq} declares unsupported schema_version {:?}",
            probe.schema_version
        ))
    }
}

/// The last plan-producing stage of a v1/v2 stage list.
fn producer_v1(stages: &[StageRecordV1]) -> Option<(String, Vec<String>)> {
    stages
        .iter()
        .rfind(|stage| matches!(stage.name, StageNameV1::Architect | StageNameV1::Revise))
        .map(|stage| {
            (
                stage.name.as_str().to_owned(),
                stage.artifacts.clone().unwrap_or_default(),
            )
        })
}

/// The canonical artifact digest form: `sha256:` + 64 lowercase hex.
fn is_digest(value: &str) -> bool {
    value.strip_prefix("sha256:").is_some_and(|hex| {
        hex.len() == 64
            && hex
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const DIGEST_A: &str =
        "sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    const DIGEST_B: &str =
        "sha256:bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
    const APPROVAL_A: &str = "01900000-0000-7000-8000-00000000e0a1";
    const APPROVAL_B: &str = "01900000-0000-7000-8000-00000000e0a2";
    const KEY: &str = "01900000-0000-7000-8000-000000000e01/code/1";

    fn stage(name: &str, suffix: &str, artifacts: &str) -> String {
        format!(
            r#"{{"stage_id":"01900000-0000-7000-8000-000000{suffix}","name":"{name}","kind":"probabilistic","actor":{{"performer":{{"kind":"model","id":"route:standard"}},"accountable":"planner"}},"verdict_kind":"pass-fail","verdict":"pass","started_at":"2026-11-20T16:00:00Z","ended_at":"2026-11-20T16:01:00Z","attempts":1,"artifacts":{artifacts},"model_invocations":[{{"provider":"example","model":"m","input_tokens":1,"output_tokens":1,"cost_usd":0.0,"accounting":"gateway-metered"}}]}}"#
        )
    }

    fn v1_record(stages: &str, extra: &str) -> Vec<u8> {
        format!(
            r#"{{"schema_version":"evidence-envelope.v1","request_id":"01900000-0000-7000-8000-000000000e01","request_type":"plan","provenance":{{"workflow_version":"test","policy_version":"test"}},"stages":[{stages}],"policy":{{"risk_tier":"T2","decisions":[]}},"economics":{{"model_cost_usd":0.0,"budget_utilization":0.0}},{extra}"outcome":{{"status":"pending"}}}}"#
        )
        .into_bytes()
    }

    fn approvals_json(approver: &str, digest: &str) -> String {
        format!(
            r#""approvals":[{{"gate":"plan-approval","approver":"{approver}","approved_digest":"{digest}","granted_at":"2026-11-20T16:05:00Z"}}],"#
        )
    }

    fn narration_record(approval_id: &str, gate: &str, digest: &str, key: &str) -> Vec<u8> {
        format!(
            r#"{{"schema_version":"evidence-envelope.v2","request_id":"01900000-0000-7000-8000-000000000e01","request_type":"plan","provenance":{{"workflow_version":"test","policy_version":"test"}},"stages":[],"policy":{{"risk_tier":"T2","decisions":[]}},"economics":{{"model_cost_usd":0.0,"budget_utilization":0.0}},"consumptions":[{{"approval_id":"{approval_id}","gate":"{gate}","approved_digest":"{digest}","consumer_key":"{key}","consumed_at":"2026-11-22T20:00:00Z"}}],"outcome":{{"status":"pending"}}}}"#
        )
        .into_bytes()
    }

    fn row(
        approval_id: &str,
        digest: &str,
        state: BindingApprovalState,
        consumer_key: Option<&str>,
    ) -> BindingApproval {
        BindingApproval {
            approval_id: approval_id.to_owned(),
            gate: "plan-approval".to_owned(),
            approver: "operator/mario".to_owned(),
            approved_digest: digest.to_owned(),
            state,
            consumer_key: consumer_key.map(str::to_owned),
        }
    }

    fn records(byte_records: &[(i64, &[u8])]) -> Vec<BindingRecord<'static>> {
        // Leak fixture bytes: simplest lifetime handling in tests.
        byte_records
            .iter()
            .map(|(seq, bytes)| BindingRecord {
                seq: *seq,
                envelope: Box::leak(bytes.to_vec().into_boxed_slice()),
            })
            .collect()
    }

    fn cas(entries: &[(&str, bool)]) -> BTreeMap<String, bool> {
        entries
            .iter()
            .map(|(digest, verified)| ((*digest).to_owned(), *verified))
            .collect()
    }

    #[test]
    fn clean_three_way_binding_reports_no_issues() {
        let producer = v1_record(
            &stage("architect", "000001", &format!(r#"["{DIGEST_A}"]"#)),
            &approvals_json("operator/mario", DIGEST_A),
        );
        let narration = narration_record(APPROVAL_A, "plan-approval", DIGEST_A, KEY);
        let report = check_digest_binding(
            &records(&[(1, &producer), (2, &narration)]),
            &[row(
                APPROVAL_A,
                DIGEST_A,
                BindingApprovalState::Consumed,
                Some(KEY),
            )],
            &cas(&[(DIGEST_A, true)]),
        )
        .unwrap();
        assert!(report.is_clean(), "{report:?}");
        assert_eq!(report.approvals_checked, 1);
        assert!(report.informational.is_empty());
    }

    #[test]
    fn unconsumed_rows_are_informational_only_for_the_consumption_leg() {
        let producer = v1_record(
            &stage("architect", "000001", &format!(r#"["{DIGEST_A}"]"#)),
            &approvals_json("operator/mario", DIGEST_A),
        );
        let report = check_digest_binding(
            &records(&[(1, &producer)]),
            &[row(
                APPROVAL_A,
                DIGEST_A,
                BindingApprovalState::Reserved,
                None,
            )],
            &BTreeMap::new(),
        )
        .unwrap();
        assert!(report.is_clean(), "{report:?}");
        assert_eq!(report.informational.len(), 1);
    }

    #[test]
    fn gate_digest_mismatch_is_reported_per_live_row() {
        let producer = v1_record(
            &stage("architect", "000001", &format!(r#"["{DIGEST_A}"]"#)),
            &approvals_json("operator/mario", DIGEST_B),
        );
        let report = check_digest_binding(
            &records(&[(1, &producer)]),
            &[row(
                APPROVAL_A,
                DIGEST_B,
                BindingApprovalState::Reserved,
                None,
            )],
            &BTreeMap::new(),
        )
        .unwrap();
        let [issue] = report.gate_issues.as_slice() else {
            panic!("expected one gate issue, got {report:?}");
        };
        assert_eq!(issue.kind, "gate_digest_mismatch");
        assert_eq!(issue.expected_digest.as_deref(), Some(DIGEST_A));
        assert_eq!(issue.actual_digest.as_deref(), Some(DIGEST_B));
        assert_eq!(issue.approval_id.as_deref(), Some(APPROVAL_A));
    }

    #[test]
    fn malformed_latest_producer_fails_closed_without_fallback() {
        // Record 1 carries a VALID producer; record 2's producer is
        // malformed (two artifacts). The locator must use record 2 and
        // fail closed — never fall back to record 1.
        let valid = v1_record(
            &stage("architect", "000001", &format!(r#"["{DIGEST_A}"]"#)),
            "",
        );
        let malformed = v1_record(
            &stage(
                "revise",
                "000002",
                &format!(r#"["{DIGEST_A}","{DIGEST_B}"]"#),
            ),
            &approvals_json("operator/mario", DIGEST_A),
        );
        let report = check_digest_binding(
            &records(&[(1, &valid), (2, &malformed)]),
            &[row(
                APPROVAL_A,
                DIGEST_A,
                BindingApprovalState::Reserved,
                None,
            )],
            &BTreeMap::new(),
        )
        .unwrap();
        let [issue] = report.gate_issues.as_slice() else {
            panic!("expected one gate issue, got {report:?}");
        };
        assert_eq!(issue.kind, "gate_producer_invalid");
        assert_eq!(issue.expected_digest, None);
        assert_eq!(issue.actual_digest.as_deref(), Some(DIGEST_A));
    }

    #[test]
    fn revoked_rows_no_longer_assert_a_gate_binding() {
        // A revoked approval for a superseded digest is terminal: only the
        // live row is gate-checked; the approval leg still sees both.
        let producer = v1_record(
            &stage("architect", "000001", &format!(r#"["{DIGEST_A}"]"#)),
            &approvals_json("operator/mario", DIGEST_A),
        );
        let report = check_digest_binding(
            &records(&[(1, &producer)]),
            &[
                row(
                    APPROVAL_A,
                    DIGEST_B,
                    BindingApprovalState::Revoked,
                    Some("revoked"),
                ),
                row(APPROVAL_B, DIGEST_A, BindingApprovalState::Reserved, None),
            ],
            &BTreeMap::new(),
        )
        .unwrap();
        assert!(report.gate_issues.is_empty(), "{report:?}");
        // The revoked row's grant was never narrated: approval-leg mismatch.
        let [issue] = report.approval_issues.as_slice() else {
            panic!("expected one approval issue, got {report:?}");
        };
        assert_eq!(issue.kind, "approval_evidence_mismatch");
        assert_eq!(issue.approval_id.as_deref(), Some(APPROVAL_A));
    }

    #[test]
    fn approval_leg_matches_set_based_in_both_directions() {
        let producer = v1_record(
            &stage("architect", "000001", &format!(r#"["{DIGEST_A}"]"#)),
            &approvals_json("operator/sam", DIGEST_A),
        );
        // Row tuple (mario) has no evidence entry; evidence tuple (sam)
        // has no row: two mismatches, one carrying the approval_id, the
        // orphan entry carrying null approval_id.
        let report = check_digest_binding(
            &records(&[(1, &producer)]),
            &[row(
                APPROVAL_A,
                DIGEST_A,
                BindingApprovalState::Reserved,
                None,
            )],
            &BTreeMap::new(),
        )
        .unwrap();
        assert_eq!(report.approval_issues.len(), 2, "{report:?}");
        assert!(report.approval_issues.iter().any(|issue| {
            issue.kind == "approval_evidence_mismatch"
                && issue.approval_id.as_deref() == Some(APPROVAL_A)
                && issue.actual_digest.is_none()
        }));
        assert!(report.approval_issues.iter().any(|issue| {
            issue.kind == "approval_evidence_mismatch"
                && issue.approval_id.is_none()
                && issue.expected_digest.is_none()
        }));
    }

    #[test]
    fn equal_duplicate_tuples_are_multiplicity_ambiguity_not_verification() {
        let producer = v1_record(
            &stage("architect", "000001", &format!(r#"["{DIGEST_A}"]"#)),
            &approvals_json("operator/mario", DIGEST_A),
        );
        let report = check_digest_binding(
            &records(&[(1, &producer)]),
            &[
                row(APPROVAL_A, DIGEST_A, BindingApprovalState::Reserved, None),
                row(APPROVAL_B, DIGEST_A, BindingApprovalState::Reserved, None),
            ],
            &BTreeMap::new(),
        )
        .unwrap();
        let [issue] = report.approval_issues.as_slice() else {
            panic!("expected one approval issue, got {report:?}");
        };
        assert_eq!(issue.kind, "approval_evidence_multiplicity_ambiguous");
        assert_eq!(issue.approval_id, None);
    }

    #[test]
    fn consumption_leg_verifies_cas_and_exactly_one_matching_narration() {
        let producer = v1_record(
            &stage("architect", "000001", &format!(r#"["{DIGEST_A}"]"#)),
            &approvals_json("operator/mario", DIGEST_A),
        );
        let consumed = [row(
            APPROVAL_A,
            DIGEST_A,
            BindingApprovalState::Consumed,
            Some(KEY),
        )];

        // Missing narration + unresolved CAS: two issues.
        let report = check_digest_binding(
            &records(&[(1, &producer)]),
            &consumed,
            &cas(&[(DIGEST_A, false)]),
        )
        .unwrap();
        assert_eq!(report.consumption_issues.len(), 2, "{report:?}");
        assert!(
            report
                .consumption_issues
                .iter()
                .any(|issue| issue.kind == "cas_artifact_missing")
        );
        assert!(
            report
                .consumption_issues
                .iter()
                .any(|issue| issue.kind == "consumption_evidence_missing")
        );

        // A narration disagreeing on consumer key: mismatch.
        let divergent = narration_record(APPROVAL_A, "plan-approval", DIGEST_A, "other/key/9");
        let report = check_digest_binding(
            &records(&[(1, &producer), (2, &divergent)]),
            &consumed,
            &cas(&[(DIGEST_A, true)]),
        )
        .unwrap();
        let [issue] = report.consumption_issues.as_slice() else {
            panic!("expected one consumption issue, got {report:?}");
        };
        assert_eq!(issue.kind, "consumption_evidence_mismatch");

        // Duplicate narrations for one approval_id: mismatch (integrity).
        let narration = narration_record(APPROVAL_A, "plan-approval", DIGEST_A, KEY);
        let report = check_digest_binding(
            &records(&[(1, &producer), (2, &narration), (3, &narration)]),
            &consumed,
            &cas(&[(DIGEST_A, true)]),
        )
        .unwrap();
        let [issue] = report.consumption_issues.as_slice() else {
            panic!("expected one consumption issue, got {report:?}");
        };
        assert_eq!(issue.kind, "consumption_evidence_mismatch");
        assert!(issue.detail.contains("narrated 2 times"));
    }

    #[test]
    fn orphan_narrations_are_divergences() {
        let producer = v1_record(
            &stage("architect", "000001", &format!(r#"["{DIGEST_A}"]"#)),
            &approvals_json("operator/mario", DIGEST_A),
        );
        // Narration for a reserved (never consumed) approval, and one for
        // an approval id with no row at all.
        let for_reserved = narration_record(APPROVAL_A, "plan-approval", DIGEST_A, KEY);
        let for_missing = narration_record(APPROVAL_B, "plan-approval", DIGEST_A, KEY);
        let report = check_digest_binding(
            &records(&[(1, &producer), (2, &for_reserved), (3, &for_missing)]),
            &[row(
                APPROVAL_A,
                DIGEST_A,
                BindingApprovalState::Reserved,
                None,
            )],
            &BTreeMap::new(),
        )
        .unwrap();
        assert_eq!(report.consumption_issues.len(), 2, "{report:?}");
        assert!(
            report
                .consumption_issues
                .iter()
                .all(|issue| issue.kind == "consumption_evidence_mismatch")
        );
    }

    #[test]
    fn malformed_or_undeclared_records_fail_the_whole_check_closed() {
        assert!(
            check_digest_binding(&records(&[(1, b"not json")]), &[], &BTreeMap::new()).is_err()
        );
        assert!(
            check_digest_binding(
                &records(&[(1, br#"{"schema_version":"evidence-envelope.v3"}"#)]),
                &[],
                &BTreeMap::new()
            )
            .is_err()
        );
    }

    #[test]
    fn issue_json_always_emits_the_three_identity_fields() {
        let issue = BindingIssue {
            kind: "consumption_evidence_missing",
            approval_id: Some(APPROVAL_A.to_owned()),
            expected_digest: None,
            actual_digest: None,
            detail: "d".to_owned(),
        };
        let json = serde_json::to_value(&issue).unwrap();
        assert_eq!(json["approval_id"], serde_json::json!(APPROVAL_A));
        assert!(json["expected_digest"].is_null());
        assert!(json["actual_digest"].is_null());
    }
}
