# Operator rulings

Standing product-acceptance rulings recorded by the accountable operator.
Each ruling resolves an ambiguity or conflict that caused (or would
cause) review churn, and binds future takes until the operator
supersedes it. Cite the ruling number in escalation dispositions and
ticket amendments.

## Ruling #1 — Real-browser integration testing is sanctioned; Playwright is an authorized dev dependency (2026-12-15)

**Context:** execution reviews of MAMBO-69249-03 demanded an
"actual-browser capture-control integration check." The product suite
was vitest+jsdom only, and no ticket authorized a browser-automation
dependency, making the demand unfulfillable as written.

**Ruling (product owner decision):** the higher test standard stands.
Playwright is authorized as a development-only dependency for
`products/` test suites. Capture-control and trusted-event-boundary
behavior must be covered by a real-browser integration check in addition
to the deterministic jsdom/vitest suite. More broadly: dependencies that
materially advance the reliability of pipeline-produced software are
approvable; each one must still be named in the consuming ticket's
"Permitted new dependencies" section via operator amendment before a
take may introduce it.

## Ruling #2 — The in-memory session repository is this product's ratified production authority (2026-12-15)

**Context:** the MAMBO-69249-03 retake was held for using "the
prohibited in-memory authority." The ratified ticket MAMBO-69249-04
states: "No new runtime dependencies; an in-memory repository and
deterministic clock/test utilities are permitted" — and the merged
MAMBO-69249-04-01 delivered `src/sessions/productionSingletons.ts` as
exactly that sanctioned store, mirroring the pattern established in
`products/video-call-evaluation/src/store.ts`.

**Ruling:** for `products/video-call-evaluation-v3`, the in-memory
session repository behind the authenticated session-service seam IS the
authoritative production session store. Binding media-status decisions
to it through an authenticated current-session identity satisfies every
"authoritative" requirement in MAMBO-69249-03. Reviewers must hold
takes against the ratified ticket text and this ruling — not against an
assumed external-durability standard the program never adopted. A
durable (non-process-local) store is a legitimate future upgrade and
requires its own ticket.

Operator: operator/mario-guerra.

## Ruling #3 — Pre-approved budget grants up to a $250 program envelope for MAMBO-69249 (2026-12-15)

**Context:** program MAMBO-69249 was ratified with a $150 envelope;
operator-granted extensions (gap #109 protocol) took the effective
envelope to $180, with spend at ~$174 and four of nine members not yet
started. Pausing a healthy member mid-flight to wait for a human
budget rejection is the dominant source of multi-hour stalls.

**Ruling:** the operator pre-approves budget-envelope grants for this
program up to an effective envelope of **$250**. The auto-advance
watchdog may execute these grants autonomously: each budget-envelope
park is rejected with a disposition citing this ruling, granting the
parked member's ratified allocation, provided the effective envelope
before the grant is below $250. Parks at or above the ceiling — and
every non-budget park — remain exclusively human-dispositioned. Each
automated grant is still an individually recorded, accountable
evidence event naming the member, amounts, and this ruling.

Operator: operator/mario-guerra.
