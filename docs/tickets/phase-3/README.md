# Phase 3 tickets — rules of engagement

**Status: RATIFIED (operator, 2026-11-29; Amendments A1, A2 same
day).** Binding inputs: `SCOPE.md` (this directory), the
production-readiness audit and its remediation plan
(`docs/audit/audit-report-2026-11-29.md`,
`docs/audit/remediation-plan-2026-11-29.md`), and ADR-0010
(deployment topology, as amended). Build order:
**W0 → W1 → W3 → W2 → W4**; W5 is CUT.

## Rules (binding for every ticket)

Phase 1/2 discipline carries over unchanged:

- Implement only the assigned ticket's acceptance criteria;
  out-of-scope items are forbidden even if trivially easy.
- `.lockedfiles` globs are never created, modified, or deleted —
  **with two ratified exceptions**: Amendment A1 grants a T3 exception
  for `.github/workflows/*`, usable **only** by SALSA-3-01 and
  SALSA-3-02 and only to add/extend CI workflow files; the A1
  extension (2026-11-29) grants SALSA-3-07 **only** the right to edit
  `.agent/workflows/stage-{code,review,fix}.md` (additive directive
  text) and repin their `skill_ref.content_hash` values in
  `contracts/stages/*.v0.json`. Schemas and
  ratified design documents are frozen; code conforms to them, never
  the reverse. Apparent conflicts: STOP, write the exact conflict to
  `docs/reports/phase-3/escalations.md`, end the run.
- New dependencies only if named in the ticket's "Permitted new
  dependencies" section.
- Done = `cargo fmt --check`, `cargo clippy --workspace --all-targets
  -- -D warnings`, `cargo test --workspace` green from `crates/`, ajv
  suite green from `contracts/tests`, plus the ticket's acceptance
  criteria. Once SALSA-3-01 is merged, a green CI run on the ticket
  branch is additionally part of Done.
- Exactly one commit, subject `SALSA-3-NN: <ticket title>`. No
  trailers. Never commit `research/` or `.tmp/`.
- Deliverable reports go in `docs/reports/phase-3/` — the only docs
  path a builder may write to, **plus one ratified exception**: a
  ticket that remediates an audit row MUST flip that row's Status in
  `docs/audit/remediation-plan-2026-11-29.md` to
  `REMEDIATED (pending re-audit)` and fill its verification-evidence
  column **in the same commit**. No other edit to that file is
  permitted; verdicts and VERIFIED flips belong to the auditor.

Carried protocols: factory-first dispatch under D4 (critique GO
auto-advances T0/T1; T2+ plans need operator ratification; tickets
marked *(direct)* are architect-planned); escalation disposition
through the operator; the single-amendment rule (E2-08); the plan
authority boundary (E2-09) — cross-cutting inventions escalate to the
architect instead of being designed inside a plan.

## W0 ticket set (ratified 2026-11-29)

| # | Title | Audit rows | Depends on |
|---|---|---|---|
| SALSA-3-01 | Rust CI: DoD on every PR and push *(direct)* | 1.14, 3.10 | — |
| SALSA-3-02 | Secret and dependency scanning: CI + publish admission | 1.9, 1.13 | 01, 05 |
| SALSA-3-03 | Kill switch: `salsa kill` | 1.6 | — |
| SALSA-3-04 | Factory-wide daily spend ceiling | 1.5 | — |
| SALSA-3-05 | Deterministic diff guards at publish admission (E2-22 fix) | 1.15 | — |
| SALSA-3-06 | Publish dry-run | 1.7 | 05, 08 |
| SALSA-3-07 | Injection defense model *(direct)* | 1.12 | — |
| SALSA-3-08 | Local publication target (golden path) | ADR-0010 | 05 |

Parallelizable fronts: {01, 03, 04, 05, 07} are mutually independent.
The publish-path chain is strictly serial — 05 → 08 → 06, with 02's
admission guards after 05 — because all four edit
`crates/gh/src/publish.rs` and its admission seam.

## Plan execution closure (SALSA-3-24)

With SALSA-3-24 merged, converged plans are consumed inside the
factory: `salsa execute <planning-request-id>` derives the next
eligible member from durable evidence, consumes a digest-bound
operator approval at admission (never in the CLI), and runs the
member through the existing execution loop. Publication of every
accepted member and digest-bound gate-GO approvals are evidence-chain
facts, surfaced in the runs index as `publication-parked` and
`gate-parked:<gate>` sub-statuses. The operator runbook is
`docs/reports/phase-3/SALSA-3-24-operator-runbook.md`.

**D4 retirement protocol.** The D4 carve-out — architect-operated
worktrees and background agents consuming plans outside the factory —
is retired for in-capability work the moment SALSA-3-24's live
closure (AC5) completes. From then on:

- Factory tickets whose plan members fit the sandbox loop's
  capabilities MUST be dispatched through `salsa execute`. Dispatch
  outside the loop for in-capability work is a protocol violation.
- The architect-subagent carve-out survives **only** for work the
  loop cannot yet execute (see the capability boundary in the
  SALSA-3-24 exit note). **Each such use must name, in its dispatch
  record, exactly which capability gap forces it** — a per-use
  rationale, not a standing exemption. A D4 dispatch without a named
  capability gap is out of protocol.
- The capability boundary is re-evaluated whenever the loop's stage
  skills or sandbox change; gaps closed there shrink the carve-out
  automatically.

**Direct-ingress dispatch boundary.** `salsa execute` submits the
member's `ExecutionRequest` directly to the Restate ingress
(`ExecutionWorkflow` durable `/send` handler, keyed by a
CLI-generated request UUID) — the SALSA-2-15 precedent, ratified in
the ticket's §6 Amendment. Intake HTTP routing is NOT widened: the
front door still accepts planning requests only. All authority checks
stay at workflow admission — the CLI never reserves, consumes, or
self-authorizes a dispatch approval; admission owns consumption and
the identical-body resubmission is idempotent under the durable
request id.

**Accepted concurrency limitation.** Two `salsa execute` invocations
racing on the same planning request can both pass the read-side
eligibility check and dispatch duplicate members (each consuming its
own reserved approval). This race is accepted under the factory's
single-operator posture (§6 Amendment ruling 4): there is no
cross-process dispatch lock, and none is planned until a
multi-operator posture exists. The sequencer detects the resulting
duplicate lineage afterward and fails closed (refusal, not silent
progression). Operators must not run concurrent `execute` commands
against one planning request, and after an uncertain ingress
submission must wait for the consumption narration (`salsa runs show`)
instead of dispatching a replacement.

## Exit (restated from SCOPE.md Amendment A1)

Every W0 ticket lands DoD-green with its audit rows flipped to
REMEDIATED (pending re-audit) and evidence recorded in the remediation
plan. E2-22 is closed in `docs/reports/phase-2/escalations.md` by
SALSA-3-05 (closure note is part of that ticket, written to the
phase-2 ledger as the defect's home — ratified exception to the
reports-path rule above).
