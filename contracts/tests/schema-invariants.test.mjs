// Schema invariant suite — the committed, repeatable proof that the contract
// schemas ENFORCE the governance invariants rather than describe them.
// Every invariant gets at least one positive and one negative instance.
// Exit code 0 = all invariants hold; non-zero = a schema regressed.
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
const reqSchema = load("request-envelope.v0.schema.json");
const stageSchema = load("stage-contract.v0.schema.json");
const evSchema = load("evidence-envelope.v0.schema.json");

const req = ajv.compile(reqSchema);
const stage = ajv.compile(stageSchema);
const ev = ajv.compile(evSchema);
console.log("all three schemas compile under ajv strict mode");

let pass = 0, fail = 0;
function expect(name, validator, instance, shouldBeValid) {
  const ok = validator(instance);
  if (ok === shouldBeValid) { pass++; console.log(`PASS ${name}`); }
  else {
    fail++;
    console.log(`FAIL ${name}`);
    if (!ok) console.log(JSON.stringify(validator.errors?.slice(0, 3), null, 1));
  }
}
function assert(name, cond) {
  if (cond) { pass++; console.log(`PASS ${name}`); }
  else { fail++; console.log(`FAIL ${name}`); }
}

// ---- Cross-schema conformance: stage-name enums must be identical ----------
assert(
  "cross-schema: stageName enums identical in stage-contract and evidence-envelope",
  JSON.stringify(stageSchema.$defs.stageName.enum) === JSON.stringify(evSchema.$defs.stageName.enum)
);

// ---- Request envelope -------------------------------------------------------
const uuid7 = "01932c5a-1234-7abc-8def-0123456789ab";
const baseReq = {
  schema_version: "request-envelope.v0", id: uuid7, created_at: "2026-11-15T20:00:00Z",
  type: "plan", requester: { principal: "mario", kind: "human" }, purpose: "test",
  targets: [{ repo: "mario/app", ref: "main" }], outcome: "planning package exists",
  risk: { tier: "T1", reversibility: "reversible" },
  authority: { max_credential_ttl_seconds: 600 },
  budgets: { wall_time_seconds: 600, cost_usd: 2 },
  execution_profile: { plane_requirements: ["linux-container"] },
  rollout_profile: "plan-only"
};
const withGh = (over = {}) => ({
  ...baseReq,
  authority: { max_credential_ttl_seconds: 600, github: { installation_id: 42, scopes: ["contents:write"] } },
  ...over
});
expect("req R1: plan-only without github block is valid", req, baseReq, true);
expect("req R2: draft-pr without github block is INVALID", req, { ...baseReq, rollout_profile: "draft-pr" }, false);
expect("req R3: draft-pr with github block is valid", req, withGh({ rollout_profile: "draft-pr" }), true);
expect("req R4: auto-merge-eligible without rollback_ref is INVALID", req, withGh({ rollout_profile: "auto-merge-eligible" }), false);
expect("req R5: irreversible + auto-merge-eligible is INVALID", req,
  withGh({ rollout_profile: "auto-merge-eligible", rollback_ref: "docs/rollback.md@abc", risk: { tier: "T1", reversibility: "irreversible" } }), false);
expect("req R6: credential TTL below 60s is INVALID", req, { ...baseReq, authority: { max_credential_ttl_seconds: 59 } }, false);
expect("req R7: non-v7 UUID is INVALID", req, { ...baseReq, id: "a8098c1a-f86e-11da-bd1a-00112444be1e" }, false);
expect("req R8: zero-dollar budget is INVALID (admitted-only-to-fail request)", req,
  { ...baseReq, budgets: { wall_time_seconds: 600, cost_usd: 0 } }, false);
expect("req R9: malformed repo string is INVALID", req,
  { ...baseReq, targets: [{ repo: "not a repo at all", ref: "main" }] }, false);
expect("req R10: zero token ceiling is INVALID (same admit-only-to-fail defect as \$0 — absent means no explicit ceiling)", req,
  { ...baseReq, budgets: { wall_time_seconds: 600, cost_usd: 2, tokens: 0 } }, false);
expect("req R10b: absent token ceiling is valid (cost_usd + wall_time are the required ceilings)", req, baseReq, true);
expect("req R10c: zero tool_calls ceiling is INVALID", req,
  { ...baseReq, budgets: { wall_time_seconds: 600, cost_usd: 2, tool_calls: 0 } }, false);
expect("req R10d: zero llm_calls ceiling is INVALID", req,
  { ...baseReq, budgets: { wall_time_seconds: 600, cost_usd: 2, llm_calls: 0 } }, false);
expect("req R10e: positive token ceiling is valid", req,
  { ...baseReq, budgets: { wall_time_seconds: 600, cost_usd: 2, tokens: 200000 } }, true);
// Amendment 2026-11-17: additive optional declared paths per target.
expect("req R11: target with declared paths is valid (2026-11-17 amendment)", req,
  { ...baseReq, targets: [{ repo: "mario/app", ref: "main", paths: ["src/lib.rs", "docs/plan.md"] }] }, true);
expect("req R11b: target without paths stays valid (fail-closed to T3 is classifier policy, not schema)", req, baseReq, true);
expect("req R11c: empty paths array is INVALID (absent is the only way to say 'undeclared')", req,
  { ...baseReq, targets: [{ repo: "mario/app", ref: "main", paths: [] }] }, false);
expect("req R11d: absolute path is INVALID (paths are repo-relative)", req,
  { ...baseReq, targets: [{ repo: "mario/app", ref: "main", paths: ["/etc/passwd"] }] }, false);
expect("req R11e: empty-string path is INVALID", req,
  { ...baseReq, targets: [{ repo: "mario/app", ref: "main", paths: [""] }] }, false);

// ---- Stage contract ---------------------------------------------------------
const baseStage = {
  schema_version: "stage-contract.v0", stage_id: uuid7, request_id: uuid7,
  name: "critique", kind: "probabilistic",
  skill_ref: { path: ".agent/workflows/critique.md", content_hash: "sha256:" + "a".repeat(64) },
  model_route: { tier: "standard", independence: "fresh-context" },
  inputs: [{ name: "plan", artifact_ref: "art://abc" }],
  expected_outputs: ["critique-report"],
  verdict_spec: { kind: "report-only" },
  budgets: { wall_time_seconds: 900, cost_usd: 3, max_agent_turns: 20 },
  retry: { class: "transport-only", max_attempts: 2, max_format_repairs: 2 },
  idempotency_key: "0123456789abcdef",
  tool_allowlist: ["fs-read"]
};
const detStage = {
  schema_version: "stage-contract.v0", stage_id: uuid7, request_id: uuid7,
  name: "context-snapshot", kind: "deterministic",
  inputs: [{ name: "repo", artifact_ref: "repo@sha" }], expected_outputs: ["repo-map"],
  verdict_spec: { kind: "pass-fail" }, budgets: { wall_time_seconds: 300 },
  retry: { class: "transport-only", max_attempts: 2, max_format_repairs: 0 },
  idempotency_key: "0123456789abcdef"
};
expect("stage S1: valid probabilistic critique", stage, baseStage, true);
expect("stage S2: probabilistic without skill_ref is INVALID", stage, (() => { const { skill_ref, ...r } = baseStage; return r; })(), false);
expect("stage S3: probabilistic without tool_allowlist is INVALID", stage, (() => { const { tool_allowlist, ...r } = baseStage; return r; })(), false);
expect("stage S4: probabilistic without budgets.cost_usd is INVALID", stage,
  { ...baseStage, budgets: { wall_time_seconds: 900, max_agent_turns: 20 } }, false);
expect("stage S5: happy-gate with independence 'none' is INVALID", stage,
  { ...baseStage, name: "happy-gate", model_route: { tier: "strong", independence: "none" },
    verdict_spec: { kind: "go-hold", route_on_hold: "critique", max_loops: 3 } }, false);
expect("stage S6: happy-gate with different-model + go-hold routing is valid", stage,
  { ...baseStage, name: "happy-gate", model_route: { tier: "strong", independence: "different-model" },
    verdict_spec: { kind: "go-hold", route_on_hold: "critique", max_loops: 3 } }, true);
expect("stage S7: go-hold without route_on_hold/max_loops is INVALID", stage,
  { ...baseStage, verdict_spec: { kind: "go-hold" } }, false);
expect("stage S8: valid deterministic stage", stage, detStage, true);
expect("stage S9: deterministic with skill_ref is INVALID", stage,
  { ...detStage, skill_ref: { path: "x", content_hash: "sha256:" + "a".repeat(64) } }, false);
expect("stage S10: deterministic with format_repairs>0 is INVALID", stage,
  { ...detStage, retry: { class: "transport-only", max_attempts: 2, max_format_repairs: 2 } }, false);
expect("stage S11: route_on_hold outside stage vocabulary is INVALID", stage,
  { ...baseStage, verdict_spec: { kind: "go-hold", route_on_hold: "not-a-real-stage", max_loops: 3 } }, false);
expect("stage S12: deterministic evaluator (happy-gate) is INVALID — evaluators are probabilistic by definition", stage,
  { ...detStage, name: "happy-gate" }, false);

// ---- Evidence envelope ------------------------------------------------------
const baseEvStage = {
  stage_id: uuid7, name: "critique", kind: "probabilistic",
  verdict_kind: "report-only", verdict: "report",
  started_at: "2026-11-15T20:00:00Z", ended_at: "2026-11-15T20:05:00Z", attempts: 1,
  model_invocations: [{ provider: "openai", model: "gpt-5.6-terra", input_tokens: 1000, cached_input_tokens: 800, output_tokens: 300, cost_usd: 0.02, accounting: "gateway-metered" }]
};
const baseEv = {
  schema_version: "evidence-envelope.v0", request_id: uuid7,
  provenance: { workflow_version: "plan.v0", policy_version: "risk-tiers.v0" },
  stages: [baseEvStage],
  policy: { risk_tier: "T1", decisions: [{ decision: "auto-proceed", rule: "rt.v0#t1-plan", at: "2026-11-15T20:00:00Z" }] },
  economics: { model_cost_usd: 0.02, budget_utilization: 0.4 },
  outcome: { status: "pending" }
};
const evWith = (over) => ({ ...baseEv, ...over });
const stageWith = (over) => evWith({ stages: [{ ...baseEvStage, ...over }] });
const invocWith = (inv) => stageWith({ model_invocations: [inv] });

expect("evidence E1: valid envelope", ev, baseEv, true);
expect("evidence E1b: chain metadata inside the payload is INVALID (seq/prev_record_hash are NOT NULL store columns per ADR-0007 — a payload field would be optional and hashable-before-assigned)", ev,
  evWith({ seq: 17, prev_record_hash: "sha256:" + "b".repeat(64) }), false);
expect("evidence E2: metered invocation without cost_usd is INVALID", ev,
  invocWith({ provider: "openai", model: "m", input_tokens: 1, output_tokens: 1, accounting: "gateway-metered" }), false);
expect("evidence E3: subscription-imputed without imputation_method is INVALID", ev,
  invocWith({ provider: "github", model: "copilot", input_tokens: 1, output_tokens: 1, accounting: "subscription-imputed" }), false);
expect("evidence E4: subscription-imputed with method is valid", ev,
  invocWith({ provider: "github", model: "copilot", input_tokens: 1, output_tokens: 1, accounting: "subscription-imputed", imputation_method: "provider list-price rate card 2026-11" }), true);
expect("evidence E5: free-string stage name is INVALID", ev, stageWith({ name: "vibes" }), false);
expect("evidence E6: stringly check result is INVALID", ev,
  evWith({ checks: { deterministic: ["clippy:pass"] } }), false);
expect("evidence E7: structured check result is valid", ev,
  evWith({ checks: { deterministic: [{ name: "clippy", result: "pass" }] } }), true);
expect("evidence E8: status=accepted WITHOUT acceptance_basis is INVALID", ev,
  evWith({ outcome: { status: "accepted" } }), false);
expect("evidence E8b: status=accepted with empty acceptance_basis is INVALID", ev,
  evWith({ outcome: { status: "accepted", acceptance_basis: [] } }), false);
expect("evidence E8c: status=accepted with objective basis is valid", ev,
  evWith({ outcome: { status: "accepted", acceptance_basis: ["merged-unmodified", "ci-green"] } }), true);
const escalation = { gate: "critique", iterations: 3, defects: ["plan omits rollback for the schema migration"] };
expect("evidence E14: status=escalated with full diagnosis is valid (2026-11-17 amendment, ref-arch A1)", ev,
  evWith({ outcome: { status: "escalated", escalation } }), true);
expect("evidence E14b: status=escalated WITHOUT escalation diagnosis is INVALID", ev,
  evWith({ outcome: { status: "escalated" } }), false);
expect("evidence E14c: escalation diagnosis on a non-escalated status is INVALID (diagnosis cannot float free of its outcome)", ev,
  evWith({ outcome: { status: "pending", escalation } }), false);
expect("evidence E14d: escalation with empty defects is INVALID (exhaustion ends on a HOLD, and HOLDs name defects)", ev,
  evWith({ outcome: { status: "escalated", escalation: { ...escalation, defects: [] } } }), false);
expect("evidence E14e: escalation missing iterations is INVALID", ev,
  evWith({ outcome: { status: "escalated", escalation: { gate: "critique", defects: ["d"] } } }), false);
expect("evidence E14f: escalation with zero iterations is INVALID (a bound cannot exhaust before one iteration)", ev,
  evWith({ outcome: { status: "escalated", escalation: { ...escalation, iterations: 0 } } }), false);
expect("evidence E14g: unknown escalation field is INVALID (closed object)", ev,
  evWith({ outcome: { status: "escalated", escalation: { ...escalation, mood: "tense" } } }), false);
expect("evidence E9: deterministic stage with model_invocations is INVALID", ev,
  stageWith({ kind: "deterministic", name: "context-snapshot", verdict_kind: "pass-fail", verdict: "pass" }), false);
expect("evidence E9b: deterministic stage without invocations and zero repairs is valid", ev,
  stageWith({ kind: "deterministic", name: "context-snapshot", verdict_kind: "pass-fail", verdict: "pass", model_invocations: undefined, format_repairs: 0 }), true);
expect("evidence E9c: probabilistic stage WITHOUT model_invocations is INVALID — the independence check must never pass vacuously on an empty evaluator set", ev,
  stageWith({ model_invocations: undefined }), false);
expect("evidence E9d: probabilistic stage with EMPTY model_invocations is INVALID", ev,
  stageWith({ model_invocations: [] }), false);
expect("evidence E9e: probabilistic stage refused before its first call (typed pre_invocation_failure + failing verdict, zero invocations) is VALID — ADR-0006 mandates this outcome exists", ev,
  stageWith({ verdict_kind: "pass-fail", verdict: "fail", model_invocations: undefined, pre_invocation_failure: "budget-admission-refused" }), true);
expect("evidence E9f: pre_invocation_failure with a passing verdict is INVALID — a refusal cannot dress up as success", ev,
  stageWith({ verdict_kind: "pass-fail", verdict: "pass", model_invocations: undefined, pre_invocation_failure: "budget-admission-refused" }), false);
expect("evidence E9g: pre_invocation_failure alongside recorded invocations is INVALID — a stage that spent anything was not refused before its first call", ev,
  stageWith({ verdict_kind: "pass-fail", verdict: "fail", pre_invocation_failure: "budget-admission-refused" }), false);
expect("evidence E9h: deterministic stage with pre_invocation_failure is INVALID — there is no model call to fail before", ev,
  stageWith({ kind: "deterministic", name: "context-snapshot", verdict_kind: "pass-fail", verdict: "fail", model_invocations: undefined, format_repairs: 0, pre_invocation_failure: "dispatch-timeout" }), false);
expect("evidence E9i: free-string pre_invocation_failure class is INVALID — closed enum, a new class is a schema change", ev,
  stageWith({ verdict_kind: "pass-fail", verdict: "fail", model_invocations: undefined, pre_invocation_failure: "ran-out-of-vibes" }), false);
expect("evidence E9j: pre_invocation_failure with nonzero format_repairs is INVALID — repairs are paid re-prompts, and a stage that spent anything was not refused before its first call", ev,
  stageWith({ verdict_kind: "pass-fail", verdict: "fail", model_invocations: undefined, format_repairs: 2, pre_invocation_failure: "budget-admission-refused" }), false);
expect("evidence E10: pass-fail verdict_kind with verdict 'go' is INVALID", ev,
  stageWith({ verdict_kind: "pass-fail", verdict: "go" }), false);
expect("evidence E10b: go-hold verdict_kind with verdict 'report' is INVALID", ev,
  stageWith({ verdict_kind: "go-hold", verdict: "report" }), false);
expect("evidence E11: budget_utilization > 1.0 without a policy exception is INVALID", ev,
  evWith({ economics: { model_cost_usd: 5, budget_utilization: 1.2 } }), false);
const overshootException = { kind: "budget-overshoot", detail: "copilot-cli usage report exceeded admission estimate", at: "2026-11-15T20:05:00Z" };
expect("evidence E11b: budget_utilization > 1.0 with a budget-overshoot exception is valid", ev,
  evWith({
    economics: { model_cost_usd: 5, budget_utilization: 1.2 },
    policy: { ...baseEv.policy, exceptions: [overshootException] }
  }), true);
expect("evidence E11c: budget_utilization > 2.0 is INVALID regardless of exceptions", ev,
  evWith({
    economics: { model_cost_usd: 5, budget_utilization: 2.5 },
    policy: { ...baseEv.policy, exceptions: [overshootException] }
  }), false);
expect("evidence E11d: overshoot with only an UNRELATED exception kind is INVALID (a lint waiver cannot license a budget overshoot)", ev,
  evWith({
    economics: { model_cost_usd: 5, budget_utilization: 1.2 },
    policy: { ...baseEv.policy, exceptions: [{ kind: "policy-waiver", detail: "lint rule waived", at: "2026-11-15T20:05:00Z" }] }
  }), false);
expect("evidence E11e: free-string exception is INVALID (exceptions are typed)", ev,
  evWith({
    economics: { model_cost_usd: 5, budget_utilization: 1.2 },
    policy: { ...baseEv.policy, exceptions: ["any unrelated string"] }
  }), false);
expect("evidence E11f: economics WITHOUT budget_utilization is INVALID (omission must not dodge the overshoot conditional)", ev,
  evWith({ economics: { model_cost_usd: 5 } }), false);
expect("evidence E12: compensation record is representable and typed", ev,
  evWith({
    compensations: [{ stage_id: uuid7, mutation_ref: "factory/01932c5a/code branch", action: "delete-branch", result: "compensated", at: "2026-11-15T20:10:00Z" }]
  }), true);
expect("evidence E12b: compensation record missing result is INVALID", ev,
  evWith({
    compensations: [{ stage_id: uuid7, mutation_ref: "x", action: "delete-branch", at: "2026-11-15T20:10:00Z" }]
  }), false);
expect("evidence E13: missing verdict_kind is INVALID", ev,
  stageWith({ verdict_kind: undefined }), false);

console.log(`\n${pass} passed, ${fail} failed`);
process.exit(fail ? 1 : 0);
