# `budget-stop-placeholder.json` — amendment owner: T3

This fixture is the **placeholder** budget-stop response body consumed by
`tests/loopback_protocol.rs`. It matches the pre-audit heuristic mapping in
`src/gateway.rs` (`body_marks_budget_stop`): HTTP `402` or a 4xx whose JSON
body carries a budget-marked `error.code` maps to the `budget_stop` error
code.

**Amendment owner: T3 (MAMBO-40175-03).** T3 must audit the verified
model-gateway facade budget-stop response shape, amend `src/gateway.rs` and
this fixture to that shape, and remove this placeholder note before T4.
This placeholder must not ship unamended to the sandbox.
