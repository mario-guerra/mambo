# model-gateway

This crate exposes the Phase 1 gateway as an **in-process library API**. The
loopback-TLS service surface is deferred because it is not required by the P1
planning loop. Routing is loaded once when `Gateway` is constructed; create a
new gateway to adopt a new routing-table version.

Use `Gateway::start_session` for a stage's admitted budget session. Each call
requires its actual input-token count, is clamped to the remaining configured
budget, and reports typed `BudgetStop` variants for admission, per-call,
truncation, turn, and wall-time stops. `Gateway::invoke` is the one-call
convenience path.
