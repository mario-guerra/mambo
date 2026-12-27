//! Live assembly of the facts the program-dispatch sequencer consumes.
//!
//! Everything here reads durable records and derives; nothing is cached,
//! nothing is remembered between steps. That is what makes a crashed and
//! restarted dispatch workflow resume rather than restart: the queue is a
//! function of the chain, not of the workflow journal.
//!
//! The program chain is mixed-schema (the decomposition terminal is
//! `evidence-envelope.v0` while Gate P/PM/authority/dispatch narrations
//! are `program-evidence.v0`), and member chains are the ordinary
//! per-ticket schema. Rather than re-deriving every envelope shape, the
//! measure readers here probe generically for `outcome.measures`, which is
//! identical across all of them and is the only field dispatch narration
//! uses.

use std::collections::{BTreeMap, BTreeSet};

use artifact_store::ArtifactStore;
use contracts::{
    EvidenceEnvelope, ProgramRequestEnvelope,
    program_dag::{DagEdge, ProgramDagManifest},
};
use evidence::{EvidenceRecord, EvidenceStore};
use serde::Deserialize;
use uuid::Uuid;

use super::board::{BoardPosition, TakeFacts, position_for_decision};
use super::feature_sessions::{
    EdgeAmendment, ProgramFeatureTicket, apply_edge_amendments, parse_session_grant_measure,
};
use super::{
    DispatchControl, MemberLineage, MemberLineageState, ProgramDispatchFacts,
    parse_lineage_measure, parse_park_measure,
};
use crate::autonomy::assemble_plan_facts;
use crate::decomposition::{
    DAG_MANIFEST_PATH, DECOMPOSITION_TREE_SCHEMA_VERSION, DecompositionTreeIndex,
};
use crate::execution::closure::{
    self, ClosureDecision, EscalationDisposition, MemberExecution, MemberOutcome,
};
use crate::execution::tickets::validate_feature_ticket;
use crate::plan_resume::{REVISION_BASIS_PREFIX, plan_rejection_resumable};
use crate::program_authority::{
    PlanApprovalResolution, ProgramAuthority, load_chain_authority, resolve_member_plan_approval,
};

/// The measure the merge engine stamps on a performed merge. Matched as a
/// literal string on purpose: `merge` depends on `orchestration`, so this
/// crate cannot link it, exactly as [`crate::autonomy`] reads the
/// publication ledger by raw query rather than linking `gh`.
const MERGE_PERFORMED_MEASURE: &str = "merge.event=performed";

/// The measure that names a performed merge's resulting commit, stamped
/// by the same engine record. Matched literally for the same
/// no-reverse-dependency reason as [`MERGE_PERFORMED_MEASURE`].
const MERGE_COMMIT_MEASURE_PREFIX: &str = "merge.commit=";

/// Measure prefixes of the Gate D publication narration (`mambo approve
/// dag` stamps them). Matched literally: the CLI depends on this crate,
/// not the reverse.
const PUBLICATION_COMMIT_MEASURE_PREFIX: &str = "program-publication commit ";
const PUBLICATION_FILE_MEASURE_PREFIX: &str = "program-publication file ";
const PUBLICATION_SPEC_MEASURE_PREFIX: &str = "program-publication spec ";

/// A schema-agnostic view of the one envelope field dispatch narration
/// reads. Every evidence schema in the factory carries `outcome.measures`
/// in this shape.
#[derive(Debug, Deserialize)]
struct MeasureProbe {
    #[serde(default)]
    outcome: OutcomeProbe,
}

#[derive(Debug, Default, Deserialize)]
struct OutcomeProbe {
    #[serde(default)]
    measures: Option<Vec<String>>,
    #[serde(default)]
    status: Option<String>,
}

/// Every measure of a chain, oldest record first.
fn chain_measures(records: &[EvidenceRecord]) -> Vec<Vec<String>> {
    records
        .iter()
        .map(|record| {
            serde_json::from_slice::<MeasureProbe>(&record.envelope)
                .ok()
                .and_then(|probe| probe.outcome.measures)
                .unwrap_or_default()
        })
        .collect()
}

/// The assembled sequencer facts plus the submission inputs a dispatch
/// needs: the program request the members inherit from, and the chain's
/// pinned target refs.
#[derive(Debug, Clone)]
pub struct ProgramDispatchContext {
    pub facts: ProgramDispatchFacts,
    pub program: ProgramRequestEnvelope,
    pub target_refs: Vec<String>,
    /// The Gate D publication, when the chain records one. Members are
    /// pinned to its commit so their checkouts contain their tickets.
    pub publication: Option<PublicationFacts>,
    /// The newest performed member merge's resulting commit, so each
    /// subsequent member builds atop its merged dependencies rather than
    /// atop the bare publication commit.
    pub latest_merge_commit: Option<String>,
    /// Member id → the operator's newest REJECTED disposition text for
    /// that member's newest attempt, so a retry is briefed with the
    /// recorded guidance instead of re-raising settled questions.
    pub rejected_dispositions: BTreeMap<String, String>,
    /// Member id → the revision candidate derived from that member's
    /// newest rejected take, when one exists (hill climbing).
    pub revision_candidates: BTreeMap<String, RevisionCandidate>,
    /// Every rejected-terminal digest an arming narration already
    /// consumed (`revision-basis:` measures): one revision per terminal.
    pub consumed_revision_bases: BTreeSet<String>,
    /// Member id → consecutive trailing takes that were BOTH armed as
    /// revisions AND rejected — the plateau signal.
    pub consecutive_revision_rejections: BTreeMap<String, u32>,
    /// Narrated planning request id → the `revision-basis:` digest its
    /// arming narration carried, so a crash-window re-submission rebuilds
    /// the same revision-shaped request.
    pub narrated_revision_bases: BTreeMap<Uuid, String>,
    /// Narrated planning request id → that take's ClosureDecision-fidelity
    /// board facts (dashboard rethink MVP) — produced by the SAME
    /// [`assess_member_lineage`] call that derives the lineage state, so
    /// the board can never disagree with the sequencer.
    pub takes: BTreeMap<Uuid, TakeFacts>,
}

/// The durable facts of one member's newest rejected take, assessed for
/// revision-take arming: the lineage holding the draft, the rejecting
/// rulings disposition, the terminal's content identity, and whether the
/// terminal escalated at a revisable quality gate.
#[derive(Debug, Clone)]
pub struct RevisionCandidate {
    pub rejected_planning_request_id: Uuid,
    pub disposition_digest: String,
    /// sha256 of the rejected terminal's stored envelope bytes — the
    /// identity the `revision-basis:` arming measure cites.
    pub terminal_digest: String,
    /// True when the terminal escalated at a revisable gate
    /// ([`crate::plan_resume::plan_rejection_resumable`]).
    pub resumable: bool,
}

/// The Gate D publication read back off the program chain: the commit
/// that holds the ratified tickets and each member's published path.
#[derive(Debug, Clone)]
pub struct PublicationFacts {
    pub commit: String,
    /// Member id → repository-relative published ticket path.
    pub member_paths: BTreeMap<String, String>,
    /// Repository-relative path of the co-published architect-stage spec,
    /// absent on publications made before the spec rode along.
    pub spec_path: Option<String>,
}

/// The newest publication narrated on the chain. Newest wins on purpose:
/// a re-driven publication narrates the same derived commit again, and a
/// fresh ratification narrates a new one.
fn chain_publication(records: &[EvidenceRecord]) -> Option<PublicationFacts> {
    let all = chain_measures(records);
    let measures = all.iter().rev().find(|measures| {
        measures
            .iter()
            .any(|measure| measure.starts_with(PUBLICATION_COMMIT_MEASURE_PREFIX))
    })?;
    let commit = measures
        .iter()
        .find_map(|measure| measure.strip_prefix(PUBLICATION_COMMIT_MEASURE_PREFIX))?
        .to_owned();
    let spec_path = measures
        .iter()
        .find_map(|measure| measure.strip_prefix(PUBLICATION_SPEC_MEASURE_PREFIX))
        .and_then(|rest| rest.rsplit_once(' '))
        .map(|(path, _digest)| path.to_owned());
    let mut member_paths = BTreeMap::new();
    for measure in measures {
        let Some(rest) = measure.strip_prefix(PUBLICATION_FILE_MEASURE_PREFIX) else {
            continue;
        };
        let Some((path, _digest)) = rest.rsplit_once(' ') else {
            continue;
        };
        // The published file's stem is the member id by the publication
        // layout contract (docs/tickets/<program-id>/<member-id>.md).
        let Some(member_id) = std::path::Path::new(path)
            .file_stem()
            .and_then(|stem| stem.to_str())
        else {
            continue;
        };
        member_paths.insert(member_id.to_owned(), path.to_owned());
    }
    Some(PublicationFacts {
        commit,
        member_paths,
        spec_path,
    })
}

/// Operator grants read off the program chain for one park code. A park
/// names its member in the park measure; the operator's REJECTED
/// disposition resolving that exact park record grants the named member
/// once. `retry-exhausted` grants buy one more attempt
/// (`ProgramDispatchFacts::retry_grants`); `budget-envelope` grants
/// extend the epic envelope by the member's ratified allocation
/// (`ProgramDispatchFacts::budget_grants`). Accepted or unresolved parks
/// grant nothing.
fn chain_park_grants(records: &[EvidenceRecord], park_code: &str) -> BTreeMap<String, u32> {
    let mut parked_member_by_seq: BTreeMap<i64, String> = BTreeMap::new();
    let mut grants: BTreeMap<String, u32> = BTreeMap::new();
    for record in records {
        let Ok(probe) = serde_json::from_slice::<TerminalProbe>(&record.envelope) else {
            continue;
        };
        match probe.outcome.status.as_deref() {
            Some("escalated") => {
                let measures = serde_json::from_slice::<MeasureProbe>(&record.envelope)
                    .ok()
                    .and_then(|measure_probe| measure_probe.outcome.measures)
                    .unwrap_or_default();
                for measure in &measures {
                    if let Some((code, member_id)) = parse_park_measure(measure)
                        && code == park_code
                    {
                        parked_member_by_seq.insert(record.seq, member_id);
                    }
                }
            }
            Some("rejected") => {
                let Some(resolved_seq) = probe
                    .outcome
                    .disposition
                    .as_ref()
                    .and_then(|disposition| disposition.get("resolves_evidence_seq"))
                    .and_then(serde_json::Value::as_i64)
                else {
                    continue;
                };
                if let Some(member_id) = parked_member_by_seq.get(&resolved_seq) {
                    *grants.entry(member_id.clone()).or_default() += 1;
                }
            }
            _ => {}
        }
    }
    grants
}

/// Assembles every durable fact for one program: the ratified authority,
/// the ratified dependency edges, the narrated member lineages with their
/// live member-chain state, the epic envelope, the attributed spend, and
/// the recorded pause state.
pub async fn assemble_program_dispatch_facts(
    pool: &sqlx::PgPool,
    artifacts: &ArtifactStore,
    program_id: Uuid,
) -> Result<ProgramDispatchContext, String> {
    let evidence = EvidenceStore::new(pool.clone());
    let key = program_id.to_string();
    let records = evidence
        .get_by_request_id(&key)
        .await
        .map_err(|error| error.to_string())?;
    if records.is_empty() {
        return Err(format!("evidence request id not found: {key}"));
    }
    let authority = load_chain_authority(&evidence, artifacts, &key)
        .await?
        .ok_or_else(|| {
            format!(
                "program {key} carries no ratified program-authority record; run \
                 `mambo program approve-dag` before dispatch"
            )
        })?;
    let tree_index = load_ratified_tree_index(artifacts, &authority.approved_digest).await?;
    let ratified_edges = ratified_edges_from_index(artifacts, &tree_index).await?;
    let feature_tickets = load_feature_tickets(artifacts, &tree_index, &authority).await;
    let member_deliverables = load_member_deliverables(artifacts, &tree_index, &authority).await;
    let program = recover_program_envelope(&records, artifacts).await?;
    let target_refs = chain_target_refs(&records)?;

    let measures = chain_measures(&records);
    // Recorded operator seam-edge amendments fold over the ratified edges
    // in chain order (MAMBO-V2-05 `amend-edge`): the manifest stays
    // frozen; the amendments are evidence.
    let edges = apply_edge_amendments(
        ratified_edges,
        measures
            .iter()
            .flatten()
            .filter_map(|measure| EdgeAmendment::parse(measure)),
    );
    // Engine-native session sub-envelope raises (ADR-0015 R2), summed per
    // member off the chain's recorded grant measures.
    let mut session_grants: BTreeMap<String, f64> = BTreeMap::new();
    for (member_id, raise_usd, _) in measures
        .iter()
        .flatten()
        .filter_map(|measure| parse_session_grant_measure(measure))
    {
        *session_grants.entry(member_id).or_insert(0.0) += raise_usd;
    }
    let paused = measures
        .iter()
        .flatten()
        .filter_map(|measure| DispatchControl::parse(measure))
        .next_back()
        .is_some_and(|control| control == DispatchControl::Pause);

    // Lineage narrations grouped per record: a take armed as a revision
    // carries its `revision-basis:` measure in the SAME narration record
    // as its lineage measure (hill climbing).
    let narrated: Vec<(String, u32, Uuid, Option<String>)> = measures
        .iter()
        .flat_map(|group| {
            let basis = group
                .iter()
                .find_map(|measure| measure.strip_prefix(REVISION_BASIS_PREFIX))
                .map(str::to_owned);
            group
                .iter()
                .filter_map(|measure| parse_lineage_measure(measure))
                .map(move |(member, attempt, id)| (member, attempt, id, basis.clone()))
        })
        .collect();

    let mut lineages = Vec::with_capacity(narrated.len());
    let mut spend_ids: BTreeSet<String> = BTreeSet::new();
    let mut latest_merge: Option<(i64, String)> = None;
    // A member's newest rejected take: attempt, disposition digest, the
    // take's planning request id, and the terminal envelope bytes (when
    // the staged ESCALATED record was readable).
    struct NewestRejected {
        attempt: u32,
        disposition_digest: String,
        planning_request_id: Uuid,
        terminal_bytes: Option<Vec<u8>>,
    }
    let mut newest_rejected: BTreeMap<String, NewestRejected> = BTreeMap::new();
    let mut consumed_revision_bases: BTreeSet<String> = BTreeSet::new();
    let mut narrated_revision_bases: BTreeMap<Uuid, String> = BTreeMap::new();
    // Member id → takes in attempt order as (attempt, revision-armed,
    // rejected), the plateau-counting history.
    let mut take_history: BTreeMap<String, Vec<(u32, bool, bool)>> = BTreeMap::new();
    let mut takes: BTreeMap<Uuid, TakeFacts> = BTreeMap::new();
    for (member_id, attempt, planning_request_id, basis) in narrated {
        let resolution = resolve_member_plan_approval(&authority, &member_id)?;
        let mut assessment = assess_member_lineage(pool, planning_request_id, &resolution).await?;
        if let Some(disposition) = publish_refusal_disposition(&records, planning_request_id) {
            assessment.state = MemberLineageState::Escalated {
                gate: "publish-admission".to_owned(),
                disposition,
            };
            assessment.position = BoardPosition::Escalated {
                gate: "publish-admission".to_owned(),
                disposition,
                resolve_request_id: program_id,
            };
        }
        // The board read model (dashboard rethink MVP): the same
        // assessment that derived the lineage state publishes its
        // ClosureDecision-fidelity position, so board and sequencer can
        // never disagree.
        takes.insert(
            planning_request_id,
            TakeFacts {
                position: assessment.position.clone(),
                execution_request_ids: assessment.execution_request_ids.clone(),
            },
        );
        spend_ids.insert(planning_request_id.to_string());
        spend_ids.extend(assessment.spend_ids);
        if let Some((seq, commit)) = assessment.merge_commit
            && latest_merge
                .as_ref()
                .is_none_or(|(latest, _)| seq > *latest)
        {
            latest_merge = Some((seq, commit));
        }
        if let Some(basis_digest) = basis {
            consumed_revision_bases.insert(basis_digest.clone());
            narrated_revision_bases.insert(planning_request_id, basis_digest);
        }
        let rejected = matches!(
            assessment.state,
            MemberLineageState::Escalated {
                disposition: EscalationDisposition::Rejected,
                ..
            }
        );
        take_history.entry(member_id.clone()).or_default().push((
            attempt,
            narrated_revision_bases.contains_key(&planning_request_id),
            rejected,
        ));
        if let Some(digest) = assessment.rejected_disposition_digest
            && newest_rejected
                .get(&member_id)
                .is_none_or(|newest| attempt > newest.attempt)
        {
            newest_rejected.insert(
                member_id.clone(),
                NewestRejected {
                    attempt,
                    disposition_digest: digest,
                    planning_request_id,
                    terminal_bytes: assessment.rejected_terminal,
                },
            );
        }
        lineages.push(MemberLineage {
            member_id,
            attempt,
            planning_request_id,
            state: assessment.state,
        });
    }

    // Trailing consecutive takes that were BOTH revision-armed AND
    // rejected — the plateau signal. Any newer take (fresh, live,
    // converged, or accepted-escalation) resets the count to zero.
    let consecutive_revision_rejections: BTreeMap<String, u32> = take_history
        .into_iter()
        .map(|(member_id, takes)| (member_id, trailing_revision_rejections(takes)))
        .collect();

    // Revision candidates from each member's newest rejected take: the
    // arming decision is advisory here — the planning workflow re-derives
    // the basis fail-closed from the lineage chain before resuming.
    let mut revision_candidates = BTreeMap::new();
    for (member_id, newest) in &newest_rejected {
        let Some(bytes) = &newest.terminal_bytes else {
            continue;
        };
        let resumable = serde_json::from_slice::<EvidenceEnvelope>(bytes)
            .is_ok_and(|envelope| plan_rejection_resumable(&envelope));
        let terminal_digest = {
            use sha2::{Digest, Sha256};
            format!("sha256:{:x}", Sha256::digest(bytes))
        };
        revision_candidates.insert(
            member_id.clone(),
            RevisionCandidate {
                rejected_planning_request_id: newest.planning_request_id,
                disposition_digest: newest.disposition_digest.clone(),
                terminal_digest,
                resumable,
            },
        );
    }
    let mut rejected_dispositions = BTreeMap::new();
    for (member_id, newest) in &newest_rejected {
        let digest = &newest.disposition_digest;
        let Some(artifact) = artifacts.get(digest).await.map_err(|e| e.to_string())? else {
            continue; // fail open: guidance is an aid, never a dispatch gate
        };
        if let Ok(text) = String::from_utf8(artifact.content) {
            rejected_dispositions.insert(member_id.clone(), text);
        }
    }
    let spent_usd = attributed_spend(pool, &spend_ids).await?;
    let publication = chain_publication(&records);

    Ok(ProgramDispatchContext {
        facts: ProgramDispatchFacts {
            program_id,
            authority,
            edges,
            lineages,
            envelope_budget_usd: program.budgets.cost_usd,
            spent_usd,
            paused,
            retry_grants: chain_park_grants(&records, "retry-exhausted"),
            budget_grants: chain_park_grants(&records, "budget-envelope"),
            feature_tickets,
            session_grants,
            member_deliverables,
        },
        program,
        target_refs,
        publication,
        latest_merge_commit: latest_merge.map(|(_, commit)| commit),
        rejected_dispositions,
        revision_candidates,
        consumed_revision_bases,
        consecutive_revision_rejections,
        narrated_revision_bases,
        takes,
    })
}

/// Loads the ratified `decomposition-tree.v1` index the Gate D approval
/// was bound to — the digest-verifying root every ratified file (DAG
/// manifest, member tickets) is read through.
async fn load_ratified_tree_index(
    artifacts: &ArtifactStore,
    approved_digest: &str,
) -> Result<DecompositionTreeIndex, String> {
    let index_bytes = artifacts
        .get(approved_digest)
        .await
        .map_err(|error| format!("decomposition tree index read failed: {error}"))?
        .ok_or_else(|| format!("decomposition tree index {approved_digest} is missing"))?;
    let index: DecompositionTreeIndex = serde_json::from_slice(&index_bytes.content)
        .map_err(|error| format!("stored decomposition tree index is invalid: {error}"))?;
    if index.schema_version != DECOMPOSITION_TREE_SCHEMA_VERSION {
        return Err(format!(
            "decomposition tree index {approved_digest} declares schema_version {:?}, \
             expected {DECOMPOSITION_TREE_SCHEMA_VERSION:?}",
            index.schema_version
        ));
    }
    Ok(index)
}

/// The ratified DAG's dependency edges, read through an already-verified
/// tree index.
async fn ratified_edges_from_index(
    artifacts: &ArtifactStore,
    index: &DecompositionTreeIndex,
) -> Result<Vec<DagEdge>, String> {
    let manifest_ref = index
        .files
        .get(DAG_MANIFEST_PATH)
        .ok_or_else(|| format!("tree index does not name {DAG_MANIFEST_PATH}"))?;
    let manifest_bytes = artifacts
        .get(manifest_ref)
        .await
        .map_err(|error| format!("program-dag manifest read failed: {error}"))?
        .ok_or_else(|| format!("program-dag manifest {manifest_ref} is missing"))?;
    let manifest: ProgramDagManifest = serde_json::from_slice(&manifest_bytes.content)
        .map_err(|error| format!("stored program-dag manifest is invalid: {error}"))?;
    Ok(manifest.edges)
}

/// Loads the ratified DAG's dependency edges through the digest-verifying
/// store path the Gate D approval was bound to: the approved
/// `decomposition-tree.v1` index names the manifest's exact bytes.
pub async fn load_ratified_edges(
    artifacts: &ArtifactStore,
    approved_digest: &str,
) -> Result<Vec<DagEdge>, String> {
    let index = load_ratified_tree_index(artifacts, approved_digest).await?;
    ratified_edges_from_index(artifacts, &index).await
}

/// Loads the program's ratified feature tickets off the approved tree,
/// all-or-nothing: every authority member's ratified ticket must exist in
/// the tree and parse as a feature ticket (MAMBO-V2-04's pinned sections),
/// otherwise the result is empty — a pre-v2 program whose members are not
/// feature-shaped, for which the seam check is vacuous. A v2 planner
/// output that fails here fails at admission long before dispatch.
async fn load_feature_tickets(
    artifacts: &ArtifactStore,
    index: &DecompositionTreeIndex,
    authority: &ProgramAuthority,
) -> Vec<ProgramFeatureTicket> {
    let mut tickets = Vec::with_capacity(authority.members.len());
    for member in &authority.members {
        let Some(ticket_ref) = index.files.get(&member.path) else {
            return Vec::new();
        };
        let Ok(Some(bytes)) = artifacts.get(ticket_ref).await else {
            return Vec::new();
        };
        let Ok(ticket) = validate_feature_ticket(&bytes.content) else {
            return Vec::new();
        };
        tickets.push(ProgramFeatureTicket {
            member_id: member.id.clone(),
            ticket,
        });
    }
    tickets
}

/// Parses `- <path>` bullets following a `Deliverable paths:` or
/// `## Deliverable paths` header in a ticket markdown document.
fn parse_deliverable_paths(markdown: &str) -> Vec<String> {
    let mut paths = Vec::new();
    let mut in_block = false;
    for raw_line in markdown.lines() {
        let line = raw_line.trim();
        if !in_block {
            if line.eq_ignore_ascii_case("Deliverable paths:")
                || line.eq_ignore_ascii_case("## Deliverable paths")
            {
                in_block = true;
            }
            continue;
        }
        if line.is_empty() {
            if !paths.is_empty() {
                break;
            }
            continue;
        }
        if let Some(rest) = line.strip_prefix("- ") {
            let cleaned = rest.trim().trim_matches('`').trim();
            if !cleaned.is_empty() {
                paths.push(cleaned.to_owned());
            }
        } else {
            break;
        }
    }
    paths
}

/// Loads declared `Deliverable paths:` for every authority member directly
/// from the ratified decomposition tree so `program-dag.v0` programs can use
/// bounded parallel DAG dispatch safely across disjoint lanes.
async fn load_member_deliverables(
    artifacts: &ArtifactStore,
    index: &DecompositionTreeIndex,
    authority: &ProgramAuthority,
) -> BTreeMap<String, Vec<String>> {
    let mut map = BTreeMap::new();
    for member in &authority.members {
        let Some(ticket_ref) = index.files.get(&member.path) else {
            continue;
        };
        let Ok(Some(bytes)) = artifacts.get(ticket_ref).await else {
            continue;
        };
        let Ok(text) = std::str::from_utf8(&bytes.content) else {
            continue;
        };
        let paths = parse_deliverable_paths(text);
        if !paths.is_empty() {
            map.insert(member.id.clone(), paths);
        }
    }
    map
}

/// The program request — and with it the epic envelope every dispatch is
/// checked against — recovered off the chain's intake-classify stage
/// artifact, the same way `mambo program publish` recovers it.
async fn recover_program_envelope(
    records: &[EvidenceRecord],
    artifacts: &ArtifactStore,
) -> Result<ProgramRequestEnvelope, String> {
    #[derive(Deserialize)]
    struct StageProbe {
        #[serde(default)]
        stages: Vec<StageEntry>,
    }
    #[derive(Deserialize)]
    struct StageEntry {
        #[serde(default)]
        name: String,
        #[serde(default)]
        artifacts: Option<Vec<String>>,
    }
    let reference = records
        .iter()
        .filter_map(|record| serde_json::from_slice::<StageProbe>(&record.envelope).ok())
        .flat_map(|probe| probe.stages)
        .find(|stage| stage.name == "intake-classify")
        .and_then(|stage| stage.artifacts.and_then(|refs| refs.first().cloned()))
        .ok_or_else(|| {
            "no intake-classify stage artifact on the program chain; the epic envelope \
             cannot be recovered"
                .to_owned()
        })?;
    let bytes = artifacts
        .get(&reference)
        .await
        .map_err(|error| format!("program envelope read failed: {error}"))?
        .ok_or_else(|| format!("program envelope artifact {reference} is missing"))?;
    serde_json::from_slice(&bytes.content)
        .map_err(|error| format!("stored program envelope is invalid: {error}"))
}

/// The chain's pinned target refs, from the newest record that records
/// any. Members are planned against the same pinned checkout the program
/// was decomposed from.
fn chain_target_refs(records: &[EvidenceRecord]) -> Result<Vec<String>, String> {
    #[derive(Deserialize)]
    struct ProvenanceProbe {
        #[serde(default)]
        provenance: ProvenanceBlock,
    }
    #[derive(Default, Deserialize)]
    struct ProvenanceBlock {
        #[serde(default)]
        target_refs: Option<Vec<String>>,
    }
    records
        .iter()
        .rev()
        .filter_map(|record| serde_json::from_slice::<ProvenanceProbe>(&record.envelope).ok())
        .find_map(|probe| probe.provenance.target_refs.filter(|refs| !refs.is_empty()))
        .ok_or_else(|| {
            "the program chain's provenance records no target refs; member dispatch \
             cannot pin the checkout"
                .to_owned()
        })
}

/// Cumulative gateway-metered spend attributed to a program's member
/// request ids. Members are the program's spend (ticket §2.5); the
/// program's own PM and decomposition stages were spent before Gate D and
/// are not part of the dispatch envelope check.
async fn attributed_spend(
    pool: &sqlx::PgPool,
    request_ids: &BTreeSet<String>,
) -> Result<f64, String> {
    if request_ids.is_empty() {
        return Ok(0.0);
    }
    let ids: Vec<String> = request_ids.iter().cloned().collect();
    let total: Option<f64> = sqlx::query_scalar(
        "SELECT COALESCE(SUM(cost_usd), 0)::double precision FROM model_gateway_attribution \
         WHERE request_id = ANY($1)",
    )
    .bind(&ids)
    .fetch_one(pool)
    .await
    .map_err(|error| format!("attribution read failed: {error}"))?;
    Ok(total.unwrap_or_default())
}

/// One member lineage's derived state plus the request ids whose spend is
/// attributed to the program.
struct LineageAssessment {
    state: MemberLineageState,
    /// The take's ClosureDecision-fidelity board position, derived from
    /// the SAME match that produced `state` (dashboard rethink MVP) —
    /// one derivation, two fidelities.
    position: BoardPosition,
    /// Execution request ids in the take's lineage, oldest first — the
    /// evidence chains that date this take's liveness on the board.
    execution_request_ids: Vec<Uuid>,
    spend_ids: Vec<String>,
    /// The newest performed merge's `(evidence seq, commit)` when this
    /// lineage is merged, so dispatch can pin later members atop it.
    merge_commit: Option<(i64, String)>,
    /// The artifact digest of the newest REJECTED disposition on this
    /// lineage's chain, so a retry can be briefed with the operator's
    /// recorded guidance instead of re-raising the same questions.
    rejected_disposition_digest: Option<String>,
    /// The stored envelope bytes of this lineage's escalated planning
    /// terminal when its escalation was REJECTED — the revision-take
    /// basis (hill climbing).
    rejected_terminal: Option<Vec<u8>>,
}

/// Derives one member lineage's state from that member's OWN chains:
/// planning terminal, plan approval, plan closure, publication ledger, and
/// merge records. Nothing here consults program-workflow state.
async fn assess_member_lineage(
    pool: &sqlx::PgPool,
    planning_request_id: Uuid,
    resolution: &PlanApprovalResolution,
) -> Result<LineageAssessment, String> {
    let evidence = EvidenceStore::new(pool.clone());
    let key = planning_request_id.to_string();
    let records = evidence
        .get_by_request_id(&key)
        .await
        .map_err(|error| error.to_string())?;
    if records.is_empty() {
        // Narrated but not yet (or only just) submitted. The submission is
        // keyed by this same derived id, so the driver converges on it.
        return Ok(LineageAssessment {
            state: MemberLineageState::Running,
            position: BoardPosition::Dispatched,
            execution_request_ids: Vec::new(),
            spend_ids: Vec::new(),
            merge_commit: None,
            rejected_disposition_digest: None,
            rejected_terminal: None,
        });
    }
    if let Some(gate) = escalated_gate(&records) {
        let disposition = chain_disposition(&records);
        // A disposition on a product-clarification bounce arms the retry
        // whichever way it was decided: the bounce asks questions, the
        // disposition document answers them, and the only forward path
        // either way is a fresh take briefed with that document. No
        // resume flavor serves the product front door (gap #74 is
        // critique-only), so holding an accepted bounce would park the
        // member forever on a resolution that resolved nothing.
        let retry_armed = disposition == EscalationDisposition::Rejected
            || (disposition == EscalationDisposition::Accepted
                && gate == crate::workflow::PRODUCT_CLARIFICATION_GATE);
        let rejected_disposition_digest = retry_armed
            .then(|| chain_disposition_digest(&records))
            .flatten();
        let rejected_terminal = retry_armed
            .then(|| escalated_terminal_bytes(&records))
            .flatten();
        return Ok(LineageAssessment {
            // A planning-chain escalation resolves on the planning chain
            // itself, so the board's resolve target is this request id.
            position: BoardPosition::Escalated {
                gate: gate.clone(),
                disposition,
                resolve_request_id: planning_request_id,
            },
            state: MemberLineageState::Escalated { gate, disposition },
            execution_request_ids: Vec::new(),
            spend_ids: Vec::new(),
            merge_commit: None,
            rejected_disposition_digest,
            rejected_terminal,
        });
    }
    if is_abandoned(&records) {
        // An abandoned planning run (e.g., exhausted grammar repair or daily
        // ceiling) is terminal and will never produce a converged plan. Treat
        // it as a consumed failed lineage (`disposition: Rejected`) so
        // `program_dispatch::derive` immediately advances to the next bounded
        // retry (or parks `retry-exhausted`) instead of deadlocking forever in
        // `MemberLineageState::Running`.
        return Ok(LineageAssessment {
            position: BoardPosition::Escalated {
                gate: "plan-abandoned".to_owned(),
                disposition: EscalationDisposition::Rejected,
                resolve_request_id: planning_request_id,
            },
            state: MemberLineageState::Escalated {
                gate: "plan-abandoned".to_owned(),
                disposition: EscalationDisposition::Rejected,
            },
            execution_request_ids: Vec::new(),
            spend_ids: Vec::new(),
            merge_commit: None,
            rejected_disposition_digest: None,
            rejected_terminal: None,
        });
    }

    let context = match assemble_plan_facts(pool, &key).await {
        Ok(context) => context,
        // No converged plan yet: planning is still in flight.
        Err(_) => {
            return Ok(LineageAssessment {
                state: MemberLineageState::Running,
                position: BoardPosition::Planning,
                execution_request_ids: Vec::new(),
                spend_ids: Vec::new(),
                merge_commit: None,
                rejected_disposition_digest: None,
                rejected_terminal: None,
            });
        }
    };
    let execution_request_ids: Vec<Uuid> = context
        .facts
        .executions
        .iter()
        .map(|execution| execution.request_id)
        .collect();
    let spend_ids: Vec<String> = execution_request_ids.iter().map(Uuid::to_string).collect();

    // ADR-0012's autonomy bound is stricter than the risk-tiers.v0 plan
    // table: a T2+ member's converged plan waits for a FRESH human
    // approval, which the program authority never supplies.
    if matches!(resolution, PlanApprovalResolution::HumanRequired { .. })
        && context.facts.executions.is_empty()
    {
        return Ok(LineageAssessment {
            state: MemberLineageState::AwaitingHumanApproval,
            position: BoardPosition::PlanApproval,
            execution_request_ids,
            spend_ids,
            merge_commit: None,
            rejected_disposition_digest: None,
            rejected_terminal: None,
        });
    }

    let newest_execution = execution_request_ids.last().copied();
    let mut merge_commit = None;
    let mut rejected_disposition_digest = None;
    let (state, position) = match closure::derive(&context.facts) {
        Ok(decision @ ClosureDecision::Complete) => {
            let (merged, newest) =
                member_merge_commit(&evidence, &context.facts.executions).await?;
            let commit = newest.as_ref().map(|(_, commit)| commit.clone());
            let position = position_for_decision(&decision, merged, commit, newest_execution);
            if merged {
                merge_commit = newest;
                (MemberLineageState::Merged, position)
            } else {
                // Converged and published, merge not yet recorded: the
                // merge-policy engine owns it. Dependents stay blocked
                // until the merge record exists.
                (MemberLineageState::Running, position)
            }
        }
        Ok(decision @ ClosureDecision::EscalationParked { .. }) => {
            let position = position_for_decision(&decision, false, None, newest_execution);
            let ClosureDecision::EscalationParked {
                gate,
                disposition,
                execution_request_id,
                ..
            } = decision
            else {
                unreachable!("matched EscalationParked above");
            };
            // The rejecting rulings live on the EXECUTION chain — the
            // operator disposed the execution's escalation there, and the
            // planning chain never saw the document. Read the retry
            // briefing from that chain so the next take is armed with the
            // NEWEST rulings instead of a stale planning-era disposition.
            // An operator kill carries no disposition and contributes
            // nothing, leaving older rulings as the newest guidance.
            if disposition == EscalationDisposition::Rejected {
                let execution_records = evidence
                    .get_by_request_id(&execution_request_id.to_string())
                    .await
                    .map_err(|error| error.to_string())?;
                rejected_disposition_digest = chain_disposition_digest(&execution_records);
            }
            (
                MemberLineageState::Escalated { gate, disposition },
                position,
            )
        }
        Ok(decision) => (
            MemberLineageState::Running,
            position_for_decision(&decision, false, None, newest_execution),
        ),
        Err(refusal) => {
            return Err(format!("member plan {key} has invalid lineage: {refusal}"));
        }
    };
    Ok(LineageAssessment {
        state,
        position,
        execution_request_ids,
        spend_ids,
        merge_commit,
        rejected_disposition_digest,
        // An execution-stage rejection briefs the next take through the
        // disposition document alone: the converged plan was never the
        // defect, so there is no planning terminal to revise against.
        rejected_terminal: None,
    })
}

/// A probe for the fields that distinguish a terminal from a narration.
/// Narrations and grants carry an empty `stages` list by house convention,
/// so the newest record that asserts work is the chain's live terminal —
/// including after an answer-clarifications resume appends a converged
/// terminal behind an earlier escalation.
#[derive(Deserialize)]
struct TerminalProbe {
    #[serde(default)]
    stages: Vec<serde_json::Value>,
    #[serde(default)]
    outcome: TerminalOutcome,
}

#[derive(Default, Deserialize)]
struct TerminalOutcome {
    #[serde(default)]
    status: Option<String>,
    #[serde(default)]
    escalation: Option<EscalationBlock>,
    #[serde(default)]
    disposition: Option<serde_json::Value>,
}

#[derive(Deserialize)]
struct EscalationBlock {
    #[serde(default)]
    gate: Option<String>,
}

/// The gate of the chain's live terminal when that terminal is escalated.
fn escalated_gate(records: &[EvidenceRecord]) -> Option<String> {
    let terminal = records.iter().rev().find_map(|record| {
        serde_json::from_slice::<TerminalProbe>(&record.envelope)
            .ok()
            .filter(|probe| !probe.stages.is_empty())
    })?;
    if terminal.outcome.status.as_deref() != Some("escalated") {
        return None;
    }
    Some(
        terminal
            .outcome
            .escalation
            .and_then(|block| block.gate)
            .unwrap_or_else(|| "unspecified".to_owned()),
    )
}

/// True when the chain carries a terminal `abandoned` outcome record (for
/// example, a planning run whose tickets stage exhausted grammar repair).
fn is_abandoned(records: &[EvidenceRecord]) -> bool {
    records.iter().rev().any(|record| {
        serde_json::from_slice::<TerminalProbe>(&record.envelope)
            .ok()
            .and_then(|probe| probe.outcome.status)
            .as_deref()
            == Some("abandoned")
    })
}

/// Checks whether the program chain carries a deterministic `publish-refused`
/// escalation for `planning_request_id`, and returns its disposition state
/// (unresolved, accepted, or rejected).
fn publish_refusal_disposition(
    program_records: &[EvidenceRecord],
    planning_request_id: Uuid,
) -> Option<EscalationDisposition> {
    let prefix = format!(
        "{}{planning_request_id} ",
        super::driver::PUBLISH_REFUSED_MEASURE_PREFIX
    );
    let mut refused_seq: Option<i64> = None;
    let mut disposition = EscalationDisposition::Unresolved;
    for record in program_records {
        let Ok(probe) = serde_json::from_slice::<TerminalProbe>(&record.envelope) else {
            continue;
        };
        match probe.outcome.status.as_deref() {
            Some("escalated") => {
                let measures = serde_json::from_slice::<MeasureProbe>(&record.envelope)
                    .ok()
                    .and_then(|m| m.outcome.measures)
                    .unwrap_or_default();
                if measures.iter().any(|m| m.starts_with(&prefix)) {
                    refused_seq = Some(record.seq);
                    disposition = EscalationDisposition::Unresolved;
                }
            }
            Some("rejected") => {
                if let Some(target_seq) = refused_seq
                    && probe
                        .outcome
                        .disposition
                        .as_ref()
                        .and_then(|d| d.get("resolves_evidence_seq"))
                        .and_then(serde_json::Value::as_i64)
                        .is_some_and(|resolved| resolved >= target_seq)
                {
                    disposition = EscalationDisposition::Rejected;
                }
            }
            Some("accepted") => {
                if let Some(target_seq) = refused_seq
                    && probe
                        .outcome
                        .disposition
                        .as_ref()
                        .and_then(|d| d.get("resolves_evidence_seq"))
                        .and_then(serde_json::Value::as_i64)
                        .is_some_and(|resolved| resolved >= target_seq)
                {
                    disposition = EscalationDisposition::Accepted;
                }
            }
            _ => {}
        }
    }
    refused_seq.map(|_| disposition)
}

/// The plateau count: trailing consecutive takes of one member — in
/// attempt order — that were BOTH revision-armed AND rejected. Any newer
/// take in a different state (fresh-armed, live, converged, or an
/// accepted escalation) resets the count to zero.
fn trailing_revision_rejections(mut takes: Vec<(u32, bool, bool)>) -> u32 {
    takes.sort_by_key(|(attempt, ..)| *attempt);
    let count = takes
        .iter()
        .rev()
        .take_while(|(_, revision_armed, rejected)| *revision_armed && *rejected)
        .count();
    u32::try_from(count).unwrap_or(u32::MAX)
}

/// The stored envelope bytes of the chain's escalated planning terminal
/// (the newest staged record), mirroring `escalated_gate`'s read, so a
/// revision take can be seeded from the exact bytes the operator rejected.
fn escalated_terminal_bytes(records: &[EvidenceRecord]) -> Option<Vec<u8>> {
    records
        .iter()
        .rev()
        .find(|record| {
            serde_json::from_slice::<TerminalProbe>(&record.envelope)
                .ok()
                .is_some_and(|probe| {
                    !probe.stages.is_empty() && probe.outcome.status.as_deref() == Some("escalated")
                })
        })
        .map(|record| record.envelope.clone())
}

/// The accountable disposition of a chain's escalation: the newest
/// disposition-resolution record decides, exactly as plan closure reads
/// execution dispositions.
fn chain_disposition(records: &[EvidenceRecord]) -> EscalationDisposition {
    records
        .iter()
        .rev()
        .filter_map(|record| serde_json::from_slice::<TerminalProbe>(&record.envelope).ok())
        .find(|probe| probe.outcome.disposition.is_some())
        .map_or(EscalationDisposition::Unresolved, |probe| {
            match probe.outcome.status.as_deref() {
                Some("accepted") => EscalationDisposition::Accepted,
                Some("rejected") => EscalationDisposition::Rejected,
                _ => EscalationDisposition::Unresolved,
            }
        })
}

/// The artifact digest carried by the chain's newest disposition record,
/// mirroring `chain_disposition`'s newest-wins read.
fn chain_disposition_digest(records: &[EvidenceRecord]) -> Option<String> {
    records
        .iter()
        .rev()
        .filter_map(|record| serde_json::from_slice::<TerminalProbe>(&record.envelope).ok())
        .find_map(|probe| probe.outcome.disposition)
        .and_then(|disposition| {
            disposition
                .get("artifact_digest")
                .and_then(serde_json::Value::as_str)
                .map(str::to_owned)
        })
}

/// The executions of a member lineage that owe a performed-merge record:
/// every converged take. Rejected escalations are dead and superseded by
/// a re-armed take (gap #62), so they owe nothing; an execution still in
/// flight or parked means the lineage cannot count as merged at all
/// (`None`). An empty obligation list also returns `None`: a member with
/// nothing merged satisfies no dependency edge.
fn merge_obligations(executions: &[MemberExecution]) -> Option<Vec<&MemberExecution>> {
    let mut obligations = Vec::new();
    for execution in executions {
        match &execution.outcome {
            Some(MemberOutcome::Converged { .. }) => obligations.push(execution),
            Some(MemberOutcome::Escalated {
                disposition: EscalationDisposition::Rejected,
                ..
            }) => {}
            _ => return None,
        }
    }
    if obligations.is_empty() {
        None
    } else {
        Some(obligations)
    }
}

/// Whether every converged execution of a member lineage carries a
/// performed-merge record on its chain. "MERGED per the evidence chain"
/// is the only thing that satisfies a dependency edge; takes that were
/// resolve-rejected and re-armed are superseded, not unmerged. Shared
/// with the driver's intra-member progression probe, which uses the same
/// merged-lineage truth to gate the next ticket's dispatch.
pub(crate) async fn member_merge_commit(
    evidence: &EvidenceStore,
    executions: &[MemberExecution],
) -> Result<(bool, Option<(i64, String)>), String> {
    let Some(obligations) = merge_obligations(executions) else {
        return Ok((false, None));
    };
    let mut newest: Option<(i64, String)> = None;
    for execution in obligations {
        let records = evidence
            .get_by_request_id(&execution.request_id.to_string())
            .await
            .map_err(|error| error.to_string())?;
        let mut merged = false;
        for record in &records {
            let measures = serde_json::from_slice::<MeasureProbe>(&record.envelope)
                .ok()
                .and_then(|probe| probe.outcome.measures)
                .unwrap_or_default();
            if !measures
                .iter()
                .any(|measure| measure == MERGE_PERFORMED_MEASURE)
            {
                continue;
            }
            merged = true;
            if let Some(commit) = measures
                .iter()
                .find_map(|measure| measure.strip_prefix(MERGE_COMMIT_MEASURE_PREFIX))
                && newest.as_ref().is_none_or(|(seq, _)| record.seq > *seq)
            {
                newest = Some((record.seq, commit.to_owned()));
            }
        }
        if !merged {
            return Ok((false, None));
        }
    }
    Ok((true, newest))
}

/// The converged executions of a member lineage that still owe a
/// performed-merge record, in take order — the delivery probe's work
/// queue. Empty when the lineage has no obligations yet (a take is in
/// flight, parked, or nothing converged) or when everything owed is
/// merged; the same obligation rule as [`member_merge_commit`].
pub(crate) async fn unmerged_merge_obligations(
    evidence: &EvidenceStore,
    executions: &[MemberExecution],
) -> Result<Vec<uuid::Uuid>, String> {
    let Some(obligations) = merge_obligations(executions) else {
        return Ok(Vec::new());
    };
    let mut unmerged = Vec::new();
    for execution in obligations {
        let records = evidence
            .get_by_request_id(&execution.request_id.to_string())
            .await
            .map_err(|error| error.to_string())?;
        if !records_carry_performed_merge(&records) {
            unmerged.push(execution.request_id);
        }
    }
    Ok(unmerged)
}

/// Whether any record on one execution's chain carries the
/// performed-merge measure — the pure heart of the obligation check.
fn records_carry_performed_merge(records: &[EvidenceRecord]) -> bool {
    records.iter().any(|record| {
        serde_json::from_slice::<MeasureProbe>(&record.envelope)
            .ok()
            .and_then(|probe| probe.outcome.measures)
            .unwrap_or_default()
            .iter()
            .any(|measure| measure == MERGE_PERFORMED_MEASURE)
    })
}

/// The status word of a chain's newest record, for operator rendering.
#[must_use]
pub fn latest_status(records: &[EvidenceRecord]) -> Option<String> {
    records.iter().rev().find_map(|record| {
        serde_json::from_slice::<MeasureProbe>(&record.envelope)
            .ok()
            .and_then(|probe| probe.outcome.status)
    })
}

#[cfg(test)]
mod tests {
    use super::super::feature_sessions::session_grant_measure;
    use super::*;
    use evidence::EvidenceRecord;

    fn record(seq: i64, envelope: serde_json::Value) -> EvidenceRecord {
        EvidenceRecord {
            seq,
            request_id: "01900000-0000-7000-8000-000000000337".to_owned(),
            envelope: serde_json::to_vec(&envelope).expect("fixture envelope"),
            prev_record_hash: format!("hash-{}", seq - 1),
            record_hash: format!("hash-{seq}"),
        }
    }

    fn execution(take: u32, outcome: Option<MemberOutcome>) -> MemberExecution {
        MemberExecution {
            request_id: uuid::Uuid::from_u128(take.into()),
            ticket_index: 1,
            asserted_plan_digest: "sha256:plan".to_owned(),
            outcome,
        }
    }

    /// AC3 (MAMBO-V2-05): an `amend-edge` operator verb round-trips as an
    /// evidence record — the recorded measure parses back and the facts
    /// fold applies it over the ratified edges in chain order, exactly as
    /// the live assembly does.
    #[test]
    fn amend_edge_round_trips_as_an_evidence_record_and_folds_into_edges() {
        use super::super::feature_sessions::{EdgeAmendment, EdgeAmendmentAction};
        let amendment = EdgeAmendment {
            action: EdgeAmendmentAction::Add,
            from: "FEAT-02".to_owned(),
            to: "FEAT-01".to_owned(),
        };
        let records = vec![
            record(1, serde_json::json!({"outcome": {"status": "pending"}})),
            record(
                2,
                serde_json::json!({"outcome": {
                    "status": "pending",
                    "measures": [amendment.measure()],
                }}),
            ),
        ];
        let measures = chain_measures(&records);
        let recovered: Vec<EdgeAmendment> = measures
            .iter()
            .flatten()
            .filter_map(|measure| EdgeAmendment::parse(measure))
            .collect();
        assert_eq!(recovered, vec![amendment.clone()]);
        let edges = apply_edge_amendments(
            vec![DagEdge {
                from: "FEAT-03".to_owned(),
                to: "FEAT-01".to_owned(),
            }],
            recovered,
        );
        assert_eq!(edges.len(), 2);
        assert_eq!(edges[1].from, "FEAT-02");
        assert_eq!(edges[1].to, "FEAT-01");

        // A later remove record folds after the add, in chain order.
        let remove = EdgeAmendment {
            action: EdgeAmendmentAction::Remove,
            ..amendment
        };
        let records = vec![record(
            3,
            serde_json::json!({"outcome": {"status": "pending", "measures": [remove.measure()]}}),
        )];
        let edges = apply_edge_amendments(
            edges,
            chain_measures(&records)
                .iter()
                .flatten()
                .filter_map(|measure| EdgeAmendment::parse(measure)),
        );
        assert_eq!(edges.len(), 1);
        assert_eq!(edges[0].from, "FEAT-03");
    }

    /// Session sub-envelope grants read back off the chain's recorded
    /// grant measures, summed per member — the ADR-0015 R2 lane's durable
    /// half, exactly as the live assembly sums them.
    #[test]
    fn session_grants_read_back_summed_per_member() {
        let records = vec![
            record(
                1,
                serde_json::json!({"outcome": {
                    "status": "accepted",
                    "measures": [session_grant_measure("FEAT-01", 25.0, 100.0)],
                }}),
            ),
            record(
                2,
                serde_json::json!({"outcome": {
                    "status": "accepted",
                    "measures": [session_grant_measure("FEAT-01", 10.0, 110.0)],
                }}),
            ),
        ];
        let mut session_grants: BTreeMap<String, f64> = BTreeMap::new();
        for (member_id, raise_usd, _) in chain_measures(&records)
            .iter()
            .flatten()
            .filter_map(|measure| parse_session_grant_measure(measure))
        {
            *session_grants.entry(member_id).or_insert(0.0) += raise_usd;
        }
        assert!((session_grants["FEAT-01"] - 35.0).abs() < f64::EPSILON);
    }

    /// The performed-merge probe keys on the exact `merge.event=performed`
    /// measure the merge engine records — the same shape
    /// [`member_merge_commit`] and the delivery probe's work queue read.
    #[test]
    fn performed_merge_probe_keys_on_the_recorded_measure() {
        let merged = record(
            2,
            serde_json::json!({
                "outcome": {"measures": ["merge.event=performed", "merge.commit=abc123"]}
            }),
        );
        let verdict_only = record(
            1,
            serde_json::json!({
                "outcome": {"measures": ["merge.event=verdict", "decision=hold-for-human"]}
            }),
        );
        let unrelated = record(0, serde_json::json!({"outcome": {"status": "accepted"}}));

        assert!(records_carry_performed_merge(&[
            unrelated.clone(),
            verdict_only.clone(),
            merged
        ]));
        assert!(!records_carry_performed_merge(&[unrelated, verdict_only]));
        assert!(!records_carry_performed_merge(&[]));
    }

    /// Rejected (re-armed) takes are superseded, not unmerged: only
    /// converged takes owe a merge record, while an in-flight or parked
    /// take blocks the lineage outright.
    #[test]
    fn merge_obligations_skip_rejected_takes_and_block_on_live_ones() {
        let converged = MemberOutcome::Converged {
            result_tree_digest: "sha256:tree".to_owned(),
        };
        let rejected = MemberOutcome::Escalated {
            gate: "test".to_owned(),
            disposition: EscalationDisposition::Rejected,
        };
        let unresolved = MemberOutcome::Escalated {
            gate: "test".to_owned(),
            disposition: EscalationDisposition::Unresolved,
        };

        // A re-armed lineage: three rejected takes, one converged.
        let lineage = vec![
            execution(6, Some(rejected.clone())),
            execution(7, Some(rejected.clone())),
            execution(8, Some(rejected.clone())),
            execution(9, Some(converged.clone())),
        ];
        let obligations = merge_obligations(&lineage).expect("the converged take owes a merge");
        assert_eq!(obligations.len(), 1);
        assert_eq!(obligations[0].request_id, uuid::Uuid::from_u128(9));

        // An in-flight take (no terminal) blocks the lineage.
        assert!(merge_obligations(&[execution(1, None)]).is_none());
        // A parked escalation blocks the lineage.
        assert!(merge_obligations(&[execution(1, Some(unresolved))]).is_none());
        // Nothing converged satisfies no dependency edge.
        assert!(merge_obligations(&[execution(1, Some(rejected))]).is_none());
        assert!(merge_obligations(&[]).is_none());
    }

    /// Dispatch narration must be readable off every evidence schema the
    /// mixed program chain carries, without decoding the whole envelope.
    #[test]
    fn measures_are_read_across_mixed_schema_records() {
        let records = vec![
            record(
                1,
                serde_json::json!({
                    "schema_version": "evidence-envelope.v0",
                    "outcome": {"status": "accepted", "measures": ["result-tree.v1=abc"]}
                }),
            ),
            record(
                2,
                serde_json::json!({
                    "schema_version": "program-evidence.v0",
                    "outcome": {
                        "status": "accepted",
                        "measures": [
                            "program-dispatch lineage EPIC-01 0 \
                             01900000-0000-7000-8000-000000000101"
                        ]
                    }
                }),
            ),
            record(
                3,
                serde_json::json!({"schema_version": "program-evidence.v0"}),
            ),
        ];
        let measures = chain_measures(&records);
        assert_eq!(measures.len(), 3);
        assert!(measures[2].is_empty());
        let lineages: Vec<_> = measures
            .iter()
            .flatten()
            .filter_map(|measure| parse_lineage_measure(measure))
            .collect();
        assert_eq!(lineages.len(), 1);
        assert_eq!(lineages[0].0, "EPIC-01");
    }

    /// The newest publication narration wins, and member ids are derived
    /// from the published file stems so dispatch can brief each member
    /// with its OWN published ticket.
    #[test]
    fn chain_publication_reads_the_newest_narration_and_maps_member_paths() {
        let records = vec![
            record(
                1,
                serde_json::json!({
                    "schema_version": "program-evidence.v0",
                    "outcome": {"status": "accepted", "measures": [
                        "program-publication commit aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
                        "program-publication file docs/tickets/p/EPIC-01.md sha256:old"
                    ]}
                }),
            ),
            record(
                2,
                serde_json::json!({
                    "schema_version": "program-evidence.v0",
                    "outcome": {"status": "accepted", "measures": [
                        "program-publication commit bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
                        "program-publication branch mambo/p",
                        "program-publication file docs/tickets/p/EPIC-01.md sha256:one",
                        "program-publication file docs/tickets/p/EPIC-02.md sha256:two",
                        "program-publication spec docs/tickets/p/spec.md sha256:spec"
                    ]}
                }),
            ),
        ];
        let publication = chain_publication(&records).expect("publication");
        assert_eq!(publication.commit, "b".repeat(40));
        assert_eq!(
            publication.member_paths.get("EPIC-01").map(String::as_str),
            Some("docs/tickets/p/EPIC-01.md")
        );
        assert_eq!(
            publication.member_paths.get("EPIC-02").map(String::as_str),
            Some("docs/tickets/p/EPIC-02.md")
        );
        // The spec rides its own measure, never a `file` measure: member
        // paths stay members-only and the spec path is reported apart.
        assert_eq!(
            publication.spec_path.as_deref(),
            Some("docs/tickets/p/spec.md")
        );
        assert!(!publication.member_paths.contains_key("spec"));
        assert!(chain_publication(&records[..0]).is_none());
    }

    /// The plateau counter reads trailing takes in attempt order: only an
    /// unbroken revision-and-rejected tail counts, and any newer take in a
    /// different state resets it.
    #[test]
    fn plateau_counts_only_the_trailing_revision_rejections() {
        // (attempt, revision-armed, rejected)
        assert_eq!(trailing_revision_rejections(vec![]), 0);
        // Fresh rejected take: no revision yet.
        assert_eq!(trailing_revision_rejections(vec![(0, false, true)]), 0);
        // Fresh rejection then one rejected revision.
        assert_eq!(
            trailing_revision_rejections(vec![(0, false, true), (1, true, true)]),
            1
        );
        // Two rejected revisions in a row — out-of-order input is sorted.
        assert_eq!(
            trailing_revision_rejections(vec![(2, true, true), (0, false, true), (1, true, true)]),
            2
        );
        // A live (unrejected) revision take at the tail resets the count.
        assert_eq!(
            trailing_revision_rejections(vec![(0, true, true), (1, true, false)]),
            0
        );
        // A fresh take after a plateau resets the count.
        assert_eq!(
            trailing_revision_rejections(vec![(0, true, true), (1, true, true), (2, false, true)]),
            0
        );
    }

    /// A revision-armed take carries its `revision-basis:` measure in the
    /// SAME narration record as its lineage measure; group-scoped parsing
    /// must bind them together and never bleed a basis across records.
    #[test]
    fn revision_basis_measures_bind_to_their_own_narration_group() {
        let records = vec![
            record(
                1,
                serde_json::json!({
                    "schema_version": "program-evidence.v0",
                    "outcome": {"status": "pending", "measures": [
                        "program-dispatch lineage EPIC-01 0 \
                         01900000-0000-7000-8000-000000000101"
                    ]}
                }),
            ),
            record(
                2,
                serde_json::json!({
                    "schema_version": "program-evidence.v0",
                    "outcome": {"status": "pending", "measures": [
                        "program-dispatch lineage EPIC-01 1 \
                         01900000-0000-7000-8000-000000000102",
                        "revision-basis: sha256:terminal"
                    ]}
                }),
            ),
        ];
        let measures = chain_measures(&records);
        let narrated: Vec<(String, u32, Uuid, Option<String>)> = measures
            .iter()
            .flat_map(|group| {
                let basis = group
                    .iter()
                    .find_map(|measure| measure.strip_prefix(REVISION_BASIS_PREFIX))
                    .map(str::to_owned);
                group
                    .iter()
                    .filter_map(|measure| parse_lineage_measure(measure))
                    .map(move |(member, attempt, id)| (member, attempt, id, basis.clone()))
            })
            .collect();
        assert_eq!(narrated.len(), 2);
        assert_eq!(narrated[0].1, 0);
        assert_eq!(narrated[0].3, None);
        assert_eq!(narrated[1].1, 1);
        assert_eq!(narrated[1].3.as_deref(), Some("sha256:terminal"));
    }

    /// The revision basis is the exact bytes of the ESCALATED terminal —
    /// never a disposition or narration record.
    #[test]
    fn escalated_terminal_bytes_find_the_staged_escalated_record() {
        let terminal = serde_json::json!({
            "schema_version": "evidence-envelope.v0",
            "stages": [{"name": "critique"}],
            "outcome": {"status": "escalated"}
        });
        let records = vec![
            record(
                1,
                serde_json::json!({
                    "schema_version": "evidence-envelope.v0",
                    "stages": [],
                    "outcome": {"status": "pending"}
                }),
            ),
            record(2, terminal.clone()),
            record(
                3,
                serde_json::json!({
                    "schema_version": "evidence-envelope.v2",
                    "stages": [],
                    "outcome": {"status": "rejected"}
                }),
            ),
        ];
        let bytes = escalated_terminal_bytes(&records).expect("terminal bytes");
        assert_eq!(bytes, serde_json::to_vec(&terminal).expect("fixture"));
        // A chain whose staged records never escalated yields nothing.
        assert!(escalated_terminal_bytes(&records[..1]).is_none());
    }

    /// A rejected disposition resolving a retry-exhausted park grants the
    /// named member one more attempt; accepted resolutions and parks for
    /// other reasons grant nothing.
    #[test]
    fn retry_grants_count_rejected_resolutions_of_retry_exhausted_parks() {
        let park = |member: &str| {
            serde_json::json!({
                "outcome": {"status": "escalated", "measures": [
                    format!("program-dispatch parked retry-exhausted {member}")
                ]}
            })
        };
        let resolution = |status: &str, resolves: i64| {
            serde_json::json!({
                "outcome": {"status": status,
                            "disposition": {"resolves_evidence_seq": resolves}}
            })
        };
        let records = vec![
            record(1, park("EPIC-01")),
            record(2, resolution("rejected", 1)),
            record(3, park("EPIC-01")),
            record(4, resolution("accepted", 3)),
            record(
                5,
                serde_json::json!({
                    "outcome": {"status": "escalated", "measures": [
                        "program-dispatch parked budget-envelope EPIC-02"
                    ]}
                }),
            ),
            record(6, resolution("rejected", 5)),
        ];
        let grants = chain_park_grants(&records, "retry-exhausted");
        assert_eq!(grants.get("EPIC-01").copied(), Some(1));
        assert_eq!(grants.get("EPIC-02"), None, "budget parks grant no retries");
        let budget_grants = chain_park_grants(&records, "budget-envelope");
        assert_eq!(budget_grants.get("EPIC-02").copied(), Some(1));
        assert_eq!(
            budget_grants.get("EPIC-01"),
            None,
            "retry parks grant no budget"
        );
    }

    /// The newest control record decides; an earlier pause does not
    /// survive a later resume.
    #[test]
    fn the_newest_control_record_decides_pause_state() {
        let paused = |envelopes: Vec<serde_json::Value>| {
            let records: Vec<_> = envelopes
                .into_iter()
                .enumerate()
                .map(|(index, envelope)| record(index as i64 + 1, envelope))
                .collect();
            chain_measures(&records)
                .iter()
                .flatten()
                .filter_map(|measure| DispatchControl::parse(measure))
                .next_back()
                .is_some_and(|control| control == DispatchControl::Pause)
        };
        let control = |word: &str| {
            serde_json::json!({
                "outcome": {"status": "accepted",
                            "measures": [format!("program-dispatch control {word}")]}
            })
        };
        assert!(!paused(vec![serde_json::json!({"outcome": {}})]));
        assert!(paused(vec![control("pause")]));
        assert!(!paused(vec![control("pause"), control("resume")]));
        assert!(paused(vec![
            control("pause"),
            control("resume"),
            control("pause")
        ]));
    }

    /// The live terminal decides, not the newest record: narrations and
    /// grants carry no stages and never mask an escalation, while an
    /// answer-clarifications resume's converged terminal does.
    #[test]
    fn escalation_detection_reads_the_live_terminal() {
        let escalated = serde_json::json!({
            "stages": [{"name": "tickets"}],
            "outcome": {"status": "escalated", "escalation": {"gate": "happy-gate"}}
        });
        let narration = serde_json::json!({"stages": [], "outcome": {"status": "accepted"}});
        let resumed = serde_json::json!({
            "stages": [{"name": "tickets"}],
            "outcome": {"status": "accepted"}
        });
        assert_eq!(
            escalated_gate(&[record(1, escalated.clone())]),
            Some("happy-gate".to_owned())
        );
        assert_eq!(
            escalated_gate(&[record(1, escalated.clone()), record(2, narration.clone())]),
            Some("happy-gate".to_owned()),
            "a disposition narration must not look like a converged terminal"
        );
        assert_eq!(
            escalated_gate(&[record(1, escalated.clone()), record(2, resumed)]),
            None
        );
        assert_eq!(
            escalated_gate(&[record(
                1,
                serde_json::json!({"stages": [{}], "outcome": {"status": "escalated"}})
            )]),
            Some("unspecified".to_owned())
        );
        assert_eq!(escalated_gate(&[record(1, narration)]), None);
    }

    /// The newest disposition-resolution record carries the accountable
    /// human decision; without one the escalation is unresolved.
    #[test]
    fn disposition_reads_the_newest_resolution_record() {
        let escalated = serde_json::json!({
            "stages": [{"name": "tickets"}],
            "outcome": {"status": "escalated", "escalation": {"gate": "happy-gate"}}
        });
        let resolution = |status: &str| {
            serde_json::json!({
                "stages": [],
                "outcome": {"status": status, "disposition": {"escalation_seq": 1}}
            })
        };
        assert_eq!(
            chain_disposition(&[record(1, escalated.clone())]),
            EscalationDisposition::Unresolved
        );
        assert_eq!(
            chain_disposition(&[
                record(1, escalated.clone()),
                record(2, resolution("rejected"))
            ]),
            EscalationDisposition::Rejected
        );
        assert_eq!(
            chain_disposition(&[
                record(1, escalated),
                record(2, resolution("rejected")),
                record(3, resolution("accepted"))
            ]),
            EscalationDisposition::Accepted
        );
    }

    /// The guidance digest follows the same newest-wins read as the
    /// disposition decision itself.
    #[test]
    fn disposition_digest_reads_the_newest_resolution_record() {
        let resolution = |digest: &str| {
            serde_json::json!({
                "stages": [],
                "outcome": {"status": "rejected",
                            "disposition": {"artifact_digest": digest}}
            })
        };
        assert_eq!(chain_disposition_digest(&[]), None);
        assert_eq!(
            chain_disposition_digest(&[
                record(1, resolution("sha256:old")),
                record(2, resolution("sha256:new"))
            ]),
            Some("sha256:new".to_owned())
        );
    }

    #[test]
    fn is_abandoned_detects_terminal_abandoned_planning_record() {
        let abandoned = serde_json::json!({
            "stages": [],
            "outcome": {"status": "abandoned", "measures": ["grammar repair exhausted"]}
        });
        let escalated = serde_json::json!({
            "stages": [{"name": "product"}],
            "outcome": {"status": "escalated", "escalation": {"gate": "product-clarification"}}
        });
        assert!(!is_abandoned(&[]));
        assert!(!is_abandoned(&[record(1, escalated)]));
        assert!(is_abandoned(&[record(1, abandoned)]));
    }

    #[test]
    fn publish_refusal_disposition_tracks_unresolved_and_rejected_states() {
        let plan_id = Uuid::now_v7();
        let exec_id = Uuid::now_v7();
        let refused = serde_json::json!({
            "stages": [],
            "outcome": {
                "status": "escalated",
                "measures": [format!("program-dispatch publish-refused {plan_id} {exec_id}")],
                "escalation": {"gate": "publish-admission"}
            }
        });
        let rejected = serde_json::json!({
            "stages": [],
            "outcome": {
                "status": "rejected",
                "disposition": {"resolves_evidence_seq": 10}
            }
        });
        assert_eq!(publish_refusal_disposition(&[], plan_id), None);
        assert_eq!(
            publish_refusal_disposition(&[record(10, refused.clone())], plan_id),
            Some(EscalationDisposition::Unresolved)
        );
        assert_eq!(
            publish_refusal_disposition(&[record(10, refused), record(11, rejected)], plan_id),
            Some(EscalationDisposition::Rejected)
        );
    }
}
