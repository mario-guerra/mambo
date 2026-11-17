# SF-1-13: Policy crate — decisions-as-records, exceptions, T0–T3 rules

**Sprint:** 3 · **Priority:** P1 · **Effort:** S · **Status:** DEFERRED UNTIL SF-1-03

## 1. Overview

The `policy` crate: risk-tier rules as versioned data, policy decisions as
typed records (never booleans that vanish), and the typed exception
machinery the evidence schema's conditionals bind to. Phase 1 needs only
the planning-loop subset — the ratchet's track-record store is schema-only
stubbing until outcomes exist.

## 2. Technical

Spec: `docs/policies/risk-tiers.md` (the policy of record — the crate
encodes it, cites `risk-tiers.v0` as `policy_version`, and must not
paraphrase it); evidence schema `policy` object.

- Rule evaluation: given (workflow type, tier, stage), return the decision
  the risk-tiers table specifies for Phase 1's planning loop (per-tier
  plan approval requirements; T3 ⇒ human approval, etc.), as a
  `policy.decisions[]` record: `{decision, rule, at}` with `rule` = stable
  rule id + `risk-tiers.v0`. Rule ids defined once in a table literal that
  a unit test cross-checks against the policy file's section anchors
  (cheap drift tripwire; the full prose stays the source of truth).
- Typed exceptions: constructors for the five schema kinds
  (`budget-overshoot`, `policy-waiver`, `manual-override`,
  `tooling-defect`, `other`) requiring non-empty `detail` — the schema's
  `minLength: 1` mirrored at the type level.
- Tier semantics helpers: `tier_raised` tracking (tiers raise mid-flight,
  never lower — enforce in the type: a `raise(to)` method that refuses
  lower targets).
- Track record / ratchet: **types only** (serde structs matching the
  WorkflowType×Tier 1→1 TrackRecord entity in ref-arch §6), no store, no
  evaluation — the ratchet has preconditions (chain verification,
  independence) that do not exist until later tickets/phases, and a
  stubbed evaluator would be exactly the vacuous machinery the critique
  rounds kept catching. A doc comment states this and points at
  risk-tiers "The ratchet".

## 3. Validation

- Table-driven tests: every (tier × planning-loop stage) combination
  returns the documented decision; tier-raise monotonicity; exception
  constructors reject empty detail; rule-id drift tripwire against the
  policy file.

## 4. Acceptance criteria

- [ ] Decisions are records with rule ids citing `risk-tiers.v0`.
- [ ] No ratchet evaluation code exists (types + doc pointer only).
- [ ] Tier monotonicity enforced by API shape.
- [ ] Drift tripwire test reads `docs/policies/risk-tiers.md` at test
      time (read-only).

## 5. Dependencies

- Blocked by: SF-1-03. Blocks: SF-1-12 (decision records), SF-1-17.

## 6. Cross-boundary impact

Decision/exception types serialize into the evidence envelope — shapes come
from the `contracts` crate; this crate adds behavior, not parallel structs.

## 7. Permitted new dependencies

None beyond workspace deps.

## 8. Out of scope

Ratchet evaluation, sampling, auto-merge policy (Phase 2+); editing
`docs/policies/*` (locked); persistence (decisions persist inside evidence
envelopes in P1; the track-record Postgres table arrives with the ratchet).
