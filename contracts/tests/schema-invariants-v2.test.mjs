// Schema invariant suite for evidence-envelope.v2 (SALSA-2-14, T3
// authorization E2-16) — the committed, repeatable proof that the v2 schema
// ENFORCES the disposition-resolution invariants rather than describes them.
// v2 is v1 plus exactly one addition: outcome.disposition, valid only on
// accepted/rejected disposition-resolution outcomes.
//
// Deliberately EXCLUDED from this suite (schema-inexpressible, enforced by
// the coded validator in crates/evidence and the store's conditional append,
// with Rust rejecting tests):
//   - the fail-closed 7-step linkage algorithm (same request, escalated
//     outcome at the named seq/hash, immediately preceding record, no
//     intervening record, fail closed on any mismatch or ambiguity);
//   - declared-version-only dispatch (a v1 record is never reinterpreted
//     as v2 and vice versa — the stores dispatch on schema_version alone).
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
const evSchemaV2 = load("evidence-envelope.v2.schema.json");
const evV1 = ajv.compile(evSchemaV1);
const evV2 = ajv.compile(evSchemaV2);
console.log("evidence-envelope.v2 compiles under ajv strict mode");

let pass = 0, fail = 0;
function expectAgainst(validator, name, instance, shouldBeValid) {
  const ok = validator(instance);
  if (ok === shouldBeValid) { pass++; console.log(`PASS ${name}`); }
  else {
    fail++;
    console.log(`FAIL ${name}`);
    if (!ok) console.log(JSON.stringify(validator.errors?.slice(0, 3), null, 1));
  }
}
const expect = (name, instance, shouldBeValid) => expectAgainst(evV2, name, instance, shouldBeValid);
function assert(name, cond, detail) {
  if (cond) { pass++; console.log(`PASS ${name}`); }
  else { fail++; console.log(`FAIL ${name}`); if (detail) console.log(detail); }
}

// ---- Structural parity: v2 is v1 plus outcome.disposition and nothing else.
// Compare the two schema documents after removing the exact authorized delta
// (E2-16 locks the scope: one new outcome property, three new outcome.allOf
// conditionals, the version const, and descriptive text).
function stripDescriptions(node) {
  if (Array.isArray(node)) return node.map(stripDescriptions);
  if (node && typeof node === "object") {
    const out = {};
    for (const [k, v] of Object.entries(node)) {
      if (k === "description") continue;
      out[k] = stripDescriptions(v);
    }
    return out;
  }
  return node;
}
const v1Cmp = stripDescriptions(evSchemaV1);
const v2Cmp = stripDescriptions(evSchemaV2);
delete v2Cmp.properties.outcome.properties.disposition;
v2Cmp.properties.outcome.allOf = v2Cmp.properties.outcome.allOf.slice(0, 2);
// E2-18 (SALSA-2-08): the second authorized additive delta — the optional
// top-level consumptions array. Removed here so the parity check keeps
// proving no OTHER drift from v1 exists.
delete v2Cmp.properties.consumptions;
v2Cmp.properties.schema_version = { const: "evidence-envelope.v1" };
v2Cmp.$id = v1Cmp.$id;
assert(
  "G1: aside from schema_version, $id, outcome.disposition, the three disposition conditionals, and the E2-18 consumptions array, v2 is byte-for-byte v1 (descriptions excluded)",
  JSON.stringify(v2Cmp) === JSON.stringify(v1Cmp)
);

// ---- Base fixtures ---------------------------------------------------------
const uuid7 = "01932c5a-1234-7abc-8def-0123456789ab";
const digestA = "sha256:" + "a".repeat(64);
const recordHash = "b".repeat(64);
const disposition = {
  artifact_digest: digestA,
  author: "mario",
  resolves_evidence_seq: 7,
  resolves_record_hash: recordHash
};
// A disposition-resolution record: plan-scoped, empty stages (no stage ran —
// an operator judged), derived provenance/policy/economics.
const baseResolution = {
  schema_version: "evidence-envelope.v2", request_id: uuid7, request_type: "plan",
  provenance: { workflow_version: "plan.v1", policy_version: "risk-tiers.v0" },
  stages: [],
  policy: { risk_tier: "T2", decisions: [{ decision: "human-approval-required", rule: "rt.v0#t2-plan", at: "2026-11-20T20:00:00Z" }] },
  economics: { model_cost_usd: 0.02, budget_utilization: 0.4 },
  outcome: { status: "accepted", acceptance_basis: ["human-verdict"], disposition }
};
const withOutcome = (outcome) => ({ ...baseResolution, outcome });
const withDisposition = (over) =>
  withOutcome({ ...baseResolution.outcome, disposition: { ...disposition, ...over } });

// ---- Core: declared version and the two resolution shapes ------------------
expect("R1: accepted disposition-resolution record is valid", baseResolution, true);
expect("R2: rejected disposition-resolution record (no acceptance_basis) is valid",
  withOutcome({ status: "rejected", disposition }), true);
expect("R3: v1 schema_version is INVALID under the v2 const (no shape inference)",
  { ...baseResolution, schema_version: "evidence-envelope.v1" }, false);
expect("R3b: v0 schema_version is INVALID under the v2 const",
  { ...baseResolution, schema_version: "evidence-envelope.v0" }, false);
expect("R4: empty stages are valid on a resolution record (no stage ran; an operator judged)",
  baseResolution, true);
expect("R5: chain metadata inside the payload stays INVALID (ADR-0007 carried forward)",
  { ...baseResolution, seq: 9, prev_record_hash: recordHash }, false);

// ---- Disposition is valid ONLY on accepted/rejected -------------------------
expect("S1: disposition on status=pending is INVALID",
  withOutcome({ status: "pending", disposition }), false);
expect("S2: disposition on status=abandoned is INVALID",
  withOutcome({ status: "abandoned", disposition }), false);
expect("S3: disposition on status=escalated is INVALID",
  withOutcome({
    status: "escalated",
    escalation: { gate: "critique", iterations: 3, defects: ["unresolved defect"] },
    disposition
  }), false);
expect("S4: a resolution record carrying outcome.escalation is INVALID (escalation is exactly-when-escalated, carried from v1)",
  withOutcome({
    status: "accepted", acceptance_basis: ["human-verdict"], disposition,
    escalation: { gate: "critique", iterations: 3, defects: ["unresolved defect"] }
  }), false);

// ---- Human-verdict basis rules ----------------------------------------------
expect("H1: accepted resolution WITHOUT acceptance_basis is INVALID",
  withOutcome({ status: "accepted", disposition }), false);
expect("H2: accepted resolution whose basis omits human-verdict is INVALID",
  withOutcome({ status: "accepted", acceptance_basis: ["ci-green"], disposition }), false);
expect("H3: rejected resolution claiming human-verdict is INVALID",
  withOutcome({ status: "rejected", acceptance_basis: ["human-verdict"], disposition }), false);
expect("H4: rejected resolution with a non-human-verdict basis stays valid (only the human-verdict claim is forbidden)",
  withOutcome({ status: "rejected", acceptance_basis: ["ci-green"], disposition }), true);

// ---- Disposition field shapes ------------------------------------------------
expect("F1: non-digest artifact_digest is INVALID", withDisposition({ artifact_digest: "plan-v2" }), false);
expect("F1b: uppercase-hex artifact_digest is INVALID",
  withDisposition({ artifact_digest: "sha256:" + "A".repeat(64) }), false);
expect("F2: author violating the canonical principal pattern is INVALID",
  withDisposition({ author: "The Architect" }), false);
expect("F2b: two-segment principal author is valid", withDisposition({ author: "factory/operator" }), true);
expect("F3: resolves_evidence_seq 0 is INVALID (minimum 1)",
  withDisposition({ resolves_evidence_seq: 0 }), false);
expect("F3b: non-integer resolves_evidence_seq is INVALID",
  withDisposition({ resolves_evidence_seq: 7.5 }), false);
expect("F4: 63-hex resolves_record_hash is INVALID",
  withDisposition({ resolves_record_hash: "b".repeat(63) }), false);
expect("F4b: sha256:-prefixed resolves_record_hash is INVALID (chain hashes are stored unprefixed)",
  withDisposition({ resolves_record_hash: "sha256:" + "b".repeat(64) }), false);
expect("F4c: uppercase resolves_record_hash is INVALID",
  withDisposition({ resolves_record_hash: "B".repeat(64) }), false);
expect("F5: missing resolves_record_hash is INVALID",
  withDisposition({ resolves_record_hash: undefined }), false);
expect("F5b: unknown disposition field is INVALID (additionalProperties: false)",
  withDisposition({ prose: "resolved because…" }), false);
expect("F5c: duplicate prose/ruling fields are INVALID (the document lives in the CAS, not the envelope)",
  withDisposition({ ruling: "approve" }), false);

// ---- Consumption narration (SALSA-2-08, T3 authorization E2-18) --------------
const consumption = {
  approval_id: uuid7,
  gate: "plan-approval",
  approved_digest: digestA,
  consumer_key: "01932c5a-1234-7abc-8def-0123456789ab/code/1",
  consumed_at: "2026-11-22T20:00:00Z"
};
const withConsumptions = (entries) => ({
  ...baseResolution,
  outcome: { status: "pending" },
  consumptions: entries
});
const consumptionWith = (over) => withConsumptions([{ ...consumption, ...over }]);
expect("C1: a record with one well-formed consumptions entry is valid",
  withConsumptions([consumption]), true);
expect("C2: a v2 record WITHOUT consumptions remains valid (additive optional)",
  { ...baseResolution, outcome: { status: "pending" } }, true);
expect("C3: an empty consumptions array is valid",
  withConsumptions([]), true);
expect("C4: non-UUIDv7 approval_id is INVALID",
  consumptionWith({ approval_id: "550e8400-e29b-41d4-a716-446655440000" }), false);
expect("C4b: non-uuid approval_id is INVALID",
  consumptionWith({ approval_id: "approval-1" }), false);
expect("C5: non-digest approved_digest is INVALID",
  consumptionWith({ approved_digest: "plan-v2" }), false);
expect("C5b: uppercase-hex approved_digest is INVALID",
  consumptionWith({ approved_digest: "sha256:" + "A".repeat(64) }), false);
expect("C6: empty consumer_key is INVALID (minLength 1)",
  consumptionWith({ consumer_key: "" }), false);
expect("C7: non-date-time consumed_at is INVALID",
  consumptionWith({ consumed_at: "yesterday" }), false);
for (const field of ["approval_id", "gate", "approved_digest", "consumer_key", "consumed_at"]) {
  expect(`C8: missing ${field} is INVALID (all five identity fields required)`,
    consumptionWith({ [field]: undefined }), false);
}
expect("C9: unknown consumption field is INVALID (additionalProperties: false)",
  consumptionWith({ approver: "mario" }), false);
expectAgainst(evV1, "C10: consumptions is INVALID under the v1 schema (v1 untouched)",
  {
    schema_version: "evidence-envelope.v1", request_id: uuid7, request_type: "plan",
    provenance: { workflow_version: "plan.v1", policy_version: "risk-tiers.v0" },
    stages: [],
    policy: { risk_tier: "T2", decisions: [{ decision: "human-approval-required", rule: "rt.v0#t2-plan", at: "2026-11-20T20:00:00Z" }] },
    economics: { model_cost_usd: 0.02, budget_utilization: 0.4 },
    outcome: { status: "pending" },
    consumptions: [consumption]
  }, false);

// ---- Cross-version: v1 stays frozen ------------------------------------------
expectAgainst(evV1, "X1: outcome.disposition is INVALID under the v1 schema (v1 untouched)",
  { ...baseResolution, schema_version: "evidence-envelope.v1" }, false);
expectAgainst(evV1, "X2: the v1 suite's base fixture remains valid under v1 (v1 untouched)",
  {
    schema_version: "evidence-envelope.v1", request_id: uuid7, request_type: "plan",
    provenance: { workflow_version: "plan.v1", policy_version: "risk-tiers.v0" },
    stages: [],
    policy: { risk_tier: "T1", decisions: [{ decision: "auto-proceed", rule: "rt.v0#t1-plan", at: "2026-11-20T20:00:00Z" }] },
    economics: { model_cost_usd: 0.02, budget_utilization: 0.4 },
    outcome: { status: "pending" }
  }, true);

// ---- v1 shapes carry forward into v2 unchanged --------------------------------
expect("Y1: an escalated v2 record (no disposition) is valid — repeated escalations stay representable",
  withOutcome({ status: "escalated", escalation: { gate: "critique", iterations: 3, defects: ["new defect"] } }), true);
expect("Y2: a pending v2 record without disposition is valid (v2 is additive, not resolution-only)",
  withOutcome({ status: "pending" }), true);
expect("Y3: accepted without disposition still requires acceptance_basis (v1 rule carried forward)",
  withOutcome({ status: "accepted" }), false);

console.log(`\n${pass} passed, ${fail} failed`);
process.exit(fail ? 1 : 0);
