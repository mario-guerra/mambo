# MAMBO-3-46 — Program layer: Gate D machine half — independent DAG re-validation

**Sprint:** 3 (launch-blocking) · **Priority:** P0 · **Effort:** S ·
**Status:** PROPOSED — first of the Gate D split (parent SALSA-3-36 was
CUT after the code-stage builder escalated it Substantive as an XL
single-commit member, evidence seq 445; the split follows the
builder's own seam analysis).

**Depends on:** SALSA-3-35 (decomposition artifact + DAG manifest —
this gate's input).

**Spec basis:** ADR-0012 §Decision item 5 (machine half only); gap
ledger row #53; SALSA-3-36 §0 intake clarifications (operator/
mario-guerra, 2026-12-08), which carry over verbatim; the existing
happy-gate machinery.

## 0. Intake clarifications (operator/mario-guerra, 2026-12-07; gate product-clarification, evidence seq 447)

1. **Durable state owner and transitions.** The evidence chain is the
   only durable state owner; queue state is derived from it, never
   stored (`crates/runs` queue-derivation rules). The
   `ProgramDecompositionWorkflow` appends every record; this ticket
   adds no new state store and no new transition record.
   - *Pass:* the machine half runs inside decomposition completion,
     before the terminal envelope is appended. The terminal envelope
     carries outcome `Pending` and pins the validated
     decomposition-tree.v1 index digest in the terminal tickets-stage
     record's `artifacts` digest list (see item 4). Under the
     derived-queue rules, a program run whose latest envelope is
     `Pending` with no consumptions sits at `awaiting-ratification`
     (sub-status converged) — the parked state Gate D's human half
     (MAMBO-3-47) later consumes.
   - *First machine-half failure:* re-enter the tickets stage exactly
     once with the violation set as revise context; the rerun's
     attempts and defects are evidence-recorded in that stage record
     (mirrors Gate P's bounded-rework convention, SALSA-3-36 §0.4).
   - *Second machine-half failure:* terminal envelope with an
     `Escalated` outcome naming the gate (`gate-d-machine`) and the
     violation set as defects; derived queue = escalated, human
     disposition required.
2. **Canonical digest.** Gate D binds the **decomposition-tree.v1
   index digest** — the CAS ref of the `DecompositionTreeIndex`
   (schema version plus a path→CAS-ref map covering every emitted
   file, including `program-dag.json`). The stage produces it, stores
   it in CAS, and records it in the tickets stage record's
   `artifacts` digest list of the terminal envelope; readers obtain
   it from that envelope (item 4 fixes the exact recording
   mechanics). Binding the index transitively pins the
   `program-dag.json` manifest (reachable only through an index
   entry), so the tamper check is two-level: member bytes re-hashed
   against their index refs, and the index digest checked against
   the envelope-recorded digest. Binding the bare manifest digest
   alone would leave ticket members unpinned and is explicitly not
   the design.
3. **Acceptance authority.** The factory's own pipeline is the
   acceptance authority for this ticket: the standard T2 gates
   (human plan approval by a principal with `approve` in
   `config/identity.v1.toml`, then code/review/fix/test) plus the
   green DoD and the workflow tests in §3. No additional named
   operator must separately accept the machine-half behavior or the
   `awaiting-ratification` parked state — that state is already live
   factory behavior (program MAMBO-E-01) and is validated here by
   workflow tests. Per-run human acceptance of a parked DAG tree is
   deliberately NOT this ticket: that is Gate D's human half,
   `mambo approve dag` (MAMBO-3-47), exercised by an authorized
   operator per the identity model carried over from SALSA-3-36 §0.1.
4. **Envelope recording mechanics (clarification round 4, Q1).** The
   frozen `EvidenceEnvelope` contract is NOT modified — no terminal
   artifact map is added. Where this ticket says "artifact map" it
   refers to the decomposition workflow's internal
   `BTreeMap<String, ArtifactRef>` keyed `decomposition-tree.v1`
   (`crates/orchestration/src/decomposition.rs`, the stage result's
   `artifacts`), which is workflow plumbing, not envelope schema.
   Acceptance means: the decomposition-tree.v1 index digest is
   present in the terminal **tickets-stage record's `artifacts`
   digest list** (the stage already records the tree ref first in
   its recorded artifacts). Gate D binds by digest equality against
   that list — the same scan-the-stage-artifact-lists convention
   execution admission already uses for `decomposition_digest`
   (`crates/orchestration/src/execution/admission.rs`). Any change
   to the evidence-envelope schema is explicitly NOT authorized.
5. **Durable violation-set handoff on first failure (clarification
   round 4, Q2).** The handoff uses existing persisted mechanisms
   plus one new logical artifact key — no new state store:
   - The machine-half validator is deterministic over the pinned
     artifact tree. On first failure its violation set is serialized
     to CAS via the existing `ArtifactStore` under the new logical
     key `gate-d-violations.v1` (a JSON array of violation strings),
     and that artifact ref is recorded in the failed attempt's stage
     record artifacts.
   - The one permitted re-entry of the production
     `execute_tickets_stage` path receives the violation set through
     the stage's EXISTING `violations_context` parameter (the same
     channel the stage self-lint loop already uses), resolved from
     that CAS artifact. No new field is added to the decomposition
     request or stage request.
   - Recovery: the `ProgramDecompositionWorkflow` is a durable
     (journaled) workflow, so the sequence validate → persist
     violations → re-enter is exactly-once under replay. A resume
     between validation failure and re-entry replays the journal:
     the CAS put is idempotent (content-addressed), and the
     deterministic validator re-derives the identical violation set,
     so the run can neither double re-enter nor lose the violations.

6. **Single-commit delivery discipline across fix loops (binding,
   learned from review of execution 777866f7, findings
   sha256:937d48bd… and sha256:9e67d3ab…).** The repository invariant
   requires exactly ONE builder commit containing the implementation,
   tests, and report. Fix-stage iterations MUST NOT append commits:
   - Every fix loop amends the single builder commit in place
     (`git commit --amend`) — never `git commit` a new one. Before
     handing back to review, the builder verifies
     `git rev-list --count <pinned-base>..HEAD` prints exactly `1`.
   - The candidate branch must contain only the builder's own commit
     from the pinned base; no unrelated commits may enter the range.
   - The verified-facts report's diff section MUST name the pinned
     base commit as the comparison base and list exactly the paths in
     `git diff --name-only <pinned-base>..HEAD` — no more, no fewer.
   - The candidate touches only paths required by this ticket; files
     outside the orchestration/contracts/runs crates and the report
     path (e.g. `products/`) must not appear in the diff.

---

## 1. Why — the gate's machine half must be independent of the stage

The decomposition stage self-lints its own output; trusting that
self-report would make the stage its own evaluator. Gate D's machine
half re-validates the converged artifact tree independently, so the
human who later ratifies (MAMBO-3-47) reviews work a second
implementation has already proven structurally sound. This ticket
builds ONLY the machine half; ratification, authority, and
publication are MAMBO-3-47 and MAMBO-3-48.

## 2. Required change

1. **Independent re-validation.** On decomposition completion the
   program workflow re-validates the artifact tree independently of
   the stage's self-lint (defense in depth, evaluator independence):
   every ticket through the real linter
   (`contracts::ticket_lint`), plus DAG structural checks — acyclic,
   every edge resolves to a member, risk tiers within the policy
   vocabulary, budget allocations sum within the program envelope,
   every P0 PRD requirement covered by at least one ticket.
2. **Fail-closed rework.** Any machine-half failure fails closed back
   to the decomposition stage with the violation set as revise
   context, exactly once; a second machine-half failure escalates
   (mirrors Gate P's bounded-rework convention per SALSA-3-36 §0.4).
3. **Terminal parked state.** A tree that passes the machine half
   leaves the program parked at `awaiting-ratification` (the state
   the live MAMBO-E-01 program already demonstrates), recording the
   validated decomposition-tree.v1 index digest the human half will
   bind to (§0.2).
4. **Tamper evidence.** The machine half operates on the pinned
   artifact tree by digest; any post-stage mutation of a member is a
   digest mismatch and refuses fail-closed.

## 3. Acceptance criteria

1. [ ] The SALSA-3-35 decomposition fixture corpus passes the machine
   half and parks at `awaiting-ratification` with the validated
   decomposition-tree.v1 index digest recorded (workflow test).
2. [ ] The machine half refuses a tampered artifact tree (one ticket
   mutated post-stage) — digest mismatch, fail closed (test).
3. [ ] The checks catch each fixture class: lint-violating ticket,
   cyclic DAG, dangling edge, over-envelope allocation, uncovered P0
   (table-driven tests, independent of the 3-35 stage self-lint
   implementation).
4. [ ] First machine-half failure re-enters decomposition exactly once
   with the violation set as revise context; a second failure
   escalates (workflow test).
5. [ ] DoD: `cargo fmt --check`, `cargo clippy --workspace
   --all-targets -- -D warnings`, `cargo test --workspace` green from
   `crates/`.
6. [ ] Test-liveness requirements (binding, learned from review of the
   prior execution 51d5a3b6, findings sha256:4a746459… and
   sha256:02176f0c…):
   - Every test this ticket requires runs under a plain
     `cargo test --workspace` from `crates/` — none may be marked
     `#[ignore]` or gated behind feature flags, external services, or
     environment variables absent from the repository test
     environment.
   - The validator and workflow cases exercise the persisted
     `ArtifactStore` and the production `execute_tickets_stage` path
     (not reimplementations or stubs of either).
   - The passing index-binding case feeds the Gate-D-produced terminal
     envelope through the established queue derivation
     (`crates/runs`) and asserts the run derives
     `awaiting-ratification` — in the same test, not only via the
     pre-existing classifier fixture.
7. [ ] Single-commit delivery (binding, §0.6): the final candidate is
   exactly one commit from the pinned base
   (`git rev-list --count <pinned-base>..HEAD` = 1), its diff touches
   only ticket-scoped paths, and the verified-facts report names the
   pinned base and the exact delivered path list.

## 4. Out of scope

- `mambo approve dag`, `mambo program show`, the program-authority
  record (MAMBO-3-47).
- Ticket publication (MAMBO-3-48).
- Dispatch of ratified tickets (SALSA-3-37); rollup (SALSA-3-38).

## 5. Permitted new dependencies

None. Linter, evidence, and digest machinery all exist.
