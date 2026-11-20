// Schema invariant suite for evidence-envelope.v1 (SALSA-2-01) — the
// committed, repeatable proof that the v1 schema ENFORCES its governance
// invariants rather than describes them. Every schema-expressible v1 rule
// gets at least one positive and one negative instance.
//
// Deliberately EXCLUDED from this suite (schema-inexpressible, enforced by
// the coded validator in crates/evidence with Rust rejecting tests):
//   - stages[].stage_id uniqueness within an envelope;
//   - producers never approve their own output (approver ≠ accountable of
//     any stage whose artifacts contain approved_digest).
// No parity assertion is placed on the inherited v0 release.pr_url format
// divergence (ticket Formats section).
//
// Run: npm test (from contracts/tests/). CI: .github/workflows/contracts.yml.

import Ajv2020 from "ajv/dist/2020.js";
import addFormats from "ajv-formats";
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const schemasDir = join(dirname(fileURLToPath(import.meta.url)), "..", "schemas");
const ajv = new Ajv2020.default({ strict: true, strictRequired: false, allErrors: true });
addFormats.default(ajv);

const load = (f) => JSON.parse(readFileSync(join(schemasDir, f), "utf8"));
const evSchemaV1 = load("evidence-envelope.v1.schema.json");
const ev = ajv.compile(evSchemaV1);
console.log("evidence-envelope.v1 compiles under ajv strict mode");

let pass = 0, fail = 0;
function expect(name, instance, shouldBeValid) {
  const ok = ev(instance);
  if (ok === shouldBeValid) { pass++; console.log(`PASS ${name}`); }
  else {
    fail++;
    console.log(`FAIL ${name}`);
    if (!ok) console.log(JSON.stringify(ev.errors?.slice(0, 3), null, 1));
  }
}
function assert(name, cond) {
  if (cond) { pass++; console.log(`PASS ${name}`); }
  else { fail++; console.log(`FAIL ${name}`); }
}

// ---- Format audit: no new v1 field carries a format other than date-time;
// the single inherited exception is v0's release.pr_url (format: uri).
const formats = [];
(function collect(node, path) {
  if (Array.isArray(node)) { node.forEach((v, i) => collect(v, `${path}[${i}]`)); return; }
  if (node && typeof node === "object") {
    if (typeof node.format === "string") formats.push({ path, format: node.format });
    for (const [k, v] of Object.entries(node)) collect(v, path ? `${path}.${k}` : k);
  }
})(evSchemaV1, "");
assert(
  "v1 formats: every format keyword is date-time except the inherited release.pr_url uri",
  formats.every(({ path, format }) =>
    format === "date-time" || (format === "uri" && path === "properties.release.properties.pr_url"))
);
assert("v1 formats: the inherited release.pr_url uri format is present exactly once",
  formats.filter(({ format }) => format === "uri").length === 1);

// ---- No stable artifact identity other than the digest --------------------
const propertyNames = [];
(function collectProps(node) {
  if (Array.isArray(node)) { node.forEach(collectProps); return; }
  if (node && typeof node === "object") {
    if (node.properties && typeof node.properties === "object") {
      propertyNames.push(...Object.keys(node.properties));
    }
    Object.values(node).forEach(collectProps);
  }
})(evSchemaV1);
assert(
  "v1 identity: no artifact_id (or equivalent stable-identifier) property is defined anywhere in the schema",
  !propertyNames.some((name) => name === "artifact_id" || name.endsWith("_artifact_id"))
);

// ---- Base fixtures ---------------------------------------------------------
const uuid7 = "01932c5a-1234-7abc-8def-0123456789ab";
const uuid7b = "01932c5a-5678-7abc-8def-0123456789ab";
const digestA = "sha256:" + "a".repeat(64);
const digestB = "sha256:" + "b".repeat(64);
const digestC = "sha256:" + "c".repeat(64);
const actor = { performer: { kind: "model", id: "route:standard" }, accountable: "factory/critic" };

const planStage = {
  stage_id: uuid7, name: "critique", kind: "probabilistic", actor,
  verdict_kind: "report-only", verdict: "report",
  started_at: "2026-11-20T20:00:00Z", ended_at: "2026-11-20T20:05:00Z", attempts: 1,
  artifacts: [digestA],
  model_invocations: [{ provider: "example", model: "critic", input_tokens: 1000, output_tokens: 300, cost_usd: 0.02, accounting: "gateway-metered" }]
};
const basePlan = {
  schema_version: "evidence-envelope.v1", request_id: uuid7, request_type: "plan",
  provenance: { workflow_version: "plan.v1", policy_version: "risk-tiers.v0" },
  stages: [planStage],
  policy: { risk_tier: "T1", decisions: [{ decision: "auto-proceed", rule: "rt.v0#t1-plan", at: "2026-11-20T20:00:00Z" }] },
  economics: { model_cost_usd: 0.02, budget_utilization: 0.4 },
  outcome: { status: "pending" }
};
const execStage = { ...planStage, name: "code", inputs: [digestB], artifacts: [digestA] };
const baseExec = {
  ...basePlan,
  request_type: "execute",
  stages: [execStage],
  approvals: [{ gate: "happy-gate", approver: "mario", approved_digest: digestA, granted_at: "2026-11-20T20:06:00Z" }],
  pull_request: { repo: "mario/app", number: 7, url: "draft PR, link recorded as plain text" }
};
const planWith = (over) => ({ ...basePlan, ...over });
const execWith = (over) => ({ ...baseExec, ...over });
const planStageWith = (over) => planWith({ stages: [{ ...planStage, ...over }] });
const execStageWith = (over) => execWith({ stages: [{ ...execStage, ...over }] });

// ---- Core envelope / schema_version / request_type -------------------------
expect("V1: valid plan envelope", basePlan, true);
expect("V1b: valid execute envelope exercising actor/inputs/artifacts/approvals/pull_request", baseExec, true);
expect("V2: v0 schema_version is INVALID under v1 const", planWith({ schema_version: "evidence-envelope.v0" }), false);
expect("V3: missing request_type is INVALID (required discriminator)", (() => { const { request_type, ...r } = basePlan; return r; })(), false);
expect("V3b: free-string request_type is INVALID", planWith({ request_type: "deploy" }), false);
expect("V4: chain metadata inside the payload is INVALID (ADR-0007: store columns, not payload fields)",
  planWith({ seq: 17, prev_record_hash: digestB }), false);

// ---- Stage-name vocabulary (Amendment 1 ruling) ----------------------------
expect("N1: 'tickets' is a valid planning stage name on a plan envelope",
  planStageWith({ name: "tickets", kind: "deterministic", verdict_kind: "pass-fail", verdict: "pass", actor: undefined, model_invocations: undefined }), true);
expect("N2: execution stage name 'code' on a plan envelope is INVALID (request_type conditional)",
  planStageWith({ name: "code" }), false);
expect("N2b: execution stage name 'test' on a plan envelope is INVALID",
  planStageWith({ name: "test" }), false);
expect("N3: execution stage name 'code' on an execute envelope is valid", baseExec, true);
expect("N3b: all four execution names are valid on an execute envelope",
  execWith({ stages: ["code", "review", "fix", "test"].map((name, i) => ({ ...execStage, name, stage_id: `01932c5a-000${i}-7abc-8def-0123456789ab` })) }), true);
expect("N3c: planning stage name on an execute envelope is valid (planning stages may precede execution)",
  execStageWith({ name: "critique" }), true);
expect("N4: dropped v0 name 'scaffold' is INVALID even on execute (v1 intentionally narrows the vocabulary)",
  execStageWith({ name: "scaffold" }), false);
expect("N4b: dropped v0 name 'security-review' is INVALID", execStageWith({ name: "security-review" }), false);
expect("N4c: dropped v0 name 'package-pr' is INVALID", execStageWith({ name: "package-pr" }), false);
expect("N4d: dropped v0 name 'policy-decision' is INVALID", execStageWith({ name: "policy-decision" }), false);
expect("N4e: free-string stage name is INVALID", execStageWith({ name: "vibes" }), false);
expect("N4f: 'verify' is NOT a v1 stage name (Amendment 1 correction: the stage is 'test')",
  execStageWith({ name: "verify" }), false);

// ---- Actor split ------------------------------------------------------------
expect("A1: probabilistic stage WITHOUT actor is INVALID", planStageWith({ actor: undefined }), false);
expect("A2: deterministic stage without actor is valid",
  planStageWith({ name: "context-snapshot", kind: "deterministic", verdict_kind: "pass-fail", verdict: "pass", actor: undefined, model_invocations: undefined }), true);
expect("A2b: deterministic stage WITH actor is valid (optional on deterministic)",
  planStageWith({ name: "context-snapshot", kind: "deterministic", verdict_kind: "pass-fail", verdict: "pass", model_invocations: undefined }), true);
expect("A3: free-string performer.kind is INVALID (closed enum)",
  planStageWith({ actor: { ...actor, performer: { kind: "robot", id: "x" } } }), false);
expect("A4: actor missing accountable is INVALID",
  planStageWith({ actor: { performer: actor.performer } }), false);
expect("A5: accountable with uppercase is INVALID (canonical principal form)",
  planStageWith({ actor: { ...actor, accountable: "Factory/Critic" } }), false);
expect("A5b: accountable with a second slash segment is INVALID",
  planStageWith({ actor: { ...actor, accountable: "a/b/c" } }), false);
expect("A5c: accountable starting with '-' is INVALID",
  planStageWith({ actor: { ...actor, accountable: "-nope" } }), false);
expect("A5d: single-segment principal is valid",
  planStageWith({ actor: { ...actor, accountable: "mario" } }), true);

// ---- Digest-only artifact references (v1 tightening) ------------------------
expect("D1: arbitrary-string artifact ref is INVALID in v1 (v0 permitted it; intentional tightening)",
  planStageWith({ artifacts: ["artifact:review"] }), false);
expect("D1b: uppercase-hex digest is INVALID", planStageWith({ artifacts: ["sha256:" + "A".repeat(64)] }), false);
expect("D1c: 63-hex-char digest is INVALID", planStageWith({ artifacts: ["sha256:" + "a".repeat(63)] }), false);
expect("D2: stage inputs as digests are valid", planStageWith({ inputs: [digestB, digestC] }), true);
expect("D2b: non-digest stage input is INVALID", planStageWith({ inputs: ["art://abc"] }), false);
expect("D3: digest_lineage with current/previous digests and a reason is valid",
  planStageWith({ digest_lineage: [{ current_digest: digestA, previous_digest: digestB, reason: "normalized line endings before re-digest" }] }), true);
expect("D3b: digest_lineage missing reason is INVALID",
  planStageWith({ digest_lineage: [{ current_digest: digestA, previous_digest: digestB }] }), false);
expect("D3c: digest_lineage with non-digest previous_digest is INVALID",
  planStageWith({ digest_lineage: [{ current_digest: digestA, previous_digest: "v2", reason: "r" }] }), false);

// ---- Top-level approvals (digest-bound; sole successor of decisions.approvals)
expect("P1: digest-bound approval is valid", baseExec, true);
expect("P1b: approvals are valid on a plan envelope too (one shape for all approvals)",
  planWith({ approvals: baseExec.approvals }), true);
expect("P2: approval missing approved_digest is INVALID",
  execWith({ approvals: [{ gate: "happy-gate", approver: "mario", granted_at: "2026-11-20T20:06:00Z" }] }), false);
expect("P2b: approval with non-digest approved_digest is INVALID",
  execWith({ approvals: [{ gate: "happy-gate", approver: "mario", approved_digest: "plan-v2", granted_at: "2026-11-20T20:06:00Z" }] }), false);
expect("P3: approver violating the principal pattern is INVALID",
  execWith({ approvals: [{ gate: "happy-gate", approver: "Mario!", approved_digest: digestA, granted_at: "2026-11-20T20:06:00Z" }] }), false);
expect("P4: approval with malformed granted_at is INVALID (date-time is schema-enforced)",
  execWith({ approvals: [{ gate: "happy-gate", approver: "mario", approved_digest: digestA, granted_at: "yesterday" }] }), false);
expect("P5: v0-style decisions.approvals is INVALID in v1 (removed; top-level approvals[] is its sole successor)",
  planWith({ decisions: { approvals: [{ approver: "mario", surface: "plan-approval", at: "2026-11-20T20:06:00Z" }] } }), false);
expect("P5b: decisions.sampling alone remains valid",
  planWith({ decisions: { sampling: { sampled: true, verdict: "accept", reasons: ["spot check"] } } }), true);

// ---- pull_request (execute-only; url has NO format keyword) -----------------
expect("Q1: pull_request on a plan envelope is INVALID (request_type conditional)",
  planWith({ pull_request: { repo: "mario/app", number: 7, url: "x" } }), false);
expect("Q2: pull_request.url accepts any non-empty string (no uri format on new v1 fields)",
  execWith({ pull_request: { repo: "mario/app", number: 7, url: "definitely not a URI — plain text with spaces" } }), true);
expect("Q2b: empty pull_request.url is INVALID", execWith({ pull_request: { repo: "mario/app", number: 7, url: "" } }), false);
expect("Q3: pull_request.number 0 is INVALID (minimum 1)", execWith({ pull_request: { repo: "mario/app", number: 0, url: "x" } }), false);
expect("Q3b: non-integer pull_request.number is INVALID", execWith({ pull_request: { repo: "mario/app", number: 1.5, url: "x" } }), false);
expect("Q4: empty pull_request.repo is INVALID", execWith({ pull_request: { repo: "", number: 7, url: "x" } }), false);
expect("Q5: pull_request missing number is INVALID", execWith({ pull_request: { repo: "mario/app", url: "x" } }), false);

// ---- Escalation disposition (Seed 3 shape) ----------------------------------
const escalation = { gate: "critique", iterations: 3, defects: ["plan omits rollback for the schema migration"] };
const disposition = { text: "residual risk is unjudgeable; default reject", author: "mario", ruling: "reject", defect_digests: [digestC] };
expect("S1: escalated outcome with disposition is valid",
  planWith({ outcome: { status: "escalated", escalation: { ...escalation, disposition } } }), true);
expect("S1b: escalated outcome without disposition stays valid (disposition is optional)",
  planWith({ outcome: { status: "escalated", escalation } }), true);
expect("S2: free-string disposition ruling is INVALID",
  planWith({ outcome: { status: "escalated", escalation: { ...escalation, disposition: { ...disposition, ruling: "maybe" } } } }), false);
expect("S3: disposition author violating the principal pattern is INVALID",
  planWith({ outcome: { status: "escalated", escalation: { ...escalation, disposition: { ...disposition, author: "The Architect" } } } }), false);
expect("S4: non-digest defect_digests entry is INVALID",
  planWith({ outcome: { status: "escalated", escalation: { ...escalation, disposition: { ...disposition, defect_digests: ["defect-1"] } } } }), false);
expect("S5: disposition missing ruling is INVALID",
  planWith({ outcome: { status: "escalated", escalation: { ...escalation, disposition: (() => { const { ruling, ...r } = disposition; return r; })() } } }), false);

// ---- v0 invariants carried forward verbatim ---------------------------------
expect("C1: budget_utilization > 1.0 without a budget-overshoot exception is INVALID",
  planWith({ economics: { model_cost_usd: 5, budget_utilization: 1.2 } }), false);
expect("C1b: budget_utilization > 1.0 WITH a budget-overshoot exception is valid",
  planWith({
    economics: { model_cost_usd: 5, budget_utilization: 1.2 },
    policy: { ...basePlan.policy, exceptions: [{ kind: "budget-overshoot", detail: "post-hoc reconciliation overshoot", at: "2026-11-20T20:05:00Z" }] }
  }), true);
expect("C2: pre_invocation_failure with a passing verdict is INVALID (a refusal cannot dress up as success)",
  planStageWith({ verdict_kind: "pass-fail", verdict: "pass", model_invocations: undefined, pre_invocation_failure: "budget-admission-refused" }), false);
expect("C2b: pre_invocation_failure with failing verdict and zero invocations is valid",
  planStageWith({ verdict_kind: "pass-fail", verdict: "fail", model_invocations: undefined, pre_invocation_failure: "budget-admission-refused" }), true);
expect("C3: probabilistic stage WITHOUT model_invocations is INVALID (evaluators never pass vacuously)",
  planStageWith({ model_invocations: undefined }), false);
expect("C3b: deterministic stage with model_invocations is INVALID",
  planStageWith({ name: "context-snapshot", kind: "deterministic", verdict_kind: "pass-fail", verdict: "pass", actor: undefined }), false);
expect("C4: status=accepted WITHOUT acceptance_basis is INVALID",
  planWith({ outcome: { status: "accepted" } }), false);
expect("C4b: status=accepted with a basis is valid",
  planWith({ outcome: { status: "accepted", acceptance_basis: ["human-verdict"] } }), true);
expect("C5: status=escalated WITHOUT escalation diagnosis is INVALID",
  planWith({ outcome: { status: "escalated" } }), false);
expect("C5b: escalation diagnosis on a non-escalated status is INVALID",
  planWith({ outcome: { status: "pending", escalation } }), false);
expect("C6: verdict not matching verdict_kind is INVALID",
  planStageWith({ verdict_kind: "pass-fail", verdict: "go" }), false);
expect("C7: metered invocation without cost_usd is INVALID",
  planStageWith({ model_invocations: [{ provider: "example", model: "critic", input_tokens: 1, output_tokens: 1, accounting: "gateway-metered" }] }), false);

console.log(`\n${pass} passed, ${fail} failed`);
process.exit(fail ? 1 : 0);
