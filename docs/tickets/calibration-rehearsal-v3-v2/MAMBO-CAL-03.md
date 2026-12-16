# MAMBO-CAL-03: Evidence-grounded evaluation and operational validation

**Status:** PROPOSED
**Dependencies:** MAMBO-CAL-01, MAMBO-CAL-02
**Spec basis:** Rehearsal v3 Architecture Specification; MAMBO-69249-06, -08, -09, and report-presentation AC6 from -07; Rehearsal v3 epic; ADR-0015 and Execution-v2 specification §§3, 4, 7, 11.
**Permitted new dependencies:** No new runtime dependencies; deterministic scheduler/clock utilities are permitted; a deterministic committed JSON Schema validation development dependency is permitted. No other new dependency is permitted.
**Commit subject:** `MAMBO-CAL-03: deliver grounded evaluation and validation tooling`
**Budget:** $75 initial session sub-envelope; $140 non-negotiable hard cost bound per merged feature; proposed $420 program envelope (`3 × $140`) pending operator ratification. Standing auto-grant may raise this session only within both its $140 bound and the remaining $420 program envelope; at either ceiling checkpoint and park with work preserved.

## Why

Complete the participant outcome and operator handoff in one coherent feature: only settled same-session evidence can produce a fair report; retention and observability enforce the same privacy boundary; and deterministic probes/docs expose a truthful post-merge live-validation path without pretending that live validation happened at merge.

## Required change

Consume provider readiness facts from CAL-01 and authoritative settled-session evidence from CAL-02 without redefining either seam. All browser media/source state, authorization-generation, transmission, and session identity metadata comes only through CAL-02's `settled-session-evidence-boundary`; CAL-01 provides no media.

Implement session-scoped evidence records with source-kind-specific validity, evaluation adapter boundary, report validation, retry-state presentation contract, authorized retrieval, report rendering, and expiry jobs. Reject evaluation unless settled/released with a valid current successor capability. Reject cross-session, unavailable, malformed, unsupported, protected-trait, and visual-source-absence claims. Every substantive item must cite same-session evidence and a permitted observation/coaching/next-action kind. Reports include strengths, opportunities, next actions, limitations, links, fairness boundary, and rehearsal-only disclaimer.

Prohibit raw-media persistence. Expire reports and evidence within 24 hours; expire usage, reservation, settlement, and audit records within 90 days. Implement allowlisted structured events, correlation IDs, retention classification, metrics, and redaction guards across lifecycle, relay, and evaluation paths. Prohibited media, frame bytes, transcripts except approved redacted summaries, credentials, session secrets, capability/recovery values, cookies, and attestation signatures must not enter structured logs.

Commit the Evidence and Evaluation formal model, checker configuration, action coverage, and deterministic tests. Invalid/failure inputs must be reachable; the model must reject invalid evidence and protected scoring while accepting valid same-session statement, event, and transmitted visual coaching.

Add dry-run/mock probes, strict non-dry-run runtime-input guards, operator runbook/checklist, README truthfulness validation, and program-evidence JSON Schema, pending template, conforming example, validator command, and deterministic negative tests. Cover provider verification/attestation renewal/revocation, ZDR/equivalent posture, realtime transport, microphone/camera/screen paths, cutoff, recovery, failures, retention, and evidence commit procedure. The operator may later execute live probes and commit outcomes under `docs/reports/rehearsal-v3/`; no live result, credential, hardware, or operator participation is required for this feature to merge.

## Deliverable paths

- products/video-call-evaluation-v3/
- docs/reports/rehearsal-v3/

## Seams

### Provides
- completed-rehearsal-validation-boundary: owns validated evidence-grounded reports, participant report presentation, retention/redaction classifications, deterministic probe behavior, evidence-record schema and pending artifacts, and truthful post-merge operator procedure without asserting a live result

### Consumes
- verified-readiness-boundary: consumes provider support, binding, privacy, server-time freshness, revocation, contract-support, and disabled-capability facts for evaluation/probe/documentation truthfulness; it receives no media or session status from this seam
- settled-session-evidence-boundary: consumes authenticated session identity and status, browser source lifecycle and authorization-generation metadata, current successor authorization, settlement/release state, transmitted source/evidence event metadata, trusted usage/ledger records, and retention inputs without inventing lifecycle or media state

## Bar intents

- Evaluation is impossible before authoritative settlement/release and current successor authorization, and every accepted substantive report item cites valid same-session evidence of a permitted kind.
- Visual evidence consumes only CAL-02-owned current source/transmission metadata; statement and event evidence obey their distinct source-validity rules, and protected traits or absent camera/screen context can never become evaluative dimensions.
- The participant report exposes strengths, opportunities, next actions, evidence links, limitations, fairness boundary, and rehearsal-only status without extending authorization or retention.
- No raw media or secret enters persistence or structured logs, and permitted report/evidence and operational records receive their respective 24-hour and 90-day classifications and expiry behavior.
- Allowlisted observability exposes required operational fields and metrics while rejecting every prohibited field class.
- Credential-free dry-run probes and evidence validators pass deterministically, while non-dry-run invocation fails deterministically when required runtime configuration is absent.
- The runbook and checklist truthfully separate committed merge evidence from post-merge operator live validation and direct later outcomes/defects to the authorized report path.
- The evidence model exercises valid, invalid, cross-session, unavailable, malformed, visual-transmission, and protected-scoring paths with declared action coverage.

## Acceptance criteria

- [ ] **CAL03-AC01** (`MAMBO-69249-06` AC1): Evaluation requests are rejected unless the session is settled or released and has a valid current successor capability.
- [ ] **CAL03-AC02** (`MAMBO-69249-06` AC2): Every substantive report item contains one or more same-session evidence identifiers and a permitted kind of observation, coaching, or next action.
- [ ] **CAL03-AC03** (`MAMBO-69249-06` AC3): Visual evidence requires active authorized source, transmission, availability, and session ownership; statement and event evidence use their source-specific validity rules.
- [ ] **CAL03-AC04** (`MAMBO-69249-06` AC4): Reports reject protected traits, appearance, accent, disability, identity, socioeconomic background, and camera/screen absence as evaluative dimensions.
- [ ] **CAL03-AC05** (`MAMBO-69249-06` AC5): Reports include strengths, opportunities, next actions, limitations, evidence links, and rehearsal-only disclaimer.
- [ ] **CAL03-AC06** (`MAMBO-69249-06` AC6): Report retrieval cannot cross session boundaries or extend capability/report-retention expiry.
- [ ] **CAL03-AC07** (`MAMBO-69249-06` AC7): Persistence tests prove raw audio, video, and frames have no allowed persistence schema and verify 24-hour and 90-day expiry behavior.
- [ ] **CAL03-AC08** (`MAMBO-69249-06` AC8): Formal-model and deterministic tests reject invalid evidence and protected scoring while accepting valid same-session coaching.
- [ ] **CAL03-AC09** (`MAMBO-69249-07` AC6): Report UI displays evidence links, limitations, fairness boundary, and rehearsal-only disclaimer.
- [ ] **CAL03-AC10** (`MAMBO-69249-08` AC1): Structured logs include required operational fields such as event, session ID, phase, verification state, limit state, reservation state, outcome, tariff version where applicable, and redacted failure classification.
- [ ] **CAL03-AC11** (`MAMBO-69249-08` AC2): Structured logs reject raw media, sampled-frame bytes, provider credentials, session secrets, capabilities, recovery-cookie values, and attestation signatures.
- [ ] **CAL03-AC12** (`MAMBO-69249-08` AC3): Metrics cover verification blocks, capture-before-verification, active sessions, cutoffs, stuck reservations, settlement latency, recovery outcomes, and invalid report evidence.
- [ ] **CAL03-AC13** (`MAMBO-69249-08` AC4): Audit, usage, reservation, and settlement records use the 90-day retention classification; reports and evidence use the 24-hour classification.
- [ ] **CAL03-AC14** (`MAMBO-69249-08` AC5): Deterministic tests assert prohibited-field redaction and retention classification across representative lifecycle and relay events.
- [ ] **CAL03-AC15** (`MAMBO-69249-09` AC1): Dry-run/mock probes complete without credentials, hardware, microphone, camera, screen sharing, or live provider access.
- [ ] **CAL03-AC16** (`MAMBO-69249-09` AC2): Non-dry-run probe invocation fails deterministically when required runtime configuration is absent.
- [ ] **CAL03-AC17** (`MAMBO-69249-09` AC3): The runbook directs post-merge live results and defects to `docs/reports/rehearsal-v3/` without making those results a merge prerequisite.
- [ ] **CAL03-AC18** (`MAMBO-69249-09` AC4): The checklist covers provider verification, ZDR/equivalent posture, freshness/revocation, media paths, relay, cutoff, recovery, failure surfaces, retention, and README truthfulness.
- [ ] **CAL03-AC19** (`MAMBO-69249-09` AC5): `docs/reports/rehearsal-v3/program-evidence.schema.json` requires program identifier, member identifier, merge timestamp, interventions, cost, review rounds, convergence, deterministic result, live-validation outcome, and live defects as distinct fields.
- [ ] **CAL03-AC20** (`MAMBO-69249-09` AC6): `docs/reports/rehearsal-v3/program-evidence.template.json` is valid pending evidence, and tests accept a conforming example while rejecting missing, malformed, and category-conflating records.
- [ ] **CAL03-AC21** (`MAMBO-69249-09` AC7): README validation fails when shipped behavior, known limits, validation status, or operator-only requirements are absent or contradicted.
- [ ] **CAL03-AC22** (`MAMBO-69249-09` AC8): Product build, test, and lint commands remain passing as part of the final deterministic validation suite.

## Invariants

This feature owns and must prove:

- **INV-8:** every accepted report claim is grounded in valid, available, same-session evidence, and raw media has no persistence path.
- **INV-9:** protected traits, identity proxies, socioeconomic background, and visual-source absence are never evaluative dimensions.
- **INV-11:** live-validation status is evidenced only by later committed operator results; merge-time tooling and docs never claim live execution or require credentials/hardware.

It preserves INV-1 by retaining passing product commands, consumes CAL-01-owned INV-2 only through `verified-readiness-boundary`, and consumes CAL-02-owned INV-3/4/5/6/7/10/12 only through `settled-session-evidence-boundary`.

## Out of scope

Browser media acquisition or source authority, session mutation, provider transport authority, executing live validation, adding credentials, issuing/signing an attestation, configuring external telemetry/alerts/dashboards, committing completed operator evidence, and report export/copy are out of scope.

## Rollback and park conditions

Fail closed and park with work preserved on unsettled or ambiguous authority, invalid/cross-session evidence, prohibited evaluation dimensions, inability to enforce retention/redaction, truthful-doc conflict, required `.lockedfiles` edit, unpermitted dependency, seam change, loop exhaustion, the $140 per-feature bound, or exhaustion of the remaining ratified program envelope. Never accept ungrounded output, source media from CAL-01, persist raw media, collapse deterministic and live outcomes, or mark pending evidence as completed.

## Validation

Before merge, run the repository verification profile plus product `npm run build`, `npm test`, and `npm run lint`; the evidence-model checker/action-coverage command; deterministic report validation/retrieval/expiry/redaction/metrics tests; dry-run probes; absent-configuration non-dry-run negative checks; evidence-schema positive/negative validation; and README truthfulness checks. All merge checks are credential-free and hardware-free. Live provider/project validation is post-merge operator work and is never a merge prerequisite.

## Locked-surface rule

Never create, modify, or delete a `.lockedfiles` match. This ticket may change only `products/video-call-evaluation-v3/` and `docs/reports/rehearsal-v3/`; it must not touch `config/test-commands.v2.toml`, old products, or old tickets/specs. It must not implement browser media or source media from CAL-01. If implementation appears to require any other path, frozen contract/ADR/policy edit, or dependency not expressly permitted above, stop and escalate before work starts.