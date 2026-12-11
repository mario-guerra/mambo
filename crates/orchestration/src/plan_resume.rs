//! Answer-in-place resume for plan-gate clarification escalations (gap #74).
//!
//! When the critique gate exhausts its revise budget with open
//! `needs-clarification:` questions, the escalation batches EVERY residual
//! question (workflow.rs, half one of MAMBO-5-02) and the operator answers
//! them all in ONE round: `mambo escalation resolve --decision accept
//! --answer-clarifications` records the answers as the disposition artifact
//! and submits this module's resume. The SAME planning run — same request
//! id, same evidence chain — resumes at the revise stage with the answered
//! findings standing as the gate findings, against a FRESH checkout pin at
//! the product repository's current head (the operator may have amended the
//! ticket or landed commits since the escalation).
//!
//! Fail-closed boundaries, mirroring the SALSA-3-39 / gap-#73 resume
//! machinery:
//! - Only escalated v0 planning terminals at the `critique` gate whose
//!   defects carry the `needs-clarification:` marker are resumable
//!   ([`plan_clarification_escalation`]). Product-clarification bounces have
//!   no plan to revise and stay resubmit-only; non-clarification critique
//!   exhaustions have nothing an answer could resolve.
//! - One resume per escalation: the resume workflow is keyed by the request
//!   id (at most one resume instance ever), the facts assembly refuses when
//!   the chain already carries a `clarification-answers:` measure citing a
//!   different disposition, and the CLI refuses a further answer-accept once
//!   the one-time resume was consumed.
//! - Every fact the resume dispatches is durable: the request envelope is
//!   fetched from CAS via the `request-envelope:` measure the escalated
//!   terminal recorded, the prior plan and the final critique findings come
//!   from the terminal's own stage records, and the answered-findings
//!   artifact is a deterministic function of stored bytes — replays
//!   converge on identical requests.
//! - A resumed run that exhausts critique again escalates through the
//!   standard batched grammar; accepting THAT escalation with answers is
//!   refused by the consumed-resume guard, so answer/resume cannot loop.

use crate::checkout::fresh_head_target_ref;
use crate::execution::resume::resume_basis_measure;
use crate::workflow::{
    MEDIA_TYPE_PLAIN, NEEDS_CLARIFICATION_MARKER, PlanResumeSeed, PlanningRequest,
    REQUEST_ENVELOPE_MEASURE_PREFIX, TrustedRuntimeConfig,
};
use artifact_store::ArtifactStore;
use contracts::{
    EVIDENCE_SCHEMA_VERSION, EvidenceEnvelope, EvidenceEnvelopeV2, OutcomeStatus, RequestEnvelope,
    StageName,
};
use evidence::EvidenceStore;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// The only plan-time gate whose escalations resume in place: the batched
/// critique clarification exhaustion. Product-clarification bounces carry no
/// plan and stay resubmit-only.
pub const PLAN_RESUMABLE_GATE: &str = "critique";

/// Measure grammar recorded on the accepting resolution when the operator
/// answered the batched questions: `clarification-answers: sha256:<hex>`
/// citing the answers (disposition) document. Detection predicate for the
/// one-resume-per-escalation guard and for crash-window recovery.
pub const CLARIFICATION_ANSWERS_PREFIX: &str = "clarification-answers: ";

/// Measure grammar narrating the fresh checkout pin the resumed run was
/// planned against: `resume-pin: <repo>@<sha>`.
pub const RESUME_PIN_PREFIX: &str = "resume-pin: ";

/// The measure citing the operator's answers document.
#[must_use]
pub fn clarification_answers_measure(disposition_digest: &str) -> String {
    format!("{CLARIFICATION_ANSWERS_PREFIX}{disposition_digest}")
}

/// The measure narrating the fresh checkout pin.
#[must_use]
pub fn resume_pin_measure(target_ref: &str) -> String {
    format!("{RESUME_PIN_PREFIX}{target_ref}")
}

/// The caller-supplied plan-resume request. `deny_unknown_fields`: a
/// malformed or future-shaped request fails closed at the boundary instead
/// of silently dropping fields (SALSA-3-39 request-type precedent).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PlanResumeRequest {
    /// The planning request whose clarification escalation was accepted.
    pub request_id: Uuid,
    /// CAS digest of the accepted answers (disposition) document — the
    /// resume basis.
    pub disposition_digest: String,
}

/// True when the envelope is an escalated v0 planning terminal at the
/// critique gate whose defects carry at least one `needs-clarification:`
/// question — the ONLY escalation an answer-accept resumes. Fail-closed:
/// anything else refuses.
#[must_use]
pub fn plan_clarification_escalation(envelope: &EvidenceEnvelope) -> bool {
    envelope.outcome.status == OutcomeStatus::Escalated
        && envelope
            .outcome
            .escalation
            .as_ref()
            .is_some_and(|escalation| {
                escalation.gate == PLAN_RESUMABLE_GATE
                    && escalation
                        .defects
                        .iter()
                        .any(|defect| defect.contains(NEEDS_CLARIFICATION_MARKER))
            })
}

/// True when a v2 record's outcome measures carry a clarification-answers
/// measure — the consumed-resume detection predicate.
#[must_use]
pub fn carries_clarification_answers(envelope: &EvidenceEnvelopeV2) -> bool {
    envelope.outcome.measures.as_ref().is_some_and(|measures| {
        measures
            .iter()
            .any(|measure| measure.starts_with(CLARIFICATION_ANSWERS_PREFIX))
    })
}

/// The answers digest durably recorded on a resolution's outcome measures,
/// when one parses — crash-window recovery re-submits from this value
/// rather than trusting a re-run's flag.
#[must_use]
pub fn recorded_clarification_answers(envelope: &EvidenceEnvelopeV2) -> Option<String> {
    envelope
        .outcome
        .measures
        .as_ref()?
        .iter()
        .find_map(|measure| {
            measure
                .strip_prefix(CLARIFICATION_ANSWERS_PREFIX)
                .map(str::to_owned)
        })
}

/// The CAS digest of the stored request envelope, from the escalated
/// terminal's `request-envelope:` measure (recorded by half one of this
/// ticket). An escalation predating that measure is not reconstructible and
/// refuses: the operator rejects and resubmits instead.
pub fn request_envelope_digest(escalated: &EvidenceEnvelope) -> Result<String, String> {
    escalated
        .outcome
        .measures
        .as_ref()
        .and_then(|measures| {
            measures
                .iter()
                .find_map(|measure| measure.strip_prefix(REQUEST_ENVELOPE_MEASURE_PREFIX))
        })
        .map(str::to_owned)
        .ok_or_else(|| {
            format!(
                "escalated terminal carries no `{REQUEST_ENVELOPE_MEASURE_PREFIX}` measure; \
                 escalations recorded before batched clarifications cannot resume in place — \
                 reject the escalation and resubmit the amended ticket instead"
            )
        })
}

/// The content address a plan-producing or gate stage recorded, from the
/// LAST stage record with the given name. Plan-producing and critique
/// stages record exactly one artifact (their verbatim output); anything
/// else refuses.
fn sole_stage_artifact(
    escalated: &EvidenceEnvelope,
    names: &[StageName],
    what: &str,
) -> Result<String, String> {
    let stage = escalated
        .stages
        .iter()
        .rev()
        .find(|stage| names.contains(&stage.name))
        .ok_or_else(|| format!("escalated terminal records no {what} stage"))?;
    match stage.artifacts.as_deref() {
        Some([digest]) => Ok(digest.clone()),
        _ => Err(format!(
            "the escalated terminal's final {what} stage does not record exactly one \
             artifact; its output is not recoverable"
        )),
    }
}

/// The escalated run's final plan digest (`plan.v1`): the last architect or
/// revise stage's sole artifact.
pub fn prior_plan_digest(escalated: &EvidenceEnvelope) -> Result<String, String> {
    sole_stage_artifact(
        escalated,
        &[StageName::Architect, StageName::Revise],
        "plan-producing",
    )
}

/// The final critique iteration's verbatim output digest: the last critique
/// stage's sole artifact — the findings the operator's answers resolve.
pub fn final_critique_output_digest(escalated: &EvidenceEnvelope) -> Result<String, String> {
    sole_stage_artifact(escalated, &[StageName::Critique], "critique")
}

/// The deterministic answered-findings document the resumed revise stage
/// consumes as `gate-findings.v1`: the final critique findings in the exact
/// header-wrapped form the workflow stores, followed by the operator's
/// answers marked resolved-by-operator and citing the answers document.
#[must_use]
pub fn answered_findings_document(
    critique_output: &str,
    answers: &str,
    disposition_digest: &str,
) -> String {
    format!(
        "GATE FINDINGS from the critique stage (verbatim evaluator output \
         follows):\n\n{critique_output}\n\n---\n\nRESOLVED BY OPERATOR (gap #74): every \
         `needs-clarification:` question above was answered in one operator round \
         (answers document {disposition_digest}). Treat the answers below as \
         authoritative amendments to the request and revise the plan \
         accordingly:\n\n{answers}"
    )
}

/// Locates the accepted resolution citing exactly the submitted digest and
/// the escalated v0 planning terminal it resolves, fail-closed at every
/// step: the resolution must exist and be an accepted v2 record, the
/// resolved record must be a declared v0 planning terminal, that terminal
/// must be a plan-gate clarification escalation, and no other record may
/// already carry a clarification-answers measure citing a different
/// disposition (one resume per escalation — this resume's own replay cites
/// the same disposition and passes). Pure over `(seq, envelope bytes)`
/// pairs so every refusal is unit-testable without a database.
pub fn clarification_resume_target(
    records: &[(i64, Vec<u8>)],
    request_id: Uuid,
    disposition_digest: &str,
) -> Result<EvidenceEnvelope, String> {
    // Declared-version parse only (never shape inference).
    let parsed_v2: Vec<Option<EvidenceEnvelopeV2>> = records
        .iter()
        .map(|(_, bytes)| {
            serde_json::from_slice::<EvidenceEnvelopeV2>(bytes)
                .ok()
                .filter(|envelope| contracts::declares_v2_shape(&envelope.schema_version))
        })
        .collect();
    let resolution = parsed_v2
        .iter()
        .flatten()
        .find(|envelope| {
            envelope.outcome.status == OutcomeStatus::Accepted
                && envelope
                    .outcome
                    .disposition
                    .as_ref()
                    .is_some_and(|disposition| disposition.artifact_digest == disposition_digest)
        })
        .ok_or_else(|| {
            format!(
                "no accepted disposition citing {disposition_digest} exists for request \
                 {request_id}"
            )
        })?;
    let resolves_seq = resolution
        .outcome
        .disposition
        .as_ref()
        .expect("matched resolution carries a disposition")
        .resolves_evidence_seq;
    let (_, escalated_bytes) = records
        .iter()
        .find(|(seq, _)| u64::try_from(*seq) == Ok(resolves_seq))
        .ok_or_else(|| {
            format!("disposition resolves evidence seq {resolves_seq}, which is not in the chain")
        })?;
    let escalated = serde_json::from_slice::<EvidenceEnvelope>(escalated_bytes)
        .ok()
        .filter(|envelope| envelope.schema_version == EVIDENCE_SCHEMA_VERSION)
        .ok_or_else(|| {
            format!(
                "the escalated record at seq {resolves_seq} is not a declared v0 planning \
                 envelope; only plan-gate clarification escalations resume in place"
            )
        })?;
    if !plan_clarification_escalation(&escalated) {
        return Err(format!(
            "the accepted escalation of request {request_id} is not resumable: an \
             answer-in-place resume applies only to escalated planning terminals at the \
             {PLAN_RESUMABLE_GATE} gate carrying a {NEEDS_CLARIFICATION_MARKER} question"
        ));
    }
    let foreign_answers = parsed_v2.iter().flatten().any(|envelope| {
        carries_clarification_answers(envelope)
            && recorded_clarification_answers(envelope).as_deref() != Some(disposition_digest)
    });
    if foreign_answers {
        return Err(format!(
            "request {request_id} already consumed its one-time answer-in-place resume; \
             a further clarification escalation is not resumable again"
        ));
    }
    Ok(escalated)
}

/// Durable facts seeding one plan resume: the reconstructed planning
/// request (fresh pin, env-derived checkout configuration) and the machine
/// seed. Serialized into the workflow journal so replays reuse the exact
/// assembled facts.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PlanResumeFacts {
    pub request: PlanningRequest,
    pub seed: PlanResumeSeed,
}

async fn fetch_artifact(
    store: &ArtifactStore,
    digest: &str,
    what: &str,
) -> Result<Vec<u8>, String> {
    store
        .get(digest)
        .await
        .map_err(|error| format!("{what} read failed: {error}"))?
        .map(|artifact| artifact.content)
        .ok_or_else(|| format!("{what} {digest} is not present in the artifact store"))
}

/// Checkout configuration for a resumed run, recovered from the same
/// environment intake reads (explicit so facts assembly stays
/// deterministic and testable without process-global state).
#[derive(Debug, Clone)]
pub struct CheckoutEnvironment {
    pub checkout_ref: String,
    pub context_budget_bytes: usize,
}
impl CheckoutEnvironment {
    /// Reads `MAMBO_CHECKOUT_REF` / `MAMBO_CONTEXT_BUDGET_BYTES` with the
    /// intake defaults, exactly like the planning front door.
    pub fn from_env() -> Result<Self, String> {
        let checkout_ref = std::env::var("MAMBO_CHECKOUT_REF")
            .unwrap_or_else(|_| intake::DEFAULT_CHECKOUT_REF.to_owned());
        let context_budget_bytes = match std::env::var("MAMBO_CONTEXT_BUDGET_BYTES") {
            Ok(raw) => raw
                .parse::<usize>()
                .ok()
                .filter(|bytes| *bytes > 0)
                .ok_or_else(|| {
                    "MAMBO_CONTEXT_BUDGET_BYTES must be a positive integer".to_owned()
                })?,
            Err(_) => intake::DEFAULT_CONTEXT_BUDGET_BYTES,
        };
        Ok(Self {
            checkout_ref,
            context_budget_bytes,
        })
    }
}

/// Assembles the durable resume facts, fail-closed at every step (see
/// [`clarification_resume_target`] for the chain-walk guards): the request
/// envelope, the prior plan, and the final critique findings are recovered
/// from CAS by content address; the answered-findings artifact is built
/// deterministically and persisted (insert-only, so replays converge on
/// the same digest); and the primary target ref is re-pinned at the
/// product repository's current head.
pub async fn plan_resume_facts(
    request: &PlanResumeRequest,
    runtime: &TrustedRuntimeConfig,
    environment: &CheckoutEnvironment,
    store: &ArtifactStore,
    evidence_store: &EvidenceStore,
) -> Result<PlanResumeFacts, String> {
    let records = evidence_store
        .get_by_request_id(&request.request_id.to_string())
        .await
        .map_err(|error| format!("evidence read failed: {error}"))?;
    let pairs: Vec<(i64, Vec<u8>)> = records
        .into_iter()
        .map(|record| (record.seq, record.envelope))
        .collect();
    let escalated =
        clarification_resume_target(&pairs, request.request_id, &request.disposition_digest)?;

    let envelope_digest = request_envelope_digest(&escalated)?;
    let plan_digest = prior_plan_digest(&escalated)?;
    let critique_digest = final_critique_output_digest(&escalated)?;

    let envelope_bytes = fetch_artifact(store, &envelope_digest, "request envelope").await?;
    let request_envelope: RequestEnvelope = serde_json::from_slice(&envelope_bytes)
        .map_err(|error| format!("stored request envelope does not parse: {error}"))?;
    if request_envelope.id != request.request_id {
        return Err(format!(
            "stored request envelope {envelope_digest} belongs to request {}, not {}",
            request_envelope.id, request.request_id
        ));
    }
    let critique_output =
        String::from_utf8(fetch_artifact(store, &critique_digest, "critique findings").await?)
            .map_err(|_| "stored critique findings are not valid UTF-8".to_owned())?;
    let answers = String::from_utf8(
        fetch_artifact(store, &request.disposition_digest, "answers document").await?,
    )
    .map_err(|_| "stored answers document is not valid UTF-8".to_owned())?;
    let answered =
        answered_findings_document(&critique_output, &answers, &request.disposition_digest);
    let answered_findings_digest = store
        .put(
            answered.as_bytes(),
            MEDIA_TYPE_PLAIN,
            artifact_store::Provenance::Factory,
        )
        .await
        .map_err(|error| format!("answered-findings persistence failed: {error}"))?;

    // Fresh pin: the resumed run plans against the product repository's
    // CURRENT head, not the stale pin the escalated run used — the
    // operator may have amended the ticket since the escalation. Program
    // MEMBERS are the exception: their tickets are ratified and live at
    // the Gate D publication commit, not at the floating head, so a
    // member resume keeps the pin its dispatch derived.
    let mut target_refs = escalated.provenance.target_refs.clone().unwrap_or_default();
    let primary = target_refs
        .first()
        .cloned()
        .ok_or_else(|| "the escalated terminal records no target_refs entry".to_owned())?;
    let fresh_ref = if request_envelope.requester.parent_request_id.is_some() {
        primary.clone()
    } else {
        let pinned_checkout = runtime.checkout_root.join(&environment.checkout_ref);
        fresh_head_target_ref(&pinned_checkout, &primary)?
    };
    target_refs[0] = fresh_ref.clone();

    Ok(PlanResumeFacts {
        request: PlanningRequest {
            request: request_envelope,
            target_refs,
            checkout_ref: environment.checkout_ref.clone(),
            context_budget_bytes: environment.context_budget_bytes,
            // A resume re-enters at the critique gate, past the product
            // front door the guidance instruction addresses.
            operator_guidance: None,
        },
        seed: PlanResumeSeed {
            plan_digest,
            request_envelope_digest: envelope_digest,
            answered_findings_digest,
            risk_tier: escalated.policy.risk_tier,
            prior_model_spend_usd: escalated.economics.model_cost_usd,
            resume_measures: vec![
                resume_basis_measure(&request.disposition_digest),
                resume_pin_measure(&fresh_ref),
            ],
        },
    })
}

/// Facts assembly against production collaborators: pools are connected
/// from the trusted runtime configuration and the factory writer
/// environment, exactly like the evidence-append step the planning
/// workflow already performs.
pub async fn plan_resume_facts_from_env(
    request: &PlanResumeRequest,
    runtime: &TrustedRuntimeConfig,
) -> Result<PlanResumeFacts, String> {
    let factory_url = std::env::var("FACTORY_WRITER_DATABASE_URL")
        .map_err(|_| "FACTORY_WRITER_DATABASE_URL is not set".to_owned())?;
    let artifact_pool = sqlx::PgPool::connect(&runtime.artifact_database_url)
        .await
        .map_err(|error| format!("artifact database connect failed: {error}"))?;
    let factory_pool = match sqlx::PgPool::connect(&factory_url).await {
        Ok(pool) => pool,
        Err(error) => {
            artifact_pool.close().await;
            return Err(format!("evidence database connect failed: {error}"));
        }
    };
    let environment = match CheckoutEnvironment::from_env() {
        Ok(environment) => environment,
        Err(error) => {
            artifact_pool.close().await;
            factory_pool.close().await;
            return Err(error);
        }
    };
    let store = ArtifactStore::new(artifact_pool.clone());
    let evidence_store = EvidenceStore::new(factory_pool.clone());
    let result = plan_resume_facts(request, runtime, &environment, &store, &evidence_store).await;
    artifact_pool.close().await;
    factory_pool.close().await;
    result
}

#[cfg(test)]
mod tests {
    use super::{
        CLARIFICATION_ANSWERS_PREFIX, PlanResumeRequest, RESUME_PIN_PREFIX,
        answered_findings_document, carries_clarification_answers, clarification_answers_measure,
        clarification_resume_target, final_critique_output_digest, plan_clarification_escalation,
        prior_plan_digest, recorded_clarification_answers, request_envelope_digest,
        resume_pin_measure,
    };
    use contracts::{EVIDENCE_SCHEMA_VERSION, EvidenceEnvelope, EvidenceEnvelopeV2};
    use serde_json::json;
    use uuid::Uuid;

    fn request_id() -> Uuid {
        Uuid::parse_str("01900000-0000-7000-8000-00000000aaaa").unwrap()
    }

    /// A schema-valid v0 escalated planning terminal with the given gate,
    /// defects, outcome measures, and stage records.
    fn v0_escalated(
        gate: &str,
        defects: Vec<&str>,
        measures: Option<Vec<String>>,
        stages: serde_json::Value,
    ) -> serde_json::Value {
        json!({
            "schema_version": EVIDENCE_SCHEMA_VERSION,
            "request_id": request_id(),
            "provenance": {
                "workflow_version": "plan.v1",
                "policy_version": "policy.v1",
                "target_refs": ["fixture/repo@aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"]
            },
            "stages": stages,
            "policy": {"risk_tier": "T1", "decisions": []},
            "economics": {"model_cost_usd": 1.25, "budget_utilization": 0.1},
            "outcome": {
                "status": "escalated",
                "measures": measures,
                "escalation": {"gate": gate, "iterations": 4, "defects": defects}
            }
        })
    }

    fn stage(name: &str, verdict: &str, artifacts: serde_json::Value) -> serde_json::Value {
        json!({
            "stage_id": "01900000-0000-7000-8000-00000000bbbb",
            "name": name,
            "kind": "probabilistic",
            "verdict_kind": "report-only",
            "verdict": verdict,
            "started_at": "2026-11-20T12:00:00Z",
            "ended_at": "2026-11-20T12:00:01Z",
            "attempts": 1,
            "artifacts": artifacts
        })
    }

    fn clarification_terminal() -> serde_json::Value {
        v0_escalated(
            "critique",
            vec![
                "needs-clarification: which tier applies?",
                "residual-clarification: the rollout finding — needs-clarification: \
                 is a staged rollout required?",
            ],
            Some(vec!["request-envelope: sha256:envelope".to_owned()]),
            json!([
                stage("architect", "report", json!(["sha256:plan-v1"])),
                stage("critique", "hold", json!(["sha256:critique-1"])),
                stage("revise", "report", json!(["sha256:plan-v2"])),
                stage("critique", "hold", json!(["sha256:critique-final"])),
            ]),
        )
    }

    /// A v2 resolution record accepting the escalation at `resolves_seq`,
    /// citing `digest`, with the given outcome measures.
    fn v2_resolution(
        digest: &str,
        resolves_seq: u64,
        measures: Option<Vec<String>>,
    ) -> serde_json::Value {
        json!({
            "schema_version": "evidence-envelope.v2",
            "request_id": request_id(),
            "request_type": "plan",
            "provenance": {"workflow_version": "plan.v1", "policy_version": "policy.v1"},
            "stages": [],
            "policy": {"risk_tier": "T1", "decisions": []},
            "economics": {"model_cost_usd": 0.0, "budget_utilization": 0.0},
            "outcome": {
                "status": "accepted",
                "measures": measures,
                "disposition": {
                    "artifact_digest": digest,
                    "author": "v1:human:operator",
                    "resolves_evidence_seq": resolves_seq,
                    "resolves_record_hash": "ab".repeat(32)
                }
            }
        })
    }

    fn bytes(value: &serde_json::Value) -> Vec<u8> {
        serde_json::to_vec(value).unwrap()
    }

    #[test]
    fn resume_request_rejects_unknown_fields() {
        let error = serde_json::from_value::<PlanResumeRequest>(json!({
            "request_id": request_id(),
            "disposition_digest": "sha256:answers",
            "granted_review_loops": 2
        }))
        .expect_err("unknown field fails closed");
        assert!(error.to_string().contains("granted_review_loops"));
    }

    #[test]
    fn measure_grammar_is_stable() {
        assert_eq!(
            clarification_answers_measure("sha256:abc"),
            "clarification-answers: sha256:abc"
        );
        assert!(clarification_answers_measure("x").starts_with(CLARIFICATION_ANSWERS_PREFIX));
        assert_eq!(
            resume_pin_measure("fixture/repo@ff00"),
            "resume-pin: fixture/repo@ff00"
        );
        assert!(resume_pin_measure("x").starts_with(RESUME_PIN_PREFIX));
    }

    #[test]
    fn clarification_predicate_accepts_only_critique_gate_question_escalations() {
        let eligible: EvidenceEnvelope =
            serde_json::from_value(clarification_terminal()).expect("typed v0");
        assert!(plan_clarification_escalation(&eligible));
        // Critique exhaustion without any question: not resumable.
        let plain: EvidenceEnvelope = serde_json::from_value(v0_escalated(
            "critique",
            vec!["the plan omits rollback"],
            None,
            json!([]),
        ))
        .unwrap();
        assert!(!plan_clarification_escalation(&plain));
        // Product-clarification bounce: resubmit-only, never resumable.
        let product: EvidenceEnvelope = serde_json::from_value(v0_escalated(
            "product-clarification",
            vec!["needs-clarification: who is the user?"],
            None,
            json!([]),
        ))
        .unwrap();
        assert!(!plan_clarification_escalation(&product));
    }

    #[test]
    fn durable_keys_recover_from_the_escalated_terminal() {
        let terminal: EvidenceEnvelope =
            serde_json::from_value(clarification_terminal()).expect("typed v0");
        assert_eq!(
            request_envelope_digest(&terminal).unwrap(),
            "sha256:envelope"
        );
        assert_eq!(prior_plan_digest(&terminal).unwrap(), "sha256:plan-v2");
        assert_eq!(
            final_critique_output_digest(&terminal).unwrap(),
            "sha256:critique-final"
        );
    }

    #[test]
    fn missing_request_envelope_measure_refuses_with_resubmit_guidance() {
        let mut value = clarification_terminal();
        value["outcome"]["measures"] = json!(null);
        let terminal: EvidenceEnvelope = serde_json::from_value(value).unwrap();
        let error = request_envelope_digest(&terminal).expect_err("fails closed");
        assert!(
            error.contains("reject the escalation and resubmit"),
            "{error}"
        );
    }

    #[test]
    fn answered_findings_document_is_deterministic_and_cites_the_answers() {
        let document = answered_findings_document(
            "needs-clarification: which tier applies?",
            "Tier T1 applies.",
            "sha256:answers",
        );
        let again = answered_findings_document(
            "needs-clarification: which tier applies?",
            "Tier T1 applies.",
            "sha256:answers",
        );
        assert_eq!(document, again);
        assert!(document.starts_with("GATE FINDINGS from the critique stage"));
        assert!(document.contains("RESOLVED BY OPERATOR"));
        assert!(document.contains("sha256:answers"));
        assert!(document.contains("Tier T1 applies."));
    }

    #[test]
    fn chain_walk_finds_the_clarification_target() {
        let records = vec![
            (7, bytes(&clarification_terminal())),
            (9, bytes(&v2_resolution("sha256:answers", 7, None))),
        ];
        let escalated =
            clarification_resume_target(&records, request_id(), "sha256:answers").expect("target");
        assert!(plan_clarification_escalation(&escalated));
    }

    #[test]
    fn chain_walk_refuses_without_an_accepted_resolution_citing_the_digest() {
        // Non-escalated / unresolved run state: no resolution exists at all.
        let records = vec![(7, bytes(&clarification_terminal()))];
        let error = clarification_resume_target(&records, request_id(), "sha256:answers")
            .expect_err("refuses");
        assert!(error.contains("no accepted disposition"), "{error}");
    }

    #[test]
    fn chain_walk_refuses_a_non_clarification_escalation() {
        let plain = v0_escalated("critique", vec!["the plan omits rollback"], None, json!([]));
        let records = vec![
            (7, bytes(&plain)),
            (9, bytes(&v2_resolution("sha256:answers", 7, None))),
        ];
        let error = clarification_resume_target(&records, request_id(), "sha256:answers")
            .expect_err("refuses");
        assert!(error.contains("not resumable"), "{error}");
    }

    #[test]
    fn chain_walk_refuses_a_consumed_resume() {
        // A prior resolution already carries a clarification-answers measure
        // citing a DIFFERENT disposition: the one-time resume is spent.
        let records = vec![
            (7, bytes(&clarification_terminal())),
            (
                8,
                bytes(&v2_resolution(
                    "sha256:first-answers",
                    7,
                    Some(vec![clarification_answers_measure("sha256:first-answers")]),
                )),
            ),
            (11, bytes(&clarification_terminal())),
            (12, bytes(&v2_resolution("sha256:second-answers", 11, None))),
        ];
        let error = clarification_resume_target(&records, request_id(), "sha256:second-answers")
            .expect_err("refuses");
        assert!(error.contains("already consumed"), "{error}");
        // A replay citing the SAME disposition passes through.
        clarification_resume_target(&records[..2], request_id(), "sha256:first-answers")
            .expect("own replay passes");
    }

    #[test]
    fn recorded_answers_parse_back_from_a_resolution() {
        let resolution: EvidenceEnvelopeV2 = serde_json::from_value(v2_resolution(
            "sha256:answers",
            7,
            Some(vec![clarification_answers_measure("sha256:answers")]),
        ))
        .unwrap();
        assert!(carries_clarification_answers(&resolution));
        assert_eq!(
            recorded_clarification_answers(&resolution).as_deref(),
            Some("sha256:answers")
        );
    }
}
