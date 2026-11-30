# SALSA-3-16 exit note — intake-server boots its runtime before its store (E3-08)

## Defect

`crates/intake/src/bin/intake-server.rs` had a synchronous `main` that
called `IntakeState::from_env` before building its Tokio runtime.
`from_env` constructs the durable store via
`sqlx::postgres::PgPoolOptions::connect_lazy`
(`crates/intake/src/lib.rs:255`), which spawns a pool maintenance task
and requires a live Tokio reactor. Without one, the process panics
(`this functionality requires a Tokio context`, sqlx-core
`pool/inner.rs:529`) before binding its socket — the rebuilt intake
image crash-looped at startup (escalation E3-08) and the deployed
intake kept running rolled-back pre-3-12 code.

## Fix

Startup ordering only, confined to the binary: the runtime is built
first, `IntakeState::from_env` runs inside the entered runtime context
(a scoped `runtime.enter()` guard), and `intake::serve` is awaited on
the same runtime via `block_on`. No change to `IntakeStore`, admission
semantics, idempotency, migrations, the HTTP surface, environment
parsing/validation, bind configuration, or dependencies.

Post-fix flow: parse env → build runtime → enter runtime →
`from_env` (connect_lazy inside the reactor) →
`block_on(serve(state, addr))` → listener bind → serve.

## Boot regression test

`crates/intake/tests/boot.rs` —
`compiled_binary_boots_with_lazy_unreachable_store`:

- Spawns the real compiled binary via
  `env!("CARGO_BIN_EXE_intake-server")` (precedent:
  `crates/salsa-cli/tests/ticket_lint_cli.rs:55`).
- Unconditional (no `#[ignore]`, no env gate), runs under plain
  `cargo test --workspace`.
- Fully offline: `FACTORY_WRITER_DATABASE_URL` is a syntactically
  valid placeholder pointing at loopback port 1 (unreachable, no
  credentials); `connect_lazy` never dials at construction. No
  containers, no PostgreSQL, and — per E3-06 — the live `factory`
  database is never touched.
- Hermetic env (`env_clear` + explicit variables), collision-resistant
  port (bind `127.0.0.1:0`, reuse the reserved port), bounded 30 s
  readiness window at 50 ms cadence.
- Readiness assertion: `GET /requests/health-probe` without auth must
  answer **401** — the same probe as the compose healthcheck
  (`infra/compose/docker-compose.yml:75`). No `/health` route exists
  in the intake router (`crates/intake/src/lib.rs:520-526`; discovery
  report §5), so the deployed health-probe contract is the strongest
  available check and the HTTP surface is unchanged.
- Child lifecycle: a drop guard kills and reaps the server on success,
  assertion failure, and timeout; premature exits report the exit
  status and stderr with the database URL redacted.

## Revert proof

With the fix temporarily reverted (`git stash` of
`intake-server.rs` back to the `main` @ 580f8ad ordering), the
regression failed exactly as the escalation describes:

```text
---- compiled_binary_boots_with_lazy_unreachable_store stdout ----
thread 'compiled_binary_boots_with_lazy_unreachable_store' panicked at intake/tests/boot.rs:101:13:
intake-server exited during startup (status: exit status: 101); stderr:

thread 'main' panicked at .../sqlx-core-0.8.6/src/pool/inner.rs:529:5:
this functionality requires a Tokio context

test result: FAILED. 0 passed; 1 failed
```

With the fix restored (`git stash pop`), the same test passes:
`test result: ok. 1 passed; 0 failed`.

## Quality gates (run from `crates/`)

| Command | Result |
|---|---|
| `cargo fmt --check` | pass |
| `cargo clippy --workspace --all-targets -- -D warnings` | pass (zero warnings) |
| `cargo test --workspace` | pass (all suites green, 0 failed; boot regression included unconditionally) |
| `cargo build --release --package intake --bin intake-server` | pass |

## Manual health verification (AC1)

The release binary was started locally with a valid non-production
environment (placeholder operator token, unreachable placeholder
database URL, loopback bind, port 39131). It bound its socket and the
deployed health probe answered as the compose healthcheck expects:

```text
GET /requests/health-probe (no auth) → 401
```

The process was then terminated and reaped; a post-kill port check
confirmed nothing remained listening. No database was contacted.

## Scope confirmation

- Diff confined to `crates/intake/src/bin/intake-server.rs` (startup
  ordering), the new `crates/intake/tests/boot.rs`, and the two
  phase-3 reports (discovery, this exit note).
- No store, migration, API, schema, contract, admission, or
  idempotency behavior changed; no dependency or manifest changed; no
  `.lockedfiles`-protected path touched.
