# SALSA-3-11 exit note — fail-closed ticket lint at plan intake

**Commit:** one commit on `build/salsa-3-11`, subject
`SALSA-3-11: Fail-closed ticket lint at plan intake`.

## What changed

- **`crates/intake/src/lib.rs`** — the enforcement seam. Inside
  `IntakeState::submit`, immediately after target pinning and before
  the durable `intake_records` insert (and therefore before spend,
  model, and dispatch, none of which exist on this path yet), `plan`
  requests now read the declared ticket
  (`targets[0].paths[0]`, the producer/workflow convention) from the
  pinned commit via `git cat-file` against intake's local checkout —
  the same mechanism `pin_targets` uses — and run
  `contracts::ticket_lint::lint_ticket` over it. Any violation refuses
  the submission with HTTP 422 and a structured body
  `{"kind": "ticket_lint", "violations": [{path, line, column, rule,
  message, remedy}, …]}` carrying **every** violation in the lint
  library's deterministic order. Unreadable ticket content (missing
  path, non-blob object, invalid UTF-8, or a plan with no declared
  paths) is a singular-`error` 422 — fail closed, never fabricated
  violations. Git *operational* failures (spawn failure, read failure
  on a verified blob) are 500, not lint refusals. Non-`plan` requests
  are untouched.
- **`crates/salsa-cli/src/plan.rs`** — `salsa plan` decodes only the
  explicit, fully well-typed `ticket_lint` refusal; it prints
  `plan refused: the ticket failed the normative template lint`
  followed by one line per violation in the canonical
  `salsa ticket lint` format and exits nonzero. Any other error body
  keeps the pre-existing opaque `plan failed: intake returned HTTP …`
  rendering.
- **`crates/salsa-cli/src/ticket.rs`** — the canonical violation line
  (`{path}:{line}:{column}: {rule}: {message} (fix: {remedy})`) is
  extracted into `render_violation`, shared by `ticket lint` and
  `plan` so the two outputs cannot drift.
- **New tests** — in-memory intake suite (refusal completeness and
  order, accepted-path byte-identity for both the 202 response and the
  dispatched ingress payload, request-type isolation,
  duplicate-before-lint ordering, unreadable-content classification);
  `crates/intake/tests/lint_refusal_postgres.rs` (gated, E3-06
  disposable-database convention with the `ensure_not_factory` guard
  and ungated guard regression); `crates/salsa-cli/tests/plan_lint_cli.rs`
  (real binary against a mock intake); `decode_lint_refusal` unit
  tests.
- **Reports** — `SALSA-3-11-ledger-evidence-test-discovery.md`
  (sub-ticket 01 discovery gate: harness, correlation keys, residue
  observables, scratch-DB convention, with file:line citations).

No locked path was touched. Response shapes are code-defined (utoipa),
not contract-schema governed. No new dependencies; no Cargo manifest
changes (the gated test includes sibling-crate migrations via relative
`include_str!`).

## Acceptance criteria

1. **Refused before any model invocation or spend reservation,
   provable by ledger and evidence inspection** — gated test
   `a_lint_refused_plan_leaves_zero_durable_residue_and_dispatches_nothing`
   applies the intake, model-gateway, and evidence migrations to a
   disposable scratch database, submits a malformed plan through the
   real router with a mock Restate ingress, and asserts zero rows in
   `intake_records`, `intake_dispatches`, `model_gateway_attribution`
   (by request id), `model_gateway_daily_spend` (whole table), and
   `evidence_records` (by request id), plus an empty ingress sink.
   Run green against a scratch database on the dev-stack server
   (never the `factory` database; guard enforced).
2. **Every violation, with the same content as the CLI lint** — the
   refusal body is asserted equal to the library's own
   `lint_ticket` output for the committed content (all six fields,
   library order), and the CLI test asserts byte-exact canonical lines
   rendered by the *shared* `render_violation`.
3. **Conforming ticket byte-identical** —
   `conforming_plan_ticket_keeps_the_exact_response_and_dispatch_bytes`
   pins the 202 response and the raw dispatched ingress body against
   fixed byte oracles (pre-lint shapes).
4. **Distinguishable refusals** — envelope-validation refusals keep
   `{"errors": […]}`; lint refusals are `{"kind": "ticket_lint", …}`;
   unreadable-ticket refusals are singular `{"error": …}`. Tested on
   both the intake side and the CLI decoder (strict: anything not an
   exact lint refusal stays opaque).
5. **Integration coverage** — refused malformed ticket (no spend, no
   dispatch: gated DB test + in-memory sink assertions), accepted
   well-formed ticket (byte oracles), refusal output parity
   (`plan_lint_cli.rs` asserts the canonical line format end to end).

## Definition of done

From `crates/`:

- `cargo fmt --check` — clean.
- `cargo clippy --workspace --all-targets -- -D warnings` — clean.
- `cargo test --workspace` — all suites green (71 suites, 0 failures).
- Gated suites (`cargo test -p intake --test postgres --test
  lint_refusal_postgres -- --ignored` with `SALSA_TEST_*_DATABASE_URL`
  pointed at a scratch target on the dev-stack server): 5/5 green,
  zero scratch-database residue verified afterwards
  (`pg_database` count for `salsa_intake_lint_%` and
  `salsa_intake_store_%` = 0).

## Decisions and honest limitations

- **A plan with no declared ticket path is now refused** (singular
  422 `error`). Previously such an envelope would admit at T3; the
  ticket's fail-closed posture makes an unlintable plan inadmissible.
  This is a deliberate, flagged behavior change on the `plan` path
  only.
- **Duplicate resubmissions of already-admitted requests are not
  re-linted** — the durable duplicate lookup answers before pinning
  and linting, proven by resubmitting through a state with no local
  checkouts. First-writer-wins semantics are unchanged.
- **No deterministic Git operational-failure injection seam exists**
  (discovery addendum §6), so the 500-vs-422 split for subprocess
  launch failure is enforced by code structure and review rather than
  a test; content-level failures (missing, non-blob, non-UTF-8) are
  all covered by tests.
- Pre-existing scratch-database residue from *other* suites'
  earlier runs (e.g. `salsa_cli_*`, `salsa_gh_pub_*`) was observed on
  the dev-stack server; it predates this ticket and was left alone.
