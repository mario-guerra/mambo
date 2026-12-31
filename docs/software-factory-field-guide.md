# Field guide: building an AI software factory

Lessons, pitfalls, and resolutions from building MAMBO — a working AI-native
software factory. MAMBO plans, builds, reviews, tests, and publishes changes
to its own codebase, with humans supervising through policy rather than
reviewing every step. This guide is written for an engineer or architect
starting a similar build, and it assumes no prior knowledge of this project.

Every claim traces to a repo document. Citations use gap-ledger row numbers
(`#N` → [enterprise-gap-ledger.md](./enterprise-gap-ledger.md)), escalation
IDs (`E2-NN`/`E3-NN` → [phase-2](./reports/phase-2/escalations.md) /
[phase-3](./reports/phase-3/escalations.md) escalation ledgers), and ticket
IDs (`SALSA-N-NN` → `docs/tickets/`).

**What "supervised autonomy" means here.** No workflow has a hardcoded
"a human must approve this" step. Instead, a written policy
([risk-tiers.md](./policies/risk-tiers.md)) computes how much human approval
each change needs, from two inputs: how risky the change is (its *risk
tier*) and the factory's measured track record. The policy includes: a
deterministic classifier assigning a tier from the file paths a change
declares (no declared paths? it *fails closed* — when unsure, assume the
strictest tier); a machine quality gate whose evaluating model must be
provably different from the model that wrote the plan; a "ratchet" that
grants more autonomy only on verified evidence; and a rule that humans always
spot-check at least 10% of auto-approved work. Every gate fails closed, and
every decision is written to a tamper-evident log (the *evidence chain*,
defined below).

**How to read this.** Each entry follows the same shape: the pitfall, what it
cost (real dollars or outages where known), the fix, and the generalized
principle. Dollar figures are real model-API spend recorded by the factory's
own accounting. The one-sentence version of the whole guide: *your factory
will fail exactly where two "contracts" (two documents or configs that are
supposed to agree) silently disagree — the spec vs the plan, the plan vs the
executor, the repo vs the container image, the guard vs the code it polices,
the accounting vs reality. Check every such pair against each other at build
time, because discovering a mismatch at runtime costs money and lost work.*

## 0. Vocabulary and how the pipeline works

Read this section once; every later entry leans on it.

**The pipeline.** A unit of work enters as a **ticket**: a Markdown spec with
scope, acceptance criteria, and constraints, written for machine consumption.
The flow is: **intake** (the ticket is admitted and classified) → **planning**
(models turn the ticket into a plan) → **approval** (a human or policy
approves the plan) → **execution** (sandboxed agents do the work) →
**review/test** (independent checks) → **publish** (the result becomes a git
branch) → **merge** (into main). Each step records what it did and why.

**Stage.** One step of a workflow, run by one model invocation or one
deterministic program. Planning stages include: *architect* (writes the
plan), *critique* (reviews it), *revise* (fixes it per the critique), and
*happy-gate* (a final independent go/no-go check). Execution stages include
*code*, *review*, *fix*, and *test*. Each stage has a versioned contract
describing its inputs and outputs, and a **skill** — the pinned prompt/
instruction file the model runs with.

**Plan and members.** A plan decomposes a ticket into one or more
**members** — sub-tasks executed one at a time, each by a sandboxed agent. A
plan is **converged** when the critique and happy-gate stages have both said
GO; getting there typically takes a few paid model iterations, so a converged
plan represents real money (usually $1–3). Losing one means paying to re-plan.

**Pinned base.** The exact git commit a member starts from. The member's
output is its **result tree** — the state of the files when it finishes,
identified by a cryptographic **digest** (a SHA-256 hash; if one byte
differs, the digest differs). The execution plane accepts a member only if
its result tree contains at least one commit beyond the pinned base.

**Evidence chain.** An append-only database log of every decision, verdict,
approval, and cost. Each record includes a hash of the previous record, so
any tampering or deletion is detectable (like git history, for operational
events). "Digest-bound" means a record names the exact hash of the artifact
it refers to, so it can't be quietly swapped.

**CAS (content-addressed store).** Artifact storage where each blob is keyed
by the hash of its own content. The evidence chain stores the hash; the CAS
stores the bytes; together they make every input and output replayable.

**Context snapshot.** What the planner is allowed to see: a structural map of
the repository plus the contents of files the ticket declares as targets —
*not* a live checkout. This matters constantly in §1 and §2.

**Model gateway.** The proxy all model API calls route through. It enforces
budgets per stage: before a stage runs, it **reserves** an expected amount
against a factory-wide daily spending ceiling; as calls happen, real cost is
**attributed**; when the stage ends, the unused remainder should be released
back (**settlement**). §5 is about what happens when it isn't.

**Admission and guards.** "Admission" is any checkpoint where the factory
decides whether to let work proceed. **Deterministic guards** are plain
(non-AI) programs at these checkpoints — for example, publish admission
refuses a diff that deletes a test without declaring it. Guards fail closed:
when a guard can't positively verify something, it refuses.

**Escalation.** When a stage or agent hits something it cannot resolve, it
stops and files an escalation for a human ruling, instead of guessing. An
escalated member **parks** its plan permanently — recovery is a fresh
planning run, so every unnecessary escalation costs a converged plan.

**Locked files / T3.** A list of high-blast-radius paths (policies, ADRs,
workflow skills, CI definitions) that no agent may modify without explicit
human approval. T3 is the strictest risk tier.

**Idempotent.** Safe to repeat: doing it twice has the same effect as doing
it once. Crash recovery leans on this — re-submitting the *same* request is
safe; submitting a new duplicate request is not.

**Operator and architect.** The **operator** is the human who owns the
factory, approves plans, and rules on escalations. The **architect** was an
AI assistant used while building the factory itself — scaffolding the
project deliberately wrote out of the loop (§10).

**False positive.** A guard rejecting something that is actually fine (the
opposite, accepting something bad, is a false negative). Because guards fail
closed, their false positives become outages — the theme of §4.

## 1. Spec & ticket authoring for machine consumption

Tickets are the factory's input contract. The most expensive failures in this
project were spec defects — discovered by machines that did exactly what the
spec said.

**Planners have no code access — give them a binding source contract.** The
planning stage sees only the context snapshot, never a live checkout. So a
ticket that requires internal API changes must spell out everything the
planner would otherwise need to look up: exact function signatures, file
paths, every call site that must change, and where the tests go. If it
doesn't, the critique stage (correctly) demands verification the planner
cannot perform, and the loop deadlocks. SALSA-3-28's section titled "Source
contract (binding — no discovery gate needed)" is the template
([ticket](./tickets/phase-3/SALSA-3-28-reservation-release-at-settlement.md)
§2). *Principle: anything the planner must know but cannot verify from its
inputs belongs verbatim in the ticket, explicitly marked as binding.*

**Unverified "verified facts" burn whole plan runs.** SALSA-2-02's ticket
claimed new contract files were "picked up automatically." It omitted that an
existing test pinned the exact set of allowed files — so two acceptance
criteria could not both be satisfied, and the builder discovered this only
after the planning money was spent (E2-13). SALSA-3-03's ticket likewise
asserted a persistence behavior that didn't exist (E3-01). *Principle: every
factual claim in a ticket needs a source citation (`path:line`). And adopt an
amendment protocol: when layered amendments start contradicting each other,
rewrite the ticket clean instead of adding another layer (E2-08 fix #4).*

**Self-contradictions deadlock the loop.** Example: a ticket forbids changes
outside crate X, but its own source contract requires edits to call sites in
crate Y. The critique gate finds a genuine, unresolvable defect and can never
pass the plan. SALSA-3-28 §5 shows the resolution — an explicit exception:
"no change outside `model-gateway`, EXCEPT the mechanical `.await` additions
at the call sites named in §2 … explicitly authorized by this ticket."
*Principle: before submitting a ticket, check its scope rules against its
prescribed mechanism. The critique gate will find the contradiction for you
at ~$1–2 per failed attempt.*

**Write plan-shape rules the executor actually enforces.** The execution
plane only accepts members that produce a commit. But planners, trained
toward careful decomposition, reliably emitted "discovery" members that were
explicitly read-only. The plan contract and the execution contract disagreed
about what a member even is. The mismatch burned a converged plan and $2.04:
the agent obeyed the plan's "no commit," and the machinery correctly rejected
the commitless result (#38, SALSA-3-25 §6). The amendment pattern that
stopped it: *every member commits its deliverable; fact-finding happens
inside the implementing member; keep exactly one candidate commit, updated
with `git commit --amend`; use the exact required commit subject*
(SALSA-3-27 §7, SALSA-3-28 §7). *Principle: planner and executor must share
one enforced vocabulary of member types, checked when the plan converges —
until that exists, the ticket must restate the executor's acceptance rules.*

**Amendments are the learning mechanism.** Tickets SALSA-3-25/-27/-28 each
grew an amendment section after a live failure, and later tickets inherit
those amendments as boilerplate. Treat ticket amendments as versioned spec
patches, each citing the escalation that forced it.

**Prescribe outcomes, not mechanisms — or verify the mechanism is
implementable where you prescribe it.** SALSA-3-27's criterion 9 twice
burned a full take on an operator-authored *implementation prescription*
that could not be built as written: first "retry on ETXTBSY in the test
helpers" (take 16), when the exec actually happens inside production
`run_bounded` — so the only compliant implementations either changed
production behavior or abstracted it behind a test-aware seam, both
correctly held by review. The cure was rewriting the criterion as an
outcome with constraints: *serialize the subprocess-spawning tests behind a
shared mutex; production `scan.rs` stays byte-identical*. Take 17 satisfied
it in five lines. *Principle: a spec defect that prescribes an
unimplementable mechanism is indistinguishable, in the escalation record,
from a failing builder — and costs the same money. State the invariant and
the untouchable surfaces; let the builder pick the mechanism.*

---

## 2. Planning / critique loop dynamics

The generate → critique → revise loop is the factory's core. The hard-won
lesson: it does not converge by default. You have to engineer convergence.

**A gate with no materiality threshold passes nothing.** The original
critique skill told the model to report "anything you don't like." A strong
model told to find anything it dislikes will always find something. Result:
four planning runs, ~$7.7, zero GO verdicts, and defect counts *rising*
2→5→14 across iterations (E2-04). The fix was a materiality rubric: the
`DEFECT:` label is reserved for findings that would fail an acceptance
criterion, violate a stated invariant, or force rework; style preferences
become non-blocking advisories; and GO is the *required* verdict when no
material defects remain. *Principle: a gate that can never pass provides no
signal. Adding a materiality bar is calibration, not weakening.*

**Critique is a stochastic sampler, not an exhaustive checker — so build the
loop to converge.** Even after the rubric, six runs and ~$17 produced 1 GO in
20 evaluator passes. The root-cause investigation (E2-08 — the single most
valuable investigation of the project) found why. Each critique pass surfaces
a *different random subset* of the real defects, not all of them. Meanwhile,
revise rewrote the whole document, and the next critique re-read the whole
document with no memory of prior findings. Full rewrite × memoryless
re-review means each iteration is an independent low-probability coin flip —
non-convergence was structural, not a model failure. Four changes made the
loop convergent:

1. Gates publish their findings as a structured artifact, and the next pass
   does a *scoped re-review*: verify each prior defect is resolved, review
   only the regions that changed, treat unchanged regions as settled.
2. Revise makes minimal targeted edits only, and the orchestrator computes a
   deterministic line-diff of each revision so the next reviewer knows
   exactly what moved.
3. A routing bug was fixed: revise now consumes the findings of *whichever
   gate held last*. (Before the fix, a happy-gate HOLD sent revise the stale
   GO critique — revise literally could not see why it was revising.)
4. A context floor: dependency manifests and the locked-file list are always
   included in the planner's inputs, whatever the ticket declares.

Result: defects fell 3→1→0 over three passes, $2.62 versus ~$17 before.
*Principle: give the loop memory, diffs, and a materiality bar, and route
gate findings to the reviser — otherwise every iteration is a fresh coin
flip.*

**Plans must not invent architecture.** One ticket falsely claimed "the
existing migration flow" would apply its database migration. No such flow
existed. Forced to make the plan executable anyway, the revise stage
competently designed a whole migration mechanism *inside the plan*. The plan
was rejected at ratification: a per-ticket plan binds nothing, weighs no
alternatives, and is undiscoverable later as architecture. The mechanism was
instead decided properly in an architecture decision record (E2-09 →
ADR-0009). *Principle: plans resolve ambiguity only within ticket scope;
cross-cutting gaps escalate to an ADR. Write this boundary into the planning
skill itself.*

**Teach the planner its escape hatches.** Two planning runs escalated with
the identical failure: the architect stage, unable to verify facts from its
snapshot, kept deferring verification to a "future addendum" instead of
restructuring the plan so verification happens first (E3-02/E3-03). The fix
was to the *skill*, not the tickets (SALSA-3-09) — and re-running the two
parked tickets served as the regression test of the improved skill. Both
converged. *Principle: repeated identical escalations are a skill defect,
not a ticket defect. Fix the skill, then re-run the failures as its
regression suite.*

**Budget the loop and cap its iterations — and expect the cap to bite on
runs that were actually converging.** Raising the iteration cap from 3 to 4
(~$0.60 per extra iteration of insurance) rescued loops that were converging
monotonically but dying at the cap (E2-06). Track cumulative planning spend
per ticket: it is your loudest early signal that a spec or skill is
defective.

**A verified model is not a verified product.** In the Rehearsal v4
planning attempts, the factory asked a model to generate TLA+ designs and
used a pinned deterministic checker to test their properties. The checker
exposed both malformed models and a lifecycle property violation; bounded
repair and additional authoring guidance did not establish reliable
convergence. Those findings concerned the generated designs, not confirmed
bugs in delivered product code. The latest attempt stopped earlier, during
PRD critique; it was not another formal-checking failure.

On 2026-12-22, the operator decided not to pursue a general-purpose
AI-generated formal-model gate as the default factory approach. A passing
check establishes properties only within the model and its assumptions; it
does not establish that the model captures the requirements or that the
generated implementation conforms to it. The model, its review, the
checker, and the repair loop all add cost and failure modes. We had not
measured a reduction in delivered-code defects sufficient to justify that
cost, especially under the $140 overall v4 budget. This is an engineering
judgment, not a controlled comparison showing that formal methods do not
work. The previous proposal to harden the general-purpose gate was
abandoned. The generated-design gate and separate Gate-D model-checking
tools were retired; Gate-D enforcement and historical report reading remain.
The former Stateright checker explored production-machine states, so replacing
it with selected regression tests gives up that bounded exhaustive coverage.

The preferred default is evidence from the software itself: independent
review and deterministic unit, integration, concurrency, failure-injection,
and real-browser tests as applicable. Formal modeling remains useful for
selected critical protocols when someone qualified can review the model and
its relationship to the implementation. AWS, for example, reports finding
subtle distributed-systems design bugs with formal methods while also
testing production code ([Amazon Science, 2015](https://www.amazon.science/publications/how-amazon-web-services-uses-formal-methods)).
*Principle: match the cost and strength of an assurance method to the risk
and to evidence that it improves the actual product; do not mistake a
checked abstraction for tested implementation behavior.*

**Never abandon a converged plan over a repairable format slip.** On the
first standalone OpenRouter ticket run (`MAMBO-25273-01`, run `01a2a8fd`),
`product`, `architect`, `critique`, and `happy-gate` all passed on attempt 1
($0.0513 total), and the run then abandoned at `tickets` because the model
omitted the parent-ticket preamble heading (`# MAMBO-25273-01: Features`).
Two gaps combined: `tickets_grammar_instruction` never stated the preamble
requirement, and `plan.v1`'s `tickets` stage had zero format-repair retries
when member-grammar validation failed. The fix: document the preamble heading
explicitly in `tickets_grammar_instruction` and add a bounded 2-repair retry
loop (`TICKETS_GRAMMAR_MAX_REPAIRS`) feeding the exact validation error back
into the stage. *Principle: any deterministic output grammar enforced after a
converged planning loop needs both explicit prompt coverage and a bounded
in-stage repair loop — throwing away a converged plan over a one-line heading
typo is self-inflicted waste.*

---

## 3. Review-loop dynamics: holds are usually right

**Treat reviewer holds as spec bugs. Amend the ticket; don't fight the
reviewer.** Across the whole project, holds issued after the materiality
rubric landed were verified true at a rate that makes "the reviewer is
wrong" the losing bet. E2-05's two final holds were both confirmed on
inspection (a schema contradiction, and a dependency the fix needed but the
ticket forbade adding); the cure was a small ticket amendment and one clean
rerun. Later, a candidate was held *solely* for carrying two commits where
the ticket demanded one — and the response was to add an explicit "use
`--amend`, never stack a second commit" rule to the ticket, not to override
the reviewer (SALSA-3-27 §7). *Principle: a hold loop encodes a real
contradiction between the spec and reality. The cheap exit is amending the
spec, citing the hold.*

**Evaluator independence must be machine-checkable, or it isn't
independence.** The final quality gate is only meaningful if the model
grading the plan is different from the model that wrote it. MAMBO enforces
this mechanically: the happy-gate's recorded model set must not overlap the
planner's, *as written per-stage into the evidence record* — and it must be
non-empty, because an empty set overlaps nothing and is exactly what a broken
or faked evaluator looks like ([risk-tiers.md](./policies/risk-tiers.md)).
The autonomy ratchet refuses to loosen on outcomes whose independence is
merely asserted. *Principle: one routing-table edit can silently make the
evaluator and the generator the same model. Verify independence from recorded
evidence at every ratchet evaluation.*

**Verdicts are evidence, not authority.** The machine gate outputs GO/HOLD;
a separate policy engine decides what that verdict *means* (auto-proceed,
sampled review, or required human approval). Keeping those two concerns
separate is what allowed recalibrating the gate (E2-04) without touching any
approval semantics.

**The gates eventually catch everyone — coder, reviewer, AND the human
writing the specs.** One hard ticket (SALSA-3-27, a language-aware publish
guard) ran enough attempts to produce a defect from every participant, and a
gate caught each one. The *coding agent* smuggled in a heuristic the ticket
explicitly banned — the review gate held it, correctly, citing the ticket
(take 12). The *review stage* itself spent several earlier attempts
demanding fixes for inputs that could never occur in production while
missing the one real bug — which the deterministic corpus test (added to
the ticket as a required unit test) then caught mechanically (take 9's
lesson, enforced from take 11 on). And the *operator's own spec* accreted a
contradiction across many amendments — one paragraph said "refuse malformed
forms", a later hard rule said "never refuse" — and the planning critique
gate blocked the plan in under a minute as unimplementable (take 14). That
last one matters most: the system protected itself from the person running
it. *Principle: design every gate assuming all three parties — generator,
evaluator, and operator — will eventually be wrong, because they will be.*

---

## 4. Deterministic guards: validate against the corpus you police

Deterministic guards (SALSA-3-05) — plain programs that check diffs at
publish time — are the cheapest, most reliable safety layer in the factory.
They were also its sharpest foot-gun, for one reason: a fail-closed guard's
false positives are outages.

**A naive lexer turns valid code into publish outages.** One guard protects
against silently removed tests. To sanity-check a file, it counted raw `{`
and `}` bytes — including braces inside string literals and comments, which a
real parser would skip. `salsa-cli/src/main.rs` legitimately contains 1608
`{` and 1609 `}` (the extra one lives inside a string). So an already
accepted, already reviewed member was refused at publish with "unbalanced
braces" — and *every* future change touching that file was blocked (#43,
fixed by
[SALSA-3-27](./tickets/phase-3/SALSA-3-27-literal-aware-brace-guard.md)).

**Bounded grammars accrete false-positive classes one outage at a time.**
Days later, the *same guard's* test-attribute grammar refused
`#[tokio::test(flavor = "multi_thread")]` — a legitimate form that already
existed on main — blocking a second accepted member that had merely touched a
file containing it (#44). *Principle: before a guard ships, run it against
every tracked file in the corpus it will police, as a CI test. Both outages
would have been caught at the guard's own merge, for the cost of one test.*

**A guard-fix must pass the unfixed guard — and the ticket must state the
guard's exact semantics.** Here's the chicken-and-egg: the fix for the brace
guard is itself a code change, full of brace-heavy test fixtures, and it must
publish *through the still-broken guard*. The first candidate was refused —
because the live guard doesn't just compare totals, it tracks *running
depth* and refuses if the count ever dips negative mid-file. The ticket
constraint had only said "keep totals equal." The amended constraint states
the exact algorithm and ships a one-line verification script to run before
committing (SALSA-3-27 §4). *Principle: when a change must pass through the
system it repairs, the ticket must encode that system's precise current
behavior — not a paraphrase of it.*

**Guards must understand provenance — where each file came from — not just
diffs.** A publication silently deleted a tracked-but-gitignored file
(`.env.example`, force-added past an ignore rule). The publish path rebuilt
the result tree with `git add -A` in a fresh throwaway repo that had no
inherited index, so git's ignore rules dropped the file. Review said GO,
tests said PASS; neither could see it (E2-22). The fix: stage only validated
result-tree paths explicitly (preserving tracked-but-ignored bytes), plus a
new admission rule — any deletion relative to the pinned base must be
attributable to the agent's declared change set, else refuse. *Principle: the
publish path must preserve file fidelity by construction, and fail closed on
any deletion it cannot explain.*

**A flaky deterministic gate is worse than no gate: it randomly executes
good candidates.** The deterministic test stage is supposed to be the one
verdict nobody argues with. Then a pre-existing test started failing with
`Text file busy` — an OS-level race (ETXTBSY): one test writes a fake tool
binary and immediately runs it, while another test forks a subprocess (the
new corpus test shelling out to `git ls-files`); for a few microseconds the
forked child holds the binary's file handle open, and the exec fails. The
race had been latent for weeks; the corpus test's extra subprocess made it
fire. It killed two otherwise-sound candidates (takes 11 and 15 of
SALSA-3-27) — review had GO'd one of them, and the "deterministic" gate
overturned it on a coin flip. The fix belongs to whichever ticket introduces
the interaction: make subprocess-spawning test helpers retry on ETXTBSY.
*Principle: the deterministic gate's authority rests entirely on its
repeatability. Audit it for hidden concurrency (temp-file execs, port
grabs, shared state) the moment it disagrees with a review GO — a flake in
the trusted gate silently converts your strongest signal into noise.*

**Two individually-tested linters can compose into an empty solution space.**
During the first live OpenRouter program rehearsal (`MAMBO-E-03`), `prd-lint`
(`PRD005`) required compiled-epic invariants to use zero-padded IDs
(`INV-01`..`INV-09`), while `ticket-lint` (`TKT018`) rejected any leading
zero. That made it mathematically impossible for any ticket to cover
`INV-01`..`INV-09`: stamping `INV-01` failed `TKT018`, while stamping
`INV-1` failed `INV001`/`INV002`. In the same run, `ticket-lint`'s
deliverable-path map (`TKT015`) recognized `crates/` and `site/` but not
`products/`, rejecting all 77 files of the new product workspace. Each linter
had green unit tests in isolation; together they burned three decomposition
attempts ($0.094 across 9 calls) and escalated at `decomposition-lint` with
102 defects — 99 of them structurally unsolvable. The fix: align
`ticket-lint`'s invariant-ID grammar with `PRD005` while keeping exact-string
matching (no fuzzy normalization), map `products/` to the TypeScript profile,
and ship a deterministic cross-stage satisfiability test
(`compiled_epic_prd_to_decomposition_lint_is_satisfiable`) proving a
`prd-lint`-clean epic passes both `decomposition-lint` and Gate D.
*Principle: unit-testing each gate in isolation never proves the pipeline is
satisfiable. Whenever stage A's output feeds stage B's validator, add a
cross-stage satisfiability test proving at least one valid artifact clears
both.*

**Don't retry an LLM against a missing factory config.** In that same
`MAMBO-E-03` failure, the `tickets` stage burned all three self-lint attempts
asking the model to fix `TKT015` ("maps to no registered verification
profile") — a repository-configuration gap no model edit could ever resolve.
The fix: detect unfixable config defects in the self-lint loop and escalate
on attempt 1, reserving retries for model-fixable defects. *Principle:
bounded retries only help when the actor being retried owns the broken
constraint; retrying a model against a factory-config defect burns budget
and obscures the root cause.*

---

## 5. Budget & spend controls

Recall from §0: every stage *reserves* expected spend against a daily
ceiling, real cost is *attributed* as calls happen, and the unused remainder
should be *released* when the stage ends (settlement).

**Ceilings work; reservation hygiene is the hard part.** The factory-wide
daily ceiling (SALSA-3-04) did its job: a runaway day was bounded to a known
dollar amount, fail-closed. But in v1, unused reservations were released only
at the UTC day rollover. So requests that had already *terminally failed*
(escalated and permanently parked) kept holding their reservations all day.
On the heaviest dogfood day, ~$20 of a $34.65 standing reservation belonged
to dead requests — and the ceiling refused a live member one fix short of
completion, twice in one day, while actual marginal spend was $0.00 (#42,
escalation seq 51/75). Fix: terminal states release their remaining
reservation at settlement, the moment the stage ends
([SALSA-3-28](./tickets/phase-3/SALSA-3-28-reservation-release-at-settlement.md)).
*Principle: accounting that reserves but never releases converts a safety
ceiling into an end-of-day availability cliff. The ceiling must reflect live
exposure, not dead bookkeeping.*

**Settlement must be awaited inline, never fire-and-forget.** A settlement
spawned as a detached background task can be lost if the process exits first
— which would recreate the exact stranded-reservation bug being fixed.
SALSA-3-28 §2 therefore makes the stage-end call async and *waits* for the
ledger update before returning. It also requires removing the stage's
registration exactly once (revoking twice must not release twice — the
operation is idempotent), and reporting settlement failures without failing
shutdown. *Principle: money bookkeeping rides the synchronous path of the
lifecycle event that triggers it.*

**Meter everything, attribute everything.** Each stage is admitted with an
expected cost × safety factor. Calls routed through the gateway are enforced
per call; agents that can't be proxied are reconciled after the fact against
provider reports (#7); agents billed by subscription rather than per token
are carried as an imputed cost with the estimation method recorded (#18).
Every per-run dollar figure in this guide exists because attribution was
built early (ADR-0006) — those figures made every later cost/benefit ruling
possible.

**Kill switches are cheap; build them first.** Per-request ceilings on wall
time, tokens, dollars, and tool calls; loop detection (an agent repeating the
same action, or making no progress); and one global pause flag that halts
intake and suspends running work at the next checkpoint
([risk-tiers.md](./policies/risk-tiers.md) §Kill switches).

**Calibrate pre-call reservation estimates to the active model family.** When
`config/routing.openrouter.toml` carried `architect.expected_case_usd = 0.15`
with `safety_factor = 2.0`, it tried to reserve $0.30 before calling a flash
model whose actual measured cost was $0.0055 (27× lower), rejecting a $0.20
ticket at admission in 0ms. The fix: calibrate `expected_case_usd` per routing
profile against measured spend (~4–6× headroom) rather than copying frontier
price cards. *Principle: an inflated pre-call reservation fails closed just
like an exhausted budget; measure real per-stage spend when onboarding a new
model tier and size reservations to match.*

---

## 6. Execution plane & sandbox engineering

The execution plane is where sandboxed agents actually run — Docker
containers with pinned images, restricted network egress, and scoped
credentials.

**Toolchain versions skew silently between the repo and the image — and
partial masking makes it worse.** The repo pinned Rust `1.100.0` (E3-05)
while the sandbox image still shipped `1.95.0`. Agent stages *hid* the skew,
because their login shells exported an environment variable forcing the
image's toolchain. But the deterministic test stage runs cargo directly,
without a login shell — so rustup honored the repo's pin, tried to download
the missing toolchain, the sandbox's network allowlist (correctly) refused
the download, and every test stage failed in ~1.5 seconds. This was
discovered inside execution attempt #8, after $3.94 of fix-loop spend (#41).
Fix: the image build itself now probes the shell-free execution path against
the repo's actual toolchain file — a skew fails the image build, not a paid
run. *Principle: environment contracts get linted against each other at
build time; and every stage must see one consistent toolchain regardless of
how it enters the shell.*

**Pin toolchains to exact versions from day one.** `channel = "stable"`
floats: CI resolved a newer linter than any local machine and went red on
main with warnings nobody could reproduce locally (E3-05). The "pinned tool
identity" rule (hash-pinned scanners, SALSA-3-02) applies to the compiler
too.

**Headless stages need purpose-built skills.** The first execution stages
reused prompts written for an interactive IDE assistant — prompts saying "No
direct commits — all changes MUST be reviewed; use the `@review-code`
command." The stage protocol says the opposite: in a headless sandbox, *the
commit is the stage's output*. Agents obeyed the skill: they briefly
analyzed, changed nothing, and exited "successfully" in 9.5 seconds —
burning three dispatch approvals before diagnosis (E2-21). Fix: write
dedicated headless stage skills and re-pin the stage contracts to them;
don't try to out-prompt a pinned skill with extra glue. *Principle: stage
skills are versioned factory components with different requirements from
interactive assistant prompts. Never reuse one as the other.*

**Workspace provisioning must be declarative and self-healing.** The
execution plane's git checkout had been seeded by hand during an earlier
ticket and never documented or automated. A VM reset (E3-09, §7) silently
destroyed it. The next dispatch failed at `git clone`, escalated, and —
because an escalated member parks its plan permanently — burned a converged
plan worth $0.59 (#37). *Principle: anything seeded by hand will eventually
be forgotten. Environment loss should degrade to a startup cost (re-clone on
boot), never a dispatch failure.*

**Watch the disk you schedule work onto.** The host disk hit 99% full — a
15 GB temporary build worktree had outlived its ticket by two phases — while
Docker separately accumulated 16.7 GB of build cache in one day. Docker then
crashed while failing to rotate its own logs, killing the in-flight member's
containers. No alert fired at any point; the discovery mechanism was the
crash (#40). Fixes: every producer bounds its own waste (the image build
script prunes build cache to a cap after each build; sandbox builds disable
incremental compilation and debug symbols, roughly halving their footprint;
scratch directories are deleted in the same pass that closes their ticket),
and free-disk headroom became an alerter check. *Principle: a platform that
schedules work onto a disk it does not monitor will always discover
exhaustion as an outage.* Related trap from the same incident family: in
containerd, deleting an image *tag* that coexists with a *digest* reference
silently drops the digest reference too — after any re-push, re-pull by
digest and inspect it before dispatching
([runbook](./reports/phase-3/SALSA-3-24-operator-runbook.md)).

**Don't rebuild the world for every ticket.** A late-breaking find, caught
only after twenty-plus executions: every run started from an empty build
directory, so each stage recompiled all ~400 third-party Rust dependencies
from source before compiling the one crate that actually changed — and paid
that price up to three times (lint pass, test pass, then the independent
test stage again). That was 10–15 minutes of pure waiting out of every
20–40 minute execution, and 12–18 GB of temporary disk per run — the
ammunition for the disk-exhaustion crashes described above (#40). The
trap is thinking the only alternative is a shared build cache, which is
genuinely dangerous here: a cache that one run writes and the next run
reads is a contamination channel into an evidence-chained test verdict.
The actual fix is to compile the dependencies *into the pinned sandbox
image itself*, keyed by the lockfile's hash (the cargo-chef pattern):
dependencies only change when `Cargo.lock` changes, the baked layer is
immutable and travels under the same image digest the evidence chain
already records, and each container gets its own throwaway copy-on-write
view — so runs stay isolated while cold builds shrink to the couple of
minutes the changed code actually needs (#45). *Principle: hermetic does
not mean amnesiac. Bake slow-changing build inputs into the pinned,
immutable image; share nothing mutable between runs.*

**Isolation is layered — and its limits are stated honestly.** The sandbox
stack layers: separate OS users for the worker and the agent; one-time
submission tokens that never enter the agent's environment; agents spawned
with an empty environment; a between-stages janitor that resets state and
verifies every postcondition; default-deny network egress with a short
explicit allowlist; and hostile-input handling when collecting agent output.
The residual risk is stated adversarially in the ledger: any local
privilege-escalation bug defeats all user-space controls at once, and a VM
boundary is the scheduled structural fix (#19, #4, #17). Prompt-injection
defense is likewise structural — provenance labels on untrusted text,
independent adversarial review, fail-closed gates, scoped credentials — with
*no claim that a scanner detects malicious text*
([injection-defense-model.md](./reports/phase-3/injection-defense-model.md)).

**Isolate tests from production state.** Database-backed tests once created
tables directly on the operator's real stack, outside the migration system,
so the next real migration failed with "relation already exists" (E3-06).
Fix: a disposable scratch-database harness whose *first act* — before any
connection — is refusing any database named `factory`. Relatedly, tables
created with superuser credentials later blocked the proper migration role
from altering them; the migration tool now asserts it owns every managed
table before running any DDL (E3-07).

**Never bind-mount the repository root into long-lived containers on macOS.**
`intake`, `alerter`, and `dashboard` mounted `../..:/srv/repo:ro` — exposing
`crates/target/` to Docker Desktop's FSEvents bridge (`grpcfuse.volume`).
Deleting `crates/target/debug` (~100,000 files) while five parallel Rust
release builds were saturating the Docker VM flooded the event queue, tripped
Docker Desktop's 60-second watchdog (`service fs failed: injecting event
blocked for 60s`), and crashed the VM mid-build. The fix: mount only the
minimal read-only subpaths each service actually reads (`.git` + `.lockedfiles`
for `intake`; `config/` for `alerter` and `dashboard`) and cap concurrent
compose builds (`COMPOSE_PARALLEL_LIMIT=2`). *Principle: bind-mounting a
workspace root turns host build-artifact churn into container-runtime
instability; scope mounts to the exact paths read and bound in-VM build
parallelism.*

---

## 7. Durability & backups: the chain that wasn't permanent

**Hash-chaining gives tamper-evidence, not permanence.** Every durable store
— the evidence chain, the CAS, intake records, approvals, spend history,
workflow state — lived in Docker volumes inside one desktop VM, with no
backup of any kind. A VM disk reset destroyed the entire live evidence chain
(E3-09, #36). Hash-chaining meant nobody could have *tampered* with the
records; nothing made the records *survive*. Neither architecture reviews,
external audit rounds, nor eight prior escalations had caught this. What
survived was everything in git: code, tickets, and every human-readable
report. *Principle: durability of an append-only store is a backup/DR
property, not a data-structure property. Give the database the same off-host
survivability that version control gives your documents.*

**The remediation shape (SALSA-3-23):** periodic `pg_dump` to storage
outside the VM's failure domain; *every* dump restore-tested into a scratch
database with a clean chain verification before it counts as a backup; a
manifest and retention policy; alerter checks that fire when the latest
backup is stale or unverifiable; a rehearsed restore drill; and recorded
RPO/RTO — worst-case data loss 6 hours, recovery under 1 minute. *An
unverified backup is a hope, not a backup.*

**Unobserved infrastructure fails silently — the alerter earns its keep
immediately.** A periodic health-checker (SALSA-3-20) happened to deploy
minutes after the VM reset. It fired chain/queue/spend failures within
seconds of boot against the empty store — the factory's newest component
alarming on its oldest unexamined assumption. The same component later
absorbed backup-staleness and disk-headroom checks. *Principle: build the
alerter early, and turn every new "this could fail silently" lesson into a
check on it.*

**Merge ≠ deploy.** Service binaries are compiled into Docker images at
build time. Restarting a container after a merge deploys *nothing* — it
reruns the old image. Both long-running services were two days and nine
merges stale before changed behavior exposed it (E3-08, #34). The rebuild
then surfaced a second lesson: the new binary crashed on boot with a bug no
unit test could catch, fixed with a smoke test that boots the *actual
compiled binary* (SALSA-3-16). *Principle: track which commits are inside
which running image, make merge imply redeploy for the affected services,
and smoke-test the artifact you actually ship.*

---

## 8. Instruction & contract consistency

**Repo-committed agent instructions are config — lint them against the
pipeline contract.** The repo's committed `AGENTS.md` (the instruction file
agents read first) still carried rules from Phase 1. The first sandboxed
agent to start real work read it, concluded — correctly — that the
factory-supplied Phase-3 ticket violated binding repo instructions, and
refused to commit. It escalated in 19 seconds for $0.13. Worse: the stale
file was itself on the locked list, so no agent could have fixed it (#39).
*Principle: the agent's refusal was correct fail-closed behavior — the
system owed it consistent instructions. Keep the repo instruction file
phase-agnostic (permanent invariants only; the stage-supplied ticket is
authoritative for scope), and regression-test it against the stage-input
contract so a contradiction is a build failure, not a paid runtime
escalation.*

**The same failure class recurs everywhere; learn to see it.** Toolchain pin
vs image (#41). Plan member vocabulary vs execution acceptance (#38). Ticket
scope rules vs ticket source contract (SALSA-3-28). Human-readable policy
prose vs the normative machine-readable path list — resolved by embedding a
mirror of the list in the prose and a committed test that fails if they
diverge ([risk-tiers.md](./policies/risk-tiers.md)). *Principle: for every
pair of documents or configs that can disagree, either derive one from the
other, or add a CI check that fails on divergence.*

**Normative text needs a single authority.** Where prose summarizes a
machine-readable source, say explicitly that the prose carries no authority
of its own, and let a committed test keep the two in sync.

**Every deterministic rule enforced on a stage's output belongs in its prompt
contract.** In the `MAMBO-E-03` decomposition run, generated program tickets
carried phase >= 7, activating `TKT013` (quantitative limits such as retry
counts or caps must carry an inline `(operator-stated: ...)` or
`(derived: ...)` provenance tag). The `tickets` stage's
`DECOMPOSITION OUTPUT CONTRACT` never mentioned `TKT013`, guaranteeing a
wasted first pass before the model ever saw the rule in a self-lint error.
The fix: state `TKT013` and verbatim invariant-ID copying directly in
`decomposition_instruction`, covered by unit tests. *Principle: a hidden lint
rule is a guaranteed first-attempt failure. Whenever you add a deterministic
lint rule, add its contract sentence to the generating stage's prompt in the
same change.*

---

## 9. Evidence chain & auditability

**Make every decision a digest-bound evidence record.** Approvals bind to
the hash of the exact plan approved; dispatching a member consumes exactly
one matching reserved approval; gate sign-offs bind to the result tree's
hash; a publication must match both the request ID *and* the digest
([runbook](./reports/phase-3/SALSA-3-24-operator-runbook.md)). This is what
turns "re-running this command is safe, but dispatching a replacement would
race the in-flight one" from operator folklore into a mechanical fact.

**What the planner saw must be replayable.** The planner's context snapshot
is stored as a digest-addressed artifact on the chain (#24), so any
post-mortem can reconstruct exactly what the model knew. Any fancier
retrieval system (search indexes, embeddings) is unacceptable as a
replacement *unless* it preserves this replayability. This property paid for
itself in every post-mortem in this guide.

**Choose your throughput ceiling consciously.** All evidence writes
serialize through a single database row lock to guarantee a gapless sequence
— a deliberate v1 ceiling of one write at a time, with a known sharding path
for later (#20). *Principle: it's fine to accept a bottleneck; say it out
loud in the ADR so it reads as a judgment, not an oversight.*

**Observability is what makes defects cheap.** The "agent exits without
committing" defect (E2-21) was diagnosed *in minutes*, because full-lifecycle
tracing — workflow → stage → agent lifecycle → per-model-call spans — had
just landed (ADR-0007). The inverse lesson: any handoff that *doesn't*
produce evidence rots invisibly. Every one of ~40 historical converged plans
sat in `awaiting-ratification` forever, because the plan→build handoff
happened outside the factory and left no record — invisible until a
runs-index view made the structural truth undeniable (#35). *Principle: an
un-evidenced handoff is a gap you cannot even measure until you build the
view that exposes it.*

**Instrument before you need it; verify the chain routinely.** Run chain
verification after every operator journey; the autonomy ratchet refuses to
evaluate on top of an unverified chain
([risk-tiers.md](./policies/risk-tiers.md)).

---

## 10. Operator workflows

**Close the direct-fix lane early, and mean it.** Twice, the supervising AI
architect fixed factory defects directly on main (E3-04 a flaky test, E3-05
lint errors) — fast, convenient, and corrosive. The operator ruling closed
that lane permanently: the architect is scaffolding, not a runtime
component, and factory defects are now fixed by the factory itself, through
the same ticket→plan→build→publish pipeline, with the operator as the only
human touchpoint (#32). The discipline was tested immediately: the brace-
guard fix (SALSA-3-27) was published *through the factory's own broken
publish pipeline*, with no bypass taken (#43). *Principle: every direct fix
is autonomy your factory never earns. The self-healing loop is just another
intake source.*

**Escalation dispositions are accountability, not retries.** An escalated
member parks its plan permanently; the human ruling records what happened
and why; recovery is a fresh planning run
([runbook](./reports/phase-3/SALSA-3-24-operator-runbook.md)). The
append-only escalation ledgers — every entry: what happened, evidence,
ruling (`PARKED`, `FIXED`, `RULED`), and regression outcome — are the
project's institutional memory. This guide is essentially a digest of them.

**On an uncertain submission: wait, never re-dispatch.** If submitting a
member errors at the transport layer, the outcome is unknown — it may or may
not be running. Re-submitting the *same* request is safe (the workflow is
keyed by request ID, so a duplicate is idempotent); dispatching a *new*
request races the possibly-in-flight one. The runbook's refusal table maps
every parked state to exactly one correct operator action.

**Manual workarounds need the same discipline as code.** The stranded-
reservation outage (#42) was relieved by hand, but via a documented
procedure: explicit preconditions (verify nothing is in flight), one bounded
SQL statement (zero the reservations, never touch attributed spend), and an
explicit note that the procedure mirrors what the ticketed fix automates.
*Principle: an operator workaround is the spec for the automation that
replaces it — write it that way the first time.*

**Merge authority scales with blast radius, by written policy.** The
operator writes the evidence bar each risk tier must clear before the
factory may merge on its own. Auto-merge waits on tripwires (automatic
detection of a policy-violating merge), automated revert, and an honesty
bound for a one-person project: while the same human is requester, approver,
and sampler, promotions past sampled review are disabled for production code
(#21, #33, [risk-tiers.md](./policies/risk-tiers.md)).

**The gates catch everyone — including their author.** The ticket-lint
contract (SALSA-3-10) plus its corpus test (`phase3_corpus_lints_clean`,
which lints every phase-3 ticket inside `cargo test --workspace`) refused
five *operator-authored* tickets in one day (2026-12-02): SALSA-3-29/-30/
-31/-32/-33 shared the same small family of defects (free-form status
words, a renamed required section, and missing checkbox criteria), and the
workspace build went red until the operator conformed his own documents to
the grammar he had commissioned. This is the desired end state, not an
embarrassment: the same machine check that polices builder output polices
operator input, and "it's my factory" buys no exemption. *Principle: a
quality gate is working when its author gets caught by it and fixes his
artifact instead of the gate.*

**A human override of one gate must not silently void the gates after it.**
The factory's first HumanVerdict accept (SALSA-3-27 take 17, after the
review loop issued one defective hold alongside two correct ones) exposed a
designed-but-unfinished seam: accepting a *review-stage* escalation leaves
no passing test stage, so no `request:result-tree:v1` claim exists and
`salsa publish` (the CLI binary of the day; now `mambo`) fail-closed
refuses the accepted candidate (#51). A second
accepted candidate was unpublishable for the inverse reason — it violated
an output contract (`.mambo/deletion-declarations.toml`) that no stage
input had ever told it about (#52). Both were operator-merged out-of-band
with full verification recorded, but every such merge is a hole in the
provenance story. *Principle: design the road back into the pipeline for
every escalation verdict — an accept that cannot re-enter the machine
converts your strongest evidence chain into a human's word exactly where
it matters most.* Both seams have since been closed: SALSA-3-39 added the
test-stage resume that gives a review-accept a passing test stage and its
result-tree claim, and SALSA-3-40 put output contracts into stage inputs;
both fixes were proven in production on 2026-12-04
([SALSA-3-39 exit note](./reports/phase-3/SALSA-3-39-exit-note.md),
[SALSA-3-40](./tickets/phase-3/SALSA-3-40-output-contracts-in-stage-inputs.md)).

**Separate Foreman review authority from irreversible human keys.** When an
AI coding agent acts as the factory's Foreman over MCP, forcing the human to
manually approve Gate P (PRD), Gate D (DAG), and every routine merge puts the
human back in the polling loop. Conversely, letting an agent lift budget
ceilings or force-kill runs weakens governance. The clean split: declare the
Foreman principal (`operator-agent/antigravity`) in `config/identity.v1.toml`
with a scoped `foreman` role (`approve`, `resolve-escalation`; no `revoke`,
no `open-pr`), expose `ratify_prd`, `ratify_dag`, and `merge_run` at
`min_tier = "agent"` in `config/operator-verbs.v1.toml`, and keep
`submit_work_budget` and `kill_run` human-tier (with `kill_run` two-keyed).
`publish_run_real` was later opened to agent tier without a confirm token
(MAMBO-4757-01), but the server's own guardrail bounds it to the local
target and recorded risk tiers `T0`-`T2`: `github` targets and `T3` runs
still refuse for agents regardless of the verb policy. *Principle: give the
Foreman the authority to review and advance reversible planning gates, and
reserve human keys for budget envelopes, T3 locked surfaces, and
irreversible actions.*

**Check merge predicates against how intake actually classifies tickets.**
`config/merge-bars.v1.toml` required `path-agreement` (`actual_tier <=
declared_tier`) on `[bars.execution-loop.T2]`, while program member tickets
are submitted by their `.md` path (`declared_tier = T0`) and land production
code under `products/` (`actual_tier = T2`). That guaranteed 100% of
product-code tickets failed `path-agreement` (`T0 -> T2`) and parked for
manual merge approval even after passing `code`, `verify`, disjoint `review`
(`GO`), and `test` (`PASS`). Removing `path-agreement` from `T2` while
keeping all 9 quality/review/test/chain/budget bars and hard-pinned `T3`
restored `sample-merge` immediately. *Principle: a merge predicate that
structurally disagrees with intake's tier classifier silently turns sampled
autonomy into 100% manual approval.*

**Never poll a long-running pipeline with LLM turns.** Waking an AI Foreman
on a timer to call `get_run` every 60 seconds burns a full context window per
poll just to report "still running." Instead, ship a zero-LLM blocking CLI
watcher (`mambo watch --json --wait-for-change <request-id>`) that polls
Postgres inside a tiny background process and exits `0` with a compact JSON
snapshot only when the run hits `awaiting-ratification`, `escalated`,
`terminal`, or a state transition. The Foreman sleeps at zero tokens and
wakes up once per real event. *Principle: push-or-block in plain code,
reason in the LLM — polling inside an agent loop is pure token burn.*

---

## 11. If we started again: build and validate in this order

1. **Evidence chain + CAS + digest-bound approvals first.** Every later
   lesson was learnable only because decisions and artifacts were on a
   verifiable, replayable chain (ADR-0007; §9).
2. **Backups with restore-verification the same week** — before the chain
   holds anything you'd mourn. Hash-chaining is not permanence (#36, E3-09).
3. **Budget metering, attribution, per-request kill switches, and a daily
   ceiling** — with reservation release at terminal settlement designed in,
   not retrofitted (#42, ADR-0006).
4. **The alerter**, seeded with chain, queue, spend, backup-staleness, and
   disk-headroom checks. Unobserved infrastructure fails silently (#40,
   E3-09).
5. **Pin everything to exact versions** — toolchain, scanners, images — and
   lint repo pins against image pins at image-build time (#41, E3-05).
6. **A convergent critique loop**: materiality rubric, structured findings
   with scoped re-review, minimal diffed revisions, correct gate→revise
   routing, context floor (E2-04, E2-08). Budget it and cap it.
7. **A ticket lint** enforcing source citations, binding source contracts
   for internal-API work, scope/mechanism consistency, and the executor's
   member-acceptance rules (§1; SALSA-3-10/-3-11).
8. **One member-type vocabulary** shared by planner and executor, enforced
   when plans converge — decide up front whether no-commit (evidence-only)
   members exist (#38).
9. **Deterministic publish guards, each validated against every tracked
   file in the corpus it polices, in CI, before it ships** (#43, #44,
   E2-22).
10. **Headless, purpose-built stage skills** pinned by content hash — never
    reuse interactive assistant prompts (E2-21).
11. **Phase-agnostic agent instructions, regression-tested against the
    stage-input contract** (#39).
12. **Declarative, self-healing workspace provisioning** — no hand-seeded
    state anywhere (#37).
13. **Merge-implies-redeploy with real-binary smoke tests** from the first
    deployed service (#34, E3-08).
14. **Scratch-database test isolation that refuses the production database
    by name**, and migrations that assert role ownership before DDL (E3-06,
    E3-07).
15. **Risk tiers + an autonomy ratchet with machine-checked evaluator
    independence and a human sampling floor** — written policy before the
    first autonomous action ([risk-tiers.md](./policies/risk-tiers.md)).
16. **Close the direct-fix lane** as soon as the pipeline can carry its own
    repairs — and prove it by shipping a factory fix through the broken
    factory (#32, #43).
17. **Keep a gap ledger and append-only escalation ledgers from day one.**
    Recording every deliberate cut as an engineering judgment with its
    scaling path is what turns incidents into a roadmap instead of folklore
    ([enterprise-gap-ledger.md](./enterprise-gap-ledger.md)).
18. **Pre-bake dependency compilation into the sandbox image from the
    first build.** Key the baked layer on the lockfile hash and keep it
    immutable; otherwise every execution pays the full cold-build tax in
    minutes and gigabytes, and you will discover it late — as throughput
    pain and disk-exhaustion outages — instead of never (#45, #40).
19. **Declare the sandbox toolchain once, verify it at image build time,
    and inject it into every planner prompt.** Planners that cannot see
    what is baked into `Dockerfile.sandbox` invent absent package managers
    (`pnpm` on Node 26 without corepack) or skewed offline browser versions
    (`@playwright/test 1.66.1` vs baked `1.65.2`). Keep `[toolchain]` in
    `config/plane-a.toml`, verify it in `build.sh`, inject it into planning
    prompts, and self-test newly added `test-commands.v2.toml` entries
    inside `verify` before merge.
20. **Shift publish guards left into `verify`, and escalate deterministic
    publish refusals instead of spinning.** Running `gitleaks` only at
    publish admission creates unpublishable, un-killable zombie `accepted`
    runs whenever a test fixture uses a high-entropy placeholder string.
    Run `gitleaks` in `verify` (so `fix` can remediate it) and escalate
    deterministic publish refusals on the program chain so `program-dispatch`
    never spins forever.
21. **Handle every terminal state in the dispatcher, and scope monorepo
    test commands to touched product roots.** Unhandled `abandoned` planning
    runs deadlock `program-dispatch` in `dispatch-await` forever. Likewise,
    running `cargo test --workspace` plus three archived products on a
    single-product diff turns a 50-second check into 8.5 minutes per pass;
    filter product-local diffs conservatively to the touched `products/<X>`
    root while keeping full-matrix execution for any cross-cutting touch.
22. **Mandate vertical entry-point wiring and a real `/` E2E test at
    Gate D.** Horizontal-layer tickets plus strict scope containment can
    pass 1,400+ unit and component tests while leaving `app/page.tsx` as
    the initial 10-line scaffold placeholder. Require Gate D to assign
    product entry points (`app/page.tsx`) to a non-scaffold ticket, require
    a real `/` Playwright check, and guard against placeholder entry points
    once `components/` exists.
23. **Enforce black-box E2E, click-through ACs, and real server/protocol
    wiring.** In Rehearsal v5 (`MAMBO-57569-05`), 805/805 unit tests and
    the Playwright suite all passed while the live app failed on the first
    click: `RehearsalApp.tsx` never passed `onEnableSource` to `SetupView`,
    `startSession()` stopped at phase `created`, no `instrumentation.ts`
    bound the server runtime, and `ProviderTransport` opened a raw TLS
    socket instead of OpenAI's Realtime WebSocket protocol. The E2E spec
    hid all four defects by importing route handlers and a test harness
    in-process (`import { POST as createSessionPost }`) and asserting only
    that `Enable` buttons were enabled without ever clicking them.
    Four rules close this permanently: (a) `tests/e2e/**` must be black-box
    browser-only — zero imports of server route handlers or runtime
    harnesses, zero `page.route()` mocks on the happy path; (b) vertical
    integration ACs must specify click-through journeys as *user action →
    observable state transition*, never presence/enabled checks; (c) "no
    live credentials at merge" still requires a real server bootstrap
    reading env vars and the real wire-protocol adapter, tested against a
    local loopback fake provider server; and (d) register `test:e2e` in
    `config/test-commands.v2.toml` so the deterministic `test` stage runs
    it before merge.
24. **Plan a purpose-built headless agent harness (`mambo-agent`) instead
    of relying long-term on interactive coding CLIs.** Baking full
    interactive CLIs (`claude` and `codex`) into Plane A sandboxes gets
    the factory off the ground fast, but creates structural mismatch once
    the factory enforces its own isolation (pinned Linux containers,
    egress proxy allowlists, single-stage gateway lease tokens, and
    deterministic post-stage guards). We disable their permissions
    (`--dangerously-skip-permissions`), persistence, telemetry, and model
    routing — yet still inherit every upstream wire and telemetry quirk:
    pinned Codex broke on OpenRouter's `/v1/responses` (`additional_tools`
    HTTP 400), Claude Code flooded `stage_transcripts` to the `8 MiB` cap
    with 945 chunks of spinner-only `thinking_tokens` ticks, its startup
    `[claude-code:unrecognized_model]` warning masked real non-zero exit
    causes, and proprietary third-party binaries cannot be legally
    redistributed in an external container product. The boring, durable
    replacement is a small Rust binary (`mambo-agent`) speaking plain
    OpenAI Chat Completions (`/v1/chat/completions`) to MAMBO's gateway
    and emitting clean typed JSONL events — **provided** it explicitly
    preserves the three capabilities that make interactive harnesses
    effective on large repositories: (a) byte-stable prompt-prefix and
    cache-breakpoint layout (on `7aa7f0e6`, a 99.4% prompt-cache hit rate
    kept 244 calls / 84.6M input tokens to $0.92), (b) automatic mid-run
    context compaction before context-window exhaustion, and (c) bounded
    tool output truncation plus exact search/edit ergonomics. Keep the
    `Harness` adapter pluggable (`config/harness.*.toml`) so `mambo-agent`
    can be A/B benchmarked against `claude` on identical tickets before
    retiring external CLIs (tracked as `docs/epics/MAMBO-E-06-mambo-agent-harness.md`).

---

*Sources: the [gap ledger](./enterprise-gap-ledger.md), the
[phase-1](./reports/phase-1/escalations.md) /
[phase-2](./reports/phase-2/escalations.md) /
[phase-3](./reports/phase-3/escalations.md) escalation ledgers, the
[operator runbook](./reports/phase-3/SALSA-3-24-operator-runbook.md),
[risk-tiers.md](./policies/risk-tiers.md), the [ADRs](./architecture/adr/),
and the exit reports under `docs/reports/`. Dollar and time figures are
evidence-chain attribution as quoted in those documents.*
