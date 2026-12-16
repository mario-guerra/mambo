# Critique — Execution v2: Coherent Feature Sessions

**Subject:** `docs/architecture/execution-v2-coherent-sessions.md` ·
**Basis:** the post-mortem, the gap ledger, and the merge engine, evidence
schemas, stage contracts, and harness registry as they exist in this tree.

**Current status: GO at Rev 6** (Rev 1 HOLD 17 defects · Rev 2 HOLD 5 ·
Rev 3 HOLD 4 · Rev 4 HOLD 3 · Rev 5 HOLD 1 · Rev 6 **GO**).

Rounds are newest-first; earlier rounds are archived below because the
plan's Appendix A cites their finding IDs.

---

# Rev 6 — scoped re-review

**Mode:** scoped re-review (prior verdict: HOLD, 1 defect + 3
advisories — a one-fix HOLD with GO conditioned on this revision).
Changed regions verified against the tree; settled text left settled.

**Verdict: GO.**

F1 is resolved, all three advisories are resolved in the body rather
than in the disposition table, and the changed regions introduce no new
material defect. Round 5 said one edit stood between this and GO. That
edit was made, correctly, and the claim it was blocking is now true.

## F1 — resolved, and resolved exactly

| Site | Rev 5 | Rev 6 | Verified |
| --- | --- | --- | --- |
| §5.1 | measures "on the `code` stage record" | attempt-scoped **envelope measures**, `code.base-pin:attempt-<N>=<digest>` | ✅ |
| §5.3 | measures "on the `test` stage record" | `bar.clause.<id>:test-attempt-<N>=pass\|fail(retries=R)` | ✅ |
| §9 | "Records otherwise carry free-form `measures`" | "The measure channel — one, flat, and on the outcome"; `properties.outcome.measures` named; prefixes stated as the *only* attribution mechanism | ✅ |
| Header | locked-surface claim inverted by the above | claim restored and now **true** | ✅ |

§9 states the schema facts correctly and completely: one measures home
at `properties.outcome.measures`, stage records closed
(`additionalProperties: false`, seventeen named properties, no
`measures`), and the acknowledgement that this is "a Rust-struct fact
as well as a schema fact" — which is right, `CompletedStageRecord`
(`machine.rs:689-703`) has no measures field either. The measure
vocabulary was rewritten to carry the prefixes rather than left stale
beneath a corrected rule, which is the part that usually gets missed.

§5.1 also adds something I did not ask for and should have: **large
values ride the CAS and the measure carries the digest.** A flat array
of strings is a poor home for touched-path summaries and probe
inventories, and the plan noticed before an implementer did.

## Prior advisories

- **A1⁗ — resolved.** §11 states both parser requirements and quotes
  the failure mode precisely ("the shipped `strip_prefix` reader
  returns the entire remainder as the digest, so under the new grammar
  it fails *open*"): split on the first `,`, validate digest shape and
  refuse on malformed, and accept the pre-v2 single-field form.
- **A2⁗ — resolved.** The hedge is gone, replaced by an affirmative
  claim: no transition window, the grammar rides the platform ticket
  landing before any v2 session dispatches, so both workloads score
  `bar-met` against the full digest receipt. That is the stronger
  answer, not the cheaper one.
- **A3⁗ — resolved.** §7 admits the re-check against `review.v0.json`'s
  per-dispatch `cost_usd: 10.0`, gateway-attributed per ADR-0006,
  counted in the session sub-envelope with no separate account, and
  says the uncomfortable part out loud: "a net-new model dispatch per
  QA round is real money against the $140 bound." **Verified:**
  ADR-0006 is "Thin in-process model gateway (routing, budgets,
  attribution)" — the citation is accurate.
- **Cosmetic — resolved.** Appendix A retitled "all rounds" with
  per-round subsections.

## Phase 0 — verification

| Claim | Source read | Result |
| --- | --- | --- |
| Sole measures home is `outcome.measures` | `evidence-envelope.v3.schema.json:397` | ✅ as now stated |
| Stage records closed, seventeen properties, no `measures` | same file, `properties.stages.items` | ✅ |
| Rust struct carries no measures | `machine.rs:689-703` | ✅ |
| Verify detail parser returns whole remainder | `resume.rs:737` | ✅ failure mode quoted correctly |
| ADR-0006 covers budgets and attribution | `docs/architecture/adr/ADR-0006-model-gateway.md` | ✅ title names both |
| `review.v0.json` `cost_usd` is per-dispatch | `contracts/stages/review.v0.json`; §11's ceiling-vs-sub-envelope distinction | ✅ consistent |
| Locked-surface claim is true | `.lockedfiles` | ✅ `contracts/stages/*`, `config/*`, `crates/**` unlocked; only `docs/architecture/adr/*` touched, via the new ADR under T3 |

That last row is the one GO actually rests on, so it was re-read rather
than assumed: the only locked glob the plan touches is the new
ADR-0015, which the header routes through a one-line operator T3
authorization. `test.v0.json`'s `max_loops: 2 → 3` and
`crates/contracts/tests/stage_contracts.rs` are both outside the locked
globs (`contracts/tests/*` is the top-level directory, not the crate's).

## One carry-forward note (not a blocker)

§5 records `fix.provenance=review|verify|test` "**plus the attempt it
answers**"; §9's vocabulary entry lists `fix.provenance=review|verify|test`
with no attempt component. The body is normative and correct, and the
attempt matters — resume reads this fail-closed to decide which
findings the next fix answers, and §9's own new rule makes the key
prefix the only attribution mechanism. Fold the attempt into the
vocabulary entry when the ticket is cut. This does not hold the
document: the design is stated completely in §5, and the machine/resume
parity tests the DoD already requires would catch the omission.

## What GO means here

GO on the **architecture document**: it is internally consistent, its
load-bearing claims about this tree are verified true, and it is
ticketable. It does not pre-authorize the things the document itself
routes to a human — the ADR-0015 T3 authorization, and §12's blocking
operator decisions and open questions. Those stand as written.

Six rounds, 17 → 5 → 4 → 3 → 1 → 0 material defects, with no round
reopening settled text. The document earned this one.

---

# Rev 5 — scoped re-review

**Mode:** scoped re-review (prior verdict: HOLD, 3 defects + 3
advisories). Prior findings verified against the tree; only changed
regions reviewed. Settled text left settled.

**Verdict: HOLD — one material defect.** It is a placement error, not
an architecture error, and the plan already demonstrates the correct
pattern in this same revision. This is a one-fix HOLD.

## Credit where it is due

- **E1 (verify receipt) — resolved, and resolved the hard way.** Rev 4
  had a conjunct with no operand. Rev 5 does not hand-wave it: it
  extends the MAMBO-3-49 detail grammar additively to
  `verify-report.v1=<digest>,patch=<digest>`, names both writer and
  reader (`machine.rs` builds it, `resume.rs` parses it), and proves
  nothing locked moves. **Verified:** `checkResult` in
  `evidence-envelope.v3.schema.json` requires `name` + `result` and
  permits `detail` as an unconstrained `{"type": "string"}` — the
  grammar extension is schema-legal with zero locked edits. The claim
  is accurate.
- **E2 (re-check stage record) — resolved, and better than the answer I
  would have given.** I expected the re-check to be pushed into the
  non-stage channel verify uses. §4 refuses, and the reasoning is
  correct: actor accountability and mandatory invocation recording bind
  on *probabilistic stage records*, so hiding a model dispatch in a
  check entry would exempt it from precisely the independence machinery
  §5.2's claims rest on. **Verified:** `CompletedStageRecord`
  (`machine.rs:689-703`) carries `stage_id` + `attempt` + a single
  `verdict` — one record per dispatch — so the
  `review.dispatch-class:attempt-<N>` join key is unique and sound.
  **Verified:** `machine.rs:546-549` gates `review_max_loops` on
  `review_holds`, not on dispatch count, so excluding the re-check from
  the hold counter does fully exempt it from the limit, exactly as §4
  claims. The `resume.rs` counterpart, the `fix.provenance` measure,
  the fail-closed read-back, and parity tests in the DoD are all
  specified. Nothing left open.
- **E3 (ADR-0011) — resolved.** Moved from **Amends** to **Keeps**,
  marked unamended, with the leftover's origin stated. The right
  instinct: do not ask the operator to authorize an engine change no
  section specifies.
- **A1‴–A3‴** — all three carried into the body.

Four rounds of real convergence. The remaining defect is not a Rev 5
regression; it is Rev 2-era text that four scoped re-reviews walked
past, mine included.

## Phase 0 — verification

| Claim | Source read | Result |
| --- | --- | --- |
| Check `detail` is a free string | `evidence-envelope.v3.schema.json` `$defs.checkResult` | ✅ `{"type":"string"}`, unconstrained; E1 legal |
| `verify-report.v1` has no JSON Schema | `contracts/schemas/` | ✅ artifact name only |
| Stage record is per-dispatch | `machine.rs:689-703` | ✅ `stage_id` + `attempt` + one `verdict` |
| Review limit keys on holds | `machine.rs:546-549` | ✅ `review_holds >= review_max_loops` |
| `review_attempts` is not a limit | `machine.rs:328,377` | ✅ seeds attempt numbers only |
| Resume parses the verify detail | `resume.rs:734-739` | ⚠️ `strip_prefix` takes the whole remainder — see A1⁗ |
| **Stage records carry `measures`** | `evidence-envelope.v3.schema.json` `properties.stages.items` | ❌ **False — see F1** |
| Where `measures` actually lives | same file, sole occurrence at `:397` | ❌ `properties.outcome.measures` only |

## F1 — DEFECT: `measures` do not exist on stage records; two sections put them there, and the plan's central locked-surface claim rests on it

`measures` occurs **exactly once** in
`contracts/schemas/evidence-envelope.v3.schema.json` — at line 397,
inside `properties.outcome`. It is `envelope.outcome.measures`: one
flat `array of string` per envelope.

Stage records are `properties.stages.items` with
`"additionalProperties": false` and exactly seventeen named properties:
`stage_id, name, kind, actor, verdict_kind, verdict, defects,
started_at, ended_at, attempts, format_repairs, execution_plane,
inputs, artifacts, digest_lineage, pre_invocation_failure,
model_invocations`. **`measures` is not among them, and
`additionalProperties: false` means it cannot be added without editing
a locked file.** `CompletedStageRecord` (`machine.rs:689-703`) has no
measures field either, so this is a Rust-struct fact as well as a
schema fact.

Two statements are therefore unimplementable as written:

- **§5.1 (line 398):** a `code` stage record "carrying base pin,
  touched-path summary, probe inventory, bar self-run results, and the
  continuity-ledger digest **as measures**."
- **§5.3 (line 492):** per-clause results, retry consumption, and
  `retried-pass` flags "recorded **as measures on the `test` stage
  record**."

And §9's generalization — "**Records** otherwise carry free-form
`measures` strings (open by schema — verified at
`...evidence-envelope.v3.schema.json:397`)" — is false for stage
records. The citation is real; the containing object is not a record.
That citation came from my own round-2 verification note, which
recorded "`:397`, open array of string" without recording what it hangs
off. **That is my error, and it is why this survived four rounds.** I
state it plainly because the workflow's Phase 0 rule binds the reviewer
first.

**Why this is material and not pedantry:**

1. The header claims the evidence-envelope schemas are kept **as
   frozen** and that "no `contracts/schemas/*` or `contracts/tests/*`
   edit is required for v2.0," and the Locked-surface impact section
   claims **exactly one** locked path is touched (the new ADR). Taken
   literally, §5.1 and §5.3 require a locked schema edit, which inverts
   the document's central constraint and widens the T3 authorization
   scope the operator is being asked to sign.
2. §5.3's per-clause record is the load-bearing one. It is what makes
   the QA verdict "deterministic *and its determinism auditable*," what
   surfaces `retried-pass` to merge sampling, and what backs the
   `bar.divergence` → bar-defect lane. Its specified home does not
   exist.
3. A ticket implementing §5.3 as written fails on first run.

**Remedy — the plan already contains it.** §4's discriminator is
specified correctly as "an **envelope** measure" with an
`:attempt-<N>` join key, and I verified that join is sound. Propagate
that pattern: all measures live in `outcome.measures`, and every
measure needing per-record attribution carries a stage-and-attempt
scoped key prefix (`bar.clause.<id>:test-attempt-<N>=…`,
`code.base-pin:attempt-<N>=…`). Then state the consequence explicitly
in §9: the envelope has **one** measure channel, it is flat, and key
prefixes are the only attribution mechanism — which is a constraint on
the measure vocabulary §9 enumerates, not a free-form string bag.

## Advisories

- **A1⁗ — the shipped verify-detail parser fails *open* under the new
  grammar.** `latest_passing_verify_report` (`resume.rs:734-739`) does
  `strip_prefix("verify-report.v1=")` and returns **the entire
  remainder** as the digest, with no delimiter handling and no
  digest-shape validation. Under E1's grammar the current reader yields
  `"<digest>,patch=<digest>"` — a corrupt digest, not an error, on a
  path §5 elsewhere calls fail-closed. §11 names `resume.rs` as a
  mandatory counterpart, so the ticket is atomic; but the ticket should
  state the two requirements explicitly: split on the first `,`, and
  **accept the pre-v2 form**, because §8's park-and-resume guarantees
  terminals escalated before the grammar lands are resumed after it.
- **A2⁗ — the `bar-met` hedge contradicts §11's packaging.** §5.3 says
  that "until the grammar lands," the conjunct is honestly only
  "highest verify attempt was a pass," acceptable for calibration.
  But §11 puts the grammar extension *inside* the machine ticket, which
  is platform work landing before the calibration workload. The
  transition window the hedge describes is empty. Either drop the hedge
  or state the window and what runs in it — as written, a reader cannot
  tell which `bar-met` §11's calibration workload is scored against,
  and §11's metrics table inherits the ambiguity.
- **A3⁗ — budget attribution for the re-check.** The re-check is a
  `review` stage record and will draw on `review.v0.json`'s
  `budget.cost_usd: 10.0`. §7 states a review-*dispatch* budget; it
  should also say whether the re-check's spend counts against the
  review stage's cost budget or is accounted separately, because §11's
  pre-registered $140 bound is the plan's headline falsifiable claim
  and the re-check is a net-new model dispatch per QA round.

## What stands between this and GO

One edit: relocate §5.1's and §5.3's measures to `outcome.measures`
with scoped key prefixes, and correct §9's "Records otherwise carry
free-form `measures` strings" to name `properties.outcome.measures`.
Reassert the locked-surface claim afterward — with the correction it is
true, which is the point. (Cosmetic, while you are in the file:
Appendix A is still titled "Rev 1 → Rev 2" but maps all five rounds.)

If Rev 6 does that and introduces no new material defect, the verdict
is **GO**. There is nothing else outstanding.

---

# Rev 4 — scoped re-review

**Mode:** scoped re-review (prior verdict: HOLD, 4 defects + 5
advisories). Prior findings verified for resolution; changed regions
(header, §4 failure path, §5 preamble + state-machine delta + diagram,
§5.2 inputs, §5.3 verdict, §7 budgets, §9, §10 R5, §11) reviewed for new
material defects; settled text left settled. ·
**Verdict: HOLD** — all 9 prior findings resolved, **3 new material
defects**, 3 advisories.

## Credit where it is due

D2 was the hard one and it was answered properly. §5's state-machine
delta is the paragraph this document has needed since Rev 1: it names
`machine.rs`, states the three shipped transitions correctly, derives
v1's dominant death mode from them, and then specifies the four changes
v2 needs (fix provenance carried through completion,
provenance-conditioned post-verify routing, re-scoped `review_holds`, a
re-check phase with its own bound). The diagram now carries the
`V -- "clean · QA-findings fix (never back through review)" --> Q`
edge, which is the whole design in one arrow. §11 names the file as the
largest single code change, prices it as platform work, and puts its
machine tests in its DoD. That is what a ticketable architecture
paragraph looks like.

The other three are also closed, and two of them are closed with better
reasoning than the critique supplied: §10 R5 doesn't just delete the
contradicting sentence, it explains *why* a ratified class split isn't
a discretionary subset carve-out; §9 now names verify's evidence
channel in full and draws the correct conclusion from it (no merge
predicate consumes it → the receipt must ride the test record). The
exhaustion-rate metric is now a failure verdict at parity standing with
the $140 bound, and §11 says in the open that parity is the only
unconditional cost promise — the uncomfortable sentence, printed.

Four rounds in, the document's argument is sound and its governance,
cost, continuity, and authority layers are done. All three findings
below are the same *class* as D2, one layer deeper: the design is
correct and the evidence plumbing under it does not yet exist. Two of
them are in the fixes for D1 and D3; one is in the header.

## Phase 0 — re-verification of this round's load-bearing claims

| Claim in Rev 4 | Source | Verdict |
|---|---|---|
| Shipped transitions as described in §5's delta (fix → verify, verify → review, test fail → fix, cumulative `review_holds`) | `machine.rs:583`, `:505-509`, `:586-615`, `:546-549` | ✅ accurate, all four |
| `verify` is deliberately not a stage record; rounds land as `checks.deterministic[]` `verify:attempt:<N>` with `verify-report.v1=<digest>` (§9) | `machine.rs:66-73`, `:925-945`; `engine.rs:1491-1498` | ✅ accurate |
| `test.v0.json` `max_loops` is the production QA round limit (§5.3, §5) | `wiring.rs:174-178` reads it into `LoopLimits` | ✅ accurate |
| Verify's counter is consecutive, true tail bounded by dollars (§7) | `machine.rs:508,519` | ✅ accurate — advisory A3 of round 3 adopted correctly |
| Review's shipped inputs `verify-report` / `prior-findings` / `fix-diff` retained (§5.2) | `contracts/stages/review.v0.json`; `stage_contracts.rs:315` | ✅ accurate |
| `measures` open by schema (§4, §9) | `evidence-envelope.v3.schema.json:397` | ✅ accurate |
| **The `bar-met` second conjunct is "computed mechanically by the bar runner" by matching the verify entry "against the publication digest under test" (§5.3)** | `verify-report.v1` body at `execution.rs:2608-2618`; check detail grammar at `machine.rs:925-945` | ❌ **no field in either carries a tree or patch digest** — E1 |
| **The re-check is "its own machine phase" whose outcomes "do not increment `review_holds`" (§4, §5, §7)** | `resume.rs:688-697`, `:621-625`; `StageNameV1` closed at `crates/contracts/src/lib.rs:608` | ❌ **the counter is reconstructed from stage records on every resume, by a second implementation the plan does not name** — E2 |
| **Header: "Amends ADR-0011 — one *additive* predicate proposed"** | the document itself: §5.4:492, §6:516, §11:744 | ❌ **no additive predicate appears anywhere in the body; three sections say the opposite** — E3 |

## Prior findings — disposition

**D1** ✅ resolved in wording and structure (§5.3 now carries one
definition, §6 and R5 inherit it) — but the conjunct it introduces is
not computable, which is E1. **D2** ✅ resolved, well. **D3** ✅
resolved in policy (infidelity rejects the amendment, returns to the
authoring fix round, two-strikes escalation, ≤ 1 per QA round) —
incomplete in its evidence home, which is E2. **D4** ✅ resolved.
Advisories **A1″–A5″** ✅ all adopted, including the two I expected to
be argued with.

## New material defects

### `DEFECT:` E1 — the verify receipt that defines `bar-met` cannot be computed from the evidence the plan names

§5.3's new definition is the right one: `bar-met` ⇔ all QA-class clauses
pass ∧ "the publication under test carries a passing verify record over
the same tree." The second conjunct is specified as mechanical: the bar
runner "reads the envelope's highest `verify:attempt:<N>`
deterministic-check entry (must be a pass carrying its
`verify-report.v1=<digest>` detail …) **and matches it against the
publication digest under test**."

There is nothing to match against. I read both halves of that evidence:

- The ledger entry is `{name: "verify:attempt:N", result, detail:
  Some("verify-report.v1=<digest>")}` (`machine.rs:925-945`). The
  detail carries the *report* digest and nothing else.
- The report body is `{schema_version, profile, verdict, commands,
  inventory_commands, guard_findings, mutation_commands, mutation,
  failure}` (`execution.rs:2608-2618`). **No patch digest, no tree
  digest, no publication digest.**

The QA side knows its publication (`machine.rs:429-432` — the test
dispatch's inputs are `patch` + `test-command`). The verify side records
no tree identity at all, so the match the conjunct is built on has no
operand. Note the engine already threads exactly this provenance on the
*failure* path — `transform_failed_verify_report(report_bytes,
verify_report_digest, patch_digest)` puts the patch digest inside the
derived finding (`transformer.rs:139-143`) — which is the proof that
the pass path's omission is an omission and not a design stance.

Drop the digest match and the conjunct degrades to "the highest verify
attempt was a pass," whose correctness then rests entirely on the
routing invariant from §5's delta — which the plan itself concedes
("guaranteed satisfiable because every fix round re-verifies before
anything downstream runs"). That is a reasonable design, but it is not
an independent receipt, and §5.3 sells it as one ("engine provenance,
builder-untouchable").

So the document must choose, and say which: record the patch digest in
the `verify:attempt:<N>` detail grammar or in the report body — a small
change, and `machine.rs`/stage-runner are both already open tickets — or
state plainly that the conjunct is an ordering assertion derived from
the state machine rather than a digest-matched receipt. What it cannot
do is claim a mechanical digest match while §5.0 and §9 simultaneously
promise that verify's contract and recording are untouched. The receipt
and the untouched recording are mutually exclusive.

### `DEFECT:` E2 — the re-scoped counters and the new fix provenance exist in one of the two places that implement them, and `resumed` is this plan's default continuity class

§5's delta re-scopes `review_holds` so the probe-fidelity re-check
doesn't increment it, and adds fix provenance as routing state. Both
changes are specified against `machine.rs`. But those counters are not
only held in the machine — they are **reconstructed from envelope
evidence on every resume**, by a second implementation in
`crates/orchestration/src/execution/resume.rs`, whose own doc comment
says it recovers "exactly the counters the machine carried when it
escalated, so the resumed dispatch keys continue the sequence"
(`:632-637`). `resume.rs` appears nowhere in §11's impact list.

Three concrete consequences, in rising order of severity:

1. **`review_holds` re-couples across a resume.** `resume.rs:689`
   computes `review_holds = verdict_count(StageNameV1::Review,
   StageVerdict::Hold)` — every Hold-verdict `review` record in the
   envelope. A re-check that lands as a `review` record with a Hold is
   counted here no matter what the machine's in-memory counter did, and
   three of them re-arm `review-hold-exhaustion` — the exact death v2
   exists to eliminate, reintroduced through the back door the plan
   didn't look at.
2. **A resumed fix can consume the wrong findings.**
   `resume.rs:621-625` hands the resumed fix the findings of the
   *highest-attempt* held review. A re-check recorded as a review
   attempt is, by construction, the highest one.
3. **Fix provenance survives nothing.** `FixResumePriors`
   (`machine.rs:128-141`) has exactly eight fields — `review_holds`,
   `test_fails`, `verify_fails`, and five attempt counters. There is no
   provenance field, because v1 never needed one. v2 routes on it. A
   take that parks mid-QA-loop and resumes therefore cannot know
   whether its next fix answers review findings or QA findings — and
   that is precisely the routing decision §5's delta is built on. §7
   makes checkpoint-and-park the standard ceiling behavior and §8 makes
   `resumed` **the day-one default continuity class**, so this is not
   an edge path; it is the normal one.

Underneath all three is an unanswered question the plan has to answer
anyway: **what stage name does a re-check record carry?**
`StageNameV1` is closed — `code`, `review`, `fix`, `test`
(`crates/contracts/src/lib.rs:608`) — so a new record name is
impossible without the locked schema edit this document is organized
around avoiding. That leaves two legal homes: a `review` record (the
trap above) or a non-stage channel. §9 already documents the right
precedent in detail — verify is "deliberately **not** a stage record"
and rides `checks.deterministic[]` — and the re-check needs the same
treatment, stated, plus the matching `resume.rs` reconstruction. The
plan puts the re-check's *measures* on the envelope and its findings in
the CAS, which is good, but a dispatched stage also produces a stage
record, and the document never says what that record is.

### `DEFECT:` E3 — the header requests authorization to amend ADR-0011 with a predicate the body nowhere proposes

The header's **Amends** line now reads: "ADR-0011 (merge policy — one
*additive* predicate proposed; the existing predicate set and evaluator
gates are retained unchanged, §5.4)."

§5.4 proposes no predicate. It says the opposite three times, and so do
two other sections: "No predicate is deleted or redefined" (§5.4),
"keeps ADR-0011's predicate set frozen" (§5.4), "Merge predicates +
evaluator gates | deterministic | **unchanged from ADR-0011**" (§6),
and §11's *Unchanged* list names "`crates/merge`
predicates/evaluator/record/revert." I grepped every occurrence of
"predicate" in the document; there is no additive predicate in it.

This is not a stray adjective. `docs/architecture/adr/*` is locked, the
**Amends** line is what defines this document's locked-surface
footprint, and §12.1 asks the operator for exactly one blocking thing —
a T3 authorization whose scope that line states. As written the
operator is asked to authorize an engine change that has no
specification, and a ticket writer reading the header has licence to
invent one. It is a one-line fix — most likely a leftover from the
draft where §5.3's verify receipt was going to be a predicate before it
became a `bar-met` conjunct — but it has to be the right one line,
because it is the line the operator signs.

## Advisories (not blocking)

1. **The five-dispatch review budget and the $6–10 cost line don't
   meet.** §7 now states the worst case honestly: 1 blocking round + 1
   verify-fix pass + ≤ 1 re-check per QA round = five dispatches under
   the review harness key. `contracts/stages/review.v0.json` budgets
   `cost_usd: 10.0` per dispatch, so the contract ceiling for that path
   is $50 against a $75 default sub-envelope, while §11's planning
   input for "review + fidelity re-checks" is $6–10 total. Ceilings
   aren't estimates and the §11 numbers are explicitly planning inputs,
   so this isn't a contradiction — but five dispatches is new in Rev 4
   and the cost line wasn't re-derived against it.
2. **"Before every republication" is now the wrong invariant** (§10
   R5). With provenance-conditioned routing, a QA-findings fix goes
   fix → verify → QA and never republishes through review. The
   guarantee the receipt needs is "a passing verify before every QA
   round," which is what §5's delta actually provides. One word.
3. **Name `resume.rs` in §11 even after E2 is fixed.** Whatever home
   the re-check gets, the resume lane reconstructs machine state from
   evidence, so every counter-semantics change in the machine ticket
   has a mandatory counterpart there. Right now the impact list implies
   the machine ticket is self-contained, and its DoD ("its machine
   tests are part of its DoD") would pass without touching the resume
   path at all.

## What stands between this and GO

1. Either record the tree binding verify currently omits, or restate
   the `bar-met` conjunct as the ordering assertion it actually is —
   and reconcile whichever you pick with §5.0/§9's "recording
   untouched" (E1).
2. Say what evidence record a probe-fidelity re-check produces, and
   extend the machine ticket to `resume.rs` so the re-scoped
   `review_holds` and the new fix provenance survive a resume — the
   state the plan's own default continuity class guarantees will
   happen (E2).
3. Fix the **Amends** line to match the body (E3).

All three are small, and none of them touches the design. E1 and E2 are
the same kind of finding as D2 was, which is a good sign rather than a
bad one: the document has been correct about *what the system should
do* since Rev 2, and each round has pushed the verification one layer
closer to the bytes. This round the layer was the evidence ledger and
the resume lane. There is one layer left below it, and it is thin.

---

# Rev 3 — scoped re-review

**Mode:** scoped re-review (prior verdict: HOLD, 5 defects + 5
advisories). Prior findings verified for resolution; changed regions
(§4, §5 preamble + diagram, §5.0, §5.4, §7, §9, §11) reviewed for new
material defects; settled text left settled. ·
**Verdict: HOLD** — all 10 prior findings resolved, **4 new material
defects**, 5 advisories. Three of the four are consequences of the N1
and N2 fixes; one is a consequence of the N5 fix.

## Credit where it is due

Every prior finding is genuinely closed, and two of them are closed
better than I asked for. N4 in particular: replacing an invented $90
threshold with a pre-registered non-negotiable bound plus a
calibration-derived operating threshold (`min($140, 1.25 × calibrated
mean)`), fixed in writing before validation dispatch, is the correct
experimental hygiene and is rarer in plans than it should be. N3's
"clause implementation is class-dependent — `dod`/`evidence` are
bar-runner-computed, never builder-authored, never amendable" is exactly
the right cut, stated in one sentence. N5's re-denomination to *per
dispatched session*, with the reasoning spelled out inline, shows the
metric was re-derived rather than patched. And §5.4's two wording
corrections (`review-stage-go` as "a recorded fact the chain asserts,
not a live gate"; `test-stage-pass` as the *final* test record) say the
unflattering thing plainly instead of burying it.

The document is now 744 lines and is, in its governance, cost, and
evidence layers, close to ticketable. The four defects below are all in
the *pipeline* layer, and they share one root cause: §5.0 added `verify`
to the prose inventory without reconciling the design against the state
machine that actually sequences these stages. I read that machine for
this round. It does not do what this document says it does.

## Phase 0 — re-verification of this round's load-bearing claims

| Claim in Rev 3 | Source | Verdict |
|---|---|---|
| Five execution stages `code`/`verify`/`review`/`fix`/`test` (§5) | `crates/stage-runner/src/execution.rs:453`; `crates/orchestration/src/execution/machine.rs:38-47` | ✅ accurate |
| `verify` keeps `kind: deterministic`, `hold → fix`, `max_loops: 3` (§5.0) | `contracts/stages/verify.v0.json` | ✅ accurate; but see A3 — the counter is *consecutive*, not cumulative (`machine.rs:508,519`) |
| `verify`'s evidence recording is untouched (§9) | `machine.rs:66-73` (`name_v1()` → `None` for Verify); `crates/orchestration/src/execution/engine.rs:1491-1498` ("verify never masquerades as a frozen-vocabulary stage record") | ✅ accurate, and more consequential than stated — see D3 |
| `measures` open by schema at `evidence-envelope.v3.schema.json:397` | that file | ✅ accurate (re-verified, cited line is right) |
| Nine T2 predicates, none deleted or redefined (§5.4) | `config/merge-bars.v1.toml` | ✅ accurate |
| `test-stage-pass` = final `test` record; `review-stage-go` 100%-passing (§5.4) | `crates/merge/src/record.rs:164-167` | ✅ accurate |
| `cold` → `tooling-defect` exception kind (§8) | `evidence-envelope.v3.schema.json` policy.exceptions enum | ✅ accurate |
| "Nothing in §5 requires a schema, contracts-crate, or harness-loader change" | `crates/contracts/tests/stage_contracts.rs` is in the contracts crate; `machine.rs` transitions | ❌ **false twice** — see D2 and A2 |
| Review's specified input set (§5.2) | `contracts/stages/review.v0.json` inputs; `stage_contracts.rs:315` | ⚠️ omits three shipped, test-asserted inputs — A1 |
| QA "Rounds: default 3" (§5.3) | `contracts/stages/test.v0.json` `max_loops: 2`, read into `LoopLimits` at `machine.rs` via `wiring.rs:167-183` | ⚠️ a one-line contract edit, but §11 names that file only for "test's bar-runner role" |

## Prior findings — disposition

**N1** ✅ resolved (§5.0 exists, `dod` placed, loop budgeted, ADR-0013
machinery explicitly kept) — but the fix is incomplete in a way that
produces D1 and D2. **N2** ✅ resolved in principle (§4's post-review
amendment re-check) — incomplete, see D3. **N3** ✅ resolved cleanly.
**N4** ✅ resolved, well. **N5** ✅ resolved, then partly undone by the
exclusion clause — see D4. Advisories **A1′–A5′** ✅ all adopted.

## New material defects

### `DEFECT:` D1 — `bar-met` is defined two incompatible ways in the same document, and the self-critique entry that governs it now argues against the design

§4 relocates the `dod` clause class: it "executes where it executes
today: in the deterministic `verify` stage (§5.0), **not re-run by QA**."
§5.0 repeats it: QA "runs the remaining clause classes (`functional`,
`invariant`, `evidence`) in the cleanroom; it does not duplicate
verify's work."

§5.3, unchanged from Rev 2, then defines the verdict as: "execute
**every ratified clause** … `bar-met` ⇔ **all clauses** pass within
declared retry bounds." §6 keeps QA as "final arbiter of product
acceptance." And §10 R5 — also unchanged — defends the cost model with
"`dod` subset re-runs stay forbidden (**partial bars reintroduce
discretion**)," which is now an argument against the design above it,
because QA runs a partial bar every round, by construction.

`bar-met` is the definition the merge lane, the authority table, and
Appendix A's D3 row ("QA *is* the test stage so `test-stage-pass` =
bar-met") all rest on. It cannot have two values. This is not a typo:
the N1 fix changed where a clause class executes without propagating
the consequence to the three places that define what acceptance means.

The honest formulation is available and short: `bar-met` ⇔ all
QA-class clauses pass **and** the publication carries a passing verify
record over the same tree. That second conjunct is not currently
expressible — which is D2 and D3's territory.

### `DEFECT:` D2 — the pipeline this document specifies is not the pipeline the engine executes, and the delta is precisely v2's headline fix

This is the big one. §5 asserts: "v2 uses the **existing execution
loop's five stages** … with changed stage *contracts*, not changed
stage *names* or count. … Nothing in this section requires a schema,
contracts-crate, or harness-loader change." §11's by-file impact list
names the planner contract, two config cells, three stage-contract
JSONs, the conformance test, stage-runner, orchestration
*program-dispatch*, and the dashboard.

It does not name `crates/orchestration/src/execution/machine.rs`. That
file owns stage sequencing and the loop counters, and its shipped
transitions are:

- `machine.rs:583` — fix completion dispatches **`Verify`**,
  unconditionally. ("the deterministic green-and-clean gate between
  **every** builder output (code or fix) and the reviewer,"
  `machine.rs:43-46`.)
- `machine.rs:505-509` — a passing verify dispatches **`Review`**,
  unconditionally. (`machine.rs:405` — "review dispatch follows a
  passing verify.")
- `machine.rs:586-615` — a failing test transforms the report into
  findings and routes to **`Fix`**.
- `machine.rs:546-549` — each review `Hold` increments `review_holds`,
  a **cumulative** counter against `review_max_loops` (3), never reset.

Compose them: every QA failure round goes fix → verify → **review** →
test. In the engine as it stands, a QA round costs a full review round,
and every review round can hold, and holds accumulate toward a terminal
`review-hold-exhaustion`. That is not an incidental detail — it is the
mechanical explanation of the post-mortem's dominant number (7/8 deaths
at review-hold-exhaustion), and it is the exact pathology §5.2 exists to
kill.

Therefore v2's load-bearing structural change — one blocking review
round, with QA failures returning to fix and back to **QA** — requires
new transitions, new routing state (the machine must know whether a fix
answered review findings or QA findings; today that provenance is
distinguished only *before* the fix, as `AwaitFindings` vs
`AwaitVerifyFindings`, and is discarded when fix completes at
`machine.rs:577-583`), and new counter semantics for `review_holds`. It
is the single largest code change in the proposal and
it appears in no impact list, no ticket seam, and no cost line. Worse,
§5's claim that only stage *contracts* change actively asserts the
opposite, so a ticket cut faithfully from this document would wire
contract edits and discover at integration that the machine still routes
fix → verify → review.

The diagram is where the omission hid. Trace its edges: `FX` has exactly
two outgoing arrows — to `V` ("re-verify") and to `VF` ("republish
(re-verify first)"). `Q` routes clause failures to `FX`. **There is no
edge from `FX` back to `Q`.** The loop that runs up to three times per
feature, the one whose cost and convergence the §11 metrics score, is
undrawn — and in the engine, the path that does exist from `FX` leads
back through `R`.

Two further consequences the document should state once D2 is fixed:
(a) QA's "default 3 rounds" exceeds `contracts/stages/test.v0.json`'s
`max_loops: 2`, which production reads into the machine's `LoopLimits`
at `wiring.rs:167-183` — a one-line edit, but §11 currently names that
file only for "test's bar-runner role"; (b) if fix no longer routes through
review, the shipped scoped-re-review wiring (`prior-findings` +
`fix-diff`, asserted at `stage_contracts.rs:315`) needs an explicit
statement about which loop still uses it.

### `DEFECT:` D3 — the fidelity re-check that closes N2 has no defined failure outcome, and no evidentiary home

§4 now says a post-review probe amendment "re-opens a scoped fidelity
re-check before the next QA round … probe-fidelity findings only," and
specifies what happens if the re-check "is unavailable or refuses" (the
take drops to mandatory human merge review).

It never says what happens when the re-check **finds infidelity** —
which is the only outcome the control exists to produce. The three
candidates are each blocked by text elsewhere in the document: it cannot
be a blocking review finding (§5.2 bounds review to one blocking round,
and the verify-fix pass is explicitly a closed finding set with "no new
blocking findings"); it cannot be non-blocking (§5.2 auto-ledgers
non-blocking findings for the *next ratification cycle*, meaning the
unfaithful probe executes in this feature's QA verdict — exactly the
hole N2 was raised to close); and escalation is not stated. A control
whose success path is specified and whose failure path is not is not yet
a control.

Mechanically it is also homeless. A re-check is a `review`-stage
dispatch, so: it can only be dispatched after a passing verify
(`machine.rs:405`, `resume.rs:704-706`); its verdict vocabulary is Go/Hold, where Hold
increments the cumulative `review_holds` against a limit of 3
(`machine.rs:546-549`); and §7 permits up to 1 blocking round + 1
verify-fix pass + one re-check per QA round = **5** review dispatches
against `review.v0.json`'s `max_loops: 3`. Meanwhile its *evidence* has
nowhere to live that merge can see: §9 waves at "`verify`'s evidence
representation is whatever it is in v1 today," which I verified means
`envelope.checks.deterministic[]` entries named `verify:attempt:N` with
detail `verify-report.v1=<digest>` (built at `machine.rs:925-945`, read
at `resume.rs:639-660` and `:702-730`, asserted never to be a stage
record at `engine.rs:1491-1498`) — a structure **no merge predicate
consumes**, and `verify-report.v1` has no JSON Schema at all (it is an
`artifact_ref` name only, same status as the `review-findings.v1` the
document is scrupulous about elsewhere).

So the whole deterministic acceptance class — `dod`, now the bar's
largest clause class — is recorded in a side channel that no gate reads,
and the §4 control layered on top of it inherits the same problem. §5.4
already proves the authors know a changed tree invalidates a `dod` run
("base drift triggers automatic rebase + `dod`-clause re-run"); the same
reasoning applied to the plan's *own* fix rounds is what D1's missing
conjunct needs.

### `DEFECT:` D4 — the headline success metric now excludes v1's dominant failure class

The N5 fix is right: stall-shaped interventions are counted per
dispatched session, with the reasoning stated inline. But the same
revision added an exclusion — "excluding by-design sampling **and
loop-bound exhaustion escalations**" — and moved exhaustions into a
companion row that is "counted per dispatched session and reported,"
with a >20% rate meaning "the bounds or the bars are mis-set and v2.1
must address which."

v1's measured dominant failure was loop-bound exhaustion: 7/8 of deaths
were review-hold-exhaustion, a terminal escalation emitted at
`machine.rs:549-558`. Rev 3's success table therefore scores zero
tolerance on everything **except** the failure mode that motivated the
redesign, and scores that one as a reporting obligation deferred to
v2.1. v2 can post a perfect headline metric while reproducing v1's
exact pathology at a 20% rate — and a plan whose acceptance criteria
cannot be falsified by the failure it was convened to fix has a hole in
its acceptance criteria, not merely in its rhetoric.

The fix is one word, not a redesign: make the >20% exhaustion rate a
**failure verdict** on the validation workload, the same way $140 is a
failure verdict on cost. The document already demonstrates it knows how
to write that sentence.

## Advisories (not blocking)

1. **§5.2's specified review input set drops three shipped inputs.**
   `contracts/stages/review.v0.json` carries `prior-findings`
   (`review-findings.v1`), `fix-diff` (`patch-diff.v1`), and
   `verify-report` (`verify-report.v1`); `stage_contracts.rs:315`
   asserts the first two by name. §5.2's "Input set (specified)" lists
   five items and none of these. The conformance test will catch it
   (§11 says so, to its credit), but the enumerated list reads as a
   replacement set, and the `prior-findings`/`fix-diff` pair *is* the
   shipped implementation of §5.2's own closed-finding-set re-pass.
2. **§5 contradicts itself within one paragraph.** "Nothing in this
   section requires a schema, contracts-crate, or harness-loader
   change" is followed three sentences later by a parenthetical naming
   `crates/contracts/tests/stage_contracts.rs`, which is in the
   contracts crate. Say "no schema, stage-enum, or harness-loader
   change" and the sentence becomes true.
3. **verify's `max_loops: 3` is consecutive, not cumulative.**
   `machine.rs:508` resets `verify_fails = 0` on every pass, and the
   escalation string at `:519` reads "failed N **consecutive** times." §7 and
   the §11 cost inputs treat it as a flat budget of three; the real
   worst case is unbounded verify rounds interleaved with passes, which
   matters once §7 is also budgeting fix rounds at $6 each.
4. **Name verify's evidence channel in §9.** "Whatever it is in v1
   today" is accurate but now load-bearing, because a bar clause class
   lives there. One sentence —
   `envelope.checks.deterministic[] = verify:attempt:N`, detail
   `verify-report.v1=<digest>`, deliberately not a stage record — would
   let a ticket writer reason about it, and would surface D1's missing
   conjunct on its own.
5. **The only unconditional cost promise is parity.** The pre-registered
   bound is $140 = v1's measured unit cost, so a v2 that costs exactly
   what the system it replaces costs passes its one non-negotiable
   gate; everything tighter is set after calibration, on a workload the
   document itself calls contaminated by hindsight. This is defensible
   and far better than Rev 2 — but say it in the open, because the
   redesign was convened by a cost overrun.

## What stands between this and GO

1. One sentence defining `bar-met` across §4/§5.3/§6/R5 (D1).
2. A correct pipeline: the QA→fix→QA return path drawn and specified,
   the re-verify obligation stated, and
   `crates/orchestration/src/execution/machine.rs` named in §11 with its
   new transitions, phase, and counter semantics — including QA's round
   limit and the review-dispatch budget (D2).
3. The fidelity re-check's failure path, bound, and evidence location
   (D3).
4. One word in the §11 exhaustion row: failure verdict, not report (D4).

None of these is a redesign. Three are propagation failures from fixes
that were themselves correct, and the fourth is a single metric
qualifier. The governance, cost, evidence, and continuity layers of this
document are done. The pipeline layer has not yet been checked against
the state machine it proposes to reuse — and that machine is where v1
died.

---

# Rev 2 — scoped re-review

**Mode:** scoped re-review (prior verdict: HOLD, 17 defects). Prior
findings verified for resolution; changed regions reviewed for new
material defects; unchanged text left settled. ·
**Verdict: HOLD** — all 17 prior defects resolved, **5 new material
defects introduced by the revision**, 5 advisories.

## Credit where it is due

This is a serious revision, not a patch. Rev 1's three structural
killers were dissolved rather than argued with: reusing the frozen stage
enum instead of demanding schema edits, reverting to gap #106's recorded
declaration-fidelity fix instead of inventing a vacuous predicate, and
retaining the n=1 honesty bound in writing instead of quietly needing it
gone. The intent/probe split is the right shape. The `resumed`-continuity
kill criterion and the calibration/validation workload split are the two
most honest paragraphs in the document. The locked-surface footprint is
now one new ADR, and I verified that claim rather than accepting it.

Then the revision introduced five new ways to lose.

## Phase 0 — re-verification of the revision's new load-bearing claims

| Rev 2 claim | Verified against | Result |
|---|---|---|
| `measures` is an open string array; no schema edit needed | `contracts/schemas/evidence-envelope.v3.schema.json:397` | **Accurate**, line citation included |
| v2 fits the frozen stage enum (`code`/`review`/`fix`/`test`) | `crates/contracts/src/lib.rs:608-629` | Accurate **but incomplete — see N1** |
| Bar ratification rides `program-evidence.v0` without a schema edit | `contracts/schemas/program-evidence.v0.schema.json` → `approvals[].gate` is a free-form string, `approved_digest` a generic digest | **Accurate** |
| `cold` continuity can fail `no-policy-exceptions` | exceptions `kind` enum includes `other`/`tooling-defect`; `record.rs` collects all exception kinds | **Accurate** — and it does *not* reset the ratchet window (`ratchet.rs:150-191` keys on a `merge.policy_violation` measure, not on envelope exceptions), so the gate parks the take without poisoning the trailing window. Correct by accident or design; either way it holds. |
| All T2 predicates retained unchanged | `config/merge-bars.v1.toml` T2 cell, `crates/merge/src/predicates.rs` | Accurate — **but the cell has nine, not "six" (A1)** |
| `test` is agentless; harness keys `code`/`review`/`fix` suffice | `config/harness.v1.toml` | Accurate |
| Nothing requires a contracts-crate change | `crates/stage-runner/src/execution.rs:453-465`, `contracts/stages/verify.v0.json`, `crates/contracts/tests/stage_contracts.rs:160-178` | **False — see N1, A2** |
| gap #111 fix adopted (seams, ancestor check, amend-edge) | ledger #111 "Fix direction" | **Accurate, verbatim** |
| Cost model derivation | plan §11 internal arithmetic vs. its own cited v1 range | **Does not reconcile — see N4** |

## Prior defects — disposition verified

D1 ✅ (footprint reduced to one ADR; verified no schema edit is forced) ·
D2 ✅ · D3 ✅ (review now ends `go` or escalates; `test-stage-pass` = the
bar run) · D4 ✅ (gates retained in writing, targets re-based) ·
D5 ✅ (ledger fix adopted; stale premise corrected in §1's F4 row) ·
D6 ✅ (reclassified procedural, decision surfaced as §12 Q2) ·
D7 ✅ (intent/probe split) · D8 ✅ (`resumed` declared the default, with a
kill criterion) · D9 ✅ (P1 reworded to accountability; #111 adopted) ·
D10 ✅ (product-semantic lane added) · D11 ✅ (retries recorded and
surfaced) · D12 ✅ (re-sourced with a correction note) · D13 ✅
(two-workload split) · D14 ✅ (cost model exists — its arithmetic is N4) ·
D15 ✅ (Q3 closed: serial) · D16 ✅ · D17 ✅ (checkpoint-and-park).

No prior defect is restated. Everything below is new, and every item sits
in text Rev 2 changed.

## New material defects

`DEFECT: the stage inventory omits the verify stage — the stage that
already owns what §4 assigns to dod clauses.` §5 states the v2 execution
vocabulary
is "`code`, `review`, `fix`, `test`" and concludes "nothing in this
section requires a schema, contracts-crate, or harness-loader change."
The execution loop has **five** stages:
`crates/stage-runner/src/execution.rs:453` — `enum ExecStage { Code,
Verify, Review, Fix, Test }`. `verify` is a real, deterministic,
contract-bearing stage (`contracts/stages/verify.v0.json`: `kind:
deterministic`, inputs `verify-command.v1` + `harness-spec.v1`, output
`verify-report.v1`, **`verdict_spec: {route_on_hold: fix, max_loops:
3}`**), and `execution.rs:1586-1600` shows it is the stage that executes
the verification profile plus inventory runs, guard findings, and
cargo-mutants runs — i.e. ADR-0013's entire mechanical core. Three
consequences the plan does not address:
(a) §4 makes `dod` "a digest reference to the repository's verification
profile," which is precisely what `verify` already runs — so either
`dod` clauses execute in `verify` (and the plan's stage inventory is
wrong) or they move into `test` (and that *is* a contracts-crate,
stage-contract, and `ExecStage` change, contradicting §5 and absent from
§11);
(b) §7's loop-bound table (review 1+1, QA 3) silently omits `verify`'s
own `max_loops: 3` hold→fix routing — a third fix loop in the lifecycle,
unbudgeted in both the bound table and the §11 cost model;
(c) the mutation/inventory/guard machinery ADR-0013 owns is neither kept
nor retired anywhere in the document, even though the header claims
ADR-0013 is "referenced … not amended in substance."

`DEFECT: the acceptance test is mutable by the party under test, after
its only independent check.` §4's "Probe repair after review" permits the
fix round to amend probes, and review's probe-fidelity pass — the single
named discretionary control in the whole acceptance path (P3, R8) — has
already been spent by then. The controls listed for the amended probe are
a `bar.probe-amended` measure and visibility to T2 sampling, i.e. a
**10% chance** of a human looking. So ~90% of merges may carry acceptance
probes that no independent gate ever examined, and the pressure to weaken
them peaks exactly where the lane is used: QA rounds 2 and 3, with a
session approaching its sub-envelope. §10 R2's mitigation cites the
fidelity pass that structurally precedes the amendment. The design makes
QA "the final arbiter of product acceptance" and then lets the builder
edit what QA executes. Cheap fix, consistent with the rest of the design:
a probe amendment re-opens a *scoped* fidelity re-check (diff-sized,
basis-pinned to the intent, probe-fidelity findings only — not a second
general review round), or the take drops to mandatory sampling.
Either closes it; silence does not.

`DEFECT: surface containment is demoted from an engine-computed control to
a builder-authored, builder-amendable probe.` §5.4 moves the
publication-paths ⊆ ratified-surface check out of the predicate set and
into a bar `evidence` clause, on the reasoning that it "gates acceptance
where it is cheap to iterate." But §4 defines a probe as "authored by the
build session" and names "the artifact probe" as one of the three probe
kinds — so on the document's own definitions, the builder writes the
check that polices the builder's path discipline, and can then amend it
under the lane in N2. That is strictly weaker than what Rev 2 correctly
restored elsewhere (the engine-computed tier-rank `path-agreement`), and
it is the one clause whose correctness cannot depend on the party being
measured. One sentence fixes it: `evidence`-class surface containment is
computed by the bar runner from (publication, pinned base, ratified
surface digest), is not builder-authored, and is not amendable. As
written, the plan does not say that, and the only reading consistent with
§4 is the wrong one.

`DEFECT: the cost threshold is fixed before the workload that exists to
calibrate it, from an estimate its own citations contradict.` §11 derives
$50/session from "code $20 + review $6 + 3 fix rounds $18 + QA compute,"
while the same paragraph reports v1 takes ran "$5–15 of model spend" for
a **sub-ticket** and normalizes a feature at ~3 sub-tickets. A v2 `code`
stage does ≥3× a sub-ticket's scope *plus* authors one probe per intent
*plus* carries a feature-wide context — so the cited range puts it at
$15–45, not $20. At the upper end the session is ~$75 and, at the plan's
own ≥80% merge rate (a 1.25× waste multiplier), ~$94 per merged feature —
through the **≤$90** threshold that §11 scores as a success criterion.
The methodological defect is the real one: §11 explicitly designates the
calibration workload to "calibrate the cost model," then fixes the
threshold *before* running it and scores it on the validation workload.
Set the threshold from calibration, in writing, before validation starts —
or state the pre-registered number and accept that missing it is a v2
failure verdict rather than a model-tuning exercise.

`DEFECT: the F3 success metric excludes the failure class Rev 2 newly
creates.` §11: "Stall-shaped operator interventions (parks/holds/wedges…)
— **0 per merged feature**." §5.2 introduces a path Rev 1 did not have:
if the verify-fix pass leaves cited findings unresolved, the take
"escalates to the operator" instead of proceeding. That is v1's
`review-hold-exhaustion` (7 of 8 escalations) reached *faster*, because
blocking rounds went 3 → 1. Features that die there never become merged
features, so their stalls never enter the metric's denominator: v1's
dominant failure mode would score **zero stalls per merged feature**. The
"≥80% of sessions reach merge" row catches some of this, but the metric
that validates P5 and closes F3 must count stall-shaped interventions per
**dispatched session**, not per merged feature. Denominator discipline is
the whole reason the post-mortem is credible; the success table should
meet the same bar.

## Advisories

- **"All six T2 predicates retained as-is" — then nine are listed.** The
  `execution-loop.T2` cell in `config/merge-bars.v1.toml` requires nine:
  `terminal-outcome-accepted`, `result-tree-bound`, `chain-verified`,
  `publication-digest-agreement`, `no-policy-exceptions`,
  `test-stage-pass`, `review-stage-go`, `review-independent-of-code`,
  `budget-compliance`. The list is right; the word "six" is wrong. In the
  section whose job is predicate reconciliation, get the count right.
- **§11's by-file impact list omits the stage contracts and their
  conformance test.** v2 changes review's input set, its blocking-round
  bound, and the test stage's role — all declared in
  `contracts/stages/{review,test,fix}.v0.json` (unlocked), and all
  asserted by `crates/contracts/tests/stage_contracts.rs`, which pins the
  exact contract file set (`:160-178`) and review's wiring (`:296-310`).
  The list's stated purpose is "by file, so tickets can be cut"; a ticket
  cut from it fails `cargo test --workspace` on first run. Cheap to fix,
  cheaper to name now.
- **`review-stage-go` is now a tautology.** §5.2 makes review end `go` or
  escalate before merge evaluation, so the predicate is satisfied on 100%
  of takes that reach the engine. That is harmless — but §5.4 cites it as
  a control that is "meaningful and not 100%-firing," which is backwards:
  it is 100%-*passing*. It is a recorded fact, not a gate. Say so.
- **"`test-stage-pass` = bar-met" is true only of the last round.**
  `record.rs`'s `has_stage` is an `any` over stage records, so a passing
  QA round after failing ones satisfies the predicate — which is what you
  want, but the equivalence should read "the final `test` stage record."
- **§8's `cold` gate works; say *how* it works.** The mechanism is a
  recorded policy exception failing `no-policy-exceptions`. The exception
  `kind` enum is closed (`budget-overshoot`, `policy-waiver`,
  `manual-override`, `tooling-defect`, `other`), so the ticket needs to
  name which kind a cold fix round records — `tooling-defect` is the
  honest one — or an implementer will reach for `other` and the audit
  class will be useless.

## What stands between this and GO

Four of the five new defects are one-paragraph fixes: name `verify` and
place `dod` execution in it (with its loop bound in §7 and its cost in
§11); re-open a scoped fidelity check on probe amendment; declare
surface containment engine-computed and non-amendable; re-denominate the
stall metric per dispatched session. The fifth is a decision, not an
edit: set the cost threshold from calibration or pre-register it and own
the verdict.

The architecture is sound now. What remains is that Rev 2, in closing
Rev 1's holes, quietly handed the builder two things the design says it
must not have — the ability to edit the test it is graded by, and the job
of checking its own path discipline — and wrote a scoreboard that cannot
see its most likely loss.

**Rev 2 verdict: HOLD** — 5 material defects, 5 advisories. No prior
defect restated; all 17 resolved.

---

---

# Rev 1 — full review (archived)

**Subject:** `docs/architecture/execution-v2-coherent-sessions.md` (draft,
2026-12-15) · **Basis:** `docs/reports/post-mortem-2026-12-15.md`,
`docs/enterprise-gap-ledger.md` (#86–#115), the merge engine, the evidence
schemas, and the harness registry as they exist in this tree ·
**Mode:** full review (first review) · **Verdict: HOLD**

---

## Phase 0 — what was verified before any finding was written

Every claim below was read from source, not recalled:

| Claim in the plan | Verified against | Result |
|---|---|---|
| `path-agreement` semantics | `crates/merge/src/engine.rs:246`, `crates/merge/src/predicates.rs:34,97` | **Plan is wrong about what it does** |
| `path-agreement` is live and firing | `config/merge-bars.v1.toml` T2 cell | **Already removed from T2 on 2026-12-14** |
| `review-independent-of-code` retained | `crates/merge/src/record.rs:176-200` | Accurate |
| reference-architecture requirement **F4** at §2 | `docs/architecture/reference-architecture.md:33` | Accurate citation |
| `review-findings.v1` is schema-validated | `contracts/stages/review.v0.json`, `contracts/schemas/` | **No such schema exists** |
| Evidence schemas "extended, not broken" | `contracts/schemas/evidence-envelope.v3.schema.json:12-23` | **Closed enum; extension = locked-file edit** |
| Stage vocabulary is open | `crates/contracts/src/lib.rs:608-629` | **Closed `string_enum!`, `is_execution` hardcodes 4 names** |
| Harness can host a durable session | `config/harness.v1.toml` (keys: `code`, `review`, `fix`) | **Unknown stage names refused at load** |
| `live` continuity exists | `crates/stage-runner/src/adapters.rs:279-313,1179-1189` | **Only `resumed` exists, as a prompt note** |
| Auto-perform merge is available | `crates/merge/src/evaluator.rs:200-255`, `crates/merge/src/revert.rs:1-13` | **Blocked by Gate 1 / Gate 2** |
| Ruling #3 pre-approved grants | `docs/operations/operator-rulings.md:48` | Accurate |
| Gap #106 "proper fix" | `docs/enterprise-gap-ledger.md:925-930` | **Ledger prescribes the opposite fix** |
| `.lockedfiles` collisions | `.lockedfiles` | **Four globs hit, zero approvals noted** |
| "16/19 tier-raises" | post-mortem + ledger, full text | **Figure appears in neither** |

---

## The one-paragraph version

This is a well-written document that correctly diagnoses v1 and then
proposes a v2 that **the current codebase physically cannot run**. The
stage vocabulary is a closed Rust enum mirrored by a closed JSON Schema
enum in a locked directory; the harness registry refuses unknown stage
names at load; the merge evaluator caps production-source autonomy at
`sampled` "however the bar file is edited"; and three of the six required
merge predicates are defined in terms of stages v2 deletes. The plan's
§11 says the merge engine core and evidence schemas are *kept*. They
cannot be. Worse, the plan's headline fix — the frozen, digest-pinned,
append-only evidence bar authored pre-build by the same planner LLM the
post-mortem indicts — is **F5 rebuilt with a stronger freeze**, and its
only escape hatch is an operator amendment, i.e. a park. v2 does not
remove the human from the loop; it moves the human from the end of the
loop to the front of it and calls that autonomy.

---

## Material defects

`DEFECT: locked-file collision with no recorded authorization.` The plan
amends ADR-0011, ADR-0012, ADR-0013 (`docs/architecture/adr/*`), requires
new evidence record types (`contracts/schemas/*`), and would break the
schema-invariant suites (`contracts/tests/*`). All three globs are in
`.lockedfiles`. ADR-0013's own header records the pattern the plan omits:
"file created 2026-12-08 **under explicit operator T3 authorization**."
This document records none. Until a T3 authorization line is in the
header naming the exact globs, every downstream ticket derived from this
plan is unexecutable on contact with the lock.

`DEFECT: the stage vocabulary is closed, and v2's stages do not exist in
it.` `crates/contracts/src/lib.rs:608` defines `string_enum!(StageNameV1
{ intake-classify, context-snapshot, architect, critique, revise,
happy-gate, tickets, code, review, fix, test })`, and
`StageNameV1::is_execution` hardcodes `Code | Review | Fix | Test`. The
same closed list is re-asserted at `contracts/schemas/evidence-envelope.v3
.schema.json:12-23`. §9's record list (`session-dispatched`,
`session-build`, `fix-round`, `qa-verdict`, `bar-ratified`) is therefore
unrepresentable, and §11's "Kept: evidence store + schemas (extended, not
broken)" is false as written. Separately, `config/harness.v1.toml`
documents that "Unknown stages or harness values are **refused at load,
before any provisioning**" — a QA or session stage cannot even be
dispatched. The plan's migration section does not name a single one of
these edits.

`DEFECT: v2 reproduces F4 exactly — three predicates will fire on 100% of
traffic.` `config/merge-bars.v1.toml` requires `test-stage-pass` at T1+
and `review-stage-go` at T2+. `crates/merge/src/record.rs` derives them by
`has_stage(envelope, StageNameV1::Test, Pass)` and `has_stage(envelope,
StageNameV1::Review, Go)`. v2 deletes the deterministic `test` stage (bar
clauses subsume it) and explicitly lets a take proceed to QA with review's
blocking authority "spent" — i.e. not `go`. `crates/merge/src/evaluator.rs
:252` then applies: "Any unmet predicate parks the result whatever the
autonomy." §5.4 reconciles exactly one predicate (`path-agreement`) and
is silent on the rest. The plan's own P4 — "No gate may fire on 100% of
traffic and remain a gate" — is violated by the plan on day one.

`DEFECT: autonomous merge-perform is blocked by governance the plan claims
to keep.` §5.4 ("auto-performs the merge") and §6 (humans only for
tier-raised/release-lane/predicate failure) omit two gates that are in the
engine today. Gate 1, `crates/merge/src/evaluator.rs:204-218`: T2 is
capped at `sampled` "**however the bar file is edited**" — and all
production source classifies T2. `sampled` carries the 10% human-sampling
floor. Gate 2, `:222-228` + `crates/merge/src/revert.rs`: if
`revert::self_check()` (a real merge + real revert in a throwaway repo)
is not green, **every cell** falls back to mandatory human review. So the
§11 target "merges needing human verdict ≤ 1/10" is, at best, exactly the
sampling floor with zero headroom for tier-raises, and at worst
unreachable. Either v2 intends to remove the n=1 honesty bound — a
governance change the document states it is *not* making ("It does not
change the governance shell") — or the target is arithmetic fiction.
Choose one, in writing.

`DEFECT: the redefined path-agreement is vacuous and discards the control
it replaces.` Today the predicate is `tier::rank(actual.tier) <=
tier::rank(declared_tier)` (`crates/merge/src/engine.rs:246`): it detects
a take touching *higher-risk* paths than it declared. §5.4 redefines it as
"touched paths ⊆ ratified deliverable surface," and **nothing in §3 or §4
bounds the breadth of a declared surface**. A ticket that ratifies
`src/**` passes trivially, forever. A surface containing a T3 path passes
while the tier comparison that would have caught it no longer exists. The
plan has swapped a gate that fired on 100% for one that fires on 0%, which
is the same defect with the sign flipped. The ledger's recorded proper fix
(`docs/enterprise-gap-ledger.md:925-930`) is explicitly "a **planner
prompt/contract change, not an engine change**" — declare deliverable
paths and the existing predicate becomes meaningful. v2 cites #106 as
justification for doing precisely what #106 says not to do, and never
mentions that the operator already removed the predicate from the T2 cell
on 2026-12-14 (documented in `config/merge-bars.v1.toml`). The premise is
stale and the remedy is backwards.

`DEFECT: §5.2 asserts schema enforcement that does not exist.`
"`review-findings.v1` requires a `basis_ref` for `blocking: true`,
schema-validated at append time." `review-findings.v1` is an
**artifact_ref string** in `contracts/stages/review.v0.json`'s `inputs`
and `expected_outputs`. There is no `review-findings` schema in
`contracts/schemas/` and nothing validates finding shape at append time.
Writing one lands in a locked directory (see defect 1). The word
"enforced structurally" is doing load-bearing work for machinery that
has not been designed, costed, or authorized.

`DEFECT: the frozen evidence bar is F5 with a harder freeze.` §4 requires
`functional` clauses — scripted end-to-end drivers asserting observable
behavior through a running product — to be authored **before the build**,
pinned by digest, ratified by a human, and append-only ("never edit or
remove"). These clauses must name routes, selectors, ports, and fixtures
of code that does not exist yet. Any legitimate implementation divergence
makes a ratified clause unsatisfiable, and the document's only exit is an
operator bar amendment — which is a park wearing a new noun. §10 R1
contemplates only a *weak* bar; the far likelier failure is a *wrong*
bar, and it is unaddressed. The author of these clauses is the same
planner that invented an unratified spend ceiling (#99) and declares DAG
independence it cannot verify (#111). v2 takes the component with the
worst measured reliability in v1 and makes its output load-bearing,
frozen, and human-gated. P5's "parks are exceptional" has no support.

`DEFECT: P2 depends on a continuity mode that does not exist, and the mode
that does exist is the one that failed.` §3 asserts "a durable harness
conversation with a stable `session_id`." `config/harness.v1.toml`
launches a pinned per-stage CLI (Codex 0.46.0 / Claude Code 2.1.331);
nothing in `crates/stage-runner` or `crates/sandbox` carries a
conversation handle. The only continuity in the tree is MAMBO-6-04's
checkpoint note injected into a **fresh** prompt
(`crates/stage-runner/src/adapters.rs:1179-1189`: "## Resuming over your
own prior work-in-progress"). So `resumed` is not the degraded case — it
is the *only* case, on day one, and it is structurally the same move
(artifact into fresh context) that F2 says does not converge. §8 is
admirably honest about this; §11 then sets "fix-loop convergence ≥ 4/5"
as a success criterion anyway, and lists no work item for durable session
resume. The plan's second principle currently has no implementation path.

`DEFECT: P1 is contradicted by §3 two paragraphs later.` P1: "Seams are
inside a session, **never** between sessions." §3 splitting rule: when a
feature exceeds one session it splits by interface contract into two
producer sessions plus an integration session. That is a seam between
sessions, owned by a third amnesiac agent that built neither side —
F1's exact topology with a nicer name. The arbiter of "exceeds one
session" is the planner, pre-build, with no measurement. Gap #111's
recorded fix (per-ticket provides/consumes seam emission + a deterministic
ancestor check, plus a `program amend-edge` operator verb) would have
constrained this and is **not adopted anywhere in the document**; §12 Q3
shows the ordering problem is still open.

`DEFECT: the P6 blast-radius enum does not cover the population it was
designed for.` §10 R7 freezes the vocabulary as `local-naming`,
`internal-structure`, `test-detail`, "…". Every named member is a
code-shape category. The four v1 clarification parks this mechanism exists
to kill were **product-semantic** questions — the post-mortem's own
example is "what is the complete definition of INV-1?" That falls outside
the enum and still parks. P6 therefore defuses F5 for a class of
ambiguity that was never the problem, while the measured class is
untouched.

`DEFECT: the QA verdict is declared a pure function and is not one.`
§5.3: "The verdict is a pure function of (publication, base, bar) — no
agent discretion." §4: every clause "must be deterministic **or declare a
bounded retry** (`retries: N`)." R6 only routes a clause that flakes
*across* the bound. A clause that flakes *within* the bound passes
silently, so two QA runs over identical inputs can yield different
verdicts and the chain records no difference. The arbiter the whole
authority model rests on (P3, P4, §6) can emit a false green with no
operator-visible signal. At minimum, retry consumption must be a recorded
per-clause measure and any clause that needed a retry must be surfaced on
the verdict.

`DEFECT: an unsourced figure in a document whose authority is
sourcing.` §1's F4 row cites "gap #106; **16/19 tier-raises**." That
figure appears nowhere in `docs/reports/post-mortem-2026-12-15.md` or
`docs/enterprise-gap-ledger.md`. The post-mortem reports 10/19
`hold-for-human` merge verdicts and the qualitative "every T0/T1 take was
tier-raised." In a document that opens by promising every number is
"reproducible by SQL," an invented denominator in the premise table that
justifies discarding an ADR-0011 predicate is not a typo — it is the
failure mode the evidence chain exists to prevent, committed by the
architecture document itself. Every figure in §1 and §11 needs a seq
citation or deletion.

`DEFECT: the success criteria are not falsifiable as written.` (a) "Take →
merged conversion ≥ 50%" changes the denominator — v1 takes were
sub-ticket fragments, v2 takes are whole-feature sessions — so the
comparison is arithmetically meaningless; a factory that runs 5 sessions
and merges 3 is not comparable to 67→7. (b) "Integration-class defects
found post-merge: 0" over one partial workload is unfalsifiable; absence
of detection is not absence of defect, which is the exact confusion F6
names. (c) "Fix-loop convergence ≥ 4/5" at n=5 has a ±20pp quantum per
observation. (d) The first workload is the *same product, same operator,
same known failures*, so the bar will be authored with hindsight the
mechanism will not have in production — the measurement is contaminated
by construction. State the holdout, or state plainly that this run is a
smoke test and not evidence.

`DEFECT: the criterion that triggered this redesign is absent from the
criteria.` The halting event was $232.78 against a $150 envelope for ⅓ of
a product. §11's table contains **no cost metric**. Meanwhile v2
structurally increases cost per feature: larger context sessions held
across stages, plus up to 3 QA rounds where each round is a full cleanroom
rebuild *and* a full bar re-run with no partial re-runs permitted (R5
explicitly forbids `dod`-subset shortcuts), plus a browser-capable plane-A
image that §11's "New" list never mentions provisioning. §10 R5 says
"Accepted" without a single number. A redesign motivated by a 155%
overrun that declines to predict its own unit cost has not answered the
question it was convened to answer.

`DEFECT: the ≤20% dead-air target depends on an open question.` §12 Q3
leaves parallel-vs-serial feature sessions unresolved. Gap #105 (strictly
serial member dispatch) is one of the named F3 stall sources. v2's unit of
work is *larger* and its QA loop is *slower* per round; if sessions remain
serial — which Q3's "serialize QA (simple, slower)" branch would make
mandatory — v2 is more serialized than v1 while promising a 74%→20%
dead-air cut. A headline target cannot rest on a question the document
defers to its reviewers.

`DEFECT: needs-clarification: Is the operator granting T3 authorization to
modify contracts/schemas/*, contracts/tests/*, and
docs/architecture/adr/* for v2, and if so, as one blanket ratification or
per-change?` Nothing downstream of this plan can be ticketed until this is
answered, because the first implementation step hits a lock.

`DEFECT: needs-clarification: What is v2's target cost per feature
session, and what is the sanctioned behavior when a session's
sub-envelope is exhausted mid-QA-round-3 — raise, abandon, or park?` §7
names "sub-envelope" and "automatic raises within a pre-approved ceiling"
but never says what happens at the ceiling, and Ruling #3's precedent was
a one-program, $250, time-boxed grant, not a standing policy.

---

## Advisories (not blocking, but say these out loud)

- **"Advisory-but-blocking-once" is a contradiction.** §5.2's heading
  describes a gate that is binding, then isn't, on a timer. Name it
  honestly: *one bounded blocking round with a pinned basis*. The
  euphemism will propagate into ticket text and confuse implementers.
- **Append-only bar clauses are a no-op in v2.0.** §4 permits the builder
  to append clauses, then makes appended clauses advisory. A mechanism
  with zero effect on any verdict, shipped as a named principle, is
  gold-plating; defer it to v2.1 along with Q1 and delete the paragraph.
- **The evidence bar substantially duplicates existing machinery.**
  `config/verification-profiles.v1.toml` already holds an ordered,
  exact-match, fail-closed command registry that "no model ever selects or
  edits," and `config/test-commands.v2.toml` predates it. The `dod` clause
  class is that file with a new name. Say explicitly whether `dod` clauses
  *are* the verification profile (preferred — one source of truth) or a
  parallel implementation (inner-platform smell), because ADR-0013 already
  owns this ground and the plan claims to amend rather than replace it.
- **Security review is silently gone.** `reference-architecture.md:33`
  (F4, locked) names happy-gate, review, **and security-review** as the
  independence-bearing stages. v2's pipeline has no security stage and its
  clause vocabulary (`dod`/`functional`/`invariant`/`evidence`) has no
  security class. The requirement is currently unimplemented, so impact is
  low today — but an architecture doc that re-draws the pipeline should
  either carry it forward or state that it is being dropped.
- **Gap #110's recorded fix is only half-adopted.** The ledger asks for
  two things: findings contradicting ratified permissions become advisory
  (adopted, via `basis_ref`), *and* review inputs must include the scope
  declarations of DAG-predecessor tickets whose deliverables the change
  consumes (not mentioned). §5.2 never specifies review's input set at
  all.
- **The mermaid diagram does not match §5.2.** The diagram shows an
  unlabelled `FX → PUB → R` cycle; the prose bounds it to one verify-fix
  pass in closed-finding-set mode. Label the edge, or the first
  implementer will build a loop.
- **"Different model family" needs a mechanical definition.** §5.2 asserts
  it; `review-independent-of-code` is computed as *set disjointness over
  opaque identity strings* (`crates/merge/src/record.rs:176-200`), which
  is a weaker property than family-disjointness. If v2 means family, say
  which registry defines families; otherwise say "disjoint model set" and
  match the engine.
- **§8's continuity classes should be a predicate, not just telemetry.** If
  `cold` is "a defect state, alarmed, never silent," the merge bar should
  carry a `continuity-not-cold` predicate. As written, a cold-continuity
  fix round can still merge, which is the same "measured but not gated"
  pattern §1 criticizes.

---

## What to do with this plan

The diagnosis in §§1–2 is sound and the principles are the right ones.
The document fails as an *executable* plan for four reasons, in priority
order:

1. It describes a stage graph the evidence schema, the contracts crate,
   and the harness registry all structurally refuse, and claims those
   components are unchanged.
2. Its autonomy promises collide with merge-engine gates it says it keeps.
3. Its central new artifact — the pre-build frozen functional bar — has no
   cost model, no error budget, no amendment path that isn't a park, and
   is authored by the least reliable component in the system.
4. Its numbers are partly unsourced and its success criteria are not
   falsifiable on the workload it proposes.

A revision should: record the T3 authorization and enumerate every locked
file it touches; add a §11 work plan naming `StageNameV1`,
`evidence-envelope.v4`, `harness.v1` stage keys, `merge-bars` predicate
cells, and the evaluator gates by file; reconcile *all six* merge
predicates with the new stage graph; replace the vacuous surface-subset
predicate with the ledger's declaration-fidelity fix (keep the tier
comparison, fix the planner's declared paths); bound the breadth of a
deliverable surface; add a per-feature cost target and an exhaustion
policy; and either close §12 Q3 or drop the dead-air target until it is
closed.

**Verdict: HOLD** — 17 material defects (2 of them clarification
requests), 8 advisories.

---

*Verification basis: `crates/merge/src/{engine,evaluator,predicates,record,
revert,tier}.rs`, `crates/contracts/src/lib.rs`,
`crates/stage-runner/src/adapters.rs`, `contracts/schemas/
evidence-envelope.v3.schema.json`, `contracts/stages/review.v0.json`,
`config/{merge-bars.v1,harness.v1,verification-profiles.v1}.toml`,
`docs/architecture/reference-architecture.md`,
`docs/architecture/adr/ADR-00{11,12,13}*.md`,
`docs/enterprise-gap-ledger.md` (#106–#115),
`docs/operations/operator-rulings.md`, `.lockedfiles`.*
