# Phase 5 tickets — authoring-friction backlog

**Status: PROPOSED (authored 2026-12-03).** Binding inputs:
`docs/reports/program-10/ticket-authoring-learnings.md` (the
MAMBO-10-02 eight-submission cycle record) and gap-ledger entries
#73/#74. This phase hardens the ticket-authoring and clarification
loops so end users do not pay the serial-escalation tax program 10
paid.

## Dispatch gate (binding for every ticket in this phase)

**NONE of these tickets dispatch while program 10 has a run in
flight.** The program-10 victory condition (one clean end-to-end
MAMBO-10-02 run through `mambo publish`) or an explicit operator
release ruling precedes all work here. Phase 5 is non-blocking
backlog: it reduces authoring friction, it gates nothing program 10
needs.

## Tickets

| Ticket | Summary | Gate |
| --- | --- | --- |
| MAMBO-5-01 | Bake the product-ticket pre-flight into the locked ticket-authoring skills | T3 operator approval (locked `.agent/workflows/*`) |
| MAMBO-5-02 | Batch residual clarifications at revise exhaustion; answer-in-place resume for plan-gate clarification escalations (gap #74) | none beyond the phase gate |
| MAMBO-5-03 | Server-side plan-autonomy driver: converged T0–T2 plans dispatch without any client process (gap #75) | none beyond the phase gate |
| MAMBO-5-04 | Live run progress on the dashboard: stage pipeline strip, liveness indicator, stuck detection | none beyond the phase gate |
| MAMBO-5-05 | Version-skew guard between the CLI and registered service endpoints; terminal invocation failures surface (gap #76) | none beyond the phase gate |
| MAMBO-5-06 | Re-arm paths: quality-class `execute --retry` lane; review-loop grants consumed by use, not by arming (gaps #77, #79) | none beyond the phase gate |
| MAMBO-5-07 | Kill-switch coverage for every dispatch path; reservation settlement on every termination path (gaps #78, #80) | none beyond the phase gate |
| MAMBO-5-08 | Operator MCP server: read-only pipeline access (status, escalations with re-arm eligibility, evidence, transcripts, costs) for operator agents | none beyond the phase gate |
| MAMBO-5-09 | Operator MCP write verbs: full CLI parity (submit, dispatch, retry, resolve, publish, kill) under tiered policy, mandatory rationale, and confirm tokens | none beyond the phase gate |
