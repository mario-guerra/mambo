# Phase 2 scope — the Execution Loop

**Status: RATIFIED (operator, 2026-11-19).** D1 as amended below; D2 and
D3 as-is; D4 ratified with amendment (operator, 2026-11-20). The eight
seed defects have ratified architecture resolutions
(`docs/architecture/execution-loop-defect-resolutions.md`, ratified in
full 2026-11-19); the ticket-design pause is lifted. Ratified scope is
frozen; changes thereafter follow the amendment discipline.

## Mission

Phase 2 builds the Execution Loop: ticket → bounded coding agent →
adversarial review → fix → test → **draft PR carrying a rendered evidence
envelope**. Phase 1 proved the factory can plan under supervision; Phase 2
proves it can build under supervision. No auto-merge: merge authority stays
human until the ratchet earns otherwise (risk-tier policy).

## Operating mode: factory-first, exception-based supervision

Per operator decision (2026-11-19): **every substantial Phase 2 ticket is
planned by the factory itself** through the live planning pipeline before
dispatch. Trivial tickets (mechanical renames, config bumps) may be
architect-planned directly, noted as such in the ticket. Every planning
run's evidence stays in the chain — the Phase 2 build trail is itself
collateral.

Per D4 (operator, 2026-11-20), supervision is **exception-based**, not
ritual-based: the operator defines the goal, acceptance criteria, and
budget; machine gates decide advancement; humans are interrupted only by
escalations and at policy-required gates. Per-plan human ratification is
dropped for T0/T1 requests — the critique gate's GO advances the plan.
T2+ plans still require human ratification. The draft PR with its rendered
evidence envelope is the operator's single routine touchpoint. Auto-merge
remains off (see D4).

## Normative design seeds

### Seed 1 — the eight defects (verbatim from the chain)

Critique output of escalated run `01a1f09e-e043-78bd-9cb3-3a7c19fac032`
(seq 14), upheld by T3 ruling as valid architecture gaps. Phase 2 tickets
must either resolve each or record a deliberate deferral in the enterprise
gap ledger:

1. The manifest service has no defined retrieval or migration path from the
   current request-local planning artifact filesystem to the proposed
   durable artifact service.
2. Approval reservation, simulated-ledger commit, consumption, workflow
   state, and terminal evidence lack a complete cross-service commit and
   replay protocol.
3. Revocation behavior after approval reservation but before
   simulated-intent commit is undefined.
4. The result-tree digest is computed before verification, but verification
   may mutate the writable result tree and no mandatory post-verification
   equality check is defined.
5. The custom patch protocol is not connected to the current model gateway's
   bounded single-string output contract, so valid complete replacement
   patches may be untransportable.
6. Authenticated principals, roles, and separation of duties depend on an
   identity and authorization architecture that the plan does not define or
   gate as a prerequisite.
7. The proposed execution evidence identity requires an execution-aware
   schema and storage migration that is not concretely specified.
8. The plan does not define how the manifest service proves that a selected
   plan digest is the exact artifact approved by critique and happy-gate and
   consumed by ticket generation.

### Seed 2 — known limitations carried from Phase 1 (exit report)

1. Intake admits/classifies but does not initiate Restate (two-step handoff).
2. No model-call spans (`NoopSpanSink`).
3. Defect-less happy-gate exhaustion returns `PlanningError` without an
   envelope.
4. Per-stage routing requires a routing-version bump.
5. Strong tier temporarily routed to the same model as the weak tier (see
   `config/routing.v1.toml`) pending a Luna deployment.
6. Escalation resolution requires an accountable plain-language disposition;
   unjudgeable residual risk defaults to rejection.

### Seed 3 — governance finding

"The system owes the approver a judgeable decision." The
escalation-disposition protocol (Seed 2, item 6) is promoted from practice
to built feature in Phase 2.

## Decisions for ratification

### D1 — Token and budget posture

Dollars bind; tokens do not. The gateway's affordability clamp (ADR-0006
mechanism 2) remains the only hard constraint. Specifically:

- **Per-request budget defaults:** planning runs $5, execution runs $15
  (code generation is output-heavy). Operator may override per request.
- **`reasoning_effort`** is promoted from a hardcoded `"low"` in the
  provider to a per-route field in `routing.v1.toml` (requires
  routing-version bump — pairs with Seed 2 item 4). **Operator ruling
  (2026-11-19): the default stays `low`; the operator reserves the right to
  raise effort per route if low-effort output quality proves insufficient.**
  Making it config (not code) is what makes that reservation cheap to
  exercise.
- **Source-context caps** (64 KiB/file, 256 KiB total) are raised only
  **evidence-driven**: when a run's truncation markers show material loss,
  the cap is amended (T3), not preemptively. Rationale: the 1.1 M window is
  a ceiling, not a target; attention dilution is real; cost scales with
  tokens sent.
- Truncation stays loud (A2 markers); cap-hit incidents are reviewable in
  evidence.

### D2 — Isolation runtime

Plane A per ADR-0005: ephemeral Linux containers from a pinned image,
egress only via allowlisting forward proxy. Phase 2 implements Plane A
only; Plane B (local macOS worker) remains registered-but-deferred unless a
Phase 2 workload requires it. Addresses defect 6's prerequisite partially;
the identity model (defect 6) gets its own ticket.

### D3 — Scope cut line

**In scope:** execution workflow (code → review → fix → test), Plane A
sandbox runtime, durable artifact/manifest service with digest binding
(defects 1, 8), approval/intent binding with revocation semantics
(defects 2, 3), post-verification digest equality (defect 4), patch
transport through the gateway (defect 5), minimal identity model scoped to
n=1 with enterprise path in the gap ledger (defect 6), evidence schema
migration for execution identity (defect 7), intake→Restate initiation
(Seed 2 item 1), happy-gate exhaustion envelope fix (Seed 2 item 3),
routing version bump with per-stage `reasoning_effort` (Seed 2 item 4, D1),
escalation-disposition protocol as a first-class artifact (Seed 3), draft
PR creation via the GitHub App identity (ADR-0004).

**Out of scope (deferred, gap-ledger entries where applicable):** auto-merge
and any ratchet beyond recording track record, Plane B activation,
model-call spans (Seed 2 item 2 — deferred unless an in-scope ticket
touches the sink), dashboard/metrics UI (Phase 3), second contrasting repo
(Phase 3), Luna routing (operator-dependent).

### D4 — Exception-based supervision (ratified with amendment, 2026-11-20)

**What you're deciding:** how much of the pipeline runs without a human in
the loop. The operator's stated intent: *"define a goal, define the success
criteria, and get out of the way."*

The gate matrix:

| Gate | Decider |
|---|---|
| Goal definition | **Operator** — ticket with goal, acceptance criteria, budget. The only mandatory human input. |
| Plan gate | Machine critique. GO auto-advances for T0/T1; NO-GO or exhaustion escalates. T2+ requires human ratification. |
| Build/verify | Machine — tests, clippy, digest binding, checker. |
| Merge gate | Draft PR + rendered evidence envelope = the operator's single routine touchpoint. **Auto-merge stays off** until an explicit Phase 3 graduation backed by measured gate accuracy. |
| Escalations | **Always routed to the operator** (D4 amendment). The architect prepares analysis and a recommendation; every disposition is the operator's. No architect triage shortcut. |

**What can go wrong:** a plausible-but-wrong plan auto-advances at T0/T1 —
cost is bounded by budget caps and downstream verify/review gates; vague
acceptance criteria let machine gates pass work that misses intent — the
mitigation is ticket discipline, which remains binding; tests that do not
cover a defect let it reach the PR — the PR review touchpoint is the
backstop, which is why auto-merge stays off.

## Exit criterion

The factory executes one of its own Phase 2 tickets end-to-end: a live
planning run (already standard), a ratified plan, a sandboxed coding agent
producing a patch, adversarial review with at least one fix cycle, tests
green, and a **draft PR opened by the factory's GitHub App identity with
the evidence envelope rendered as a PR comment** — the full chain
verifiable by `salsa verify-chain` and the request traceable by
`salsa evidence <id> --verify`.

## Ticket discipline

Same as Phase 1: bounded tickets, per-ticket allowlists, binary acceptance
criteria, one commit per ticket, exact subject `SALSA-2-NN: <title>`, DoD =
fmt + clippy `-D warnings` + workspace tests + ajv suite + ticket
validation. `docs/tickets/phase-2/` is the ticket home; the rules of
engagement follow in `docs/tickets/phase-2/README.md` with the ticket set.
