# MAMBO-5-03 — Server-side plan-autonomy driver: converged T0–T2 plans dispatch without any client process

**Sprint:** 5 · **Priority:** P1 · **Effort:** M · **Status:**
MERGED (`ee182cf`) (operator release ruling 2026-12-03 permits phase-5 work to
proceed via delegated lanes while program 10 runs; code changes do not
affect the running planning-endpoint until an operator-timed restart)

**Depends on:** nothing in-phase. Reuses, never forks:
`crates/salsa-cli/src/autonomy.rs` (the existing risk-tiers.v0
enforcement: `drive_pending_plan`, reserve/grant/consume approval
machinery, member chaining) and the idempotency discipline of the
planning/execution workflows.

**Spec basis:** gap-ledger #75; `docs/policies/risk-tiers.md`
(`risk-tiers.v0`: plan approval is Auto for T0–T2, human-only for T3,
and no workflow hardcodes a human-in-the-loop step); the operator
ruling (2026-12-03): "If it passes all review gates and meets the
criteria defined in the ticket, I want execution to proceed without me
having to rubber stamp anything." Policies are frozen; this ticket
changes WHERE the policy is enforced, never WHAT it decides. If any
part of the design appears to require editing `docs/policies/*` or
`contracts/schemas/*`, STOP and escalate.

## 1. Why

The policy of record already grants T0–T2 plans automatic approval,
and `autonomy.rs` implements it — but the only caller is the CLI
watch loop (`plan.rs::watch_plan`). A plan submitted `--no-watch`, or
whose watch process dies, parks at `awaiting-ratification` forever and
a human ends up rubber-stamping a decision the policy already made.
That happened on MAMBO-10-02 run 01a23d6e (2026-12-03): the plan
converged cleanly and sat parked until the operator noticed. An
autonomy policy whose enforcement point lives in an optional client
process is not an autonomy policy; it is a terminal window.

## 2. Required change

1. **Move the driver into the factory.** At the planning workflow's
   pending terminal (plan converged, approval gate reached), the
   factory itself applies the risk-tiers.v0 plan-approval decision:
   - T0–T2: the policy principal reserves, grants, and consumes the
     digest-bound approval and dispatches execution for the next
     eligible member — the exact machinery `autonomy.rs` uses today,
     relocated or exposed so the orchestration side can call it; the
     CLI and server MUST share one implementation, not two copies.
   - T3: the run parks awaiting an accountable human
     `mambo approve plan`, exactly as today.
2. **Idempotent and race-safe with the CLI path:** a watch loop may
   still be attached. The grant/consume machinery is already
   digest-bound and reconciles reserved approvals; the server-side
   driver MUST reuse that reconciliation so a concurrent CLI driver
   and server driver converge on one approval and one dispatch, never
   two. The consumer key already encodes request/member/digest
   identity; a duplicate dispatch attempt must be a no-op.
3. **Evidence truthfulness:** the auto-approval evidence record is
   attributed to the policy principal citing `risk-tiers.v0`, exactly
   as the CLI auto-path records it today; the dashboard run view
   shows the plan moving from converged to execution-dispatched
   without an operator principal appearing.
4. **The CLI watch loop becomes an observer** of plan convergence and
   execution progress for T0–T2: it keeps rendering progress and
   terminal reasons, and it keeps driving nothing that the server now
   drives. Its T3 behavior (print the awaiting-human line) is
   unchanged. `mambo submit --no-watch` ends in the same dispatched
   state as watched submission.
5. **No behavior change for T3**, for escalated/rejected/abandoned
   terminals, or for `mambo approve plan` / `mambo execute` manual
   verbs — they remain valid and idempotent against an
   already-driven run.

**Blast radius:** MEDIUM — planning workflow terminal step,
autonomy-module call surface, CLI watch loop simplification.
**Rollback:** revert the commit; the CLI watch loop still contains
the driver call until this ticket removes it, so revert restores the
status quo exactly.

## 3. Acceptance criteria

1. [ ] A T0 plan submitted with `--no-watch` reaches
   execution-dispatched with no CLI process attached and no human
   approval verb invoked; a test proves the pending terminal is
   followed by a policy-principal approval and a member dispatch
   using durable records only.
2. [ ] A T3 plan submitted with `--no-watch` parks awaiting human
   approval exactly as today; a test proves no auto-grant occurs.
3. [ ] Concurrency safety: a test drives the server-side driver and
   the CLI `drive_pending_plan` path against the same converged plan
   and proves exactly one approval is consumed and exactly one
   execution dispatch occurs (byte-identical evidence under retry).
4. [ ] One shared implementation: the CLI and the server call the
   same autonomy functions; no duplicated grant/dispatch logic
   (enforced by review, demonstrated in the deliverable report).
5. [ ] No file under `docs/policies/*`, `contracts/schemas/*`, or any
   other `.lockedfiles` glob is touched.
6. [ ] `cargo fmt --check`, `cargo clippy --workspace --all-targets
   -- -D warnings`, `cargo test --workspace` green from `crates/`.

## 4. Out of scope

- Any change to what risk-tiers.v0 decides (tiers, thresholds,
  T3 human requirement).
- Auto-publishing accepted execution results (publish remains an
  operator verb).
- Program-layer (epic) chaining beyond the existing member-chaining
  machinery.
- Escalation disposition flows.

## 5. Permitted new dependencies

None.
