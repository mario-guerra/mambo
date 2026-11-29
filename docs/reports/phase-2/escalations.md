# Phase 2 escalations

Escalations route to the operator (D4 amendment, 2026-11-20). The
architect prepares a plain-language disposition and recommendation;
every ruling is the operator's.

## E2-01 — SALSA-2-01 planning run escalated at critique (2026-11-19)

**Request:** `01a1f5e5-0553-7aba-a020-ddf24b75ab07`, evidence seq 17,
hash `b6ffd1a6…`. Risk tier T3 (intake rule `intake.plan.locked-path` —
targets include locked schema globs; human approval was already
required). Critique held 3 times; budget used $1.97 of $5.00.

**Final defects (verbatim):**

1. The proposed stable `artifact_id` contradicts the ratified
   "referenced everywhere else only by digest" architecture and lacks
   allocation, scope, and reuse semantics.
2. The plan calls v1 execution-only while leaving planning-stage names
   potentially legal, so the key scope restriction is not structurally
   defined.
3. The plan lacks a complete field-level v0→v1 delta, leaving major
   schema and type decisions to the implementer.
4. Self-approval rejection relies on exact string equality while the
   principal representation and canonicalization rules remain
   unresolved.
5. The `execution.actor` definition conflates performer and accountable
   party, making the self-approval rule semantically bypassable.
6. Production structural validation feasibility and ownership remain
   unresolved, so the central admission path cannot yet be implemented
   as planned.

**Architect analysis:** the critique gate caught real under-specification,
and most of it originates in the ticket, not the plan. The ticket left
the v1 schema design to the planner; the planner improvised (stable
artifact IDs) and collided with the ratified digest-only architecture.
Defects 3, 4, 6 are ticket gaps; 1, 2, 5 are plan inventions the ticket
failed to foreclose.

**Disposition — what you're deciding:** whether the architect amends
SALSA-2-01 to pin down (a) digest-only artifact references, (b) a
structural execution-stage discriminator, (c) the complete field-level
v0→v1 delta, (d) principal canonicalization aligned with the 2-06
identity config, (e) performer/accountable-party split for the
self-approval rule, (f) validation ownership on both `append` and
`append_idempotent` — then reruns planning once.

**What can go wrong:** an over-specified ticket turns the planning run
into a transcription exercise (acceptable for a frozen-contract schema
ticket — contracts are supposed to be architect-specified); another
~$2 of planning spend; a second escalation if the amendment still
under-specifies.

**Recommendation:** amend and rerun once.

**Operator ruling (2026-11-19):** approved — amend ticket, rerun
planning once.

## E2-02 — SALSA-2-03 planning run escalated at critique (2026-11-19)

**Request:** `01a1f5ec-7209-7c9b-a3b5-670ef92cb836`, evidence seq 18,
hash `097bd458…`. Risk tier T2 (`intake.plan.declared-paths.t2`).
Critique held 3 times; budget used $1.82 of $5.00.

**Final defects (verbatim):**

1. The plan presents a concrete implementation and completion gate while
   leaving migration discovery, lock legality, runtime construction, role
   topology, and test-fixture feasibility unverified.
2. The proposed PostgreSQL `btrim` constraint does not enforce the same
   whitespace rule likely implied by Rust `str::trim`, contradicting the
   claimed shared media-type invariant.
3. `ExistingSizeMismatch` models an effectively unreachable state under
   the proposed API and validation order, adding dead public surface and
   contrived tests.
4. The plan defines validity in terms of verified persisted bytes but
   allows successful `put` to return without verifying those persisted
   bytes.
5. The deterministic concurrency suite exercises only conflict against an
   admin-preinserted row and never tests the real empty-key writer race.
6. The plan unnecessarily performs deliberate corruption in the
   production-schema test table despite already defining an isolated
   corruption fixture.
7. The proposed async-only store API has no verified integration path
   into the existing synchronous CLI.

**Architect analysis:** same failure class as E2-01 — ticket
under-specification plus one architect error: the planning request's
declared targets omitted the `salsa-cli` source, so the planner could
not verify the CLI's runtime model (defect 7) and critique correctly
refused to take it on faith. Defects 2, 4, 5, 6 are design decisions the
ticket should pin down; 1 and 3 are plan-rigor findings the amended
ticket forecloses by specifying the store API surface exactly.

**Disposition — what you're deciding:** whether the architect amends
SALSA-2-03 to specify (a) media-type validation in Rust only, DB
constraint limited to a simple pattern (no duplicated whitespace
semantics), (b) `put` verifies persisted bytes by read-back digest
comparison before returning, (c) the exact error enum (no unreachable
variants), (d) the dual-writer empty-key race test, (e) corruption tests
only against an isolated fixture table, (f) CLI integration via the
existing tokio runtime already used by `verify-chain` — and reruns
planning once with the CLI source included in the declared targets.

**What can go wrong:** ~$2 more planning spend; a third escalation if
still under-specified; over-specification making the plan transcriptive
(acceptable for storage-layer infrastructure).

**Recommendation:** amend and rerun once with corrected targets.

**Operator ruling (2026-11-19):** approved — amend ticket, rerun
planning once with corrected targets.

## E2-03 — SALSA-2-01 planning rerun escalated again (2026-11-19)

**Request:** `01a1f61b-b61a-7bf5-b935-6697f0177440`, evidence seq 19,
hash `8e03f2f2…`. T3 (locked paths). Critique held 3 times; $1.94 of
$5.00. Cumulative 2-01 planning spend: $3.91.

**Final defects (verbatim):**

1. The plan requires `stages[].artifacts` to be digest-only even though
   the normative delta calls that inherited field "unchanged" and the
   verified v0 schema permits arbitrary strings.
2. The implementation gate is incomplete because it can open without
   resolving the artifact type required by both schema validation and
   producer-self-approval data flow.
3. The duplicate-key design does not specify how duplicate detection
   remains structurally distinguishable from ordinary Serde syntax
   errors without parsing diagnostic prose.
4. A required non-panicking initialization-failure contract is accepted
   without requiring a deterministic test of that failure path.
5. The parity manifest assigns AJV outcomes to cases for which no AJV
   schema can be selected or no JSON instance exists.
6. The plan can create two different v0 acceptance languages —
   schema-valid store input and typed legacy API input — without
   requiring parity or authorizing the divergence.

**Architect analysis:** the escalation class shifted from design
invention (E2-01) to implementation feasibility, and the root cause is a
**factual error in the amended ticket**: it claimed `crates/contracts`
"already embeds and validates schemas" and directed the validation entry
point there. Verified reality: v0 runtime validation is typed serde
decode plus coded invariants in `crates/evidence::validate_envelope`;
`jsonschema` is a dev-dependency used only by conformance tests. The
planner was forced to invent a runtime JSON-Schema facility that the
no-new-dependencies rule forbids, and every remaining defect cascades
from that contradiction (parity manifest, error taxonomy, acceptance-
language divergence). My E2-01 amendment also contradicted itself on
`stages[].artifacts` ("digest-only" vs "unchanged" — v0 allows arbitrary
strings, so constraining them in v1 is a delta change, not inheritance).

**Disposition — what you're deciding:** whether the architect corrects
the ticket to mirror the verified v0 architecture — v1 as typed structs
in `crates/contracts` with dev-test schema conformance (the existing
pattern), version dispatch and coded v1 invariants in the evidence
crate's `validate_envelope` path with the v0 public API untouched,
`stages[].artifacts` digest constraint stated as an explicit delta
change, the Rust-stricter-than-schema divergence explicitly authorized
(it is today's v0 reality), and the parity corpus scoped to
schema-expressible rules only — then reruns planning once with
`crates/contracts` source and Cargo.toml added to the declared targets.

**What can go wrong:** ~$2 more (cumulative ~$6 for this ticket's
planning); a third hold if critique finds new depth — at which point the
honest options are marking 2-01 *(direct)* or accepting that
frozen-contract tickets at T3 may need architect-authored plans.

**Recommendation:** correct and rerun once more; if it holds again,
mark 2-01 *(direct)* rather than iterate further.

**Operator ruling (2026-11-19):** approved — correct the ticket to the
verified v0 architecture, rerun planning once; if critique holds again,
mark SALSA-2-01 *(direct)*.

## E2-04 — critique gate cannot pass any plan (systemic, 2026-11-19)

**Trigger:** the approved SALSA-2-03 rerun (request
`01a1f622-afba-78a6-a09e-8b7bafc2b4a6`, evidence seq 20, hash
`7f3d5c38…`, T2, $1.91) escalated after 3 critique holds — with defect
counts **rising** across iterations (2 → 5 → 14) and the final round
dominated by test-structure minutiae (subprocess stdout/stderr ordering,
fixture lifecycle aesthetics, "procedural placeholder" gate steps).

**Systemic finding:** the factory has now run four planning attempts
(2-01 ×2, 2-03 ×2, ~$7.7 total) and produced zero GO verdicts. The
pinned critique skill (`.agent/workflows/critique.md`) instructs the
model to report "gaps, unstated assumptions, brittle design elements,
code smells — and anything else you don't like," with **no materiality
threshold and no stated conditions under which GO is the correct
verdict**. A strong model told to find anything it dislikes will always
find something; three iterations will always exhaust. A gate that can
never pass provides no signal and blocks the factory unconditionally.
The SF-1-19 dogfood exhaustion in Phase 1 is consistent with this.

**Proposed remediation:** amend the critique skill to add a materiality
rubric while keeping all of its verification rigor:

- A `DEFECT:` line is reserved for **material** findings — ones that
  would cause acceptance-criteria failure, violate a stated
  invariant/policy/locked file, produce incorrect runtime behavior, or
  force rework if discovered after implementation.
- Style preferences, test-structure taste, and speculative concerns are
  reported as advisories in the critique body, not as DEFECTs.
- GO is the **required** verdict when no material defects remain, even
  if advisories exist.

Mechanics: `.agent/workflows/*` is a locked glob, so the skill edit
itself requires this explicit operator (T3) approval; the pinned
`content_hash` in `contracts/stages/critique.v0.json` is not locked and
is updated to match. No code changes.

**What you're deciding:** whether to recalibrate the quality gate. The
honest risk: loosening a gate to get a pass is exactly the failure mode
SALSA exists to prevent. The counter-argument: the current gate fails
everything, including plans whose remaining findings are stylistic;
calibration ≠ weakening when the bar being added is "defects must be
material." Real defects (e.g. this run's unit-struct/PgPool
incoherence) still hold a plan.

**Recommendation:** approve the rubric amendment, then rerun 2-01
(already corrected per E2-03) and 2-03 once each under the recalibrated
gate. If either still exhausts on material defects, those defects are
real and the per-ticket rulings (amend or mark *(direct)*) apply.

**Operator ruling (2026-11-19):** approved — amend the critique skill
with the materiality rubric (explicit T3 grant for the locked-glob
edit), re-pin the stage-contract hash, rerun 2-01 and 2-03 once each.

## E2-05 — SALSA-2-01 third run: first GO, held on two verified gaps (2026-11-19)

**Request:** `01a1f62d-1adf-7d3c-a7d5-c06d60b541fe`, evidence seq 21,
hash `683570b3…`, T3, $2.77. Cumulative 2-01 planning: $6.68.

**Gate behavior under the E2-04 rubric — working as designed:** critique
iteration 1 held on one material, correct defect (typed decode alone
does not enforce schema-expressible rules; a complete
`validate_v1_contract` mirroring v0's pattern is required). Iteration 2
issued the factory's **first GO**. The happy-gate then held on
ticket-level ambiguities, and the remaining critique holds narrowed to
two claims — **both verified true by the architect**:

1. **`decisions.approvals` contradiction:** the v0 schema already
   defines `decisions.approvals[]` ({approver, surface, at}, not
   digest-bound). The E2-01 delta added a new top-level digest-bound
   `approvals[]` without specifying the fate of the old field.
2. **Serde availability:** `crates/evidence` has no direct serde
   dependency, so the proposed local version-probe type cannot be
   defined there without a manifest change the ticket forbids.

**Disposition:** surgical ticket amendment resolving both — (a) v1
removes `decisions.approvals` (superseded by the top-level digest-bound
`approvals[]`; `decisions.sampling` unchanged; producer/approver
invariant scoped to the top-level array); (b) the version-probe type is
defined in `crates/contracts` with serde derive and imported by
`crates/evidence`, decoded through the existing sqlx JSON decode path —
zero manifest changes; (c) durably record the complete-
`validate_v1_contract` requirement and the parity direction rule
(schema-invalid fixtures must be store-invalid; schema-valid fixtures
store-valid except documented Rust-stricter divergences; date-time =
chrono RFC 3339, URI = annotation-only). Then one final rerun.

**Operator ruling (2026-11-19):** approved — amend and rerun once.

## E2-06 — SALSA-2-03 third run: converging, exhausted iterations (2026-11-19)

**Request:** `01a1f632-fd85-7a00-87e6-986a3d456453`, evidence seq 22,
hash `cce84b23…`, T2, $1.77. Cumulative 2-03 planning: $5.50.

**Gate behavior:** monotonic convergence — exactly one material,
technically correct defect per round, each newly introduced by the prior
revision's fix: (1) the isolated corruption fixture had no data path to
the production `ArtifactStore::get`; (2) the fixture schema grant lacked
`GRANT USAGE ON SCHEMA`, so the writer role could never reach the read
path; (3) disposable-database teardown never closed the sqlx pools
before `DROP DATABASE`. The design was otherwise accepted; the loop ran
out at `max_loops: 3`.

**Analysis:** the ticket's corruption-isolation requirement (E2-02)
forces a disposable-database fixture whose Postgres operational details
eat iterations one at a time. All three defects are now known and have
standard resolutions. Two levers: (a) encode the fixture-ops specifics
in the ticket so the architect doesn't have to rediscover them; (b)
raise `verdict_spec.max_loops` from 3 to 4 in
`contracts/stages/critique.v0.json` (not a locked path) — evidence from
both tickets' third runs shows convergent loops that die at the
iteration cap rather than diverge (~$0.60/iteration of insurance).

**Disposition:** amend SALSA-2-03 with normative fixture-ops points —
disposable database created by the migrator role from the production
migration; corruption seeded there; store pool pointed at it;
`GRANT USAGE ON SCHEMA` + table grants for the writer role, `CREATE`
absent; teardown = `close().await` every attached pool, then `DROP
DATABASE` from an admin connection on a maintenance database — plus
raise critique `max_loops` to 4, then rerun once.

**Operator ruling (2026-11-19):** approved — amend ticket, raise cap
to 4, rerun once.

## E2-07 — SALSA-2-01 fourth run: held at iteration 4 on two residuals (2026-11-19)

**Request:** `01a1f647-50a2-778b-88b2-ad1fdf760aa3`, evidence seq 23,
hash `6ad55534…`, T3, $2.65. Cumulative 2-01 planning: **$9.33** across
four runs.

**Final defects (both verified):**

1. The plan invented a nonnegative lower bound on `pull_request.number`
   that the ticket never states — a plan error, not a ticket defect.
2. A real contradiction introduced by the E2-05 amendment: the ticket
   declares `format: "uri"` annotation-only with no Rust-side URI
   validation, but the pinned ajv suite calls `addFormats`, which does
   enforce URI format — so a malformed-URI fixture is schema-invalid yet
   store-valid, violating the amendment's own parity-direction rule.

**Analysis:** the gate is functioning (every hold since E2-04 has been
verified true), but the ticket now carries three amendment layers and
each run surfaces a new interaction effect between them at ~$2.5/run.
The remaining fix is tiny (drop `format: "uri"` from delta item 10 so
`url` is a plain string — the contradiction dissolves; defect 1 needs no
ticket change), but this "one last fix" bet has now lost three times.

**Options:** (a) one-line amendment + fifth run (~$2.5), or (b) mark
SALSA-2-01 *(direct)*: the architect authors the plan by hand, drawing
on the four critique-validated near-plans in the CAS, and presents it
for T3 ratification — no further planning spend.

**Recommendation:** (b) mark *(direct)*. Diminishing returns; the
factory has already demonstrated the planning loop end-to-end (first GO
at seq 21), and 2-01 is the foundational schema ticket where
architect-authored precision is defensible.

**Operator ruling:** neither option. The operator rejected both the fifth
amendment and the *(direct)* fallback and ordered a Sherlock-protocol
root-cause investigation into why planning runs keep failing to ratify.
Superseded by E2-08.

## E2-08 — Sherlock investigation: planning loop is non-convergent by construction (2026-11-20)

**Trigger:** six planning runs across SALSA-2-01 and SALSA-2-03
(~$17 total) produced 1 GO in 20 evaluator passes. The operator rejected
the E2-07 options and ordered a root-cause investigation under
`.agent/workflows/sherlock.md`.

**Findings (evidence: envelopes seq 17–23 and their content-addressed
artifacts under `.tmp/`):**

1. **The critique gate is a stochastic sampler, not an exhaustive
   checker.** Each pass surfaces a different subset of real defects
   (post-rubric defect counts flatline at 1–2 per pass; they do not
   decay). Smoking gun: in seq 21 critique iteration 2 GO'd a plan whose
   artifact explicitly contains the `serde_json::Value` router design;
   iteration 3 held on that exact design. Same gate, same input class:
   GO then HOLD.
2. **The loop was architected as if critique were exhaustive.** Revise
   performed full-document rewrites, and the next critique re-reviewed
   the whole document from scratch with no memory of prior findings
   (critique's contract inputs were plan + repomap + source-context
   only). Full rewrite × memoryless re-review = each iteration is an
   independent ~5%-GO Bernoulli trial. Non-convergence is structural,
   not a model failure — every post-rubric hold was verified true.
3. **Happy-gate HOLD routing bug.** On a happy-gate HOLD, revise
   received `critique.v1` — the stale GO critique — while happy-gate's
   actual defects were written to `happy-gate.v1`, which no stage
   consumed. Revise literally could not see why it was revising.
4. **Architect-induced defects.** Several verified holds trace to
   contradictions between layered, unverified ticket amendments
   (e.g. the E2-05 `addFormats`/`format:"uri"` parity contradiction was
   present in frozen inputs from iteration 1 and mined one facet at a
   time), and to facts missing from hand-picked context targets
   (`Cargo.lock` contents, locked-file register).

**Fix (implemented in this commit, operator-authorized including T3
locked-workflow edits):**

1. **Convergent scoped re-review.** Critique and happy-gate now publish
   `gate-findings.v1` and consume `prior-findings` + `revision-diff`.
   `.agent/workflows/critique.md` gains a binding Review Mode Selection:
   full review only on first review or after a GO; otherwise verify each
   prior defect resolved/refuted, review only changed regions for new
   defects, and treat unchanged regions as settled.
2. **Minimal targeted revisions.** `.agent/workflows/revise.md` now
   requires changing only what findings require, preserving untouched
   text verbatim. The orchestrator computes a deterministic line diff of
   each revision (`plan-diff.v1`) and seeds first-review sentinels so
   iteration 1 resolves cleanly.
3. **Routing fix.** Revise consumes `gate-findings.v1` — whichever gate
   held last — instead of the stale `critique.v1`.
4. **Context floor.** The snapshot stage now always includes workspace
   dependency manifests and `.lockedfiles` in source-context, regardless
   of declared targets.
5. **Tier scoping.** Critique's rubric now treats findings the
   build/verify stage deterministically catches as advisories unless
   they invalidate architecture, contract conformance, or acceptance
   criteria.

Stage-contract hashes re-pinned; wiring pinned by
`crates/contracts/tests/stage_contracts.rs`. An amendment-protocol note
was added to the phase-2 ticket README: normative amendment claims
require source verification, and layered contradictions trigger a clean
ticket rewrite rather than another layer.

**Validation:** full DoD green. Empirical: the SALSA-2-03 planning rerun
(request `01a1f681-96ac-7e2f-a31f-739e5414f91e`, seq 26) converged
monotonically — critique held with 3 verified defects, the scoped
re-review confirmed 2 resolved and held on exactly the 1 remaining, the
next pass GO'd, and happy-gate GO'd first try. 3→1→0 across three
critique passes, no re-litigation, no new facet-mining; $2.62 of a $5
budget. Compare 20 evaluator passes and ~$17 for 1 GO before the fix.
The plan awaits T2 operator ratification per D4.

**Operator ruling:** fix architected and implemented per the operator's
directive ("architect the proper fix and implement it", 2026-11-20).

## E2-09 — Plan-level invention of cross-cutting infrastructure (SALSA-2-03 plan rejected at ratification)

**Date:** 2026-11-20 · **Status:** RESOLVED (operator ruling 2026-11-20)

**Context.** The first convergent SALSA-2-03 planning run (request
`01a1f681-96ac-7e2f-a31f-739e5414f91e`, evidence seq 26, $2.62) reached
T2 operator ratification. The ratification brief surfaced three judgment
calls; judgment call 1 was that the plan **designed the factory's schema
migration mechanism** (a one-shot Compose service `artifact-migrate`, a
shell entrypoint, and a hand-rolled `factory_schema_migrations` registry).

**Root cause (architect defect).** The ticket asserted its migration
would be applied "via the existing migration flow." No such flow exists:
`infra/compose/README.md` names `factory_migrate` as "the future DDL
role," and the phase-1 migrations were applied by hand. The critique gate
correctly held pass 1 on "no executable migration path"; the revise
stage, forced to make the plan executable within frozen inputs, filled
the architecture gap at plan level. Competent design, wrong decision
level: a per-ticket plan binds nothing, weighs no alternatives, and is
undiscoverable as architecture.

**Operator ruling.** Reject the plan (grounds: judgment call 1 exceeds
plan authority). Directives, all operator-authorized 2026-11-20
("yep, do it"), including the T3 authorization required to create a file
under the locked `docs/architecture/adr/*` path:

1. **ADR-0009** (`salsa migrate`) decides the migration mechanism at the
   architecture level: CLI subcommand, embedded ordered registry,
   `factory_schema_migrations` state table, advisory lock, sha256 drift
   fail-closed, `--baseline` adoption path. The plan-invented
   Compose/shell design and `sqlx::migrate!` were weighed and rejected
   (see the ADR's alternatives table).
2. **SALSA-2-03 amended inline** (second amendment integrated, not
   layered, per the E2-08 protocol): false "existing migration flow" and
   "CLI already drives sqlx" premises corrected; the ticket now delivers
   the first `salsa migrate` implementation per ADR-0009; permitted
   dependencies extended for `crates/salsa-cli` (`sqlx`, `sha2`).
3. **Plan authority boundary** added to the phase-2 README: plans resolve
   ambiguity only within ticket scope; cross-cutting gaps escalate
   instead of being improvised; ratification briefs must list every
   judgment call.
4. Rerun SALSA-2-03 planning against the amended ticket + ADR-0009.

**Gaps noted.** (a) The CLI has `salsa approve plan` but no reject verb;
this rejection is recorded here and envelope seq 26 remains `pending`,
superseded by the rerun — a `reject` verb with an evidence-recorded
human verdict belongs in a future ticket. (b) The ratification-brief
practice (one-page decision memo for every T2+ ratification: decision
requested, what the gates verified, judgment calls, blast radius,
spend, recommendation) is adopted as architect protocol as of this
escalation; pipeline codification as a stage remains future work.

## E2-10 — Critique gate caught two defects in ADR-0009; planning escalated at a locked-contract boundary

**Date:** 2026-11-20 · **Status:** RESOLVED (operator ruling 2026-11-20,
"ok proceed with the fix")

**Context.** The post-E2-09 SALSA-2-03 planning rerun (request
`01a1f914-df6f-7b29-8a13-5a2b6d957c1f`, evidence seq 27, $3.88) held on
pass 1 with two verified defects — both in the freshly created ADR-0009,
i.e. architect defects caught by the factory's own gate:

1. **Baseline-all contradiction.** ADR-0009 defined `--baseline` as
   recording *all registered* migrations, but the first registry already
   contains the never-applied `artifact-store/0001`. The ticket's smoke
   sequence (baseline → migrate → artifact put) would therefore mark the
   artifact migration applied without creating its table, no-op the
   migrate, and crash the put.
2. **Advisory-lock lifetime error.** ADR-0009 prescribed a
   transaction-scoped advisory lock held across multiple per-migration
   transactions — impossible in PostgreSQL; the lock dies with its
   acquiring transaction and serializes nothing.

**Governance behavior (correct).** Revise patched the plan and critique
GO'd it, but happy-gate held because the patched semantics (selected
baselining, session lock) contradicted the still-locked ADR-0009 text —
a T3 document no stage may amend. Revise then declined to iterate
further (its third revision was byte-identical), critique held on the
single blocking defect three times, and the run escalated to the
operator after 4 iterations. The plan-authority boundary (E2-09)
operated as designed: the machine stopped at the edge of its authority
and surfaced one precise blocker instead of inventing a workaround.

**Operator ruling.** Amend ADR-0009 (T3 approval granted):

1. **Selected-identity baseline:** `salsa migrate --baseline
   <identity>...` records only the explicitly named identities
   (operator assertion, recorded via `applied_by`; unknown or
   already-recorded identities refused; no baseline-all mode exists).
2. **Session-scoped locking:** one dedicated connection acquires
   `pg_advisory_lock` for the entire invocation and performs all work;
   release on completion, automatic release on crash/disconnect.

SALSA-2-03's runner block and live-smoke sequence synced to the amended
semantics. Planning rerun authorized.

## E2-11 — SALSA-2-01 rewritten clean; E2-07 contradiction dissolved (2026-11-20)

**What happened.** SALSA-2-01 carried three amendment layers (E2-01
field-level delta, E2-03 validation ownership, E2-05 corrections). The
E2-08 investigation identified layered amendments as a root cause of
planning non-convergence, and the amendment protocol now caps tickets at
one amendment layer. The E2-07 residual — the ticket declared
`format: "uri"` "annotation-only" while the pinned ajv suite activates
`ajv-formats`, which enforces every `format` keyword — was a live
contradiction awaiting resolution (its original disposition, marking the
ticket *(direct)*, was superseded by E2-08).

**Architect action (within ticket-authoring authority; no locked files
touched).** Rewrote the ticket as a single integrated layer. All
ratified semantics preserved verbatim. Two precision changes:

1. **Formats rule (dissolves E2-07):** verified that `ajv-formats` is
   active in the pinned suite, so no "annotation-only" format exists in
   this repository. v1 uses `format` only where the Rust typed side
   enforces the same lexical rule (`date-time` via chrono typed decode —
   existing v0 parity). `pull_request.url` is a plain non-empty string
   on both sides; no new v1 field carries any other format keyword. The
   inherited v0 `release.pr_url` divergence (`format: "uri"`
   schema-side, plain `Option<String>` Rust-side) is documented as
   carried-forward v0 reality, excluded from v1 parity assertions.
2. **`pull_request.number`:** pinned to `integer, minimum 1` so plans
   need not invent a bound (the fourth run's plan invented one — a
   defect under the old text).

A new acceptance criterion makes the formats rule testable. Planning
rerun to follow under the E2-08 convergent loop.

## E2-12 — Vocabulary defect in Amendment 1 corrected pre-consumption: `verify` → `test` (2026-11-20)

**What happened.** While gathering facts to author SALSA-2-02 (execution
stage contracts), the architect found that the frozen
`stage-contract.v0` schema's `stageName` enum contains `test` and has
no `verify` — and a CI conformance test (`stage_contracts.rs` /
`conformance.rs`) keeps stage vocabularies consistent across contracts.
Amendment 1 on SALSA-2-01, ratified earlier the same day, ruled the v1
execution names as `code, review, fix, verify`.

**Root cause.** The word `verify` was transcribed into Amendment 1 from
the SALSA-2-02 row title in the phase-2 README — a row title the
architect drafted. The operator-ratified source documents say `test`:
the D3 scope cut defines the execution workflow as
`code → review → fix → test`, and the SALSA-2-11 row matches. The
README 2-02 row was the lone inconsistent occurrence.

**Resolution (defect correction under existing ratification, not a new
decision).** Ratified senior documents govern over a transcription in a
junior one. Corrected in place, same day, before any consumer merged:
Amendment 1 ruling point 1 now reads `test` with an inline correction
note; dropped-name list shrinks to four (`scaffold`, `security-review`,
`package-pr`, `policy-decision`); README 2-02 row and the operator
guide corrected. The in-flight SALSA-2-01 builder was steered with the
correction before committing. No frozen file touched; the alternative
(keeping `verify`) would have forced a stage-contract schema version
bump and edits to locked conformance tests for zero semantic gain.

**Operator note.** This correction applies your prior D3 ratification;
it does not change any decision you made. Flagging it here for the
record because Amendment 1 as ratified contained the defective word.

## E2-13 — SALSA-2-02 builder STOP: AC1 and AC3 are jointly unsatisfiable (2026-11-20)

**What happened.** The SALSA-2-02 builder (direct dispatch, branch
`build/salsa-2-02`) authored the four execution stage contracts exactly
per N1–N5 and ran the pre-existing conformance suite before committing.
The first pre-existing test failed — not on the new contracts, but on
its own pinned stage-name set.

**The exact conflict.**
- AC1/N1 require four new files under `contracts/stages/`
  (`code.v0.json`, `review.v0.json`, `fix.v0.json`, `test.v0.json`).
- AC3/N6 require that "the two pre-existing tests in
  `stage_contracts.rs` are unmodified and green."
- `crates/contracts/tests/stage_contracts.rs` lines 97–110
  (`all_stage_contracts_validate_and_reference_hashed_skills`) end with
  `assert_eq!(contracts.keys()…, expected_names)` where
  `expected_names` is pinned to the seven planning stages, followed by
  `assert_eq!(files.len(), expected_names.len())`. Any new `*.json`
  file in `contracts/stages/` fails the test. AC1 and AC3 cannot both
  hold.

**False premise in the ticket's Verified facts.** The claim "New
contract files are picked up automatically" is true for schema
validation and skill-hash verification but omits the pinned-set
assertion — an E2-08-class unverified claim.

**Empirical evidence (run 2026-11-20, worktree `build/salsa-2-02`).**
With the four N1 files present, `cargo test --test stage_contracts`
yields: `planning_loop_gates_route_to_revise_with_independent_model_tiers
… ok`; `all_stage_contracts_validate_and_reference_hashed_skills …
FAILED` at line 106 with
`left: ["architect", "code", "context-snapshot", "critique", "fix",
"happy-gate", "intake-classify", "review", "revise", "test", "tickets"]`
vs `right:` the seven planning names. The failure point proves all 11
contracts passed per-file schema validation and skill-hash checks
(lines 57–95 run before the assertion) — the four new contracts are
themselves conformant.

**State left behind.** The four schema-valid contract files and this
entry are present, uncommitted, on `build/salsa-2-02`. No commit was
made; no locked file touched; the N6 wiring test was not yet added.

**Candidate resolutions (for architect disposition; builder does not
rule).** (a) Amend the ticket to permit extending the pinned
`expected_names`/count assertion in the first pre-existing test with
the four new names — a mechanical consequence of AC1 that preserves
the test's intent (closed vocabulary, no stray files); or (b) rewrite
AC3/N6 clean per the one-amendment-layer rule if an amendment would
contradict the existing "unmodified" wording.

**Resolution.** Ruled 2026-11-20 (architect): pinned-set assertion
extended to the frozen 11-name vocabulary as mechanical consequence of
AC1; ticket amended on main (b647626). Candidate resolution 1 adopted.

## E2-14 — SALSA-2-10 planning run escalated five mandatory conflicts; all five ruled (2026-11-20)

Planning run `01a1fad7-5973-7bf9-a507-010d294c30b1` (evidence seq 37,
$4.87, outcome `escalated` at the critique gate after 4 iterations)
surfaced five mandatory escalations, E-SALSA-2-10-01 through -05. Each is
a genuine spec conflict, not planner noise. Architect rulings, all
recorded as amendments to the SALSA-2-10 ticket (phase-2 tickets and
`crates/**`/`contracts/stages/**` are not locked):

**E-SALSA-2-10-01 — test contract declares no command.** Ruled: the test
command arrives as a digest-addressed `test-command.v1` input artifact
(`{"argv": […], "cwd": "…"}`, argv executed without shell interpolation).
The ticket is authorized to add `test-command.v1` to
`contracts/stages/test.v0.json` `inputs` — the file is not locked, the
version-bump precedent is SALSA-2-16, and test.v0 has no downstream
consumer until 2-11 exists. Runner fail-closes when the artifact is
absent/malformed.

**E-SALSA-2-10-02 — destroy removes the workspace before export.** Ruled:
additive sandbox lifecycle operation `quiesce` (stop+remove workload and
proxy containers and network, retain workspace; postcondition =
inspect-absence of both containers). Order: wait → quiesce →
export/digest → destroy. Destroy semantics unchanged. Failure ladder
defined (quiesce-fail ⇒ destroy w/ typed failure; export-fail ⇒ destroy;
destroy-fail-after-export ⇒ artifacts stand).

**E-SALSA-2-10-03 — loopback listener vs host.docker.internal.** Ruled:
supported mechanism is Docker Desktop host-loopback forwarding (macOS —
the factory's actual Plane A host, exercised live by 2-09's smoke test).
Proof obligations: bound-local-addr-is-loopback assertion (constructive)
plus the live conformance test. Linux portability = gap-ledger row.
Adjunct ruling: one registered token owns exactly one admitted
`GatewaySession` for the whole stage; facade never uses
fresh-session-per-call `Gateway::invoke`.

**E-SALSA-2-10-04 — no durable idempotency binding exists.** Ruled:
2-10 provides content-addressed write idempotency only. Durable
`{idempotency_key → digest}` claims and differing-bytes mismatch
detection are workflow-composition state — deferred to SALSA-2-11, whose
ticket MUST include an atomic claim operation (related: 2-08 three-way
digest binding).

**E-SALSA-2-10-05 — 300 s credential lifetime vs 3600 s stages.** Ruled:
the planner generalized `authority.max_credential_ttl_seconds: 300` from
the harness request fixture. The frozen schema's own field description
scopes that bound to provider platform credentials (GitHub installation
tokens, ADR-0004). The facade bearer token is an internal session-binding
secret, not a minted platform credential — the bound does not apply. No
rotation protocol; lifetime = registration window; revoked on every
terminal path.

Follow-ups owed: gap-ledger row (Linux facade portability); SALSA-2-11
authoring must carry the idempotency claim + the `test-command.v1`
dispatch-time production.

## E2-15 — SALSA-2-10 plan converged (seq 38, GO/GO); two in-plan items ratified with one override (2026-11-20)

Planning run `01a1fae2-7db3-7079-8589-9bb8515580d5` converged: critique GO
and happy-gate GO after 3 revisions, $4.51, evidence seq 38. The tickets
stage produced a 7-sub-ticket decomposition (serial critical path:
compatibility gate → facade → deadline-aware lifecycle → runner →
adapters → wiring → live conformance).

**Ratified: E-SALSA-2-10-Timeout-Export.** The plan's additive
`launch_until` + `wait_and_quiesce_until` deadline-authoritative APIs are
accepted as the intended interpretation of the ticket's additive-helpers
clause. One absolute deadline established before launch governs launch,
workload supervision, and quiescence; timeout retains the workspace for
best-effort export; existing `launch`/`wait`/`destroy` semantics
untouched for current consumers.

**Overridden: "authoritative tokenizer — do not estimate."** The plan
(sub-tickets 01/02) requires exact pre-call tokenization. This conflicts
with the ticket's frozen permitted-deps clause: no tokenizer crate exists
in `crates/Cargo.lock`, and the existing in-process gateway callers
themselves compute `actual_input_tokens` as `len().div_ceil(4)`
(`crates/orchestration/src/lib.rs`). Ruling: the facade computes
`actual_input_tokens` with the **same deterministic estimation rule as
existing in-process callers**, applied to the exact provider-bound
serialized request bytes; pre-call admission remains an estimate-based
gate by design, while authoritative spend remains post-call
gateway-metered accounting (plus the 2-17 overshoot exception).
Exact tokenization is a gap-ledger row, not a 2-10 requirement. The
compatibility gate's other obligations (wire profile, identity transport,
streaming mode) stand unchanged.

## E2-16 — evidence-envelope.v2 authorized (T3, human ruling, 2026-11-22)

SALSA-2-14's converged plan (request
`01a1faf0-d8a7-750e-aa8b-bd5abfd91bf3`, evidence seq 43) established that
the frozen envelope cannot legally represent an accepted/rejected
escalation-resolution record: v1 validation forbids `outcome.escalation`
on `accepted`/`rejected` outcomes, and no frozen field carries the
disposition's CAS digest plus exact source-escalation binding.

**Mario authorized option (a)**: a new `evidence-envelope.v2` schema and
v2 conformance tests, scoped exactly to the plan's §4.3 representation —
an `outcome.disposition` object `{artifact_digest, author,
resolves_evidence_seq, resolves_record_hash}` valid only on
accepted/rejected disposition-resolution records, with the fail-closed
7-step linkage algorithm; v0/v1 validation semantics untouched; v2
validates only when explicitly declared.

Locked-path authorization covers precisely:
- `contracts/schemas/evidence-envelope.v2.schema.json` (new file)
- `contracts/tests/` v2 conformance additions

No other locked file is authorized. Precedent: SALSA-2-01's v1
ratification.

## E2-17 — 2-14 plan-digest historical boundary ratified (architect ruling, 2026-11-22)

The 2-14 decomposition's closing section demanded a T3 definition of
"locate the plan-producing artifact digest from planning history at or
before the resolved escalation." The converged plan already defines it
(§ approval semantics, restated here as the binding rule):

For `approve plan --resolve-escalation` on request R whose accepted
disposition resolves the escalated record at seq E: select the **last
valid `architect` or `revise` plan-producing stage in R's own record
history at or before seq E**; that stage must carry **exactly one**
artifact digest, which binds both the approval row and the grant
evidence. A plan digest appearing only after seq E, or only in a record
belonging to a different request, never satisfies approval. No qualifying
stage → fail closed. This is the plan's own converged definition
(plan rev4 lines 88/416-417/819); ratified unchanged — no new semantics
invented.

## E2-18 — 2-08 consumption narration: frozen vocabulary insufficient (AWAITING T3 RULING)

The SALSA-2-08 planning run (request `01a2056f-3468-74b1-bc87-cbf4f54410e0`,
evidence seq 45, converged after one revise iteration) escalated rather
than plan around a contract gap, exactly as ticket N6 instructs.

**Finding.** Ticket N4 requires consumption narration "using existing
envelope vocabulary only." The only typed approval evidence structure is
`EvidenceApprovalV1` (`gate`, `approver`, `approved_digest`,
`granted_at`). It has no `approval_id` or `consumer_key`, so a consumed
approval cannot be durably and unambiguously narrated: duplicate equal
`(gate, approver, digest)` approvals cannot be told apart, and
request-level `append_idempotent` cannot provide per-consumption-event
idempotency. Encoding the tuple into prose/defect strings would be an
undocumented pseudo-contract — rejected.

**Options presented by the plan:**
(a) T3-authorize a versioned frozen-contract extension carrying
    `(approval_id, gate, approved_digest, consumer_key)` with
    per-`approval_id` idempotent narration semantics. Note: collides in
    time with the in-flight 2-14 build, whose E2-16 authorization scopes
    evidence-envelope.v2 to the disposition-resolution object ONLY; this
    would need a second authorization (v2 amendment post-merge, or v3).
(b) Amend SALSA-2-08: the durable consumption record is NOT envelope
    evidence but a dedicated `approval_consumptions` table (PK
    `approval_id`; columns gate, approved_digest, consumer_key,
    narrated_at) under ADR-0009 migration governance. The DB uniqueness
    constraint supplies exactly the event-scoped serialization and
    idempotency the plan demands; `salsa check consistency` reads the
    table for the consumption leg. Zero locked-path changes.

**Architect-delegate recommendation: (b).** Approval lifecycle state
(reserved → consumed) already lives in DB rows, not the envelope; the
grant is evidence, the consumption is state. A unique-keyed table is the
boring, reliable mechanism; it avoids churning the frozen contract twice
in one sprint and leaves the envelope as a record of stage execution.
When the execution workflow (2-11) later consumes approvals, its own
envelope already narrates the run that did the consuming.

**RESOLVED — Mario ruled Option (a), 2026-11-22: extend the frozen
evidence contract.** Architect-delegate pins the exact scope (precedent:
E2-16):

**Vehicle: additive amendment to `evidence-envelope.v2`** (not a v3).
v2 is being introduced this same sprint by SALSA-2-14, has no external
consumers, and an additive optional structure keeps every existing v2
record valid.

Locked-path authorization covers precisely:
- `contracts/schemas/evidence-envelope.v2.schema.json` — add an
  **optional** top-level `consumptions` array (sibling of `approvals`),
  each entry exactly:
  `{approval_id (uuid), gate, approved_digest (sha256 ref),
  consumer_key, consumed_at (RFC3339)}`
- `contracts/tests/` — v2 consumption conformance additions

No other locked file. v0/v1 semantics untouched; v2 records without
`consumptions` remain valid.

**Binding semantics (ratified from the plan's own Phase-0 requirements —
no new invention):**
1. `approval_id` is the immutable consumption-event identity.
2. Exactly one semantic narration exists per consumed `approval_id`.
3. Append-or-return: no record → append; matching record → return the
   existing record; a record with the same `approval_id` but differing
   gate, digest, or consumer key → integrity failure, fail closed.
4. Persistence must provide event-scoped serialization or a durable
   uniqueness mechanism keyed by `approval_id`;
   `EvidenceStore::append_idempotent` must not be reused for this.

**Sequencing:** the 2-08 build dispatches only after SALSA-2-14 merges
(the v2 schema file must exist first; the builds also overlap in
`crates/approvals` and `crates/salsa-cli`).

## E2-19 — Frozen chat wire profile is unservable by the pinned agent runtime (RULED)

**Date:** 2026-11-25 · **Source:** SALSA-2-15 exit dogfood, first live
execution dispatch (request `01a21328-dccd-7243-a920-0beae23b793e`,
evidence seq 66, escalated at gate `code`).

**Defect.** The execution facade's frozen wire profile
(`codex-rust-v0.171.0-chat-sse-v1`, SALSA-2-10) speaks the OpenAI
chat-completions SSE protocol, and `wire_api = "chat"` is what the stage
adapter configures the agent with. The sandbox image's pinned agent
runtime (Codex CLI rust-v0.171.0, ADR-0003 / SALSA-2-09) **hard-rejects
`wire_api = "chat"` at config load** — upstream removed chat-completions
support in openai/codex#10157 (2026-02-03); only `"responses"` is
accepted. The profile was authored against 0.171.0 but never validated
against the live binary (SALSA-2-11's live leg was deferred to this
dogfood). Reproduced byte-exact against the pinned image digest
`sha256:268b1094…`: config load fails before any model call.

**Consequence.** No probabilistic execution stage (code/review/fix) can
run. Admission, blessed consumption, and fail-closed escalation all
worked as designed (seq 66 records the defect on-chain). A first argv
defect found by the same dispatch (skill frontmatter parsed as flags)
was fixed as recorded glue (`--` end-of-options separator, commit
pending in the exit report); this second defect is **not glue** — it
requires either re-pinning the agent runtime or implementing a new wire
profile.

**Options for ruling:**

- **(a) Re-pin the agent runtime backward.** Pin the last
  chat-supporting Codex release (pre-2026-02-03, ≈ nine months old) in
  `infra/plane-a/Dockerfile.sandbox`, rebuild the sandbox image, update
  the digest in `config/plane-a.toml`, and version-bump the profile id
  (its name embeds v0.171.0). Small change set; keeps the frozen
  chat facade untouched. Cost: the factory's agent runtime is frozen on
  an EOL protocol the ecosystem has removed; capability gap vs. current
  agent releases; the debt deepens permanently.

- **(b) New frozen wire profile speaking the responses API.** Implement
  responses-API request parsing + SSE event emission in the facade
  (`crates/model-gateway`: facade.rs 481 lines, wire_profile.rs 322
  lines today; estimated +400–600 lines + tests), as a new profile id,
  keeping the upstream Azure translation unchanged. Keeps the pinned
  modern runtime and ecosystem alignment. Cost: its own ticket (not
  glue), delays the dogfood until built and merged.

**Recommendation:** (b). The chat protocol is dead upstream; (a) buys
one dogfood at the price of freezing the factory on a removed protocol.
The dogfood's purpose is to surface exactly this class of defect.

**Ruling (operator, 2026-11-25):** **(b)** — implement a responses-API
wire profile in the facade, scoped as an **emergent Phase-2 ticket**
(SALSA-2-20). The agent runtime pin is unchanged; the SALSA-2-15 dogfood
resumes after SALSA-2-20 merges.

**Post-ruling findings (operator probes, 2026-11-25, recorded for the
remediation ticket):**

1. **The defect is deeper than the protocol name.** The frozen chat
   profile rejects *all tool declarations* (`tools` must be absent or
   an empty array) and its upstream path is text-only end to end. A
   headless agent acts by having the model emit structured tool calls;
   a facade that strips tool declarations can never drive one. Even on
   a chat-speaking runtime the profile could not have served the code
   stage. SALSA-2-20 is therefore scoped as a *functional
   agent-serving* profile, not a re-framing of the same text-only
   semantics.
2. **Wire shape captured live.** The pinned runtime
   (image `sha256:268b1094…`) POSTs `{base_url}/responses` with
   `Accept: text/event-stream` and a body whose top-level keys are
   exactly `model, stream, input, tool_choice, parallel_tool_calls,
   reasoning, store, include, prompt_cache_key, text, client_metadata`;
   tool declarations ride *inside* `input` as an `additional_tools`
   item. Full fixture retained for the build.
3. **Pass-through upstream is proven feasible.** The upstream
   provider's native `/v1/responses` endpoint accepted the captured
   request byte-identical (model swapped to the routed model) and
   returned HTTP 200 with the full responses-API SSE sequence
   (`response.created` → `response.output_item.added` →
   `response.output_text.delta` → … → `response.completed` with usage).
   A validating, budgeting pass-through facade is therefore the
   feasibility-proven design baseline for SALSA-2-20.

## E2-20 — Model-gateway facade is unreachable from the Plane-A sandbox (RULED)

The resumed SALSA-2-15 dogfood execution run (request
`01a21357-5d30-74b9-b8b5-a029b563d5cf`, evidence seq 69) escalated at the
code stage: the agent exited 143 after repeated `ERROR: Reconnecting...
waiting for network`. The agent never reached the model gateway. With the
SALSA-2-20 responses facade merged, the wire protocol is no longer the
blocker — the network path itself has never been implemented.

**Finding (two coupled gaps, verified live):**

1. **The facade lease advertises its bind address, not a
   sandbox-visible one.** `FacadeRegistration.base_url` is
   `http://{local_addr}/v1`, where `local_addr` is the host loopback
   bind (the facade refuses non-loopback binds by design). The stage
   runner passes this URL verbatim into the agent's provider config.
   Inside the stage container — which sits on an isolated internal
   Docker network — `127.0.0.1:<port>` is the container's own loopback:
   connection refused, verified by probe from inside the live sandbox.
2. **The egress policy denies the facade's port.** ADR-0005's port
   matrix specifies that plane-A stage containers reach the model
   gateway *via the egress proxy* (network layer: proxy allowlist), and
   `config/plane-a.toml` already allowlists `host.docker.internal` for
   the code/review/fix stages for exactly this purpose. But the
   rendered squid policy hardcodes `salsa_safe_ports` = {80, 443} and
   denies everything else, while the facade binds an *ephemeral* host
   port. Even with the correct hostname, the proxy would deny the
   request (`http_access deny !salsa_safe_ports` fires before the
   destination allow).

Neither prior validation exercised this path: the SALSA-2-20 live
conformance probe ran the pinned runtime on the default bridge network
with `--add-host host.docker.internal:host-gateway` and no proxy (it
validated the wire protocol, not Plane-A topology); the Plane-A live
tests validate egress denial and allowlisted domains on ports 80/443,
not the gateway leg.

**Why this is not §7 glue.** The remediation spans the squid policy
template (`infra/plane-a/squid-policy.conf.tmpl`, the SALSA-2-09
security artifact), the sandbox crate's render/verify/launch chain, and
the stage-runner's lease plumbing — a deliberate change to the rendered
egress security policy, not a defect-local patch.

**Proposed remediation (emergent ticket, zero new dependencies):**

(a) **Gateway leg rendered per stage, tightest-scope allow.** Extend the
    policy template with `{{gateway_host}}`/`{{gateway_port}}` tokens
    and a single rule allowing plain-HTTP to exactly that
    host:port pair, placed before the safe-ports deny; render it only
    for stages that hold a facade lease (deterministic stages keep the
    current policy byte-for-byte). The sandbox launch API carries an
    optional gateway endpoint; the stage runner, which binds the facade
    before sandbox launch, passes the facade port and rewrites the
    lease's agent-facing base_url host to the sandbox-visible gateway
    host (`host.docker.internal` on the current Docker Desktop
    topology, carried in config — never hardcoded in the template).
    This implements ADR-0005's existing port-matrix row; it does not
    widen it: the added allow is one host, one port, one stage
    lifetime.

(b) Alternative: bind the facade to a fixed configured port and
    allowlist it statically in the template. Simpler plumbing, but the
    port is then open for every stage (including deterministic stages
    with no lease) and collides with parallel stage facades later.

Recommendation: (a). Awaiting T3 ruling to author the emergent ticket.

**Ruling (operator, T3, 2026-11-25): option (a)**, with one addition —
proper tracing/observability must be built in so the entire agent
lifecycle can be tracked. The operator probe of the failed run surfaced
that the execution path currently emits no telemetry at all: the
production wiring discards runner lifecycle events (`DiscardEvents`),
drops gateway invocation spans (`NoopSpanSink`), never initializes the
OTLP exporter the planning path already uses, and leaves facade events
undrained in memory. Remediation is the emergent ticket **SALSA-2-21**
(gateway reachability per option (a) + execution-path observability).

## E2-21 — Probabilistic-stage skills are interactive IDE personas; code stage completes without committing (RULED)

**Found:** 2026-11-25, SALSA-2-15 exit dogfood, first execution runs after
SALSA-2-21 merged (requests `01a213b0-cd88…`, `01a213b3-dc44…`, evidence
seq 72 and 75). **The E2-20 remediation works:** the agent reached the
facade through the Plane-A proxy on the isolated network — real model
calls, live token attribution, and the full agent lifecycle visible as
spans in the collector (workflow → stage → lifecycle events → facade
events → per-call GenAI spans). The new observability is what made this
defect diagnosable in minutes.

**Defect.** Both runs escalate at the code gate with
`stage-failure (Substantive): workload produced no commit beyond the
pinned base`. The trace shows the agent completing "successfully" in
~9.5 s after exactly 3 model calls with tiny outputs (~213/97/89 tokens)
and no workspace mutation. Root cause: the stage skill pinned by
`contracts/stages/code.v0.json` (`.agent/workflows/code.md`) is an
*interactive IDE persona* from the solo protocol, and it directly
contradicts the stage's headless output protocol:

- the skill commands **"No Direct Commits: All changes MUST be
  reviewed. Use the `@review-code` command after completion."** — the
  appended stage protocol says the opposite ("Commit your changes in
  the workspace; completed commits beyond the pinned base are the stage
  output"); the agent obeys the skill, briefly analyzes, and exits;
- it prescribes npm/pytest validation (a Rust workspace), `@command`
  operational interfaces, and a conversational output format
  ("Open Questions: numbered list…") that has no meaning under
  headless `codex exec`.

`review.md` and `fix.md` are the same class: `@review-code`/
`@apply-remediation` command menus, conversational closers ("Would you
like me to demonstrate…"), IDE-tool assumptions. The review stage's
two-file output protocol may mask it; the fix stage would hit the same
wall as code.

**Why this is not §7 glue.** The skills live under `.agent/workflows/*`
(locked, T3) and are pinned by content hash in
`contracts/stages/{code,review,fix}.v0.json`; any remediation edits a
locked path and re-pins contract hashes. Precedent: E2-04
(operator-approved T3 skill edit + re-pin, commit `9ab9b2c`).

**Options.**

- **(a) Author purpose-built headless stage skills** —
  `.agent/workflows/stage-code.md`, `stage-review.md`, `stage-fix.md`
  — written for unattended `codex exec` in the stage sandbox
  (workspace-checkout semantics, commit-as-output protocol, cargo-based
  validation, no interactive commands, no questions-to-nobody), and
  re-pin the three contracts' `skill_ref`s to them. Leaves the solo-
  protocol IDE workflows untouched for their original purpose.
- **(b) Amend the three existing skills in place** to be
  dual-use (strip interactive-only directives, add headless stage
  semantics), re-pin hashes. Precedent E2-04, but it mutates personal
  IDE workflows that work well interactively.
- **(c) Prompt-override glue:** strengthen `build_instructions` to
  explicitly supersede conflicting skill directives. No locked-file
  edit, but it institutionalizes prompt-fighting between a pinned skill
  and its stage protocol and leaves the contradiction in the contract.
  Not recommended.

**Recommendation:** (a). The dogfood's purpose is to surface exactly
this: stage skills are factory components with different requirements
from interactive workflows, and the contract layer already treats them
as pinned, versioned inputs.

Three approvals burned by this defect class so far (seq 64 pre-E2-20,
67 by E2-20, 70 and 73 by E2-21); each re-approval is a one-line CLI
call after the `801d99d` glue fix.

**Ruling (operator, 2026-11-25):** option (a) — the interactive IDE
workflow skills do not map cleanly to the agentic platform; author
purpose-built headless stage skills and re-pin the three contracts.
T3 approval covers creating `.agent/workflows/stage-{code,review,fix}.md`
and the `skill_ref` re-pins in `contracts/stages/{code,review,fix}.v0.json`.
The original solo-protocol workflows remain untouched.

---

## 2026-11-27 — SALSA-2-15 exit dogfood: closure note

The exit dogfood converged and published. Every escalation raised by the
dogfood execution attempts (interactive-skill hang, codex
self-sandboxing, missing tool-host binary, turn caps / missing DoD
toolchain / upstream 429s, Restate abort timeout, rustup offline channel
resolution, linker OOM, grandchild pipe block, tar.umask archive modes)
was dispositioned by a DoD-green glue fix and a successful re-run;
the full defect chain and fix commits are recorded in
`docs/reports/phase-2/SALSA-2-15-exit-report.md` §4–5. Accepted run:
request `01a21e49-819c-7b26-baaa-d6a2cadb9a1a`, evidence seq 115,
draft PR #1. No open escalations remain from the dogfood itself;
pre-SALSA-2-14 historical pending escalations still await operator bulk
disposition.

---

## E2-22 — Publication silently deleted a tracked-but-ignored file (2026-11-29, CLOSED)

Merging dogfood draft PR #1 (`beefaf1`) deleted
`infra/compose/.env.example` from main. The file existed at the pinned
base `6079ff1` (force-added past `.gitignore` rule `.env.*`), but the
published result tree `e3b0192` did not contain it, so the PR diff
carried the deletion. Review GO and tests PASS could not catch it, and
publish admission has no unexplained-deletion check.

**Root-cause hypothesis:** somewhere between sandbox seeding and
result-tree construction the tree is rebuilt via a `.gitignore`-respecting
path (e.g. `git add -A` over an archive-seeded worktree with no inherited
index), so tracked-but-ignored files silently fall out of the tree.

**Immediate remediation:** `infra/compose/.env.example` restored on main
from `6079ff1` (this commit). `git ls-files -ci --exclude-standard`
confirms it is the only tracked-but-ignored file in the repository, so
the blast radius was one placeholder file with no secrets.

**Required fix (Phase 3 ticket candidate):** (a) make result-tree
construction fidelity-preserving for tracked-but-ignored files, and
(b) add a publish-admission invariant: any file deleted relative to the
pinned base must be attributable to the agent's declared change set,
else refuse. Fail-closed, same posture as the mode and budget checks.

**Closure (SALSA-3-05):** Closed by this commit. The repair traced the
first reproducible loss boundary to the publication worktree index:
`git add -A` in `commit_worktree` ignored an archive-materialized tracked
`.env.*` path because the throwaway repository had no inherited index. The
fix force-stages only validated result-tree paths, preserving tracked ignored
bytes without admitting ignored untracked files. Deterministic base/result
tree admission guards now require exact reviewed declarations for deletions
and guarded test changes. Regression coverage includes the E2-22 shape; the
historical bad result-tree commit is `e3b0192`.

---

## 2026-11-29 — Bulk disposition executed (operator ruling)

Operator approved the bulk disposition of all 41 historical unresolved
escalations (25 critique, 10 code, 4 test, 1 review, 1 admission).
Executed via `salsa escalation resolve --decision reject
--approver operator/mario-guerra --disposition-file
docs/reports/phase-2/bulk-disposition-2026-11-29.md` — 41/41 succeeded,
0 failures. Chain grew seq 115 → 156 and verifies clean (head hash
`4e805654d004270b2017d2f4aea08ce5f2fb1cb636de7f18f4ad5938dc45798f`).
`salsa escalation list` is now empty. E2-22 was excluded and remains
OPEN pending its Phase 3 fix ticket.
