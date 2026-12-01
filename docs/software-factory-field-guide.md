# Field guide: building an AI software factory

Lessons, pitfalls, and resolutions from building SALSA — a working AI-native
software factory that plans, builds, reviews, tests, and publishes changes to
its own codebase under policy-governed autonomy. This guide is written for an
engineer or architect starting a similar build. Every claim traces to a repo
document; citations use gap-ledger row numbers (`#N` →
[enterprise-gap-ledger.md](./enterprise-gap-ledger.md)), escalation IDs
(`E2-NN`/`E3-NN` → [phase-2](./reports/phase-2/escalations.md) /
[phase-3](./reports/phase-3/escalations.md) escalation ledgers), and ticket IDs
(`SALSA-N-NN` → `docs/tickets/`).

**What "supervised autonomy" means here.** There is no hardcoded
human-in-the-loop step in any workflow. Approval requirements are computed by
policy as a function of risk tier × measured track record
([risk-tiers.md](./policies/risk-tiers.md)): deterministic tier classification
over declared paths (fail-closed to the strictest tier), a machine happy-gate
whose evaluator must be provably independent of the planner, a ratchet that
loosens only on chain-verified evidence, and a 10% human sampling floor that
never reaches zero. Every gate fails closed; every decision lands on a
hash-chained evidence store.

**How to read this.** Each entry is: the pitfall, what it cost, the fix, and
the generalized principle. Dollar figures are real model spend from the
evidence chain. The short version of the whole guide: *your factory will fail
exactly where two contracts silently disagree — spec vs plan, plan vs
executor, repo vs image, guard vs corpus, accounting vs reality. Lint every
pair of contracts against each other at build time, because the runtime
discovery costs money and converged plans.*

---

## 1. Spec & ticket authoring for machine consumption

Tickets are the factory's input contract. Most expensive failures in this
project were spec defects discovered by machines that did exactly what the
spec said.

**Planners have no code access — carry a binding source contract.** The
planning stage sees a context snapshot (repo map + declared targets), not a
live checkout. A ticket requiring internal API changes must carry the complete
contract: exact signatures, file paths, call sites gaining edits, and where
tests live — or the critique loop deadlocks demanding verification the planner
cannot perform. SALSA-3-28's "Source contract (binding — no discovery gate
needed)" section is the template
([ticket](./tickets/phase-3/SALSA-3-28-reservation-release-at-settlement.md) §2).
*Principle: anything the planner must know but cannot verify from its inputs
belongs verbatim in the ticket, marked binding.*

**Unverified "verified facts" burn whole plan runs.** SALSA-2-02's ticket
claimed new contract files were "picked up automatically," omitting a
pinned-set test assertion; AC1 and AC3 were jointly unsatisfiable and the
builder hit the wall after planning spend (E2-13). SALSA-3-03's ticket
asserted intake persistence that didn't exist (E3-01). *Principle: every
normative claim in a ticket needs a source citation (`path:line`), and an
amendment protocol: contradictory layered amendments trigger a clean rewrite,
not another layer (E2-08 fix #4).*

**Self-contradictions deadlock the loop.** A ticket that forbids changes
outside crate X while its source contract mandates call-site edits in crate Y
gives the critique gate a genuine, unresolvable defect. SALSA-3-28 §5 resolves
it by explicit exception: "no change outside `model-gateway`, EXCEPT the
mechanical `.await` additions at the call sites named in §2 … explicitly
authorized by this ticket." *Principle: scope rules and prescribed mechanisms
must be checked against each other before submission; the critique gate will
find the contradiction at ~$1–2 per attempt.*

**Encode plan-shape rules the executor actually enforces.** The execution
plane accepts only commit-producing members, but planners reliably emitted
no-commit discovery members; the mismatch burned a converged plan and $2.04
(#38, SALSA-3-25 §6). The amendment pattern that stopped it: *every member
commits its deliverable; discovery happens inside the implementing member; one
candidate commit maintained via `--amend`; exact commit subject specified*
(SALSA-3-27 §7, SALSA-3-28 §7). *Principle: planner and executor must share
one enforced member-capability vocabulary, checked at plan convergence — until
then, the ticket must state the executor's acceptance contract explicitly.*

**Amendments are the learning mechanism.** Tickets SALSA-3-25/-27/-28 each
grew an amendment section after a live failure; the amendments are inherited
forward as boilerplate. Treat ticket amendments as versioned spec patches with
the triggering escalation cited.

---

## 2. Planning / critique loop dynamics

The generate→critique→revise loop is the factory's core; it does not converge
by default.

**A gate with no materiality threshold passes nothing.** The original
critique skill said "report anything you don't like." Four planning runs,
~$7.7, zero GO verdicts, defect counts *rising* 2→5→14 across iterations
(E2-04). Fix: a materiality rubric — `DEFECT:` reserved for findings that fail
acceptance criteria, violate invariants, or force rework; style is advisory;
GO is *required* when no material defects remain. *Principle: a gate that can
never pass provides no signal; calibration ("defects must be material") is not
weakening.*

**Critique is a stochastic sampler, not an exhaustive checker — architect
for convergence.** Post-rubric, six runs and ~$17 produced 1 GO in 20
evaluator passes. Root cause (E2-08, the single most valuable investigation of
the project): each pass surfaces a different subset of real defects; full
rewrites × memoryless re-review = independent low-probability Bernoulli
trials. The fix made the loop convergent: (1) gates publish structured
findings consumed by the next pass; scoped re-review verifies each prior
defect resolved and reviews only changed regions; (2) revise makes minimal
targeted edits, with a deterministic line-diff artifact; (3) revise consumes
*whichever gate held last* (the original wiring fed it a stale GO critique —
revise literally couldn't see why it was revising); (4) a context floor
(dependency manifests, locked-file register) always included. Result: 3→1→0
defects over three passes, $2.62 vs ~$17. *Principle: give the loop memory,
diffs, and a materiality bar, and route gate findings to the reviser — or
every iteration is a fresh coin flip.*

**Plans must not invent architecture.** Forced to make a plan executable
against a ticket with a false premise ("the existing migration flow"), the
revise stage competently designed a whole migration mechanism at plan level —
rejected at ratification because a per-ticket plan binds nothing and is
undiscoverable as architecture (E2-09 → ADR-0009). *Principle: plans resolve
ambiguity only within ticket scope; cross-cutting gaps escalate to an ADR.
Write this boundary into the planning skill.*

**Teach the planner its escape hatches.** Two runs escalated identically
because the architect skill, unable to verify sources from the snapshot, kept
deferring verification to a "future addendum" instead of restructuring into a
discovery-first plan (E3-02/E3-03). Fixing the *skill* (SALSA-3-09) and
re-running the parked tickets as regression tests converged both. *Principle:
repeated identical escalations are a skill defect, not a ticket defect; fix
the skill, then re-run the failures as its regression suite.*

**Budget the loop, cap it, and expect caps to bind on convergent runs.**
Raising `max_loops` 3→4 (~$0.60/iteration of insurance) rescued loops dying at
the cap while converging monotonically (E2-06). Track cumulative planning
spend per ticket; it is your loudest signal of a spec or skill defect.

---

## 3. Review-loop dynamics: holds are usually right

**Treat reviewer holds as spec bugs; amend the ticket, don't fight the
reviewer.** Across the whole project, post-rubric holds verified true at a
rate that makes "the reviewer is wrong" the losing bet. E2-05's two final
holds were both verified (a schema contradiction and a missing dependency the
ticket forbade adding); the fix was a surgical ticket amendment, then one
clean rerun. A later candidate held *solely* for carrying two commits where
the ticket demanded one — the ticket gained an explicit `--amend` rule rather
than a reviewer override (SALSA-3-27 §7). *Principle: a hold loop encodes a
real contradiction between the spec and reality; the cheap exit is amending
the spec, with the hold cited.*

**Evaluator independence must be machine-checkable, or it isn't
independence.** The happy-gate's model set must be disjoint from the
planner's, *as recorded per-stage in the evidence envelope* — and non-empty,
because the empty set is disjoint from everything and is exactly what a faked
evaluator looks like ([risk-tiers.md](./policies/risk-tiers.md)). The
autonomy ratchet refuses to loosen on outcomes whose independence is asserted
rather than checked. *Principle: one routing-table edit can silently converge
evaluator and generator; verify independence from evidence on every ratchet
evaluation.*

**Verdicts are evidence, not authority.** The machine gate's GO/HOLD feeds
the policy engine; the policy engine decides. Keeping these separate let the
gate be recalibrated (E2-04) without touching approval semantics.

---

## 4. Deterministic guards: validate against the corpus you police

Deterministic publish-admission guards (SALSA-3-05) are the cheapest, most
reliable safety layer — and the sharpest foot-gun in the project.

**A naive lexer converts valid inputs into publish outages.** The
removed-test-function guard counted raw `{`/`}` bytes, including braces in
string/char/byte literals and comments. `salsa-cli/src/main.rs` legitimately
counts 1608/1609, so an accepted, reviewed member was refused at publish and
*every future change to that file was blocked* (#43, fixed by
[SALSA-3-27](./tickets/phase-3/SALSA-3-27-literal-aware-brace-guard.md)).

**Bounded grammars accrete false-positive classes one outage at a time.**
Weeks later the *same guard's* attribute grammar refused
`#[tokio::test(flavor = "multi_thread")]` — a legitimate, pre-existing form on
main — blocking a second accepted member that merely touched the file (#44).
*Principle: before a guard ships, run it over every tracked file in the corpus
it will police, at CI time. Both outages would have been caught at the guard's
own merge for the cost of one test.*

**A guard-fix must pass the unfixed guard — and constraints must state the
guard's exact semantics.** SALSA-3-27's candidate (full of brace-bearing test
fixtures) publishes through the broken byte-counting guard it fixes. A first
candidate was refused because the live guard tracks *running depth* (refusing
on any mid-file negative dip), while the ticket constraint had only said
"equal totals." The amended constraint states the exact algorithm and ships a
verification one-liner (SALSA-3-27 §4). *Principle: when a change must pass
through the system it repairs, the ticket must encode that system's precise
current behavior, not a paraphrase.*

**Guards must understand provenance, not just diffs.** Publication silently
deleted a tracked-but-ignored file because result-tree reconstruction used a
`.gitignore`-respecting `git add -A` over a fresh index; review GO and tests
PASS could not catch it (E2-22). Fix: force-stage only validated result-tree
paths, plus an admission invariant — any deletion relative to the pinned base
must be attributable to the declared change set, else refuse. *Principle: the
publish path must be fidelity-preserving by construction and guarded
fail-closed on unexplained deletions.*

---

## 5. Budget & spend controls

**Ceilings work; reservation hygiene is the hard part.** The factory-wide
daily spend ceiling (SALSA-3-04) did its job — a runaway day was bounded to a
known amount, fail-closed. But stage reservations released only at UTC
rollover, so terminally parked/escalated requests stranded their unconsumed
reservations: ~$20 of a $34.65 standing reservation belonged to dead requests,
and the ceiling refused a live member one fix short of completion — twice in
one day, at $0.00 marginal spend (#42, escalations seq 51/75). Fix: terminal
states release their remaining reservation at settlement
([SALSA-3-28](./tickets/phase-3/SALSA-3-28-reservation-release-at-settlement.md)).
*Principle: fail-closed accounting that never releases converts a safety
ceiling into an end-of-day availability cliff; the ceiling must reflect live
exposure.*

**Settlement is awaited inline, never spawned.** A fire-and-forget settlement
task can be lost at process exit — recreating the exact bug being fixed.
SALSA-3-28 §2 makes `revoke` async and awaits reconciliation before returning;
double revocation settles nothing twice; reconcile failures surface through
the existing event buffer, non-fatally. *Principle: money bookkeeping rides
the synchronous path of the lifecycle event that triggers it.*

**Meter everything, attribute everything.** Per-stage expected-case admission
× safety factor, per-call enforcement where traffic routes through the gateway,
post-hoc reconciliation where it can't (#7), and subscription-billed agents
carried as imputed cost with a recorded method (#18). The per-run dollar
figures cited throughout this guide exist because attribution was built early
(ADR-0006); they are what made every cost/benefit ruling possible.

**Kill switches are cheap; build them first.** Per-request wall-time, token,
USD, and tool-call ceilings; loop detection; one global pause flag
([risk-tiers.md](./policies/risk-tiers.md) §Kill switches).

---

## 6. Execution plane & sandbox engineering

**Toolchain contracts skew silently between repo and image — and masking
makes it worse.** The repo pinned `rust-1.100.0` (E3-05) while the sandbox
image shipped 1.95.0. Agent stages *masked* the skew (login shells exported
`RUSTUP_TOOLCHAIN`), but the deterministic test stage execs cargo as direct
argv: rustup honored the repo pin, tried a network channel sync, the egress
proxy correctly refused it, and every test stage failed in ~1.5 s — discovered
inside execution attempt #8 after $3.94 of fix-loop spend (#41). Fix: the
image build probes the shell-free exec path against the repo's actual
toolchain file; skew fails the image build. *Principle: environment contracts
are linted against each other at build time; and every stage must see one
consistent toolchain regardless of shell entry path.*

**Pin the toolchain to an exact version from day one.** `channel = "stable"`
floats: CI resolved a newer clippy than any local run and went red on main
(E3-05). The "pinned tool identity" principle (sha256-pinned scanners,
SALSA-3-02) applies to the compiler too.

**Headless stages need purpose-built skills.** Interactive IDE persona
prompts ("No direct commits — use `@review-code`") directly contradicted the
headless stage protocol ("commit is the stage output"); agents obeyed the
skill, exited in 9.5 s without mutating the workspace, and burned three
approvals (E2-21). Fix: author dedicated headless stage skills and re-pin the
contracts — don't prompt-fight a pinned skill with glue. *Principle: stage
skills are versioned factory components with different requirements from
interactive workflows.*

**Workspace provisioning must be declarative and self-healing.** A
hand-seeded execution checkout, undocumented, was silently destroyed by the
E3-09 reset; the first in-factory dispatch escalated at `git clone failed` and
burned a converged plan ($0.59) because an escalated member parks its plan
permanently (#37). *Principle: anything seeded by hand will be forgotten;
environment loss should degrade to a startup cost, not a dispatch failure.*

**Watch the disk you schedule onto.** Host disk hit 99% (a 15 GB `.tmp`
worktree outlived its ticket by two phases) while Docker crashed failing to
rotate its own logs, killing in-flight stage containers; no alert fired —
discovery was the crash (#40). Fixes: every producer bounds its own exhaust
(build-cache cap in the build script, `CARGO_INCREMENTAL=0` halving sandbox
build footprint, scratch deleted in the ticket-closure pass) and disk headroom
became an alerter check. *Principle: a platform that schedules work onto a
disk it does not monitor discovers exhaustion as an outage.* See also the
containerd tag/digest trap: removing a tag that coexists with a digest
reference drops the digest too — re-pull and inspect the pinned reference
before dispatching ([runbook](./reports/phase-3/SALSA-3-24-operator-runbook.md)).

**Isolation is layered and honestly bounded.** Separate worker/agent UIDs,
one-shot submission tokens, `env -i` spawn, an inter-stage janitor that
verifies every postcondition, default-deny egress with enumerated allows, and
hostile artifact collection — with the residual stated adversarially: a local
privilege escalation defeats all user-space controls at once, and the VM
boundary is the scheduled structural fix (#19, #4, #17). Injection defense is
structural (provenance labels, independent review, fail-closed gates, scoped
credentials), with *no scanner-based prevention claimed*
([injection-defense-model.md](./reports/phase-3/injection-defense-model.md)).

**Isolate tests from production state.** Live DB-backed tests created schema
directly on the operator's real stack, breaking the next migration (E3-06).
Fix: a disposable scratch-database harness whose first act is *refusing any
database named `factory`* before any connection or DDL. Relatedly, `salsa
migrate` asserts migration-role ownership of every managed table before DDL,
because tables once applied as superuser broke later ALTERs (E3-07).

---

## 7. Durability & backups: the chain that wasn't permanent

**Hash-chaining gives tamper-evidence, not permanence.** Every durable store
— evidence chain, CAS artifacts, intake/approvals, spend history, Restate
state — lived in Docker named volumes inside one desktop VM. A VM disk reset
destroyed the entire live evidence chain; no backup existed anywhere (E3-09,
#36). Neither architecture reviews, external audit rounds, nor eight prior
escalations caught it. What survived: everything in git — code, tickets, every
human-readable report. *Principle: the durability claim of an append-only
store is a backup/DR property, not a data-structure property; give the
database the same off-host survivability version control gives your documents.*

**The remediation shape (SALSA-3-23):** interval `pg_dump` to a mount outside
the VM failure domain, *every dump restore-verified into scratch with a clean
chain verification before it counts*, manifest + retention, alerter checks for
`backup_stale` and `backup_verification_failed`, a rehearsed restore drill,
and recorded RPO/RTO (6 h / <1 min). An unverified backup is a hope.

**Unobserved infrastructure fails silently — the alerter earns its keep
immediately.** Deployed minutes after the reset, the brand-new alerter
(SALSA-3-20) fired chain/queue/spend failures within seconds of boot against
the empty store. The same seam later absorbed backup-staleness and
disk-headroom checks. *Principle: build the alerter early and make every new
"this could fail silently" lesson a check on it.*

**Merge ≠ deploy.** Service binaries bake into images at build time;
post-merge container restarts deployed nothing, and both running images were
two days and nine merges stale before behavior exposed it (E3-08, #34). The
rebuild then exposed a boot crash no unit test could catch — fixed with a
smoke test that boots the *real compiled binary* (SALSA-3-16). *Principle:
track which commits are inside which running image, make merge imply redeploy
for affected services, and smoke-test the actual artifact you ship.*

---

## 8. Instruction & contract consistency

**Repo-committed agent instructions are config — lint them against the
pipeline contract.** A stale `AGENTS.md` still carried Phase-1 rules; the
first sandboxed agent to start work read it, correctly ruled the
factory-supplied Phase-3 ticket a violation of binding repo instructions, and
refused to commit — escalating in 19 s for $0.13. The stale file was itself
locked so no agent could fix it (#39). *Principle: the agent's refusal was
correct fail-closed behavior; the system owed it consistent instructions. Keep
the repo instruction file phase-agnostic (invariants only; the stage-supplied
ticket is authoritative for scope) and regression-test it against the
stage-input contract so a contradiction is a build failure, not a runtime
escalation.*

**The same class recurs everywhere.** Toolchain pin vs image (#41), plan
member vocabulary vs execution acceptance (#38), ticket scope vs source
contract (SALSA-3-28), locked-path prose vs the normative glob file (resolved
by a machine-checked mirror block,
[risk-tiers.md](./policies/risk-tiers.md)). *Principle: for every pair of
documents/configs that can disagree, either derive one from the other or add a
CI check that fails on divergence.*

**Normative text needs a single authority.** Where prose summarizes a
machine-readable source (the T3 path list), state explicitly that the prose
carries no authority and let a committed test enforce sync.

---

## 9. Evidence chain & auditability

**Make every decision a digest-bound evidence record.** Approvals bind to a
plan digest; dispatch consumes exactly one reserved exact-match approval;
gate-GOs bind to the result-tree digest; publications must match request id
*and* digest exactly ([runbook](./reports/phase-3/SALSA-3-24-operator-runbook.md)).
This is what makes "re-running is safe, replacing is a race" a mechanical
fact rather than operator folklore.

**What the planner saw must be replayable.** The repo-map/context snapshot is
a digest-addressed artifact on the chain (#24). Any future retrieval system
that cannot be replayed is not an acceptable substitute without an equivalent
evidence mechanism. This property paid for itself in every post-mortem in this
guide.

**Design the throughput ceiling consciously.** A factory-wide gapless counter
behind a single row lock serializes all evidence writes — a deliberate v1
ceiling with a known sharding path (#20). Say the ceiling out loud in the ADR.

**Observability is what makes defects cheap.** The E2-21 no-commit defect was
diagnosed *in minutes* because full-lifecycle spans (workflow → stage → facade
→ per-call GenAI) had just landed (ADR-0007). Un-evidenced seams rot: every
one of ~40 historical converged plans sat in `awaiting-ratification` forever
because plan consumption happened outside the factory, invisible until a runs
index made the structural truth undeniable (#35). *Principle: an un-evidenced
handoff is a gap you cannot even measure until you build the view that exposes
it.*

**Instrument before you need it; verify the chain routinely.** `verify-chain`
after every journey; ratchet evaluations are gated on a passing verification
([risk-tiers.md](./policies/risk-tiers.md)).

---

## 10. Operator workflows

**Close the direct lane early and mean it.** Twice the supervising architect
fixed factory defects directly on main (E3-04 flaky test, E3-05 lints). The
operator ruling closed that lane permanently: the architect is scaffolding,
not a runtime component; factory defects are remediated by the factory through
the same gated pipeline, operator as the only human touchpoint (#32). The
discipline was tested immediately — the guard fix SALSA-3-27 published
*through the factory's own broken pipeline*, no bypass taken (#43).
*Principle: every direct fix is autonomy your factory never earns; the
self-healing loop is just another intake producer.*

**Escalation dispositions are accountability, not retries.** An escalated
member parks its plan permanently; recovery is a fresh planning run
([runbook](./reports/phase-3/SALSA-3-24-operator-runbook.md)). Append-only
escalation ledgers with explicit operator rulings (`PARKED`, `FIXED`,
`RULED`, regression-outcome closures) are the project's institutional memory —
this guide is essentially a digest of them.

**Uncertain submission: wait, never re-dispatch.** If ingress submission
errors, the outcome is unknown; resubmitting the same durable request is
idempotent, but dispatching a replacement races the in-flight one. The
refusal table in the runbook turns every parked state into exactly one
operator action.

**Manual settlement needs the same discipline as code.** The stranded-
reservation outage (#42) was relieved by a documented operator procedure with
explicit preconditions (verify nothing in flight), a bounded SQL statement
(never touch attributed spend), and an explicit note that it mirrors what the
ticketed fix automates. *Principle: an operator workaround is a spec for the
automation that replaces it — write it that way.*

**Merge authority scales with blast radius, by written policy.** The operator
defines the evidence bar per tier; auto-merge waits on tripwires, revert
automation, and an honest n=1 bound (promotions past sampled review disabled
for production code while one person is requester, approver, and sampler)
(#21, #33, [risk-tiers.md](./policies/risk-tiers.md)).

---

## 11. If we started again: build and validate in this order

1. **Evidence chain + CAS + digest-bound approvals first.** Every later
   lesson was learnable only because decisions and artifacts were on a
   verifiable chain (ADR-0007; §9).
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
7. **A ticket contract lint** enforcing source citations, binding source
   contracts for internal-API work, scope/mechanism consistency, and the
   executor's member-acceptance rules (§1; SALSA-3-10/-3-11).
8. **One member-capability vocabulary** shared by planner and executor,
   enforced at convergence — decide up front whether evidence-only members
   exist (#38).
9. **Deterministic publish guards, each validated against every tracked file
   in the corpus it polices, in CI, before it ships** (#43, #44, E2-22).
10. **Headless, purpose-built stage skills** pinned by content hash — never
    reuse interactive personas (E2-21).
11. **Phase-agnostic agent instructions, regression-tested against the
    stage-input contract** (#39).
12. **Declarative, self-healing workspace provisioning** — no hand-seeded
    state anywhere (#37).
13. **Merge-implies-redeploy with real-binary smoke tests** from the first
    deployed service (#34, E3-08).
14. **Scratch-database test isolation that refuses the production database by
    name**, and migrations that assert role ownership before DDL (E3-06,
    E3-07).
15. **Risk tiers + autonomy ratchet with machine-checked evaluator
    independence and a sampling floor** — written policy before the first
    autonomous action ([risk-tiers.md](./policies/risk-tiers.md)).
16. **Close the direct-fix lane** as soon as the pipeline can carry its own
    repairs — and prove it by shipping a factory fix through the broken
    factory (#32, #43).
17. **Keep a gap ledger and append-only escalation ledgers from day one.**
    Every deliberate cut recorded as an engineering judgment with its scaling
    path is what turns incidents into a roadmap instead of folklore
    ([enterprise-gap-ledger.md](./enterprise-gap-ledger.md)).

---

*Sources: the [gap ledger](./enterprise-gap-ledger.md), the
[phase-1](./reports/phase-1/escalations.md) /
[phase-2](./reports/phase-2/escalations.md) /
[phase-3](./reports/phase-3/escalations.md) escalation ledgers, the
[operator runbook](./reports/phase-3/SALSA-3-24-operator-runbook.md),
[risk-tiers.md](./policies/risk-tiers.md), the [ADRs](./architecture/adr/),
and the exit reports under `docs/reports/`. Dollar and time figures are
evidence-chain attribution as quoted in those documents.*
