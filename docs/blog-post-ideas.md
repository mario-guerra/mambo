# Mostly Autonomous: blog post idea sheet

Working editorial ideas for the Mostly Autonomous journal, drawn from the
[field guide](./software-factory-field-guide.md) and
[positioning notes](./positioning-notes.md). These are outlines, not publication
claims: check the current evidence and implementation before drafting.
The positioning notes are internal working material; do not link to them from
published posts.

## Editorial direction

The strongest material is not a feature tour. Start with a concrete failure,
show what the factory did and what it cost, then explain the change and the
principle another team can use. Write as a builder reporting from the floor:
first person, specific, candid about uncertainty, and skeptical of easy
autonomy claims. Distinguish an observed incident from its proposed remedy and
from what an enterprise deployment should do.

The journal already covers the meaning of "mostly," the Foreman, PM-first
planning, the honest agent and read-only member, operator-facing evidence,
Node support, stale infrastructure after a Docker crash, and policy/runtime
autonomy drift. The pitches below deliberately avoid retelling those stories.
The linked guide sections are starting points, not substitutes for checking
the underlying records before publication.

## Recommended first

### 1. Two Green Linters, One Impossible Pipeline

**Audience:** engineers building multi-stage AI workflows.

**Thesis:** Two gates can be correct in isolation and still make it impossible
for any work to pass through the whole pipeline.

**Outline:**
1. Open on 102 decomposition defects after three attempts; 99 were
   structurally unsolvable, not the model being stubborn.
2. Show the contradiction: one linter required zero-padded invariant IDs,
   while another rejected them. A separate path/profile mapping rejected the
   product workspace.
3. Explain why green unit tests on both linters did not test their
   composition, and why retrying the model could not repair factory config.
4. Describe the cross-stage satisfiability test and early escalation for
   defects the model cannot fix.
5. Close with a transferable test: prove at least one valid artifact can
   pass every adjacent producer/consumer boundary.

**Evidence:** [Field guide §4](./software-factory-field-guide.md#4-deterministic-guards-validate-against-the-corpus-you-police),
`MAMBO-E-03`. The guide reports $0.094 across nine calls; distinguish that
from elapsed time and operator cost.

### 2. Why My Critique Loop Would Not Converge

**Audience:** practitioners designing planner/reviewer loops.

**Thesis:** More review is not automatically better review; a loop needs
memory, materiality, and bounded changes to make progress.

**Outline:**
1. Open on the critique gate whose defect counts climbed 2 → 5 → 14, with
   roughly $7.70 spent and no GO.
2. Explain the missing materiality bar, then the deeper failure: reviewers
   sampled different defects while revisions rewrote the whole plan.
3. Walk through structured findings, minimal diffed revisions, scoped
   re-review, correct routing of the last HOLD, and the context floor.
4. Report the later 3 → 1 → 0 result and $2.62 as an observed run, not a
   controlled comparison or guarantee.
5. Offer a loop-design checklist: what counts as blocking, what changed, who
   sees the last finding, and when does the loop stop?

**Evidence:** [Field guide §2](./software-factory-field-guide.md#2-planning--critique-loop-dynamics),
E2-04 and E2-08. Distinct from "The Only Honest Party": this is about
convergence mechanics, not the read-only member incident.

### 3. My Budget Was Safe. My Factory Was Stuck.

**Audience:** platform engineers and operators funding agent workloads.

**Thesis:** A spend ceiling needs reservation lifecycle management, not just
an admission check.

**Outline:**
1. Open on a live member refused twice despite $0.00 marginal spend: dead
   requests still held approximately $20 of a $34.65 reservation balance.
2. Explain reserve, attribute, settle, and release with a simple timeline.
3. Show how a correct fail-closed ceiling became an availability failure
   when terminal work never released unused reservations.
4. Describe awaited, idempotent settlement and the need to surface failures.
5. Extend the lesson to model-specific reservation estimates: safety
   margins should be based on measured exposure, not copied price cards.

**Evidence:** [Field guide §5](./software-factory-field-guide.md#5-budget--spend-controls),
gap #42 and SALSA-3-28. Verify amounts and the exact behavior in the source
records; do not imply the budget ceiling was breached.

### 4. We Stopped Asking AI to Prove Its Own Designs

**Audience:** architects evaluating formal methods and AI-assisted assurance.

**Thesis:** A checked model can be valuable without proving that the
implementation meets the real requirement; assurance has to earn its cost.

**Outline:**
1. Open on the attempt to generate TLA+ designs and check their properties.
2. Separate what was observed: malformed models and a property violation in
   generated designs, followed by repair attempts that did not reliably
   converge. These were not confirmed delivered-code defects.
3. Explain the missing links between requirements, model assumptions, and
   implementation, and the cost of generating and reviewing the abstraction.
4. Describe the decision to retire the general-purpose generated-design
   gate, while acknowledging the bounded exhaustive coverage lost when the
   separate production-state checker was replaced with selected tests.
5. Close with when a reviewed formal model may still be worthwhile for a
   critical protocol. This is a project judgment, not a controlled study or
   an argument that formal methods do not work.

**Evidence:** [Field guide §2](./software-factory-field-guide.md#2-planning--critique-loop-dynamics),
Rehearsal v4 and the 2026-12-22 operator decision. Clarify that the latest
attempt stopped at PRD critique, not another model-checking failure.

### 5. The Test Suite Passed. The Homepage Was Still a Placeholder.

**Audience:** engineering leads building multi-ticket products with agents.

**Thesis:** A stack of locally complete components is not evidence that the
user can complete a journey through the product.

**Outline:**
1. Open on the reported 1,400+ passing unit and component tests alongside
   the initial scaffold still sitting at the application entry point.
2. Explain how horizontal-layer tickets and strict scope boundaries left
   nobody responsible for connecting the layers.
3. Trace the boundary from an acceptance criterion to an assigned entry
   point to an actual browser journey.
4. Explain the proposed safeguards: assign the entry point to a
   non-scaffold ticket, test `/` in a real browser, and catch placeholder
   pages after components exist.
5. Close with a practical question for every decomposition: who owns the
   first working end-to-end slice?

**Evidence:** [Field guide §11, item 22](./software-factory-field-guide.md#11-if-we-started-again-build-and-validate-in-this-order).
Verify the incident, test count, and current status of each safeguard before
publication; frame unverified safeguards as recommendations.

## Further candidates

### 6. The Guard That Blocked the Fix for the Guard

**Audience:** engineers adding deterministic safety checks.

**Thesis:** A fail-closed guard's false positives are outages, especially when
its own repair must pass through it.

**Outline:**
1. Start with a brace counter rejecting valid Rust because it counted a
   brace in a string; an accepted change could not publish.
2. Show the repair's chicken-and-egg constraint: the broken guard also
   inspected the fix, and its running-depth rule was stricter than the
   ticket's initial summary.
3. Add the separate valid test-attribute rejection as evidence that bounded
   grammars accumulate blind spots.
4. End with corpus-wide checks before shipping a guard, exact current
   semantics in a repair ticket, and repeatability as a condition of trust.

**Evidence:** [Field guide §4](./software-factory-field-guide.md#4-deterministic-guards-validate-against-the-corpus-you-police),
gaps #43 and #44, SALSA-3-27.

### 7. A Human Said Yes. The Pipeline Still Said No.

**Audience:** people designing escalation and override workflows.

**Thesis:** A human override needs a defined route back through the remaining
controls; otherwise acceptance can become an off-pipeline escape hatch.

**Outline:**
1. Open on an accepted review escalation that could not publish because no
   passing test stage had produced the required result-tree claim.
2. Contrast a second accepted candidate that violated an output contract
   its stage input had not supplied.
3. Acknowledge the operator's out-of-band merges and the provenance gap
   instead of presenting the evidence chain as complete.
4. Describe test-stage resume after review acceptance and delivery of output
   contracts to stage inputs; distinguish those fixes from the incidents.
5. Offer a design exercise: for every override, name the next state, the
   checks still required, and the evidence emitted.

**Evidence:** [Field guide §10](./software-factory-field-guide.md#10-operator-workflows),
gaps #51 and #52; SALSA-3-39 and SALSA-3-40.

### 8. The Agent Did Not Need a Better Prompt. It Needed to Know the Rules.

**Audience:** teams writing tickets and stage contracts for coding agents.

**Thesis:** A hidden rule enforced after generation is a predictable
failure, not evidence that the model should have guessed better.

**Outline:**
1. Start with a planning run that passed its model gates, then abandoned over
   a missing required preamble heading.
2. Show the two missing pieces: the instruction did not state the grammar
   and the stage had no bounded format-repair retry.
3. Connect the incident to decomposition's unmentioned provenance rule:
   lint and the generation contract had drifted.
4. Separate repairable output errors from configuration defects that should
   escalate immediately rather than consume retries.
5. Close with a contract checklist: expose rules, return exact errors, bound
   repairs, and test the prompt/validator pair together.

**Evidence:** [Field guide §2](./software-factory-field-guide.md#2-planning--critique-loop-dynamics),
`MAMBO-25273-01`; [§8](./software-factory-field-guide.md#8-instruction--contract-consistency),
`MAMBO-E-03`.

### 9. Hermetic Does Not Mean Amnesiac

**Audience:** CI and sandbox infrastructure engineers.

**Thesis:** Reproducible, isolated builds need not recompile the world on
every run; immutable reuse is different from a shared mutable cache.

**Outline:**
1. Open on 10–15 minutes of dependency compilation per 20–40 minute
   execution and 12–18 GB of temporary disk reported in the guide.
2. Explain why a cache writable by one run and read by the next creates a
   contamination channel for test evidence.
3. Describe baking dependencies into a pinned image keyed by the lockfile,
   with isolated copy-on-write views for each run.
4. Connect image identity and reproducibility to the evidence record.
5. End with the tradeoff: rebuild when dependencies change, and verify
   toolchain/image consistency before paid work starts.

**Evidence:** [Field guide §6](./software-factory-field-guide.md#6-execution-plane--sandbox-engineering),
gaps #40, #41, and #45. Verify the current implementation and measurements
before calling the optimization shipped.

### 10. The Factory That Graded the Boss's Homework

**Audience:** engineering leaders and technical writers of agent tickets.

**Thesis:** Governance is credible only if the rules can reject the person
who wrote them, not just the agent executing them.

**Outline:**
1. Open with the operator-authored contradiction that made a ticket
   unimplementable and was caught by planning critique.
2. Contrast it with the corpus lint that rejected five operator-authored
   tickets for violating the grammar the operator commissioned.
3. Show the wider chain of fallibility: coding agent, reviewer, and
   operator can each be wrong; independent checks catch different failures.
4. Explain why findings need source evidence and a materiality threshold,
   not an appeal to the gate's authority.
5. Close with a rule: correct the artifact when the gate is right, and
   correct the gate with evidence when it is wrong.

**Evidence:** [Field guide §3](./software-factory-field-guide.md#3-review-loop-dynamics-holds-are-usually-right)
and [§10](./software-factory-field-guide.md#10-operator-workflows);
SALSA-3-27 and SALSA-3-29 through -33.

### 11. A Hash Chain Is Not a Backup

**Audience:** operators designing audit and evidence infrastructure.

**Thesis:** Tamper evidence and survivability are different properties; an
audit record that cannot survive its storage failure is not durable.

**Outline:**
1. Open on the VM disk reset that destroyed the live evidence chain and
   other stores, despite hash chaining.
2. Separate that incident from the later Docker crash where the control
   plane survived: different failures, different outcomes.
3. Explain the remediation pattern: off-host backups, restore verification,
   chain checks, stale-backup alerts, and a rehearsed restore.
4. State the reported recovery targets as targets from that remediation,
   not promises for every deployment.
5. Close with the question a team should ask before trusting its ledger:
   when was the last successful restore into a separate environment?

**Evidence:** [Field guide §7](./software-factory-field-guide.md#7-durability--backups-the-chain-that-wasnt-permanent),
E3-09, gap #36, SALSA-3-23. Related to, but not a retelling of, "Docker
Crashed. The Factory Survived."

### 12. A Coding Agent Is a Power Tool. Where Is the Factory?

**Audience:** curious engineers comparing a coding harness with a governed
delivery system.

**Thesis:** The factory consumes coding agents; its distinct job is to
govern work across sessions, not replace the tool writing the code.

**Outline:**
1. Open with the honest question: why not just use a coding agent directly?
   Acknowledge that a harness may be the right choice for interactive work.
2. Contrast a single session with a system of record across intake,
   planning, independent checks, spend, publication, and escalation.
3. Answer operational questions with incidents rather than a feature grid:
   who approved what, what did it cost, what was tested, and what happens
   when a control fails?
4. Be explicit that capabilities vary across harnesses and deployments;
   avoid claiming competing tools cannot do these things.
5. Close on an evidence-backed boundary: the factory governs tools, and its
   own gaps and human responsibilities remain visible.

**Evidence:** [Positioning notes](./positioning-notes.md) for internal
framing; [field guide §0](./software-factory-field-guide.md#0-vocabulary-and-how-the-pipeline-works)
and the incident sections for evidence. Do not link the internal notes from
the published post; verify each capability against the current system.

### 13. Put the Frontier Model in the Foreman's Office

**Audience:** teams trying to control the cost of multi-agent development.

**Thesis:** A capable Foreman can supervise a governed pipeline that routes
repetitive work to cheaper or open-weight models, without paying frontier
rates for every stage.

**Outline:**
1. Start with the difference between a model making occasional operational
   judgments and a model invoked for every pipeline step.
2. Explain the MCP boundary: the Foreman reads evidence and costs, dispatches
   work, and operates within scoped permissions; pipeline stages use their
   own model routing and independent checks.
3. Use a clearly hypothetical cost comparison to illustrate the leverage;
   include Foreman calls, retries, review, hosting, and human time in the
   real accounting.
4. Explain that lower model price does not guarantee lower cost per accepted
   change, and open weights do not mean free inference.
5. Close with the measurement needed to substantiate actual savings: compare
   attributable end-to-end costs and quality across comparable work.

**Evidence:** [Field guide §5](./software-factory-field-guide.md#5-budget--spend-controls)
for metering and model-specific reservations, and
[§10](./software-factory-field-guide.md#10-operator-workflows) for Foreman
authority and event-driven watching. The notes do not establish a measured
frontier-versus-mixed-model savings figure; do not claim one.

## Suggested sequence

Publish 1–3 as a practical series on composition, convergence, and cost;
follow with 4 for a candid assurance decision and 5 for the end-user outcome.
Use 6–11 as standalone incident reports. Publish 12 as an orientation piece
once it can link to several of the concrete stories rather than standing on
positioning alone. Sequence is editorial, not a claim that the underlying
work happened in that order. Pair 13 with the updated Foreman article: the
article introduces the model split; the separate post examines its economics.
