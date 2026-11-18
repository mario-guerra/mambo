# Phase 1 escalations

Builder agents STOP and record blockers here per `AGENTS.md`. The
architect records the resolution inline; resolved entries stay for audit.

## SF-1-11 — Budget enforcement (2026-11-17) — RESOLVED

**Blocker (builder):** SF-1-11 requires admission using `expected_case_usd`
from the routing table. ADR-0006 normatively requires admission to check
`expected_case_usd × safety_factor ≤ remaining request budget`, with a
versioned `safety_factor` of 2.0, and `budgets.cost_usd ≥
expected_case_usd` for the resolved route. `config/routing.v1.toml`
contained neither field, and the ticket confines changes to
`crates/model-gateway/`, so the values could not be added without
hardcoding policy or inventing defaults.

**Resolution (architect):** correct escalation — the SF-1-10 routing table
was seeded without the admission fields ADR-0006 defines. Added
`safety_factor = 2.0` (routing-policy level) and operator-seeded
`expected_case_usd` per route (critique 0.10, architect 0.30) to
`config/routing.v1.toml`. The routing version string is unchanged: this is
initial seeding of always-required fields before any attribution rows
exist, not a recalibration. The gateway parser reads fields by name and
tolerates additions, so the change is inert until SF-1-11 consumes it.

## SF-1-12 — Intake API (2026-11-17) — RESOLVED

**Blocker (builder):** the ticket requires schema-backed 422 responses with
the validator's error list, but `jsonschema` exists only as a
dev-dependency of `contracts`; using it from `intake` was read as an
unpermitted dependency, and exposing a validator from `contracts` exceeds
the ticket's file boundary.

**Resolution (architect):** correct escalation — the allowlist was
ambiguous ("existing workspace deps" did not clearly cover promoting a
dev-only dep). Ticket amended: `jsonschema` is explicitly permitted as a
regular dependency of `intake`; the canonical schema is embedded at
compile time from `contracts/schemas/` (never retyped); the `contracts`
crate stays untouched.

## SF-1-12 — Intake API, second escalation (2026-11-17) — RESOLVED

**Blocker (builder):** the ticket requires the tier classifier to use
request type and declared target paths, and the risk-tier policy describes
the classifier input as changed paths plus request type. The frozen
`request-envelope.v0` schema defines each target with only `repo` and
`ref`, and `additionalProperties: false` forbids adding a paths field.
There is therefore no schema-valid source of declared/changed paths at
intake. Supplying paths would require a change to the locked schema;
deriving them from `repo`/`ref` would invent semantics not defined by the
ticket or policy and would not reliably identify the requested change.
Implementation stopped pending an architect decision on a schema-compliant
source for classifier paths or an authorized contract/ticket amendment.

**Resolution (architect):** correct escalation — the ticket, policy, and
schema genuinely disagreed, and no zero-amendment option existed. Decision
(operator-authorized): amend the schema additively rather than weaken the
policy. `request-envelope.v0` gains an optional `targets[].paths` array
(repo-relative literal paths, `minItems: 1`, no leading slash); absent
paths classify **fail-closed to T3**, so under-declaring is never
advantageous. Declared paths set the tier floor at intake; actual changed
paths observed during execution may only raise the tier (SF-1-13 ratchet),
never lower it. Changes landed by the architect: schema amendment, five
new ajv invariant cases (R11–R11e proving the change additive and the
fail-closed boundaries), `RequestTarget.paths: Option<Vec<String>>` in the
`contracts` crate, ticket §2 classifier amendment naming the source and
fail-closed rules, and the risk-tiers policy sentence updated from
"changed paths" to "declared paths (floor) + actual-path raises".

## SF-1-14 — Stage runner (2026-11-17) — RESOLVED

**Blocker (builder):** the ticket requires an admission-refusal test that
creates a schema-valid evidence stage record and validates it with the
`contracts` crate against the frozen evidence schema. `stage-runner` is
permitted to add only `tempfile`, `tokio`, `sha2`/`hex`, and `regex`.
The schema validator (`jsonschema`) and JSON serializer (`serde_json`) are
private dev-dependencies of `contracts`; no public validation API exists.
Constructing a `contracts::StageRecord` also needs timestamps from `chrono`,
which is not permitted for this crate. Adding any of those direct
dependencies violates the ticket dependency allowlist, while changing
`contracts` to expose validation is out of ticket scope. Please authorize
an allowlist amendment or expose a public contracts validation helper.

**Architect resolution (2026-11-17):** `chrono 0.4.45` authorized as
stage-runner dev-dependency; `serde_json`/`jsonschema` dev-deps were
already authorized in the remediation dispatch. No contracts changes.

## SF-1-17 — Planning workflow (2026-11-17) — RESOLVED

**Blocker (builder):** SF-1-17 and the binding architect decisions require
loop-bound exhaustion to produce terminal `outcome.status: "escalated"`
and to carry an escalation record containing the exhausted gate id,
iteration count, and final critique defects verbatim. The frozen
`evidence-envelope.v0` schema permits only `pending`, `accepted`,
`rejected`, and `abandoned` for `outcome.status`, and its `outcome` object
has `additionalProperties: false` with no fields for an escalation record.
Although `policy.decisions[].decision` permits `"escalated"`, moving the
required terminal status or diagnosis there would contradict the ticket's
outcome semantics and does not provide schema fields for the gate id and
iteration count. Implementing the required envelope therefore needs a
locked schema amendment or an explicit architect-approved schema-valid
mapping. Per `AGENTS.md`, implementation stopped without interpreting or
working around the conflict.

**Architect resolution (2026-11-17, operator-approved):** The schema was
frozen before ref-arch §12 Amendment A1 sharpened the loop semantics, and
the amendment was never back-propagated — the builder's reading is
correct and the gap is in the schema. Mapping escalation onto `rejected`
or `abandoned` was rejected: it falsifies the record and `abandoned`
triggers artifact garbage collection, the opposite of what a request
awaiting human diagnosis needs. Additive amendment applied to
`evidence-envelope.v0` on main: `"escalated"` added to the
`outcome.status` enum, plus an `outcome.escalation` object (`gate`,
`iterations` ≥ 1, `defects` non-empty — the ticket's diagnosis trio)
required exactly when status is `escalated` and forbidden otherwise.
`contracts` crate gains the `Escalated` variant and `EscalationRecord`
type; ajv invariant cases E14–E14g prove the change additive and the
conditional boundaries fail-closed. Process note for SF-1-19: add a
spec-amendment back-propagation check so later ref-arch amendments are
audited against already-frozen schemas before the next phase freeze.

## SF-1-19 — P1 exit dogfood context (2026-11-18) — RESOLVED

**Blocker (builder):** The bounded streamed dogfood attempt
`01a1f060-19de-7578-94e7-6c0a498c7e77` completed cleanly through live models
and produced chained evidence at sequence 12, but exhausted the critique gate.
Its final critique states that mandatory source-level pre-flight verification
cannot be completed from the supplied repository map. This is structural, not
a transient model or transport failure: the frozen critique skill requires
reading relevant source bodies and tracing call sites, while the frozen
`critique.v0` stage contract supplies only `plan` and `repository-map` inputs
and permits no tools. The deterministic `repomap.v1` contains symbols and
signatures, not source bodies. Earlier live attempts independently converged on
the same missing-source diagnosis.

Satisfying the skill would require amending a frozen stage contract/tool
allowlist or changing the frozen context-snapshot contract to carry source
content. Continuing fresh probabilistic attempts would not resolve the missing
input and would spend live-model budget without changing the preconditions.
Per `AGENTS.md`, implementation stops pending an architect-approved contract
resolution. No Phase 1 exit claim, operator approval, exit report, or exit
commit is made.

**Resolution (architect, operator-approved T3):** upheld. The pinned
critique/architect skills mandate source-level verification that the v0
contracts could not supply (plan + repomap only, empty tool_allowlist).
Amendment A2 (commit 23693bc) adds a deterministic source-context.v1 artifact
— verbatim bodies of the request's declared target paths — emitted by
context-snapshot and consumed by architect, critique, revise, and happy-gate.
Skill hashes unchanged. The exhausted runs are retained in the evidence chain
as correct supervised-autonomy behavior: the verification gate refused to
pass what it could not verify.

## SF-1-19 — dogfood run red on substantive defects (2026-11-18) — RESOLVED BY RULING

**Blocker (builder):** With Amendment A2 source context complete and
transport stable, run `01a1f09e-e043-78bd-9cb3-3a7c19fac032` exhausted the
critique gate on substantive architecture defects (8 final defects, escalated
at seq 14, $1.97 of $20 budget). Retrying unchanged until randomness produced
GO would undermine the gate; per the ticket's red-line rule, work stopped
pending a remediation ticket or explicit ruling.

**Resolution (architect/operator ruling, T3):** Upheld as a true negative. The
critique defects are valid: the request asked a single bounded planning run to
design the whole Phase 2 execution plane — sandbox isolation, approval
binding, durable artifact storage, identity and authorization — gaps that
require operator decisions, not more revise loops. The request was overscoped,
not the factory broken. The dogfood request is rescoped to planning SALSA-2-00
(the Phase 2 entry ticket), a bounded real work item. The escalated runs remain
in the evidence chain; their defect lists are retained as seed input for the
architect's Phase 2 design work.

## SF-1-19 — bounded SALSA-2-00 dogfood red (2026-11-18) — RESOLVED

**Blocker (builder):** Per the explicit architect/operator ruling, the
materially rescoped SALSA-2-00 run was attempted exactly once. Request
`01a1f0d1-e1cb-76c3-b8b6-1f8a9a2bbb3b` had complete Amendment A2 source
context, stable streamed model transport, and the bounded rename ticket as its
scope. It exhausted critique at evidence sequence 15 after spending $1.707604
of the $20 budget. The final defects were:

1. The final rename gate's three-item allowlist omits mandatory old-name
   occurrences in the rename ticket and locked retained files, making its
   stated pass condition impossible.
2. The plan requires a Compose source comment to be validated through rendered
   configuration, but Compose rendering does not preserve comments.
3. The documented host-side SALSA smoke cannot reach PostgreSQL after the
   documented default Compose startup because the host database proxy is
   enabled only by the `dev` profile.
4. The transition procedure requires discovery of effective Compose overrides
   and profiles but then starts SALSA with only the base Compose file,
   potentially dropping required effective configuration.

The ruling required an immediate stop with no rerun if this bounded request
exhausted critique. No operator approval, exit report, or Phase 1 exit claim is
made pending architect/operator resolution of these substantive defects.

**Resolution (architect disposition, operator-ratified, T3):** All four
defects verified against the final plan text and dispositioned as
validation/runbook-level: (1) the plan's rename-gate restatement omitted the
ticket's historical-path exclusions — condition: the ticket's gate command is
used verbatim; (2) the compose preservation comment was to be verified via
rendered config, which strips comments — condition: verify in the YAML source;
(3) the post-rename DB smoke omitted the dev profile that publishes 15432 —
condition: document `--profile dev`; (4) the transition procedure discovered
but did not carry forward compose overrides/profiles — condition: carry them
into the restart command. None touches architecture or data safety; all fail
loudly rather than silently; the pinned-volume data-preservation design is
correct in the plan. The package is accepted with these four conditions
binding SALSA-2-00 execution, via explicit escalation resolution (`fab approve
plan --resolve-escalation`), appended as an accepted/human-verdict successor
envelope. Process finding for Phase 2: escalation resolution requires a
plain-language defect disposition from an accountable reviewer role before the
approver rules; an approver who cannot judge raw defects must default to reject
— the system owes the approver a judgeable decision.
