# MAMBO Execution v2 — Coherent Feature Sessions under the Governance Shell

**Status:** Rev 6, draft for re-critique (Rev 1: HOLD, 17 defects;
Rev 2: HOLD, 5 + 5; Rev 3: HOLD, 4 + 5; Rev 4: HOLD, 3 + 3; Rev 5:
HOLD, 1 defect + 3 advisories — a one-fix HOLD with GO conditioned on
this revision, all addressed here; see
`execution-v2-coherent-sessions-critique.md`; Appendix A maps every
finding of all rounds to its disposition) ·
**Date:** 2026-12-15 ·
**Owner:** Mario Guerra (operator) ·
**Derived from:** `docs/reports/post-mortem-2026-12-15.md` ·
**Amends:** ADR-0012 (program layer — feature tickets replace sub-ticket
decomposition as the dispatch unit), ADR-0013 (verification profiles — referenced as
the sole source of `dod` clauses, not amended in substance) ·
**Keeps:** ADR-0011 **unamended** (no merge predicate is added, deleted,
or redefined, and the evaluator gates are retained unchanged — §5.4;
Rev 4's header proposed an "additive predicate" no section of the body
specifies, a leftover from a draft in which the §5.3 verify receipt was
a predicate before it became a `bar-met` conjunct, and the operator must
not be asked to authorize an engine change that has no specification),
ADR-0002, ADR-0005, ADR-0006, ADR-0014, the evidence-envelope
schemas **as frozen** (§9 shows v2 fits the existing stage vocabulary and
open measure strings; no `contracts/schemas/*` or `contracts/tests/*` edit
is required for v2.0), and the budget-envelope governance primitives.

**Locked-surface impact (explicit, per `.lockedfiles`):** exactly one
locked path is touched by adopting this plan: a new
`docs/architecture/adr/ADR-0015-execution-v2.md` recording the decision,
which requires a one-line operator T3 authorization in its header (ADR-0013
precedent). v2.0 requires **no** edits to `contracts/schemas/*`,
`contracts/tests/*`, `docs/policies/*`, or
`docs/architecture/reference-architecture.md`. Config files
(`config/merge-bars.v1.toml`, `config/harness.v1.toml`, planner prompt
contracts) are not locked. If any later v2 ticket discovers a locked edit
this section does not name, that ticket escalates before work starts.

---

## 1. Problem statement

Two production program runs produced a measured verdict. Figures are from
`evidence_records` and are reproducible by SQL; each row names its basis.

- 67 takes dispatched → 7 `merge.event=performed` records (~10%
  conversion). *(whole-chain measure count)*
- Final program: 15 takes → 5 accepted (33%); $232.78 spent against a
  $150 ratified envelope for roughly one third of the product.
  *(program ledger; post-mortem §1)*
- ~23 h of the final program's 30.9 h wall clock was dead air — parks and
  holds waiting on a human. Builds ran 1.5–2.5 h. *(post-mortem §1,
  inter-record gap analysis)*
- 7 of 8 review escalations were `review-hold-exhaustion`. *(era
  escalation records; post-mortem §2)*
- 10 of 19 merge verdicts ended `hold-for-human`; 16 of 19 merge-verdict
  records carry `merge.reason=merge.tier-raised:T0->T2` *(whole-chain
  count of `merge.decision` and `merge.reason` measures — note this
  corrects Rev 1, which cited 16/19 without a basis)*.

The post-mortem reduces these to six fundamental failure modes:

| ID | Failure mode | Primary evidence |
|---|---|---|
| F1 | Decomposition destroys integration context: no take owns the seams | gap #98, gap #111, `production-reconciliation-unwired` (seq 816) |
| F2 | Cross-context fix loops do not converge | gaps #102, #104; 7/8 review-hold-exhaustions |
| F3 | Every control loop terminates in a human; parks are the default | gaps #105, #109, #113; 15 dispatch parks |
| F4 | A gate that fires on ~100% of honest traffic is a latency tax, not a control | gap #106 (and its 2026-12-14 interim fix: `path-agreement` already removed from the T2 cell — Rev 1 wrongly treated it as still firing) |
| F5 | Spec-freeze converts ambiguity into stop-the-line events | gap #99; 4 product-clarification parks |
| F6 | Gates measure process compliance, not product function | gaps #97, #98 |

v2 changes the **unit of work** and the **gate contracts**. It does not
change the governance shell: hash-chained evidence, sandboxed execution,
budget envelopes, the merge evaluator's four autonomy gates (including the
n=1 honesty bound, which v2 explicitly retains — §5.4), and operator
authority at irreversible boundaries.

## 2. Design principles

Each principle traces to a failure mode; reject any v2 mechanism that
cannot cite one.

- **P1 (← F1):** Every seam has exactly one session accountable for
  proving it works end to end. Within a feature, seams live inside the
  one session that builds it; across split features, the seam's contract
  is ratified and a designated integration session owns proving it (§3 —
  this is the honest form of Rev 1's "never between sessions," which its
  own splitting rule contradicted).
- **P2 (← F2):** Whoever built the code fixes the code. Defect reports
  return to the originating session's context (§8 defines, measures, and
  gates what "context" means mechanically — it is not assumed).
- **P3 (← F6, F2):** Acceptance derives from executing a ratified
  contract — the evidence bar — not from discretion. Where discretion
  cannot be eliminated (probe fidelity, §4), it is narrowed to one named
  act, performed by a gate that already has white-box duty, and recorded.
- **P4 (← F4):** Exactly one arbiter of product acceptance (the QA
  verdict). Other gates are bounded-blocking or advisory. No *new* gate
  may be introduced that fires on ~100% of honest traffic.
- **P5 (← F3):** Autonomy is the engine default *within the existing
  governance gates*. Humans are consulted at: bar ratification,
  by-design merge sampling (the T2 `sampled` floor stays), budget-ceiling
  breach, spec amendment, and loop-bound exhaustion. Stall-shaped parks —
  the ones automated by hand in v1 (re-arm, merge-perform, pre-approved
  grants) — become engine behavior.
- **P6 (← F5):** Ambiguity is resolved without stopping the line wherever
  a bounded, recorded, operator-reviewable interpretation exists (§7).
  Product-semantic ambiguity — the class that actually parked v1 — is
  included, via the interpretation-at-merge lane, not excluded.

## 3. The unit of work: the feature session

A **feature session** replaces ADR-0012's sub-ticket take as the dispatch
unit.

- **Scope:** one ratified feature ticket — a user-meaningful,
  independently verifiable capability, *including its wiring into the
  product's entry points*. A program is typically 3–6 features.
- **Deliverable surface (normative):** the ticket ratifies the explicit
  path set the feature will create or modify. Breadth is bounded at
  ratification by a deterministic lint: no bare `**` or single-segment
  globs over source roots; every glob names at least a second-level
  directory; any path classifying T3 (per `docs/policies/risk-tiers.md`
  path rules) is refused unless the ticket itself is ratified T3. A
  surface failing the lint fails ratification — before any build spend.
- **Size rule (normative):** the ticket's bar must exercise the feature
  through the running product in a single cleanroom pass. Can't write
  such a bar → the ticket is a fragment or an epic; both are ratification
  failures.
- **Splitting rule:** a feature that exceeds one session splits by
  **ratified interface contract**. Decomposition emits, per ticket, the
  seams it *provides* and *consumes*; a deterministic check requires
  every consumed seam to be provided by a DAG ancestor; a
  `program amend-edge` operator verb records discovered edges without
  re-ratifying the program. (This adopts gap #111's recorded fix
  verbatim — Rev 1 omitted it.) The integration session is a first-class
  feature session whose ticket *is* the seam: its bar holds the
  end-to-end functional clauses spanning the split.
- **Session identity:** a durable `session_id`, a pinned base commit, a
  budget sub-envelope, and a continuity ledger (§8). All stages that
  modify code run under this identity.

## 4. The evidence bar

The bar makes "does this product meet the bar the operator set?"
mechanical — without pretending code that doesn't exist yet can be
scripted against in advance. Rev 1 froze executable scripts pre-build;
the critique correctly showed that rebuilds F5 (any honest implementation
divergence strands a ratified clause behind an operator amendment). Rev 2
splits every clause into a frozen **intent** and an in-session **probe**:

- **Intent** (ratified pre-build, digest-pinned, frozen): a
  behavior-level statement naming observable outcomes and the ticket's
  ratified interface surface — routes, commands, user flows the ticket
  itself declares. Example: *"a participant completing the capture flow
  sees the privacy disclosure before any media-permission prompt, and the
  session survives a page reload."* Intents are what the operator
  ratifies: a readable page of behavior, not selectors. Planner
  authorship is acceptable *here* precisely because a human reads and
  ratifies every sentence pre-build — unlike the v1 DAG edges nobody
  could check (#111). An intent that proves genuinely wrong
  (contradictory, impossible) is a spec amendment and parks — that case
  is rare and *should* stop the line.
- **Probe** (authored by the build session, shipped in the publication):
  the executable realization of one intent — the Playwright script, the
  invariant check, the artifact probe. Probes live in the publication
  tree, so they are versioned, diffed, and reviewed like all other code.
- **Fidelity check:** REVIEW (§5.2) — which already holds white-box duty
  and a pinned basis — verifies each probe faithfully tests its intent
  (no stubbed assertions, no narrowed scope). Probe infidelity is a
  blocking finding citing the intent ID. This is the single, named,
  recorded discretionary act in the acceptance path (P3); the design
  states it rather than hiding it.
- **Probe repair after review:** QA rounds may surface probe defects
  (wrong selector, race). The fix round may repair probes, but a probe
  amendment **re-opens a scoped fidelity re-check before the next QA
  round**: diff-sized, basis-pinned to the amended probe's intent,
  probe-fidelity findings only — not a second general review round. The
  re-check runs under the review harness key (fresh context, disjoint
  model set) against only the probe diff; if it is unavailable or
  refuses, the take drops to **mandatory** human merge review instead.
  **Failure path (the outcome the control exists to produce — Rev 3
  specified only the success and unavailability paths):** an infidelity
  finding **rejects the amendment** — the unfaithful probe text never
  executes in a QA verdict. The finding returns to the same fix round
  that authored the amendment, riding the QA→fix loop it originated in
  (it does not consume a QA round; QA has not run). A probe whose
  amendment fails the re-check **twice** is a bar defect escalated to
  the operator with both findings — at that point the intent is
  ambiguous or the builder is gaming, and both are operator calls.
  **Bound and machine home:** at most one re-check cycle per QA round
  (≤ 3 total); the re-check is its own machine phase under the review
  harness key, and its outcomes do **not** increment the review stage's
  hold counter (§5 state-machine delta; §7 states the total
  review-dispatch budget). **Stage record (the question Rev 4 left
  unanswered — round-4 critique E2):** the re-check records as a
  **`review` stage record** (Go = faithful, Hold = amendment rejected).
  `StageNameV1` is closed, so a new record name is a locked schema edit;
  and the tempting alternative — the non-stage channel verify uses — is
  wrong for an *agentic* act, because the envelope's identity and
  honesty rules (actor accountability, mandatory invocation recording)
  bind on **probabilistic stage records**: hiding a model dispatch in a
  check entry would exempt it from exactly the independence machinery
  §5.2's claims rest on. The record is discriminated from the blocking
  round by an envelope measure,
  `review.dispatch-class:attempt-<N>=probe-fidelity-recheck`, and
  **both counter implementations key on that discriminator**: the
  machine does not count its Hold in `review_holds`, and `resume.rs`'s
  reconstruction excludes discriminated attempts from both the hold
  count and the resumed fix's findings selection (§5 delta; without
  that exclusion a resumed take would re-arm `review-hold-exhaustion`
  and consume re-check findings as if they were the blocking round's).
  **Evidence home:** the re-check emits its
  findings as a CAS artifact and its verdict is recorded as
  `bar.probe-fidelity-recheck:<clause-id>=pass|fail,findings=<digest>`
  measures on the terminal envelope (`measures` is schema-open), listed
  on the merge verdict beside the amendment measures — merge sampling
  sees both the amendment and its independent re-check, by digest.
  Amendments themselves are recorded as
  `bar.probe-amended:<clause-id>` measures with diff digests and listed
  on the merge verdict. (Rev 2 let the party under test edit its own
  acceptance probes after the only independent check, with a 10%
  sampling floor as the sole backstop — the re-critique was right that
  this breaks "QA is the final arbiter." No probe executes in a QA
  verdict without an independent fidelity pass over its current text.)
- **Clause classes:** `dod` — **a digest reference to the repository's
  verification profile** (`config/verification-profiles.v1.toml`,
  ADR-0013). One source of truth; the bar never restates commands, and
  the clause *executes where it executes today*: in the deterministic
  `verify` stage (§5.0), not re-run by QA. `functional` — boot the
  cleanroom build, exercise a seam end to end. `invariant` — scripted
  check of a ratified cross-cutting invariant. `evidence` — required
  publication contents. **Clause implementation is class-dependent:**
  `functional` and `invariant` clauses are builder-authored probes
  (§4 above); `dod` and `evidence` clauses are **bar-runner-computed —
  never builder-authored, never amendable**. In particular the §3
  surface-containment check is computed by the bar runner directly from
  (publication, pinned base, ratified surface digest); the party whose
  path discipline is being measured writes no part of it. (Rev 2's text
  allowed the reading that surface containment was a builder probe —
  the re-critique was right that the one clause policing the builder
  cannot be authored by the builder.) Surface containment is a bar
  clause rather than a merge predicate so that violations surface at QA,
  where iteration is cheap — but its *computation* has engine
  provenance, same trust class as the tier-rank `path-agreement` it
  complements (§5.4).
- **Determinism duty:** every probe is deterministic or declares
  `retries: N` (N ≤ 2). Retry consumption is recorded per clause on the
  QA verdict; a clause that passes on retry is flagged `retried-pass` on
  the verdict (visible to merge sampling); a clause flagged in two
  consecutive QA rounds, or failing across its bound, is a **bar
  defect** routed to the operator as an amendment — never silently
  waived, never silently absorbed.

The Rev 1 "builder appends binding clauses" paragraph is deleted (it was
a no-op: appended-but-advisory). Builders strengthen tests by writing
more tests in the publication like any other code; promoting
builder-authored clauses into ratified bars is deferred to v2.1.

## 5. Pipeline: stages and gate contracts

v2 uses the **existing execution loop's five stages** — `code`,
`verify`, `review`, `fix`, `test`
(`crates/stage-runner/src/execution.rs` `ExecStage`; stage contracts in
`contracts/stages/*.v0.json`) — with changed stage *contracts* **and
changed stage *transitions***, not changed stage names or count. Rev 2
listed four and omitted `verify`; §5.0 now gives it its place. Nothing
in this section requires a **schema, stage-enum, or harness-loader**
change: the harness registry's existing `code`/`review`/`fix` keys
cover every agent-bearing stage, and `verify` and `test` remain
agentless and deterministic exactly as `config/harness.v1.toml`
documents. (Rev 3 said "no contracts-crate change" three sentences
before naming the conformance test that lives in the contracts crate;
the narrower claim here is the true one.) The *unlocked* stage-contract
files `contracts/stages/{review,fix,test}.v0.json` and their
conformance test `crates/contracts/tests/stage_contracts.rs` change
where this section changes a stage's inputs or bounds, and the
sequencing changes live in the state machine — both named in §11's
impact list, the latter spelled out below, because Rev 3's claim that
only contracts change was false and would have had a faithful ticket
cut discovering it at integration.

**The state-machine delta (the largest single code change in this
proposal — stated here because Rev 3 omitted it and the round-3
critique correctly read the machine).** The shipped sequencer
(`crates/orchestration/src/execution/machine.rs`) routes every fix
completion to `verify` unconditionally, every passing verify to
`review` unconditionally, and every failing test back to `fix`;
`review_holds` is a **cumulative** counter that is never reset and
terminates in `review-hold-exhaustion` at 3. Composed, that means: in
the engine as it stands, **every QA failure round buys a full review
round, and three holds anywhere in the take's life kill it** — which is
not an incidental detail but the mechanical engine of v1's dominant
death (7/8 terminal escalations were review-hold-exhaustion). v2's
headline structural change therefore does not fit the shipped
transitions, and requires:

- **Fix provenance preserved through fix completion.** Today the
  machine distinguishes what a fix answers only *before* the fix runs
  (`AwaitFindings` vs `AwaitVerifyFindings`) and discards that when the
  fix completes — every path converges on dispatch-verify-then-review.
  v2 carries the provenance through, because routing after the fix's
  re-verify depends on it.
- **Provenance-conditioned post-verify routing.** A clean verify after
  the initial build dispatches review, unchanged. After a
  review-findings fix: the verify-fix pass (§5.2). After a QA-findings
  fix: **QA directly** — fix → verify → test, never back through
  review. (Every fix still re-verifies first; `verify` remains the
  unconditional green-and-clean gate between every builder output and
  anything downstream, exactly as its MAMBO-3-49 comment states.)
- **Re-scoped counter semantics — in both implementations.**
  `review_holds` governs only the single blocking round; the
  probe-fidelity re-check (§4) is a distinct machine phase with its own
  bound (≤ 1 per QA round, two-strikes escalation) whose outcome does
  not increment `review_holds`. QA's round limit requires the one-line
  `max_loops: 2 → 3` edit in `contracts/stages/test.v0.json` —
  production reads that value into the machine's `LoopLimits`, so the
  contract edit *is* the limit change. **The counters live in two
  places** (round-4 critique E2): the machine's in-memory state *and*
  `crates/orchestration/src/execution/resume.rs`, which reconstructs
  them from envelope evidence on every resume ("exactly the counters
  the machine carried when it escalated"). Today that reconstruction
  counts `review_holds` as *every* Hold-verdict review record and hands
  the resumed fix the *highest-attempt* held review's findings — so a
  re-check recorded as a held review would re-arm
  `review-hold-exhaustion` and hijack the findings feed across a
  resume, under the plan's own **default** continuity class. Every
  counter-semantics change in the machine ticket therefore has a
  mandatory `resume.rs` counterpart, keyed on the same §4 discriminator
  measure, with machine/resume parity tests in the ticket's DoD.
- **Fix provenance survives a resume — recorded, not inferred.**
  `FixResumePriors` carries eight counters and no provenance field,
  because v1 never routed on it; v2 does. At every escalation or park
  the machine records `fix.provenance=review|verify|test` (plus the
  attempt it answers) as an envelope measure; resume reads it
  **fail-closed** — a v2 take whose terminal lacks the measure refuses
  to resume rather than guessing which findings the next fix answers.
  Pure function of chain bytes, same posture as the existing resume
  readers.
- **Scoped-re-review wiring stays with the review loop.** The shipped
  `prior-findings` + `fix-diff` review inputs (conformance-asserted)
  are consumed by the verify-fix pass; QA-loop fix rounds consume the
  transformed test report, as today. No shipped input is orphaned.

```mermaid
flowchart LR
    T[feature ticket +<br/>ratified bar intents] --> B
    subgraph S [feature session — one identity, continuity-gated]
        B[CODE<br/>build + author probes<br/>plane-A sandbox]
        FX[FIX<br/>same session context]
    end
    B --> V{VERIFY<br/>deterministic:<br/>dod clauses = profile,<br/>guards, mutants}
    V -- "fail (≤ 3 consecutive)" --> FX
    FX -- "every fix re-verifies" --> V
    V -- "clean · initial build" --> PUB[publication<br/>branch incl. probes]
    PUB --> R{REVIEW<br/>disjoint model set,<br/>fresh context, read-only}
    R -- "blocking findings,<br/>basis-cited (round 1 of 1)" --> FX
    V -- "clean · review-findings fix" --> VF{verify-fix pass<br/>closed finding set,<br/>no new blocking findings}
    R -- no blocking findings --> Q
    VF -- cited findings resolved --> Q{TEST / QA<br/>cleanroom sandbox,<br/>deterministic bar run}
    VF -- unresolved --> E[operator escalation<br/>with findings]
    Q -- "clause failures<br/>(round ≤ 3)" --> FX
    V -- "clean · QA-findings fix<br/>(never back through review)" --> Q
    Q -- bar met --> M[MERGE<br/>existing predicates +<br/>evaluator gates]
    Q -- rounds exhausted --> E
```

### 5.0 VERIFY — deterministic, contract unchanged, and in the inventory

`verify` keeps exactly its v1 contract (`kind: deterministic`, verdict
routing `hold → fix`, `max_loops: 3`); its *recording* gains one
additive field — the patch digest in the detail grammar, §5.3/§9 — so
"unchanged" is claimed for the contract only. It executes the repository's
verification profile — which **is** the bar's `dod` clause class (§4),
resolved by digest, run once here and not re-run by QA — plus the
inventory, guard, and mutation machinery ADR-0013 owns. All of that
machinery is **kept**; v2 neither retires nor amends ADR-0013's
mechanical core, which is what the header's "not amended in substance"
now demonstrably means. Verify's hold→fix loop is a third bounded loop
in the lifecycle and is budgeted as such in §7 and costed in §11.
QA (§5.3) runs the remaining clause classes (`functional`, `invariant`,
`evidence`) in the cleanroom; it does not duplicate verify's work — it
asserts verify's receipt (§5.3's conjunct) — and a publication only
reaches *anything downstream* (review, verify-fix pass, or QA) after a
clean verify.

Terminology note: the **verify-fix pass** named in §5.2 is review's
scoped re-examination of its own cited findings; it is unrelated to the
`verify` stage despite the shared word. The name is kept because the
critique rounds already use it.

### 5.1 CODE (inside the session)

Plane-A sandbox per ADR-0005. Inputs: the ticket, the bar intents, the
deliverable surface, provides/consumes seam declarations of DAG
ancestors, read access to the product tree at the pinned base. The
session builds the feature *wired* — the functional intents are
unpassable otherwise (F1's structural fix) — and authors one probe per
intent into the publication. Output: publication branch + a `code` stage
record, with base pin, touched-path summary, probe inventory, bar
self-run results, and the continuity-ledger digest recorded as
attempt-scoped **envelope measures**
(`code.base-pin:attempt-<N>=<digest>` and kin — stage records cannot
carry measures, §9; large values ride the CAS and the measure carries
the digest).

### 5.2 REVIEW — one bounded blocking round with a pinned basis

(Named honestly per the critique; Rev 1's "advisory-but-blocking-once"
is retired.)

Fresh context, model set disjoint from the code stage's — matching the
engine's actual `review-independent-of-code` computation (set
disjointness over recorded harness identity strings,
`crates/merge/src/record.rs`). "Model-family" registries are a v2.1
refinement; v2.0 claims only what the engine measures.

- **Input set (specified, per gap #110's second half):** the publication
  diff, the ticket + ratified bar intents, the deliverable surface, the
  scope/seam declarations of DAG-predecessor tickets whose deliverables
  the change consumes, and read-only product tree — **plus the three
  inputs the shipped review contract already carries and v2 retains**
  (Rev 3's list read as a replacement set and omitted them):
  `verify-report` (`verify-report.v1`, the passing report review's
  dispatch is conditioned on), and on the verify-fix pass
  `prior-findings` (`review-findings.v1`) + `fix-diff`
  (`patch-diff.v1`), which are the shipped implementation of this
  section's closed-finding-set re-pass and are asserted by name in the
  conformance test. Review runs read-only analysis; it never edits.
- **Pinned basis:** every blocking finding must carry a `basis_ref`
  citing a ratified intent, ticket requirement, frozen invariant, or
  probe-fidelity obligation (§4). Enforcement is **procedural in v2.0**:
  the review stage prompt contract requires it, and the verify-fix pass
  and merge sampling check it. Rev 1 claimed schema enforcement by a
  schema that does not exist; a `review-findings` artifact schema would
  land in locked `contracts/schemas/*` and is explicitly deferred to the
  ADR-0015 ratification decision (§12 Q2). A finding without a basis is
  recorded non-blocking and auto-proposed as a bar clause for the next
  ratification cycle.
- **One blocking round:** blocking findings return to the session's fix
  stage. The verify-fix pass re-examines **only the cited findings** —
  closed set, no new blocking findings. If the cited findings are
  resolved, review's stage outcome is `go` (so the existing
  `review-stage-go` merge predicate is meaningful and not 100%-firing);
  if unresolved, the take escalates to the operator with the findings —
  it does **not** proceed to QA on a spent clock. (Rev 1's
  "proceeds regardless" collided with the predicate; this resolves it.)
- **Why one round:** v1's divergence mechanism was a discretionary
  reviewer getting a fresh look each cycle (7/8 hold-exhaustions).
  Closure comes from QA's closed rubric, not review quiescence. Findings
  outside the bar that review *correctly* worries about become
  non-blocking ledger input — R1's iteration lane — not grounds for
  round 2. Tier-raised (T3) tickets may ratify a second blocking round
  *in advance*, never ad hoc.
- **Sandbox:** may mount the build sandbox's *image* read-only (same
  bits, no rebuild) but never shares the build conversation.

### 5.3 TEST / QA — cleanroom, deterministic verdict, final arbiter

- **Cleanroom:** fresh plane-A sandbox built only from publication +
  pinned base. Non-negotiable; this is where "works in the builder's
  sandbox" dies. Gap #112's read-only dependency cache bounds rebuild
  cost. The plane-A image for products requiring browser probes gains a
  pinned Playwright layer — a named provisioning work item in §11, with
  its cost counted, not an afterthought.
- **Verdict — the single definition of acceptance:** execute every
  ratified **QA-class** clause (`functional`, `invariant`, `evidence` —
  probes as shipped in the publication; `dod` executes in `verify`,
  §5.0, and QA asserts its *receipt* rather than re-running it).
  **`bar-met` ⇔ all QA-class clauses pass within declared retry bounds
  ∧ the publication under test carries a passing verify record over the
  same tree.** The second conjunct is computed mechanically by the bar
  runner: it reads the envelope's highest `verify:attempt:<N>`
  deterministic-check entry (must be a pass) and matches the **patch
  digest in its detail** against the publication digest under test.
  The round-4 critique proved that operand does not exist yet: the
  shipped detail grammar carries only the report digest, and
  `verify-report.v1`'s body carries no tree identity at all — while the
  *failure* path already threads the patch digest into its derived
  findings, proof the pass path's omission is an omission. v2 chooses
  the **real receipt** over the ordering assertion: the MAMBO-3-49
  detail grammar is extended additively to
  `verify-report.v1=<digest>,patch=<digest>` by the machine ticket
  (`machine.rs` builds that detail; `resume.rs`'s parser updates with
  it — both already in §11's impact list). Nothing locked moves:
  the check detail is a free string and `verify-report.v1` is an
  artifact name with no JSON Schema (§9). There is **no transition
  window**: the grammar rides the machine ticket, which is platform
  work landing before any v2 session dispatches, so *both* workloads —
  calibration and validation — score `bar-met` against the full digest
  receipt. (Rev 5 hedged "until the grammar lands, acceptable for
  calibration"; the round-5 critique noted that window is empty by the
  plan's own packaging and the hedge only made it ambiguous which
  `bar-met` the metrics inherit. Dropped.) Engine
  provenance, builder-untouchable. This definition is
  the one §6's arbiter row and the merge lane's `test-stage-pass`
  predicate inherit — verify's side-channel evidence (§9), which no
  merge predicate consumes, becomes merge-visible *through* the test
  record. (Rev 3 said "all clauses" here while §4 moved `dod` out of
  QA — two incompatible definitions of the word the whole merge lane
  rests on; the critique was right, and this is the honest formulation
  it proposed.) Per-clause results, retry consumption, and `retried-pass`
  flags are recorded as attempt-scoped **envelope measures**
  (`bar.clause.<id>:test-attempt-<N>=pass|fail(retries=R)` — the round-5
  critique proved stage records *cannot* carry measures, §9; the QA
  round attribution the audit needs lives in the key prefix, the same
  join the §4 discriminator already uses) — the
  verdict is deterministic *and its determinism is auditable*: identical
  inputs re-run must reproduce the per-clause outcomes or the divergence
  is itself recorded (`bar.divergence` measure → bar defect lane). (Rev
  1 called the verdict "pure" while permitting silent retries; the
  critique was right that this leaked discretion — retries are now on
  the record and surfaced to merge sampling.)
- **No QA agent:** the `test` stage stays agentless (as
  `config/harness.v1.toml` requires). Raw clause failures return to the
  session's `fix` stage, where the builder — who has the most context —
  does the diagnosis. Rev 1's separate QA-diagnosis agent is deleted:
  it was another fresh-context reader, which is the F2 shape.
- **Rounds:** default 3 (ratified per ticket) — which requires the
  one-line `max_loops: 2 → 3` edit in `contracts/stages/test.v0.json`,
  because production reads that contract value into the machine's loop
  limits (Rev 3 named that file only for the bar-runner role; the round
  limit lives there too). Failure rounds return fix → verify → QA,
  never back through review (§5). Exhaustion escalates to
  the operator with the full per-clause evidence; at that point the
  ticket is wrong, the bar is wrong, or the feature exceeds session
  capability — all operator decisions.
- **Greenfield every round, by construction:** each round is a fresh
  cleanroom; safe because the verdict basis is closed — a fresh
  environment cannot "find new issues," only re-run the contract.

### 5.4 MERGE — existing predicates, existing gates, engine-native lanes

Rev 1 proposed replacing `path-agreement` with a surface-subset
predicate; the critique showed that discards a live control (the
tier-rank comparison) for a vacuous one, contradicts gap #106's recorded
fix, and ignored that the operator already removed `path-agreement` from
the T2 cell on 2026-12-14. Rev 2 adopts the ledger's fix and keeps the
engine intact:

- **All nine T2 predicates retained as-is** (Rev 2 said "six" while
  listing nine; the cell has nine): `terminal-outcome-accepted`,
  `result-tree-bound`, `chain-verified`, `publication-digest-agreement`,
  `no-policy-exceptions`, `test-stage-pass` (satisfied by the **final**
  `test` stage record being a pass — `record.rs`'s `has_stage` is an
  `any`, which is the wanted semantics across QA rounds),
  `review-stage-go`, `review-independent-of-code`, `budget-compliance`.
  No predicate is deleted or redefined. One wording correction from the
  re-critique: because §5.2 routes unresolved reviews to escalation
  before merge evaluation, `review-stage-go` is 100%-*passing* on takes
  that reach the engine — it is a **recorded fact the chain asserts**,
  not a live gate, and this document says so instead of claiming
  otherwise. The live control at review is §5.2's escalation routing;
  the predicate is its durable receipt.
- **Declaration fidelity (gap #106's proper fix, adopted):** feature
  tickets ratify deliverable *paths* (§3), and the planner contract
  declares those paths — product source, not ticket documents — so
  `tier::rank(actual) <= tier::rank(declared)` becomes meaningful at T2
  and `path-agreement` is restored to the T2 cell once the first v2
  program demonstrates declaration fidelity. A planner prompt/contract
  change plus one config-cell edit; no engine change.
- **Surface containment is a bar `evidence` clause** (§4), not a merge
  predicate — it gates acceptance where it is cheap to iterate, and
  keeps ADR-0011's predicate set frozen. Its computation is bar-runner
  (engine) provenance, never builder-authored (§4).
- **Autonomy arithmetic (stated in writing, resolving the critique's
  "choose one"):** v2 **keeps** the n=1 honesty bound (T2 caps at
  `sampled`, 10% human-sampling floor), Gate 2 (revert self-check
  readiness), Gate 3 (demotion), and Gate 4 (earned auto). Therefore
  human merge touches are: the by-design sampling floor (~10% of T2
  merges), tier-raises, predicate failures, and release-lane
  publications. Rev 1's "≤ 1/10 human verdicts" implied removing the
  bound; Rev 2 does not. The §11 metric counts **stall-shaped**
  interventions (parks, holds, wedges) separately from **by-design**
  sampling, and targets zero only for the former.
- **Engine-native lanes:** verdict-append + merge-perform become one
  atomic engine lane (gap #113's watchdog promoted); base drift
  triggers automatic rebase + `dod`-clause re-run, escalating only on
  conflict (gap #114); pre-ratified grant lanes per §7.

## 6. Authority model — one arbiter

| Gate | Character | Authority |
|---|---|---|
| Bar ratification (intents + surface) | human | absolute, pre-build |
| Review | agentic, white-box | one bounded blocking round, pinned basis; then its unresolved concerns escalate (never silently expire) |
| QA (`test` stage) | deterministic, black-box | final arbiter of product acceptance — its verdict is §5.3's single `bar-met` definition, verify receipt included |
| Merge predicates + evaluator gates | deterministic | unchanged from ADR-0011 |
| Merge sampling (T2 floor) | human, by design | retained — v2 does not relitigate the n=1 bound |
| Operator | human | ratification, ceilings, exhaustions, amendments, sampled verdicts |

Conflict rule: a review concern the bar does not encode cannot block
past its round; it auto-ledgers as a proposed clause for the next
ratification cycle. QA cannot be overridden by any agent; only the
operator can amend the bar QA runs.

## 7. Loop bounds, budgets, and the exhaustion policy

Three bounded loops, all of them in the ledger (Rev 2 budgeted two and
omitted verify's — re-critique N1b):

- Verify: `max_loops: 3` hold→fix routing (surfaced as Fail verdicts in
  the machine), per its existing v1 contract
  (`contracts/stages/verify.v0.json`) — unchanged, and counted in the
  §11 cost model. One honesty note (round-3 critique): the shipped
  counter is **consecutive** — it resets to zero on every pass — so the
  true worst case is not three verify rounds but unbounded verify
  rounds interleaved with passes. The binding bound on that tail is the
  session sub-envelope in dollars, which is why §11 prices fix rounds
  per-round across all loops rather than multiplying loop maxima.
- Review-harness dispatches, total budget stated: 1 blocking round +
  1 verify-fix pass (both fixed) + at most 1 scoped probe-fidelity
  re-check per QA round (≤ 3) = a worst case of **five** dispatches
  under the review harness key. Under the v2 machine semantics (§5),
  `review.v0.json`'s `max_loops: 3` governs only the blocking-round
  hold counter; re-check phases carry their own bound and two-strikes
  escalation (§4) and do not increment it. **Budget attribution
  (round-5 critique A3⁗):** a re-check is a `review` stage record, so
  each dispatch is admitted against `review.v0.json`'s per-dispatch
  `cost_usd: 10.0` ceiling and its spend is gateway-attributed to the
  take per ADR-0006 like any other review dispatch — it counts against
  the session sub-envelope, with **no separate account**: a net-new
  model dispatch per QA round is real money against the $140 bound and
  is priced in §11's review-path line, not hidden in a side ledger.
- QA: default 3 rounds, ratified per ticket (contract edit named in
  §5.3/§11); each failure round is fix → verify → QA.
- **Session sub-envelope:** ratified with the ticket. Auto-grant lane:
  within a **program-ratified ceiling** (the generalization of Ruling
  #3, which was a one-program grant — making it standing policy is an
  explicit operator decision this document requests, §12 Q1), the
  engine grants and records envelope raises without parking.
- **At the ceiling (the critique's question, answered):** the session
  **checkpoints and parks** — publication branch, continuity ledger,
  and per-clause state are preserved and the park record carries them.
  Work is never vaporized (gap #91's lesson). The operator's choices at
  the park: raise and resume (session continues `resumed`-class), split
  the remainder into a new ratified ticket, or abandon with the
  publication retained as evidence. Mid-QA-round exhaustion finishes
  recording the round's per-clause results first (they are already
  paid for) and then parks.
- Exhaustion of any loop bound → operator escalation carrying full
  evidence. Stall-shaped parks are the engineered-out class; P5 does
  not promise fewer *by-design* human touchpoints.

## 8. Session continuity — defined, measured, and gated

What exists today (verified): the harness launches pinned per-stage CLIs;
the only continuity mechanism in the tree is the MAMBO-6-04 checkpoint
note injected into a fresh prompt
(`crates/stage-runner/src/adapters.rs`). There is no conversation
persistence. Therefore, honestly:

- **`resumed` is the v2.0 default continuity class, on day one.** `live`
  (a genuinely persistent conversation) is a v2.1 aspiration contingent
  on harness-provider session support; no v2.0 claim depends on it.
- **Continuity ledger:** the MAMBO-6-04 note, enriched into a structured
  artifact the session itself maintains: decisions, P6 interpretations,
  feature map, dead ends, probe rationale. Injected whole into every
  fix round, alongside the session's own prior publication diff.
- **Why `resumed` is not F2 redux (the claim is testable, not
  assumed):** F2's evidence is about *cross-agent* transfer — a
  reviewer's third-person findings handed to a stranger. `resumed`
  continuity is the *same builder's first-person state* plus its own
  diff. That distinction is v2's load-bearing bet, so it is
  instrumented, not asserted: every fix round records
  `continuity.class`, and §11's calibration workload measures
  convergence *per class*. **Kill criterion:** if `resumed` fix rounds
  converge at < 3/5 on the calibration workload, v2.1's top priority
  becomes true session persistence, and until then QA round budgets are
  not raised to compensate — the bet is falsified, not patched.
- **`cold` (ledger lost) is a gated defect state, not telemetry:** a
  fix round executing with `continuity.class=cold` fails the take's
  `no-policy-exceptions` predicate via a recorded policy exception of
  kind **`tooling-defect`** (the exceptions `kind` enum is closed —
  `budget-overshoot`, `policy-waiver`, `manual-override`,
  `tooling-defect`, `other` — and ledger loss is an infrastructure
  failure, so `tooling-defect` is the honest member; naming it here
  keeps implementers off `other`, which would make the audit class
  useless). A cold fix round therefore cannot merge without the
  operator seeing exactly why, and — verified in the re-critique —
  the exception parks the take without resetting the autonomy ratchet
  window, which keys on `merge.policy_violation` measures, not envelope
  exceptions. (Critique advisory adopted; "measured but not gated" is
  the pattern this document criticizes elsewhere.)

## 9. Governance shell — unchanged schemas, new measures

Every v2 record fits `evidence-envelope.v3` as frozen: stage names from
the existing enum (`code`, `review`, `fix`, `test`). `verify` is
deliberately **not** a stage record — the frozen stage vocabularies
predate it, so each verify round lands as an
`envelope.checks.deterministic[]` entry named `verify:attempt:<N>`
carrying its result and a `verify-report.v1=<digest>` detail (the
MAMBO-3-49 grammar; same Amendment A4 posture as `product`). v2 makes
one **additive** change here: the detail grammar gains the patch digest
(`,patch=<digest>`) so §5.3's receipt has an operand — the failure path
already threads that digest, the detail is a schema-free string, and
`verify-report.v1` has no JSON Schema, so nothing frozen moves; but
"recording untouched" (Rev 3/4's claim) is hereby retired, because the
receipt and a fully untouched recording are mutually exclusive and the
receipt wins. The channel is load-bearing in v2 — the bar's largest
clause class (`dod`) is evidenced there — and **no merge predicate
consumes it**, which is exactly why §5.3's `bar-met` conjunct makes the
bar runner read it inside the test stage, whose record merge *does*
consume. The probe-fidelity re-check, by contrast, is agentic and
records as a discriminated `review` stage record, not a check entry —
§4 states why the split falls exactly there.
(`verify-report.v1` is an artifact name with no JSON Schema, the same
status as `review-findings.v1` — both ride §12 Q2's deferral.)

**The measure channel — one, flat, and on the outcome (round-5 critique
F1, the correction that makes the locked-surface claim true).** The
envelope has exactly **one** measures home:
`properties.outcome.measures` — a flat array of free strings
(`contracts/schemas/evidence-envelope.v3.schema.json:397`). Stage
records are closed objects (`additionalProperties: false`, seventeen
named properties, no `measures` — a Rust-struct fact as well as a
schema fact), so **nothing in v2 may put a measure "on" a stage
record**; Revs 2–5 said so in §5.1 and §5.3 and were unimplementable as
written. The pattern the whole document now uses is the one §4's
discriminator already proved sound: every measure needing per-record
attribution carries a **stage-and-attempt-scoped key prefix**, which is
the *only* attribution mechanism — a constraint on the vocabulary
below, not a free-form string bag. Artifacts ride the CAS by digest.
New *measure vocabularies* (not schema changes):
`bar.clause.<id>:test-attempt-<N>=pass|fail(retries=R)`,
`bar.probe-amended:<id>=<digest>`,
`bar.probe-fidelity-recheck:<id>=pass|fail,findings=<digest>`,
`review.dispatch-class:attempt-<N>=probe-fidelity-recheck`,
`fix.provenance=review|verify|test`, `bar.divergence`,
`code.base-pin:attempt-<N>=<digest>`,
`continuity.class=live|resumed|cold`,
`session.id=<uuid>`, `surface.declared=<digest>`. Bar ratification
records ride the program layer (`program-evidence.v0`) as artifact-bearing
ratification events, exactly like ticket ratification today. The
dashboard gains the per-session view (stage, round counters, continuity
class, per-clause map) — gaps #94/#96 as acceptance criteria.

**Security review:** reference-architecture requirement F4 names
`security-review` among independence-bearing stages; it is unimplemented
in v1 today and v2.0 does not implement it either — stated plainly
rather than silently dropped. The bar's `invariant` class may carry
scripted security checks and review's basis may cite ratified security
requirements, but the dedicated stage remains future work tracked
against F4 (locked requirement, so the obligation survives).

## 10. Failure modes of this design (self-critique, revised)

- **R1 — The bar is the single point of failure, in two modes.** *Weak*
  bar: QA passes a wrong product → review's non-blocking findings
  auto-propose clauses; post-merge bar-iteration lane after every merge.
  *Wrong* bar (the likelier mode the critique named): an intent that
  can't survive honest implementation divergence → §4's intent/probe
  split absorbs divergence in the probe layer without touching the
  ratified intent; genuinely wrong intents park as spec amendments,
  which is correct and expected to be rare because intents are
  behavior-level, not implementation-level. Residual risk accepted.
- **R2 — Builder teaches to the test / weakens probes.** Review's
  probe-fidelity pass (blocking, basis-cited) + the scoped fidelity
  re-check on every post-review probe amendment (§4 — no probe executes
  in a QA verdict without an independent pass over its *current* text;
  Rev 2's version of this mitigation cited a check that structurally
  preceded the amendment, which the re-critique correctly rejected) +
  amendments surfaced on the merge verdict + R1's lane. The
  deterministic clause classes (`dod`, `evidence`) are out of the
  builder's reach entirely (§4).
- **R3 — One review round too shallow for large diffs.** §3's size rule
  bounds diffs; T3 tickets pre-ratify a second round. Accepted trade:
  the unbounded alternative is the measured-worse one.
- **R4 — Session capacity ceiling.** Continuity telemetry + the §8 kill
  criterion detect it; the response is an operator split (§3), not
  silent degradation.
- **R5 — QA rounds are expensive** (cleanroom rebuild + full QA-class
  bar). Accepted with numbers in §11: the cost model budgets 3 rounds;
  gap #112's cache and probe-level parallelism bound the wall clock.
  Every QA round runs **every QA-class clause** — no subset re-runs, no
  discretionary skipping. `dod` is not a subset carve-out: its clauses
  execute in `verify` before every QA round (fix → verify → QA) and QA
  asserts the receipt mechanically (§5.3's conjunct), so nothing is
  skipped by judgment — the split is by ratified clause class, decided
  at ratification, not per-round. (Rev 3's wording "partial bars
  reintroduce discretion" argued against its own §4 relocation of
  `dod`; the critique was right that the two couldn't both stand.)
- **R6 — Flaky probes corrupt the verdict.** Determinism duty, recorded
  retries, `retried-pass` surfacing, two-round flake → bar defect. A
  silent flake surviving all that is bounded by merge sampling seeing
  the flags.
- **R7 — P6 interpretation lane is an audit soft spot.** Two sub-lanes
  (§2 P6, §5.2): *code-shape* calls (frozen enum: `local-naming`,
  `internal-structure`, `test-detail`) are self-resolved and ledgered;
  *product-semantic* ambiguity — the class that actually parked v1 —
  gets interpret-and-continue: the session records the interpretation
  as evidence, builds on it, and the interpretation is surfaced on the
  merge verdict where T2 sampling reviews it; operator rejection
  triggers a targeted fix round. Bounded by the sub-envelope: a wrong
  interpretation costs at most one session's remaining budget, against
  v1's measured alternative of a guaranteed park. Anything outside both
  sub-lanes (tier changes, surface changes, invariant conflicts) still
  parks.
- **R8 (new) — The intent/probe split relocates rather than removes
  discretion.** True, and stated: probe fidelity is one named
  discretionary judgment, performed once, by the gate already trusted
  with white-box review, recorded with a citable basis. The alternative
  designs each hide more discretion than this exposes (pre-frozen
  scripts: planner discretion disguised as determinism; QA-agent
  judgment: unbounded discretion at the arbiter).

## 11. Cost model, migration, and validation

**Cost target (the question this redesign was convened to answer —
re-critique N4's decision, made in writing).** v1 measured: $232.78 for
5 merged sub-tickets ≈ **$46.6/merged sub-ticket** ≈ **~$140 per
feature-equivalent** at ~3 sub-tickets, plus unpriced operator hours.
Rev 2 derived a $50/session estimate whose own citations contradicted
it (a feature-scale `code` stage at v1's $5–15/sub-ticket range prices
at $15–45, not $20; add probe authorship, verify loops, and the ≥80%
merge-rate waste multiplier and the estimate crosses its own $90
threshold). The honest structure is therefore:

- **Pre-registered, non-negotiable bound:** v2 fails on cost if the
  validation workload exceeds **$140 per merged feature** — v1's
  measured unit cost. Missing that is a v2 failure verdict, not a
  tuning exercise. Said in the open (round-3 critique A5): this means
  the only *unconditional* cost promise in this document is **parity**
  with the system v2 replaces; every tighter number is set after a
  calibration run the document itself calls hindsight-contaminated.
  That is deliberate — inventing a tighter unconditional number is how
  Rev 2 produced irreconcilable arithmetic — but it is a floor, not an
  ambition, and if calibration cannot honestly support a threshold
  meaningfully below parity, that is itself a result the operator rules
  on before validation dispatch.
- **Operating threshold set by calibration:** the calibration workload
  exists to calibrate the cost model (its stated purpose); the
  per-feature threshold scored on the validation workload is fixed *in
  writing, before validation dispatch*, as
  `min($140, 1.25 × calibrated mean cost per merged feature)`. The
  multiplier bounds regression; the $140 cap bounds self-grading.
- **Working estimates (planning inputs, not success criteria),
  re-derived against §7's five-dispatch review budget (round-4 critique
  A1):** code $15–45; review path $10–20 total (blocking round $5–10;
  verify-fix pass and fidelity re-checks are diff-sized, $2–4 each ×
  up to four); fix rounds $6/round across all three loops (verify
  holds, review round, QA rounds); QA compute model-light (agentless
  `test` stage). Two different kinds of number meet here and must not
  be conflated: `review.v0.json`'s `cost_usd: 10.0` is a **per-dispatch
  admission ceiling**, so the contract-ceiling worst case for five
  review dispatches is $50 — and $50 + a $45 worst-case code stage
  exceeds the $75 sub-envelope. That is by design, not an error: the
  ceilings bound single dispatches, the **sub-envelope is the binding
  aggregate bound**, and a session that composes worst cases into the
  ceiling parks at the envelope per §7 (budget admission refusal, work
  preserved). Sub-envelope default $75; hard program ceiling ratified
  per program. Plane-A Playwright layer: one-time image work item,
  amortized — platform cost, not per-feature.

**Codebase impact (by file, so tickets can be cut):**

- *Unchanged:* `contracts/schemas/*`, `contracts/tests/*`,
  `crates/contracts` stage enum, `crates/merge` predicates/evaluator/
  record/revert, evidence store, model gateway, plane infra.
- *Changed (unlocked):* planner prompt/contract (feature tickets,
  deliverable paths, seam provides/consumes, bar intents);
  `config/merge-bars.v1.toml` (restore `path-agreement` to T2 after
  fidelity lands — one cell); `config/harness.v1.toml` (no new keys —
  `code`/`review`/`fix` suffice); **`contracts/stages/{review,fix,test}
  .v0.json`** (review's input set and round bound, fix's input
  packaging, test's bar-runner role — these files are unlocked) and
  their conformance test **`crates/contracts/tests/stage_contracts.rs`**,
  which pins the exact contract set and review wiring and will fail on
  first run if tickets are cut without it (re-critique A2);
  **`crates/orchestration/src/execution/machine.rs` — the largest
  single code change in this proposal** (§5 state-machine delta: fix
  provenance carried through fix completion, provenance-conditioned
  post-verify routing so QA failures return fix → verify → QA, re-scoped
  `review_holds` semantics, a new probe-fidelity re-check phase with its
  own counter, the `fix.provenance` measure at escalation, and the
  additive `,patch=<digest>` extension of the verify detail grammar)
  **together with its mandatory counterpart
  `crates/orchestration/src/execution/resume.rs`** (round-4 critique:
  the resume lane reconstructs every machine counter from envelope
  evidence — re-check exclusion, provenance read-back fail-closed, and
  the extended detail parser all land there too, with machine/resume
  parity tests in the DoD; the machine ticket is *not* self-contained.
  Two explicit parser requirements (round-5 critique A1⁗ — the shipped
  `strip_prefix` reader returns the entire remainder as the digest, so
  under the new grammar it fails *open* with a corrupt digest on a path
  this plan calls fail-closed): split the detail on the first `,` and
  validate digest shape, refusing on malformed; and **accept the
  pre-v2 single-field form**, because §8's park-and-resume guarantees
  that terminals escalated before the grammar lands are resumed after
  it)
  plus `contracts/stages/test.v0.json` `max_loops: 2 → 3`,
  which production reads into the machine's loop limits — one ticket,
  priced as platform work, not per-feature; stage-runner (bar runner in
  the test stage, including
  the §5.3 verify-receipt conjunct; continuity-ledger enrichment;
  fix-round input packaging); orchestration
  program-dispatch (feature tickets, seam checks, `amend-edge` verb,
  engine-native merge-perform/grant lanes); runs/dashboard
  (per-session view).
- *Locked, requiring T3 authorization:* `docs/architecture/adr/
  ADR-0015-execution-v2.md` (one new file; the authorization line names
  it). Optional later: a `review-findings` schema in
  `contracts/schemas/*` (§12 Q2) — **not** required for v2.0.

**Two-workload validation (decontaminated, per the critique):**

1. **Calibration workload** — the remainder of MAMBO-69249, re-planned
   as feature tickets. Explicitly a *smoke test, not evidence*: the
   operator and bars benefit from hindsight. Purpose: shake out the bar
   runner, measure continuity-class convergence (§8 kill criterion),
   and calibrate the cost model.
2. **Validation workload** — a fresh product from the operator's
   repository pool (the reference architecture's open "second-repo
   selection"), planned without v1 hindsight. All §11 claims are scored
   here.

**Success criteria (absolute, falsifiable, measured on the validation
workload unless noted):**

| Metric | Basis | Target |
|---|---|---|
| Sessions reaching merge within ratified bounds (no operator rescue) | per-session evidence | ≥ 80% |
| Fix-round convergence under `resumed` continuity | `continuity.class` + round outcomes; measured on *both* workloads; quantum ±1/5 acknowledged at n=5, aggregated across workloads before judgment | ≥ 4/5 aggregate; kill criterion §8 at < 3/5 on calibration |
| Mean QA rounds per merged feature | test-stage records | ≤ 2.0 |
| Stall-shaped operator interventions (parks/holds/wedges, excluding by-design sampling and loop-bound exhaustion escalations) | park + disposition records | 0 per **dispatched session** (re-critique N5: the merged-feature denominator would hide exactly v1's dominant failure — sessions that die at a gate never merge, so their stalls vanished from the metric) |
| Loop-bound exhaustion escalations (review unresolved, verify or QA rounds exhausted) | escalation records | counted per dispatched session; a rate > 20% on the validation workload is a **failure verdict on v2**, same standing as the $140 cost bound — loop-bound exhaustion was v1's dominant death mode (7/8), and the redesign cannot score itself a success while reproducing it (round-3 critique D4: Rev 3 had demoted this to a v2.1 reporting obligation) |
| Dead-air share of wall clock | inter-record gap analysis, same SQL as post-mortem | ≤ 20% (basis: v1's 23 h dead air was operator-latency parks, now engine lanes — not parallelism, which v2.0 does not add; see §12 Q3 closure) |
| Cost per merged feature | gateway attribution per ADR-0006 | ≤ the §11 operating threshold, fixed in writing before validation dispatch; hard bound $140 |
| Post-merge integration defects | counted; each one triggers the bar-iteration lane | tracked, not pass/fail — absence of detection is not absence of defect (F6); the *claim* is only that every declared seam has a ratified functional intent |

**§12 Q3 closure (dead-air target's dependency, resolved):** v2.0 runs
feature sessions **serially**. The dead-air cut rests entirely on
engine-native autonomy lanes, which the v1 run already demonstrated by
hand (each automated lane removed a stall class). Parallel sessions +
a program-level integration bar are v2.1 scope, with gap #105 as the
motivating ledger entry; no v2.0 target depends on them.

## 12. Operator decisions requested (blocking) and open questions

**Blocking — the plan is not ticketable until these are answered:**

1. **T3 authorization:** one new ADR (`ADR-0015-execution-v2.md`) in
   locked `docs/architecture/adr/`. Requested form: a single
   authorization line in that ADR's header naming this file and the
   critique, per ADR-0013 precedent. Also: ratify the standing
   auto-grant policy (§7) that generalizes Ruling #3, or keep grants
   per-program.
2. **`review-findings` schema:** procedural `basis_ref` enforcement
   (v2.0 default, no locked edit) vs. schema enforcement (one new file
   in locked `contracts/schemas/*`, stronger, costs a T3 authorization
   and a schema-suite update). Recommend: procedural for v2.0,
   schema in v2.1 with evidence from the calibration run.

**Open (non-blocking, scoped to v2.1):**

3. Promoting builder-authored clauses into ratified bars after N clean
   cycles.
4. True `live` session persistence across provider session limits.
5. Parallel feature sessions and the program-level integration bar
   (gap #105).
6. Model-family registry for review independence (today: disjoint
   identity sets, matching the engine).

---

## Appendix A — Critique disposition map (all rounds)

### Rev 1 → Rev 2

| # | Critique finding (abbrev.) | Disposition |
|---|---|---|
| D1 | Locked-file collision, no authorization | Header "Locked-surface impact": footprint reduced to one new ADR; explicit T3 request §12.1 |
| D2 | Closed stage vocabulary refuses v2 stages | Dissolved: v2 reuses `code`/`review`/`fix`/`test` verbatim; no schema/enum/harness-loader change (§5, §9) |
| D3 | Three predicates fire on 100% (test-stage-pass, review-stage-go) | Dissolved: QA *is* the test stage so `test-stage-pass` = bar-met; review ends `go` or escalates, never "spent" (§5.2, §5.4) |
| D4 | Auto-perform blocked by Gate 1/Gate 2; ≤1/10 target fiction | n=1 bound + Gate 2 explicitly retained; targets re-based on stall-shaped vs by-design touches (§5.4, §11) |
| D5 | Redefined path-agreement vacuous; ledger fix inverted; stale premise | Reverted to ledger's declaration-fidelity fix; tier-rank predicate kept; surface check moved to a bar clause with breadth lint (§3, §5.4); stale-premise correction noted (§1 F4 row) |
| D6 | review-findings schema enforcement doesn't exist | Reclassified procedural for v2.0; schema decision surfaced as §12 Q2 |
| D7 | Frozen bar = F5 rebuilt | Intent/probe split (§4); probes in-session, intents behavior-level; R1 covers *wrong*-bar mode; new R8 states the relocated discretion |
| D8 | P2 depends on nonexistent continuity; `resumed` is F2's shape | `resumed` declared the day-one default; same-agent vs cross-agent distinction made an instrumented bet with a kill criterion (§8) |
| D9 | P1 contradicted by splitting rule | P1 reworded to accountability form; gap #111 fix (seams, ancestor check, amend-edge) adopted (§2, §3) |
| D10 | Blast-radius enum misses product-semantic class | P6 split: code-shape enum + interpret-and-continue lane reviewed at sampled merge (§10 R7) |
| D11 | QA verdict not a pure function (silent retries) | Per-clause retry recording, `retried-pass` flags, divergence measure, two-round flake → bar defect (§4, §5.3) |
| D12 | Unsourced 16/19 figure | Re-sourced as whole-chain measure count with correction note (§1) |
| D13 | Success criteria not falsifiable; contaminated workload | Absolute metrics; calibration vs validation split; quantum acknowledged; post-merge-defect metric reframed as tracked (§11) |
| D14 | No cost metric | Cost model + $90/feature threshold + exhaustion policy (§7, §11) |
| D15 | Dead-air target rests on open Q3 | Q3 closed: serial v2.0; target re-based on autonomy lanes only (§11) |
| D16 | Clarification: T3 authorization scope | §12.1 (blocking) |
| D17 | Clarification: cost target + ceiling behavior | §7 (checkpoint-and-park, never vaporize) + §11 cost model |
| A1 | "Advisory-but-blocking-once" euphemism | Renamed (§5.2) |
| A2 | Append-only clauses are a no-op | Paragraph deleted; deferred to v2.1 (§4, §12 Q3) |
| A3 | Bar duplicates verification profiles | `dod` = digest reference to the profile; one source of truth (§4) |
| A4 | Security review silently dropped | Stated plainly as carried-forward unimplemented F4 obligation (§9) |
| A5 | Gap #110 fix half-adopted (review inputs) | Review input set specified incl. predecessor scope declarations (§5.2) |
| A6 | Mermaid loop unlabelled | Diagram redrawn with verify-fix node and labeled edges (§5) |
| A7 | "Model family" undefined vs engine's disjoint-set check | v2.0 claims disjoint sets, matching `record.rs`; family registry → v2.1 (§5.2, §12 Q6) |
| A8 | Continuity measured but not gated | `cold` now fails `no-policy-exceptions` via recorded exception (§8) |

### Rev 2 → Rev 3

| # | Re-critique finding (abbrev.) | Disposition |
|---|---|---|
| N1 | `verify` stage omitted; `dod` placement, loop bound, and ADR-0013 machinery unaddressed | New §5.0: five-stage inventory; `dod` executes in `verify` (not QA); verify's `max_loops: 3` added to §7 and the §11 cost inputs; mutation/inventory/guard machinery explicitly kept; diagram redrawn |
| N2 | Probes amendable after their only independent check | §4: every post-review probe amendment re-opens a scoped fidelity re-check (diff-sized, intent-pinned, fidelity findings only) or the take drops to mandatory sampling; §10 R2 updated |
| N3 | Surface containment builder-authored under §4's definitions | §4: clause implementation is class-dependent — `dod`/`evidence` are bar-runner-computed, never builder-authored, never amendable; §5.4 cross-reference added |
| N4 | Cost threshold fixed before the workload that calibrates it, from irreconcilable arithmetic | §11: pre-registered non-negotiable bound ($140 = v1's measured unit cost, miss = v2 failure verdict) + operating threshold fixed in writing from calibration as `min($140, 1.25 × calibrated mean)`; Rev 2's $50/$90 numbers demoted to planning inputs |
| N5 | Stall metric per merged feature hides deaths at the gates | §11: re-denominated per dispatched session; new companion metric counts loop-bound exhaustion escalations with a 20% investigate threshold |
| A1′ | "Six" predicates, nine listed | §5.4: "nine," with the cell as source |
| A2′ | Stage-contract files + conformance test missing from impact list | §11 changed-files list names `contracts/stages/{review,fix,test}.v0.json` and `crates/contracts/tests/stage_contracts.rs` |
| A3′ | `review-stage-go` is 100%-passing, cited as a live gate | §5.4: named a recorded fact / durable receipt; the live control is §5.2's escalation routing |
| A4′ | `test-stage-pass` is an `any` over stage records | §5.4: equivalence restated as the final `test` stage record |
| A5′ | `cold` exception kind unnamed | §8: `tooling-defect`, with the closed enum quoted and the ratchet-window non-interaction noted |

### Rev 3 → Rev 4

| # | Round-3 finding (abbrev.) | Disposition |
|---|---|---|
| D1 | `bar-met` defined two incompatible ways; R5 argued against the design | §5.3: single definition — all QA-class clauses pass ∧ passing verify record over the same tree, second conjunct bar-runner-computed from the `verify:attempt:N` ledger; §6 arbiter row inherits it; §10 R5 reworked (class split is ratified, not discretionary) |
| D2 | Specified pipeline ≠ shipped machine; QA failures route through review; machine.rs in no impact list | §5: new state-machine delta section (fix provenance carried through completion, provenance-conditioned post-verify routing, re-scoped `review_holds`, re-check phase); diagram redrawn with the fix → verify → QA return edge; `test.v0.json` `max_loops: 2 → 3` named; verify-fix pass keeps the `prior-findings`/`fix-diff` wiring; §11 names machine.rs as the largest single code change, one platform ticket |
| D3 | Fidelity re-check had no failure outcome and no evidentiary home | §4: infidelity rejects the amendment, finding returns to the authoring fix round, two-strikes bar-defect escalation; own machine phase, ≤ 1 per QA round, no `review_holds` increment; verdict + findings digest recorded as `bar.probe-fidelity-recheck` measures on the envelope, listed on the merge verdict; §7 states the five-dispatch review budget |
| D4 | Headline metric excluded v1's dominant failure class | §11: > 20% exhaustion rate on the validation workload is a failure verdict, same standing as the $140 bound |
| A1″ | Review input list dropped three shipped inputs | §5.2 input set names `verify-report`, `prior-findings`, `fix-diff` as retained shipped inputs |
| A2″ | "No contracts-crate change" contradicted three sentences later | §5: claim narrowed to "no schema, stage-enum, or harness-loader change" |
| A3″ | Verify's loop counter is consecutive, not cumulative | §7: stated, with the sub-envelope as the binding bound on the interleaved worst case |
| A4″ | Verify's evidence channel unnamed while load-bearing | §9: channel named in full (`checks.deterministic[]`, `verify:attempt:N`, `verify-report.v1=<digest>`, not a stage record, consumed by no predicate — hence the §5.3 conjunct) |
| A5″ | Only unconditional cost promise is parity | §11: said in the open, with the operator ruling point before validation dispatch |

### Rev 4 → Rev 5

| # | Round-4 finding (abbrev.) | Disposition |
|---|---|---|
| E1 | The `bar-met` receipt has no operand — no field in the detail grammar or report body carries tree identity | §5.3/§9: chose the real receipt — the MAMBO-3-49 detail grammar gains `,patch=<digest>` additively (free string, no schema; the failure path already threads that digest); `resume.rs` parser updates with it; "recording untouched" retired in §9 because receipt and untouched recording are mutually exclusive; until the grammar lands the conjunct is stated honestly as an ordering assertion — acceptable for calibration, required receipt for validation |
| E2 | Counters and provenance exist in one of two implementations; re-check stage record unanswered; `resume.rs` unnamed | §4: re-check records as a discriminated `review` stage record (agentic acts stay in stage records — actor/invocation honesty binds there; non-stage channel reserved for deterministic verify), discriminator measure `review.dispatch-class:attempt-<N>=probe-fidelity-recheck`; §5 delta: both counter implementations key on it, `fix.provenance` recorded at escalation and read fail-closed on resume; §11: `resume.rs` named as mandatory counterpart with parity tests in DoD |
| E3 | Header proposed an additive ADR-0011 predicate the body nowhere specifies | Header: ADR-0011 moved from **Amends** to **Keeps**, explicitly unamended, with the leftover's origin stated — the operator signs a line that matches the body |
| A1‴ | Five-dispatch review budget never re-derived against the $6–10 cost line | §11: re-derived — review path $10–20 planning estimate; contract-ceiling worst case $50 stated, with the sub-envelope named as the binding aggregate bound and ceiling-composition parking by design |
| A2‴ | "Before every republication" is the wrong invariant under provenance routing | §10 R5: "before every QA round (fix → verify → QA)" |
| A3‴ | `resume.rs` must be named even after E2 | §11: named inside the machine-ticket entry; ticket explicitly not self-contained |

### Rev 5 → Rev 6

| # | Round-5 finding (abbrev.) | Disposition |
|---|---|---|
| F1 | Stage records cannot carry `measures` (`additionalProperties: false`, seventeen properties, sole `measures` at `outcome:397`); §5.1/§5.3 unimplementable as written and the locked-surface claim inverted | §5.1/§5.3: all measures relocated to `outcome.measures` with stage-and-attempt-scoped key prefixes (`code.base-pin:attempt-<N>`, `bar.clause.<id>:test-attempt-<N>`) — the join the §4 discriminator already proved; §9: the one-flat-channel constraint stated as the rule, vocabulary updated to carry the prefixes; with the correction the header's frozen-schema claim is true again, which was the point |
| A1⁗ | Shipped verify-detail parser fails open under the new grammar | §11 machine ticket: split on first `,`, validate digest shape fail-closed, accept the pre-v2 single-field form (park-and-resume spans the grammar landing) |
| A2⁗ | The `bar-met` hedge described an empty transition window | §5.3: hedge dropped — the grammar rides the platform ticket landing before any v2 dispatch; both workloads score against the full digest receipt |
| A3⁗ | Re-check budget attribution unstated against the $140 bound | §7: admitted against review's per-dispatch `cost_usd` ceiling, gateway-attributed per ADR-0006, counts against the sub-envelope, no separate account |
| — | Cosmetic: Appendix A title said "Rev 1 → Rev 2" while mapping five rounds | Retitled "all rounds" with per-round subsections |

---

*Companion documents: `docs/reports/post-mortem-2026-12-15.md`,
`docs/architecture/execution-v2-coherent-sessions-critique.md` (Rev 1
critique), `docs/enterprise-gap-ledger.md`,
`docs/operations/operator-rulings.md`, `docs/architecture/adr/`.*
