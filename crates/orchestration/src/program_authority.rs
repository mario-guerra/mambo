//! Program authority (MAMBO-3-47, ADR-0012 §Decision item 5): the durable
//! record of the one concentrated human judgment of Gate D. Consuming the
//! DAG ratification approval writes a `program-authority.v1` artifact to
//! CAS and narrates a program evidence record whose outcome measure binds
//! the artifact digest (`program-authority.v1=<digest>`, mirroring the
//! `result-tree.v1=` execution convention). The record enumerates the
//! ratified member tickets and their risk tiers.
//!
//! Per ADR-0012's autonomy bound, this authority auto-grants future
//! per-ticket PLAN approvals for T0/T1 members only; T2+ members still
//! require fresh human plan approval at dispatch time (SALSA-3-37).
//! Merge autonomy is untouched (ADR-0011 governs). Note this bound is
//! deliberately stricter than the risk-tiers.v0 plan-approval table
//! (Auto through T2): program authority is a blanket grant over generated
//! work, so it stops at T1.

use artifact_store::ArtifactStore;
use contracts::{
    EvidenceSchemaVersionProbe, PROGRAM_EVIDENCE_SCHEMA_VERSION, ProgramEvidenceEnvelope, RiskTier,
    program_dag::ProgramDagManifest,
};
use evidence::{EvidenceRecord, EvidenceStore};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// Declared schema version of the program-authority artifact.
pub const PROGRAM_AUTHORITY_SCHEMA_VERSION: &str = "program-authority.v1";
/// The Gate D ratification gate name, used for the reserve/consume row and
/// the grant record's `approvals[]` entry (the DAG twin of `prd`).
pub const DAG_APPROVAL_GATE: &str = "dag";
/// Outcome-measure prefix binding the authority artifact digest on the
/// program chain, mirroring the `result-tree.v1=<digest>` convention.
pub const PROGRAM_AUTHORITY_MEASURE_PREFIX: &str = "program-authority.v1=";

/// The content-addressed program-authority record: who ratified which
/// decomposition tree, and the member tickets that ratification covers.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProgramAuthority {
    /// Always [`PROGRAM_AUTHORITY_SCHEMA_VERSION`].
    pub schema_version: String,
    /// The program request this authority belongs to.
    pub program_id: Uuid,
    /// Always [`DAG_APPROVAL_GATE`].
    pub gate: String,
    /// The human principal whose Gate D verdict this authority carries.
    pub approver: String,
    /// The consumed approval row (audit join key into the approvals store).
    pub approval_id: String,
    /// The ratified `decomposition-tree.v1` index digest the approval was
    /// bound to (MAMBO-3-46 §0.2: the index, never the bare manifest).
    pub approved_digest: String,
    /// The ratified member tickets, in manifest (build) order.
    pub members: Vec<AuthorityMember>,
}

/// One ratified member ticket, carried verbatim from the validated
/// `program-dag.v0` manifest.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AuthorityMember {
    pub id: String,
    pub path: String,
    pub title: String,
    pub risk_tier: RiskTier,
    pub budget_usd: f64,
}

impl ProgramAuthority {
    /// Builds the authority record from the ratified manifest. The caller
    /// must have loaded the manifest through the digest-verifying store
    /// path pinned by `approved_digest`'s tree index.
    #[must_use]
    pub fn from_ratified_manifest(
        manifest: &ProgramDagManifest,
        program_id: Uuid,
        approver: &str,
        approval_id: &str,
        approved_digest: &str,
    ) -> Self {
        Self {
            schema_version: PROGRAM_AUTHORITY_SCHEMA_VERSION.to_owned(),
            program_id,
            gate: DAG_APPROVAL_GATE.to_owned(),
            approver: approver.to_owned(),
            approval_id: approval_id.to_owned(),
            approved_digest: approved_digest.to_owned(),
            members: manifest
                .tickets
                .iter()
                .map(|ticket| AuthorityMember {
                    id: ticket.id.clone(),
                    path: ticket.path.clone(),
                    title: ticket.title.clone(),
                    risk_tier: ticket.risk_tier,
                    budget_usd: ticket.budget_usd,
                })
                .collect(),
        }
    }
}

/// The outcome measure binding an authority artifact digest on the chain.
#[must_use]
pub fn authority_measure(digest: &str) -> String {
    format!("{PROGRAM_AUTHORITY_MEASURE_PREFIX}{digest}")
}

/// Parses one outcome measure back into the authority artifact digest.
#[must_use]
pub fn authority_digest_from_measure(measure: &str) -> Option<&str> {
    measure
        .strip_prefix(PROGRAM_AUTHORITY_MEASURE_PREFIX)
        .filter(|digest| !digest.is_empty())
}

/// How a member ticket's future PLAN approval resolves from the program
/// authority (ADR-0012 autonomy bound).
#[derive(Debug, Clone, PartialEq)]
pub enum PlanApprovalResolution {
    /// T0/T1: the DAG ratification already covers the member's plan
    /// approval; dispatch proceeds without operator action, accountable to
    /// the Gate D approver and digest.
    AutoGranted {
        member_tier: RiskTier,
        approver: String,
        approval_id: String,
        approved_digest: String,
    },
    /// T2+: the authority grants nothing; a fresh human plan approval is
    /// required at dispatch time.
    HumanRequired { member_tier: RiskTier },
}

/// Resolves one member's future plan approval from the authority record.
/// Fails closed on a schema-version mismatch or an unknown member id.
pub fn resolve_member_plan_approval(
    authority: &ProgramAuthority,
    member_id: &str,
) -> Result<PlanApprovalResolution, String> {
    if authority.schema_version != PROGRAM_AUTHORITY_SCHEMA_VERSION {
        return Err(format!(
            "program-authority record declares schema_version {:?}, expected \
             {PROGRAM_AUTHORITY_SCHEMA_VERSION:?}",
            authority.schema_version
        ));
    }
    let member = authority
        .members
        .iter()
        .find(|member| member.id == member_id)
        .ok_or_else(|| {
            format!(
                "member {member_id} is not enumerated by the program-authority record \
                 for program {}; no authority exists for it",
                authority.program_id
            )
        })?;
    Ok(match member.risk_tier {
        RiskTier::T0 | RiskTier::T1 => PlanApprovalResolution::AutoGranted {
            member_tier: member.risk_tier,
            approver: authority.approver.clone(),
            approval_id: authority.approval_id.clone(),
            approved_digest: authority.approved_digest.clone(),
        },
        RiskTier::T2 | RiskTier::T3 => PlanApprovalResolution::HumanRequired {
            member_tier: member.risk_tier,
        },
    })
}

/// Locates the newest program-authority measure across a program chain's
/// raw evidence records. Program chains are mixed-schema (the
/// decomposition terminal is `evidence-envelope.v0`); only
/// `program-evidence.v0` records can carry the authority narration, so
/// other schema versions are skipped, not failed.
pub fn authority_digest_on_chain(records: &[EvidenceRecord]) -> Result<Option<String>, String> {
    for record in records.iter().rev() {
        let probe: EvidenceSchemaVersionProbe = serde_json::from_slice(&record.envelope)
            .map_err(|error| format!("evidence seq {}: invalid JSON: {error}", record.seq))?;
        if probe.schema_version != PROGRAM_EVIDENCE_SCHEMA_VERSION {
            continue;
        }
        let envelope: ProgramEvidenceEnvelope = serde_json::from_slice(&record.envelope)
            .map_err(|error| format!("evidence seq {}: invalid envelope: {error}", record.seq))?;
        if let Some(digest) = envelope
            .outcome
            .measures
            .iter()
            .flatten()
            .find_map(|measure| authority_digest_from_measure(measure))
        {
            return Ok(Some(digest.to_owned()));
        }
    }
    Ok(None)
}

/// Loads the chain's program-authority record through the digest-verifying
/// store path: locate the newest authority measure, fetch the artifact,
/// and verify it describes this program. Returns `Ok(None)` when the chain
/// carries no authority (the DAG was never ratified).
pub async fn load_chain_authority(
    evidence: &EvidenceStore,
    artifacts: &ArtifactStore,
    request_id: &str,
) -> Result<Option<ProgramAuthority>, String> {
    let records = evidence
        .get_by_request_id(request_id)
        .await
        .map_err(|error| error.to_string())?;
    let Some(digest) = authority_digest_on_chain(&records)? else {
        return Ok(None);
    };
    let bytes = artifacts
        .get(&digest)
        .await
        .map_err(|error| format!("program-authority artifact read failed: {error}"))?
        .ok_or_else(|| format!("program-authority artifact {digest} is missing"))?;
    let authority: ProgramAuthority = serde_json::from_slice(&bytes.content)
        .map_err(|error| format!("stored program-authority record is invalid: {error}"))?;
    if authority.schema_version != PROGRAM_AUTHORITY_SCHEMA_VERSION {
        return Err(format!(
            "program-authority artifact {digest} declares schema_version {:?}",
            authority.schema_version
        ));
    }
    if authority.program_id.to_string() != request_id {
        return Err(format!(
            "program-authority artifact {digest} belongs to program {}, not {request_id}",
            authority.program_id
        ));
    }
    Ok(Some(authority))
}

/// One-call resolution for dispatch (SALSA-3-37 seam): loads the chain's
/// authority and resolves the member's plan approval from it. Fails closed
/// when the chain carries no ratified authority.
pub async fn resolve_plan_approval_on_chain(
    evidence: &EvidenceStore,
    artifacts: &ArtifactStore,
    request_id: &str,
    member_id: &str,
) -> Result<PlanApprovalResolution, String> {
    let authority = load_chain_authority(evidence, artifacts, request_id)
        .await?
        .ok_or_else(|| {
            format!("program {request_id} carries no ratified program-authority record")
        })?;
    resolve_member_plan_approval(&authority, member_id)
}

#[cfg(test)]
mod tests {
    use super::{
        AuthorityMember, PROGRAM_AUTHORITY_SCHEMA_VERSION, PlanApprovalResolution,
        ProgramAuthority, authority_digest_from_measure, authority_measure,
        resolve_member_plan_approval,
    };
    use contracts::{RiskTier, program_dag::ProgramDagManifest};
    use uuid::Uuid;

    const PROGRAM_ID: &str = "01900000-0000-7000-8000-000000000347";
    const DIGEST: &str = "sha256:1111111111111111111111111111111111111111111111111111111111111111";

    fn manifest() -> ProgramDagManifest {
        serde_json::from_value(serde_json::json!({
            "schema_version": "program-dag.v0",
            "ticket_namespace": "MAMBO-839",
            "tickets": [
                {"id": "MAMBO-839-01", "path": "tickets/MAMBO-839-01.md",
                 "title": "Low-tier member", "risk_tier": "T0", "budget_usd": 1.0},
                {"id": "MAMBO-839-02", "path": "tickets/MAMBO-839-02.md",
                 "title": "Mid-tier member", "risk_tier": "T1", "budget_usd": 2.0},
                {"id": "MAMBO-839-03", "path": "tickets/MAMBO-839-03.md",
                 "title": "High-tier member", "risk_tier": "T2", "budget_usd": 3.0}
            ],
            "edges": [],
            "p0_coverage": {}
        }))
        .expect("typed manifest")
    }

    fn authority() -> ProgramAuthority {
        ProgramAuthority::from_ratified_manifest(
            &manifest(),
            Uuid::parse_str(PROGRAM_ID).unwrap(),
            "operator/mario-guerra",
            "approval-row-id",
            DIGEST,
        )
    }

    #[test]
    fn authority_enumerates_members_and_tiers_from_the_manifest() {
        let authority = authority();
        assert_eq!(authority.schema_version, PROGRAM_AUTHORITY_SCHEMA_VERSION);
        assert_eq!(authority.gate, "dag");
        assert_eq!(authority.approved_digest, DIGEST);
        assert_eq!(
            authority
                .members
                .iter()
                .map(|m| (m.id.as_str(), m.risk_tier))
                .collect::<Vec<_>>(),
            vec![
                ("MAMBO-839-01", RiskTier::T0),
                ("MAMBO-839-02", RiskTier::T1),
                ("MAMBO-839-03", RiskTier::T2),
            ]
        );
    }

    #[test]
    fn measure_round_trips_the_artifact_digest() {
        let measure = authority_measure(DIGEST);
        assert_eq!(measure, format!("program-authority.v1={DIGEST}"));
        assert_eq!(authority_digest_from_measure(&measure), Some(DIGEST));
        assert_eq!(authority_digest_from_measure("program-authority.v1="), None);
        assert_eq!(authority_digest_from_measure("result-tree.v1=abc"), None);
    }

    /// ADR-0012 autonomy bound: T0 and T1 auto-grant from the ratifying
    /// approver without operator action; T2+ never do.
    #[test]
    fn t0_and_t1_members_auto_grant_but_t2_requires_a_human() {
        let authority = authority();
        for member in ["MAMBO-839-01", "MAMBO-839-02"] {
            match resolve_member_plan_approval(&authority, member).expect("resolves") {
                PlanApprovalResolution::AutoGranted {
                    approver,
                    approved_digest,
                    ..
                } => {
                    assert_eq!(approver, "operator/mario-guerra");
                    assert_eq!(approved_digest, DIGEST);
                }
                other => panic!("{member} must auto-grant, got {other:?}"),
            }
        }
        assert_eq!(
            resolve_member_plan_approval(&authority, "MAMBO-839-03").expect("resolves"),
            PlanApprovalResolution::HumanRequired {
                member_tier: RiskTier::T2
            }
        );
    }

    #[test]
    fn unknown_members_and_wrong_schema_versions_fail_closed() {
        let authority = authority();
        let error = resolve_member_plan_approval(&authority, "MAMBO-839-99").unwrap_err();
        assert!(error.contains("not enumerated"), "{error}");
        let mut wrong = authority;
        wrong.schema_version = "program-authority.v2".to_owned();
        let error = resolve_member_plan_approval(&wrong, "MAMBO-839-01").unwrap_err();
        assert!(error.contains("schema_version"), "{error}");
    }

    #[test]
    fn missing_member_fields_are_rejected_not_defaulted() {
        let member = AuthorityMember {
            id: "MAMBO-839-01".to_owned(),
            path: "tickets/MAMBO-839-01.md".to_owned(),
            title: "Low-tier member".to_owned(),
            risk_tier: RiskTier::T0,
            budget_usd: 1.0,
        };
        let bytes = serde_json::to_vec(&member).expect("serializes");
        let round: AuthorityMember = serde_json::from_slice(&bytes).expect("round trips");
        assert_eq!(round, member);
        assert!(serde_json::from_str::<AuthorityMember>("{\"id\":\"x\"}").is_err());
    }
}
