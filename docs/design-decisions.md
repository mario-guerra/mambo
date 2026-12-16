# MAMBO design decisions — why the factory is shaped this way

This is a companion to the [pipeline overview](./pipeline-overview.md)
(*what each stage does*) and the [container map](./container-map.md)
(*where it runs*). This document catalogs the significant design
decisions behind MAMBO and the reasoning for each — the *why*, the
alternative that was rejected, and the consequence that was accepted.

Sources are cited inline so you can go deeper: ADRs live in
[docs/architecture/adr/](./architecture/adr/), the macro design in the
[reference architecture](./architecture/reference-architecture.md),
policies in [docs/policies/](./policies/), stage contracts in
[contracts/](../contracts/README.md), and hard-won corrections in the
[enterprise gap ledger](./enterprise-gap-ledger.md) (cited as "gap #N")
and [operator rulings](./operations/operator-rulings.md). Where a
decision lives only in code, the file path is the citation.

**Contents**

1. [The founding premise](#1-the-founding-premise)
2. [Trust and isolation](#2-trust-and-isolation)
3. [Evidence and auditability](#3-evidence-and-auditability)
4. [Economics and budgets](#4-economics-and-budgets)
5. [Quality gates and review](#5-quality-gates-and-review)
6. [Human accountability and escalation](#6-human-accountability-and-escalation)
7. [Model and agent architecture](#7-model-and-agent-architecture)
8. [Runtime topology and deployment](#8-runtime-topology-and-deployment)
9. [Orchestration and durability](#9-orchestration-and-durability)
10. [Program orchestration and the ticket DAG](#10-program-orchestration-and-the-ticket-dag)
11. [Identity, publication, and merge](#11-identity-publication-and-merge)

---

## 1. The founding premise

**Every probabilistic step runs inside a deterministic envelope; trust is
earned by evidence per change, never granted to a model.** Models are
assumed fallible at all times, so deterministic orchestration code owns
ordering, routing, bounds, and evidence recording, while model stages own
only judgment. The rejected alternative — an agent framework that lets
models drive control flow — makes failures unbounded and unattributable.
The consequence is more plumbing per stage (contracts, budgets, typed
verdicts), paid once, in exchange for every failure having a defined,
bounded path (reference architecture §1, §8; ADR-0003).

**When anything is uncertain, the factory fails closed and escalates to a
human rather than guessing.** A check that cannot positively verify
something refuses; unknown routes, unregistered profiles, missing declared
paths, absent scanners, and malformed configs all halt work rather than
proceed on a best guess. The alternative — defaulting open for
throughput — silently converts verification gaps into trust. The accepted
cost is that honest infrastructure hiccups stop work until a human or a
recorded recovery path clears them (risk-tiers.md; ADR-0013; gap #108).

---

## 2. Trust and isolation

**Each pipeline stage runs in a fresh ephemeral sandbox, destroyed after
artifact extraction.** The code stage is untrusted arbitrary-command
execution; a later stage reusing its filesystem would be judging an
environment the judged code authored (tampered test runners, PATH shims,
background processes survive into any new LLM session). Fresh containers
make every verdict a function of pinned inputs — which is what makes the
evidence chain evidence rather than testimony. Speed is recovered through
shared read-only caches, never shared mutable state (ADR-0005; gap #112).

**Sandbox speed comes from immutable, content-addressed caches keyed by
lockfile digest — never from persisting sandbox state.** Re-resolving
dependencies per stage is slow, but a mutable shared cache would let one
compromised stage poison every later one. Read-only mounts keyed by the
digest of the lockfile that produced them give most of the speed back
while keeping each stage's filesystem a function of its declared inputs
(gap #112).

**Sandboxed containers have no direct internet; the only egress is a
per-stage squid proxy enforcing a per-stage-name domain allowlist.** Each
stage container joins exactly one `internal: true` Docker network whose
only route out is its own dual-homed proxy; the policy is rendered fresh
per stage, stamped with request/stage identifiers, validated with
`squid -k parse` before start, and every denial is a structured policy
event. The alternative — a shared egress gateway or host networking —
would let one stage's compromise reach another stage's lease or the host
(infra/plane-a/README.md; config/plane-a.toml; ADR-0005).

**Agents hold no API keys; model calls go through a per-stage loopback
facade with a single revocable bearer token.** The facade binds an
ephemeral host loopback port allowlisted only in that stage's proxy
policy, serializes all calls through one admitted `GatewaySession`, and
revokes the token at stage end — making it structurally impossible for an
agent to make an unattributed or unbudgeted model call. The fail-closed
ladder (401 token → 403 identity → 400 wire profile → 429 budget → 502
provider) refuses before any provider spend
(crates/model-gateway/src/facade.rs; ADR-0006).

**Artifact collection treats sandbox output as hostile: unsafe paths,
links, special files, and excess size or count are rejected before
upload.** Credentials and collected artifacts are security boundaries,
not trusted workspace contents; a stage-scoped model credential and a
separate single-use submission token limit what a compromised agent can
persist or exfiltrate. The honest residual: none of this prevents an
agent from tampering with its *own* stage outputs — that is what
independent review and deterministic verification are for (ADR-0005).

**macOS work runs on a two-UID host worker (Plane B) instead of a VM —
with explicit triggers for upgrading to VMs.** Xcode/iOS workloads need
macOS; a supervising worker user (`fab-factory`) spawns agents as a
separate sandbox user (`fab-worker`), with a janitor that kills
processes, unloads launch agents, clears crontabs, and recreates the
agent home between stages. This is acknowledged as weaker than a VM
boundary; Tart VMs are the scheduled replacement if a dedicated host
appears, plane-B conformance fails, or usage grows beyond single-operator
dogfooding — the decision records its own expiry conditions (ADR-0005).

**Skill files (agent instructions) are T3-locked and referenced by
content hash.** A poisoned skill file is a prompt-injection vector into
every future run, so `.agent/workflows/` is on `.lockedfiles`, and stage
contracts pin skills by SHA-256 with the hash recorded in evidence — you
can always prove exactly which instructions a model ran with, and a
tampered file simply fails its pin (ADR-0003; .lockedfiles).

**Agents see only contract-named inputs, materialized into the
workspace — never ambient repository or conversation access.** Cross-stage
memory travels as typed, digest-pinned artifacts rather than shared chat
history, which keeps each stage's inputs enumerable and replayable. The
rejected alternative, long-lived agent sessions, makes verdicts depend on
unauditable accumulated context (ADR-0003).

---

## 3. Evidence and auditability

**The evidence store is the system of record: an append-only, hash-chained
log of every decision, verdict, approval, and cost.** Each envelope row
embeds the hash of the previous row, and a locked `chain_head` row assigns
gapless sequence numbers transactionally; the accepted trade-off is
factory-wide serialized evidence writes. The chain is deliberately
described as *tamper-evident*, not immutable — a precise claim that can
actually be verified (ADR-0007; reference architecture §6, §10).

**Immutability is a database grant, not a code convention.** The runtime
`factory_writer` role cannot UPDATE or DELETE evidence rows — enforced and
conformance-tested at the permission level — so no bug or compromised
service code path can silently rewrite history. Migrations run under a
separate `factory_migrate` role; the superuser URL exists in exactly one
container (backup, which must create scratch databases) (ADR-0009;
infra/compose/docker-compose.yml).

**Stored envelope bytes are hashed verbatim — no JSON canonicalization.**
Canonicalization creates a gap between what was stored and what was
hashed, and canonicalizers are themselves a defect surface. Hashing the
exact bytes makes verification a pure recomputation (ADR-0007).

**Artifacts live in a content-addressed store; the chain stores digests.**
Plans, repo maps, findings, and result trees are keyed by the SHA-256 of
their own bytes, so every stage input and output is replayable and any
byte-level tamper changes the key. Together the chain and CAS make the
question "what exactly did this stage see and produce?" mechanically
answerable (reference architecture; crates/artifact-store).

**Authority is always bound to content hashes, never to names or IDs.**
Plan approvals name the digest of the exact artifact and are consumed
atomically once; if the plan changes by a byte, the approval no longer
applies. The rejected alternative — approving "the plan for ticket X" —
can be silently re-pointed at different content (crates/approvals;
pipeline overview §6).

**Chain verification runs before every autonomy decision, daily, and
before export — and a failed verification is a loudly dead process.** The
`verify-chain` container exits nonzero on failure, so a broken chain is a
visibly stopped container rather than a quiet log line; the ratchet
refuses to evaluate over an unverified chain (ADR-0007;
infra/compose/docker-compose.yml; risk-tiers.md).

**Agent-influenced text is rendered as hostile input, never trusted
Markdown or HTML.** Model output that reaches a PR comment could forge
status blocks, mention arbitrary users, or hide content in comments;
rendering discipline plus deterministic truncation at GitHub's limit
closes that injection surface (ADR-0007).

**Costs are labeled by accounting class; imputed subscription costs are
never mixed with metered spend.** Cost-per-outcome analysis survives only
if the numbers are honest about their provenance — claiming invoice
precision for estimated spend would corrupt every economic decision made
on top of it (ADR-0006).

**Backups count only after being proven restorable.** Each `pg_dump` is
restored into a scratch database and chain-verified *before* the dump
gets a `verified` manifest record; retention counts only verified dumps.
The alternative — trusting that a dump file is a backup — discovers
corruption at the worst possible moment (crates/backup;
docs/operations/backup-restore.md).

**In-doubt work is never guessed at, but the operator gets an
evidence-backed reconciliation path.** Fail-closed handling of unrecorded
work is correct, yet without a way to attest or void what actually
happened, ordinary restarts force wasteful full retakes; the two are
designed as a pair (gap #108).

---

## 4. Economics and budgets

**A thin in-process model gateway owns routing, budget enforcement, and
invocation attribution.** Every model call flows through one library (not
a network service), which maps each stage to a versioned route, reserves
expected cost against a daily ceiling before the stage runs, attributes
actual tokens and cost per call, and settles unused reservation at stage
end. Unknown routes fail closed. The accepted weakness: agents that
cannot route through the gateway get reconciled-and-labeled spend rather
than precisely metered spend (ADR-0006; config/routing.v2.toml).

**Admission refuses calls that cannot possibly be useful before any money
is spent.** Expected cost carries a 2.0 safety factor; per-call output is
clamped to affordable tokens; a call whose input alone exceeds budget, or
whose affordable output falls below a minimum-useful threshold, is
refused up front. Cost expectations recalibrate from trailing medians (20
completed stages, or immediately on >1.5× divergence) rather than static
guesses (ADR-0006).

**Token efficiency is an architectural invariant, not an optimization
pass.** Prompts are assembled prefix-stable (static content first) so
provider KV-caching actually hits; stages receive narrow tool allowlists
instead of a global catalog; planners get a two-tier repository map plus
targeted file contents, never a live checkout or whole-file dumps. The
goal is selecting useful context, not blind truncation; response caching
was explicitly rejected in favor of provider-side prefix caching
(ADR-0008).

**Budget and loop limits are policy with a recorded exception path — not
immutable constants.** A human may grant bounded additional review
iterations or budget, and the grant is recorded on the chain; hard limits
with no extension protocol force operators to choose between abandoning
intact work and tampering with the audit trail. The bound survives
because every extension is a named, accountable human decision
(gaps #73, #109).

**A grant is consumed when exercised, not when armed.** If admission or
provisioning fails before the first model call, the grant is returned —
"never exercised" and "exhausted" are distinguishable states. Otherwise
infrastructure flakes burn scarce human-authorized capacity (gap #79).

**Budget exhaustion checkpoints work instead of destroying it.** Resumable
work is preserved separately from attested stage output, so an authorized
budget increase continues from the checkpoint rather than re-buying
everything; paired with this, a budget death never forces replanning by
itself — after an accountable rejection, the same converged plan re-arms
(gaps #91, #93).

**Verification-stage budget failures get a surgical resume, not a
rebuild.** When review dies on budget, the built and pinned tree is
intact; a recorded `granted-review-budget: 1.5x` grant resumes *at
review* over the same pinned artifacts, extending only the review caps
(gap #88; crates/orchestration/src/execution/resume.rs).

**Fixed turn caps are not used as proxies for workload shape.** A
legitimately large task can exceed a cap without looping; limits must
reflect actual scope and pair with a safe recovery path for intact work,
otherwise the cap punishes honesty about scope (gap #89).

**Retry eligibility is classified by failure rationale, not a single
taxonomy label.** A budget-admission refusal where no model produced
defective content is an environment fault and is re-dispatchable without
a new plan; transient platform faults get a bounded, accountable
disposition that preserves take lineage. A retry should cost a new
execution, never discard a valid converged plan (gaps #62, #85, #77).

---

## 5. Quality gates and review

**Every stage runs under a typed contract with an explicit verdict
vocabulary and bounded, named failure routes.** Verdicts are `pass-fail`,
`go-hold`, or `report-only`; a `go-hold` stage must name its
`route_on_hold` and a `max_loops` between 1 and 10. Planning allows
critique→revise at most 5 loops and happy-gate→revise at most 3;
execution allows 3 review holds, 3 verify failures, and 2 test failures
before escalation. Exhaustion never retries forever — it escalates with
the final defect list attached (contracts/schemas/stage-contract.v0.schema.json;
contracts/stages/; crates/orchestration/src/execution/machine.rs).

**The builder never approves its own result; evaluators must be provably
different models.** Code and fix stages are `report-only` with
independence `none`; critique, happy-gate, and review declare
`independence: "different-model"`, and the contracts require the code and
review model sets to be disjoint. A model grading its own homework is not
evidence (contracts/stages/README.md; ADR-0003).

**Independence extends down to the agent harness, and routing authority
stays with the platform.** `config/harness.v1.toml` pins which CLI agent
runs each execution stage (builder and reviewer on different vendors);
harness-level model fallbacks and subagent model selection are pinned or
disabled, and observed-versus-routed model divergence is flagged. This
exists because a production incident showed a reviewer silently inheriting
the builder's model via harness fallback — independence is a property to
verify, not assume (gap #103; config/harness.v1.toml).

**A HOLD requires material defects; a GO is required when none remain.**
Only findings that would fail an acceptance criterion or force rework
justify blocking; style preferences are non-blocking advisories. Without
the second half, a risk-averse evaluator can hold forever at real cost
(contracts/stages/README.md; .agent/workflows/critique.md).

**Reviews must be exhaustive and traceable to acceptance criteria, and
reviewers get the same contracts the builder got.** A review carries a
criterion-by-criterion coverage table and enumerates all material defects
even when one already justifies the HOLD — withheld findings create
repeated, expensive review rounds. A required output file must be
recognized as in-scope, not reported as a violation because the reviewer
wasn't told it was required (gaps #81, #83).

**Review standards are pinned to what the ratified ticket actually
permits.** A reviewer may not turn an unadopted external standard into a
blocking defect; scope declarations from predecessor tickets inform the
review, and contradictions become advisories or escalations. Operator
ruling #2 applied this concretely: the ticket-ratified in-memory session
store is the production authority, and imposing an unstated durability
standard is reviewer overreach (gap #110; operator-rulings.md).

**Review findings are grounded against the actual workload tree; phantom
findings demote instead of block.** A "finding" citing code that isn't
there is a model hallucination, and letting it block the member converts
hallucination into veto power (crates/orchestration/src/autonomy/mod.rs).

**Re-review judges whether prior findings were addressed — it does not
restart from scratch.** The fix stage returns through verify to a review
that receives the prior findings and the fix diff; and review closure
must be monotone and machine-verifiable, because the same finding
surviving repeated rounds indicates a verification-harness gap, not a
need for more sampling of the same distribution (machine.rs; gap #102).

**Test strength is itself tested: scoped mutation testing is part of the
verify design.** Passing tests prove little if the tests are weak;
deliberately injected bugs that survive the suite are reported as named
findings, scoped to the member's deliverable paths under a wall-time
budget (docs/tickets/phase-3/MAMBO-3-51-mutation-testing.md).

**The factory's most intricate state machine is formally modeled twice,
with enforced parity.** The Gate-D decomposition machine has a TLA+ spec
(exhaustive state exploration proving safety and termination) and a
Stateright twin whose explored states come from the *real production
machine* via its public API — asserting distinct-state parity (80 states,
depth 12) so the formal model cannot silently rot while the code moves
(specs/tla/GateD.tla; crates/orchestration/tests/gate_d_stateright.rs).

**New designs get the same treatment: a model may write the TLA+ spec,
but only a deterministic checker decides whether it holds.** Design
verify runs between architecture acceptance and decomposition; a
counterexample trace is threaded verbatim into the revise loop so the
model sees exactly how its design breaks
(crates/orchestration/src/design_verify.rs; scripts/design-verify.sh).

**Only ecosystems with a registered verification profile may receive
program logic.** Full profiles require hermetic tests,
warnings-as-errors analysis, canonical formatting, and reproducible
dependencies (tier 1: Rust, TypeScript/Node, Python, Go); admission
fails closed when program logic maps to no profile. The boundary is
deterministic verifiability, not language popularity — support files can
still be generated under reduced checks, honestly labeled (ADR-0013,
draft; config/verification-profiles.v1.toml).

**"Done" includes the user boundary, not just hermetic green.** Hermetic
tests establish internal consistency, not that a live provider accepts
your calls or that a user can operate the product; live probes, contract
round-trips, production-build smoke tests, and browser acceptance are
part of acceptance where applicable. Operator ruling #1 authorized
Playwright as a dev dependency for exactly this reason (gaps #84,
#87–#98, #100; operator-rulings.md).

**Builders follow a build method, not just a post-hoc self-audit.**
Inventory requirements, map them to files and tests, draft tests first,
then implement — omissions get caught before the expensive review round
instead of by it (gap #82).

**A control that predictably rejects honest work is removed when a
stronger control already covers the risk.** The T2 `path-agreement`
predicate was false by construction for ticket-document paths while
tier-raise already selected the stricter bar — so it was removed with a
documented restoration condition. A never-passing predicate teaches
operators to rubber-stamp overrides, which is worse than no predicate
(gap #106).

---

## 6. Human accountability and escalation

**Approval requirements are derived from policy data, not hardcoded into
workflows.** `crates/policy` evaluates risk tier and measured track
record; no workflow contains "a human must approve this" as code. Policy
is versioned, reviewed data — changing the human's role in the loop is
itself a governed change (docs/policies/risk-tiers.md).

**Risk tiers are computed from touched paths by impact and
reversibility, and the tier can only ratchet up.** Declared paths set a
floor; observed changes may raise but never lower the tier; a request
with no declared paths fails closed to T3. This prevents an incomplete
scope assertion — whether careless or adversarial — from reducing the
applicable safeguards (risk-tiers.md).

**`.lockedfiles` is the authoritative, machine-checked T3 boundary.** The
glob file governs; the policy document's table is only prose, and a
committed test (`contracts/tests/policy-consistency.test.mjs`) fails if
the two diverge. Policies, ADRs, contracts, schemas, CI workflows, and
skills all live behind it, because these are the files whose silent
modification would subvert every other control (risk-tiers.md;
.lockedfiles).

**Autonomy grows only through a measured ratchet, and demotion is
automatic while promotion requires a human.** Promotion needs ≥95%
acceptance across 30 outcomes with zero policy violations and reverts,
over a verified chain with verified evaluator independence; a defect or
revert demotes immediately. At n=1 operating history, T2+ promotions
beyond sampled review are honestly disabled rather than extrapolated
(risk-tiers.md; ADR-0011).

**A ≥10% human post-merge sampling floor is permanent.** Even at full
earned autonomy, sampled human review continues — both as a tripwire and
to preserve human feedback as calibration data. Autonomy reduces routine
synchronous review; it never eliminates human contact with the output
(risk-tiers.md; ADR-0011).

**Escalations park work; every disposition is chain-recorded before
anything moves.** Failure classes are typed — transport retries with
backoff, format gets a bounded repair loop, semantic failures route or
escalate, and policy denials are *never* retried, because retrying a
security signal converts it into noise. Even `mambo kill` becomes
evidence (ADR-0003 failure taxonomy; pipeline overview §13).

**Operator rulings are named, recorded precedents folded into future
work.** Product-acceptance judgments (a new dependency, a ratified
storage authority) are written as rulings referenced by Gate-D
ratification rather than living in chat history, so the next reviewer and
the next ticket inherit them (docs/operations/operator-rulings.md;
ADR-0012).

**Plan rejections hill-climb instead of starting over — until
hill-climbing stops helping.** An operator rejection arms a revision take
that resumes from the rejected take's context with a revision-basis
document framing the rejection; two consecutive revision-armed rejections
plateau back to a fresh take (`revision-plateau` measure). Blind fresh
retries re-buy work; unbounded revision chases a local optimum
(crates/orchestration/src/plan_resume.rs).

**Bounded operator kill switches exist at every level.** Per-request
wall-time, token, USD, and tool-call limits halt and escalate; loop
detection bounds turns; a factory-wide pause halts intake and suspends
work at checkpoints (risk-tiers.md).

---

## 7. Model and agent architecture

**Probabilistic stages run commodity headless CLI coding agents under
supervision, rather than a bespoke agent framework.** This buys
tool-use, repo navigation, and self-correction capabilities the market
already ships, while the factory supplies the envelope: contracts,
budgets, typed artifact parsing, and bounded format-repair. The accepted
cost is maintaining vendor-specific adapters and parsing contracts
(ADR-0003).

**The control plane is Rust.** The compiler and clippy act as a
deterministic structural check on model-generated code — a free, strict
reviewer that runs before any model reviewer — and the choice doubles as
an infrastructure-credibility signal. TypeScript, Go, and Python were
rejected for weaker fit; the accepted cost is slower iteration
(estimated 1.3–1.5×, recorded as a guess pending measurement)
(ADR-0002).

**Planning stages are direct library calls inside the engine — no
sandbox, no facade.** No untrusted agent subprocess is involved: planning
contracts carry empty tool allowlists, so the model only transforms
pinned context into typed artifacts. Sandboxing them would add cost and
latency without a threat to contain (contracts/stages/architect.v0.json;
container map §6).

**Model independence is claimed in honest tiers, not as a blanket
guarantee.** The factory's outputs build and deploy without any model
vendor; operation supports any endpoint speaking the pinned
OpenAI-compatible profile; convergence *quality* on a particular model is
explicitly not claimed. A weaker model produces more escalations and
budget exhaustion — never weaker gates, which stay fail-closed
(ADR-0010).

**Malformed model output is a format failure with a bounded repair loop —
never coerced.** Free text that doesn't parse into the typed verdict gets
a counted re-prompt (0–3 repairs by schema); persistent failure becomes a
semantic failure. Silently coercing or best-guessing output would launder
model noise into recorded verdicts
(contracts/schemas/stage-contract.v0.schema.json; ADR-0003).

---

## 8. Runtime topology and deployment

**There is exactly one brain: a single engine host process, enforced by a
Postgres advisory lock.** A dedicated connection holds the lock; a second
engine exits immediately, and a disconnect releases it. One endpoint
means one registration story and one restart verb — the dual-endpoint
"stale deployment" incident class is structurally impossible
(crates/orchestration/src/engine.rs; ADR-0014 §S1).

**The engine runs on the host — not in a container — because it must
drive the host Docker daemon.** Creating and destroying Plane A sandboxes
from inside a container requires socket mounting (a sandbox-escape gift)
or a privileged broker; running on the host under launchd supervision
(`com.mambo.engine`, 10-second restart throttle) is simpler and safer
(infra/host/com.mambo.engine.plist; container map §4).

**Shutdown is graceful by design: SIGTERM stops new work but lets the
currently driven row finish.** launchd allows 5400 seconds for graceful
completion, so a deploy or reboot never bisects a stage mid-flight; the
resume loop covers the truly abrupt cases
(crates/orchestration/src/engine.rs; infra/host/com.mambo.engine.plist).

**Everything host-published binds loopback; the compose stack has zero
off-box surface.** Intake `:3000`, dashboard `:8088`, dev Postgres
`:15432`, and facade leases all bind `127.0.0.1`; intake is poller-first
(~30–60 s) so even GitHub integration requires no inbound reachability —
webhooks are an optional latency upgrade, with polling retained as the
correctness mechanism (ADR-0010; infra/compose/docker-compose.yml).

**Credentials narrow with the job.** Only the backup service holds the
superuser URL (it must create scratch databases); every other service
uses `factory_writer`; the dashboard additionally forces
`default_transaction_read_only=on` per connection, so a compromised
dashboard cannot write by grant, not by discipline
(infra/compose/docker-compose.yml).

**Every external runtime is pinned and verified before use.** Postgres,
squid, the sandbox image (digest-pinned via a loopback local registry
build), the agent CLIs, the scanners, and the TLC toolchain are version-
or digest-pinned; a floating tag is not evidence, because a runtime you
cannot name exactly is a runtime you cannot attest
(config/plane-a.toml; infra/plane-a/build.sh; container map §8).

**The factory is operator-owned, single-tenant, and local-first.** The
golden path needs one machine, a model endpoint, and an API key; local
publication to a review branch requires no GitHub credentials at all, and
the cloud path runs the same compose containers on a VM with nothing
cloud-specific added. Hosted multi-tenant operation is deliberately out
of scope (ADR-0010).

**Operator tooling obeys the same policy-as-data discipline as the
pipeline.** Write-capable verbs are governed by
`config/operator-verbs.v1.toml` (per-verb principal tiers, confirmations,
ceilings), and the MCP server for AI assistants is read-only by
construction — an operator's own copilot gets inspection, never authority
(crates/mcp-operator; config/operator-verbs.v1.toml).

---

## 9. Orchestration and durability

**Durable orchestration was bought (Restate), then deliberately retired
for a Postgres run-state projection plus resume loop (ADR-0014).** The
original call — don't rebuild workflow-engine correctness — was
reasonable, but two production program runs showed the workload
(sequential, human-paced, one machine) never exercised Restate's
guarantees while its plumbing caused the worst incidents
(endpoint-registration failures, opaque recovery, retry re-spend). The
evidence chain was already the durable truth; the run-state table is just
a queryable projection of it. Accepted trade-off: a crash may re-run one
stage, bounded by idempotency and completion reuse (ADR-0001;
ADR-0014 §S2).

**A run-state row only advances after the durable writes it
summarizes.** A stale `in_flight` row therefore causes a safe re-entry —
never lost work, never an invisible completion. Re-entry is cheap because
a completion cache recalls already-recorded stage results instead of
re-buying the model call; worst case per crash is one stage's re-spend
(crates/run-state; ADR-0014).

**Workflow starts are exactly-once because intake admits and enqueues in
a single Postgres transaction.** There is no separate ingress hop whose
failure can strand an admitted request or double-start one; the durable
admission write *is* the start (infra/compose/docker-compose.yml;
ADR-0014 §S2).

**Observability was cut to what incidents actually used: evidence and
economics live, tracing deferred.** The Jaeger/OTel pair ran for weeks
and was consulted in zero incidents — every investigation went through
the evidence chain, Postgres, and engine logs — so ADR-0014 removed the
containers while keeping OTLP export compiled in behind a config flag.
Deleting unexercised infrastructure is itself a recorded decision
(ADR-0007; ADR-0014 §S3).

**Schema changes flow only through `mambo migrate`: an embedded,
hash-checked registry with immutable applied migrations.** Each crate
ships its migrations registered by crate, name, and content SHA-256; an
applied migration whose file hash changes aborts the runner, and runs are
serialized by an advisory lock. Baseline-all was rejected because it
could mark unapplied migrations complete; baselining names identities
explicitly (ADR-0009).

**Waits on external infrastructure are bounded, probed, and honest about
failure.** Readiness probes verify the behavior a dependent needs (not
mere process existence), deadlines keep blocked work from freezing the
engine loop, and process health alone is never treated as engine
liveness (gaps #100, #107).

---

## 10. Program orchestration and the ticket DAG

**The program layer is a governed path from epic to sequenced work,
reusing existing primitives rather than adding an orchestration
substrate.** Epic → PRD → architecture → ticket DAG runs as a durable,
evidence-chained workflow using the same critique, approvals, linting,
and merge machinery; humans ratify at Gate P (PRD) and Gate D (ticket
plan). Gate D auto-grants per-ticket plan approvals only for T0/T1 —
T2+ still requires fresh human plan approval (ADR-0012).

**A member gets at most two attempts — one original lineage plus one
post-disposition re-plan — before the program parks.**
`MAX_MEMBER_ATTEMPTS = 2` bounds autonomous spend per member; beyond it,
only a recorded human grant (an extra attempt after a REJECTED
disposition, or a budget-envelope extension by the member's ratified
allocation) continues the work. The bound survives because every
extension is an accountable decision on the chain
(crates/orchestration/src/program_dispatch/mod.rs; gap #109).

**Dispatch narrates every derived action on the evidence chain *before*
performing it.** A crash between narration and action then converges on
resume instead of double-running; combined with idempotent side effects
and completed-stage reuse, autonomous dispatch never re-buys finished
work (ADR-0012; pipeline overview §7).

**Later tickets re-pin atop the lineage's newest merge commit.** Each
ticket builds on what actually landed, not the stale program base —
otherwise every member after the first is verified against a fiction
(crates/orchestration/src/program_dispatch/driver.rs).

**Dispatch is serial at launch; parallelism is permitted only with
merge-attestation safeguards.** Parallel members require disjoint
declared paths, common-base batch barriers, deterministic merge order,
and integration verification of the composed tree — because without
them, no member's evidence attests the tree that actually merged
(ADR-0012; gap #105).

**DAG edges are validated at the seam level, and ratified DAGs accept
recorded corrections.** Every consumed interface must be supplied by an
ancestor ticket — narrative-only dependency reasoning caused a costly
misordering — and an accountable operator can amend an edge
post-ratification rather than re-running the whole planning pipeline
(gap #111).

**Oversized greenfield work is routed to a program of bounded member
pipelines at intake.** A single build/review/fix cycle degrades on large
scopes; decomposition keeps each cycle within the size the gates handle
well. Classification starts with deterministic heuristics, with the
routing decision recorded (gap #90).

**Members must be completable purely by committing files.** The
commit-only member lint rejects, at planning time, members that demand
human-held artifacts or read-only "discovery" work — before execution
money is spent on a member that can never converge (pipeline overview
§5).

---

## 11. Identity, publication, and merge

**The factory acts on GitHub as a machine App identity with per-repo,
minimum-permission installation tokens — never a person's credentials.**
Tokens are scoped to the single repository in the request and actively
revoked at stage end; since GitHub fixes token TTL at ~1 hour, a failed
revocation is treated as a security event, not a cleanup chore.
Code-signing and human-approval identities remain with the human
(ADR-0004).

**Publication is gated by fail-closed admission guards on the host.**
Pinned `gitleaks` (secrets), pinned `cargo-deny` + advisory DB
(dependencies), the locked-files check, and test-integrity guards all
run before anything leaves the factory — and a missing, wrong-version,
or crashing scanner *refuses* publication, because a guard that cannot
verify cannot approve (crates/gh; pipeline overview §8).

**Merge authority is a deterministic evaluator over verified evidence,
with its verdict recorded before any git operation.** The engine
recomputes risk from actual changed paths, applies operator-authored
evidence bars per workflow × tier, and derives ratchet state from the
chain rather than a mutable table. Model-evaluated merge and
unconditional green-CI auto-merge were rejected as unauditable or blind
to blast radius and reversibility (ADR-0011; config/merge-bars.v1.toml).

**No merge without a proven revert path.** Automated revert must exist
and pass its test before autonomy applies; reversibility is a predicate,
not an aspiration — it is what makes "sampled" autonomy recoverable when
sampling catches a defect (ADR-0011).

**`auto` (unconditional merge) is deliberately unspelled in the
configuration.** The engine refuses it until a trailing track-record
window justifies it, revert automation exists, and an operator edits the
file; the strongest autonomy level requires both earned evidence and an
explicit human act. T3 remains `mandatory`, hard-pinned in code and
backstopped by branch protection — the App cannot approve its own PRs
(config/merge-bars.v1.toml; ADR-0011; ADR-0004).

**Autonomous delivery composes the exact same pipeline as the operator
verbs — and owns no policy of its own.** `crates/delivery` invokes the
same publish pipeline (scanners included) and the same merge engine with
the same prerequisites, so an autonomous invocation writes identical
durable records and cannot relax a bar; the lane is off until the
operator configures a publication target (crates/delivery; pipeline
overview §8).

**A human merging by hand is adopted, not refused.** If the operator
merges a published branch through normal git, the engine verifies
ancestry and per-path content fidelity against the published result tree
and records the operator's merge commit as the merge record — keeping
program dispatch flowing instead of fighting the human for ceremony
(crates/merge; pipeline overview §9).
