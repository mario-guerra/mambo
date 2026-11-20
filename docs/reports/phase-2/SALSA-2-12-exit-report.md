# SALSA-2-12 exit report — Operator dispatch

Branch: `build/salsa-2-12`. One commit, subject
`SALSA-2-12: Operator dispatch — intake initiates Restate, exhaustion envelope, persistent services, salsa plan`.

## What shipped

- **N1 — intake initiates the workflow.** `crates/intake` now carries a
  `WorkflowInitiator` (stub for hermetic tests, Restate for production).
  After admission (schema-valid, targets pinned, classified), intake
  constructs the workflow body itself and submits the durable async send
  `POST {SALSA_RESTATE_INGRESS_URL}/PlanWorkflow/{request_id}/plan/send`.
  Fail-closed atomicity: if Restate does not accept the send, the request
  is **not** stored and intake answers `502` with a body naming the
  initiation failure (`{"error": "workflow initiation failed: …"}`). The
  202 `SubmissionResponse` gains `invocation_id`. Idempotency surfaces
  Restate's own keying: a 409 "previously accepted" response is treated
  as success and its invocation id (JSON body or `x-restate-id` header)
  is returned; re-POSTing the same request id never starts a second
  workflow. `SALSA_RESTATE_INGRESS_URL` is required (fail-closed);
  `SALSA_CHECKOUT_REF` (default `salsa`) and
  `SALSA_CONTEXT_BUDGET_BYTES` (default `524288`, the current harness
  value) are intake configuration.
- **N2 — intake as a persistent service.** The serve example was
  promoted to a real binary `crates/intake/src/bin/intake-server.rs`
  (bind address/port via `SALSA_INTAKE_BIND_ADDR`/`SALSA_INTAKE_PORT`,
  default loopback-safe `127.0.0.1:3000`; bearer auth retained). Compose
  service `intake` (`infra/compose/Dockerfile.intake`, verify-chain
  build pattern): repo mounted read-only at `/srv/repo` for target
  pinning and trusted `.lockedfiles` (`SALSA_CONFIG_ROOT`), token from
  `.env`, port published loopback-only `127.0.0.1:3000:3000`,
  `depends_on` restate + postgres healthy (a healthcheck was added to
  the restate service), healthcheck = unauthenticated probe answers 401.
- **N3 — planning-endpoint as a persistent service.** Compose service
  `planning-endpoint` (`infra/compose/Dockerfile.planning-endpoint`):
  full post-2-04 env set pointed at compose-internal hosts, repo
  read-only at `/srv/repo`, writable `planning-checkouts` volume for
  `SALSA_CHECKOUT_ROOT`, secrets from `.env` (no literal in tracked
  files), binds `0.0.0.0:9081` via new `SALSA_PLANNING_ENDPOINT_BIND`
  (binary default remains `127.0.0.1:9081`). Its entrypoint
  (`planning-endpoint-entrypoint.sh`) pins the `salsa` checkout to the
  repository HEAD, starts the endpoint, then registers the deployment
  with `POST http://restate:9070/deployments`
  (`{"uri":"http://planning-endpoint:9081"}`) — automatic and
  idempotent: 2xx and 409 both count as registered, so unchanged
  re-registration across restarts never fails the service. The service
  healthcheck passes only after registration.
- **N4 — `salsa plan <ticket-file>`.** New subcommand
  (`crates/salsa-cli/src/plan.rs`): validates the ticket file is inside
  a repo; builds a `request-envelope.v0` exactly as the harness does
  (UUIDv7 id generated inline from clock + `/dev/urandom`, principal
  from `SALSA_OPERATOR_PRINCIPAL` fail-closed, type `plan`, targets
  pinned to repo HEAD, paths = ticket + `--path` repeats, T0/reversible,
  wall_time 3600, `--budget-usd` defaulting to the routing table's
  `planning_budget_default_usd()`); POSTs to `SALSA_INTAKE_URL` with
  `SALSA_OPERATOR_TOKEN`; prints request id + invocation id; watches
  attribution progress (the harness's query) until the terminal evidence
  record appears, then prints status/gate/evidence seq. Exit 0 for a
  converged plan (`pending`/`accepted`), nonzero for
  escalated/rejected/abandoned or watch timeout; `--no-watch` exits 0
  right after admission. No new crate dependencies: workspace-internal
  `model-gateway` reuse plus the existing workspace `reqwest`.
- **N5 — exhaustion envelope, defect-less included.**
  `workflow.rs::escalated()` is now infallible: gate exhaustion always
  persists an escalated envelope; when the final critique named no
  `DEFECT:` lines, the single canonical entry
  `exhaustion-without-named-defects: <gate> exhausted after <n> iterations`
  is synthesized. The `PlanningError::Validation` path for empty defects
  is removed; `route_on_hold`/`max_loops` misconfiguration remain
  errors. Unit-tested both ways (schema-validated via
  `validate_terminal_envelope`); the ignored integration test now
  asserts the synthesized escalation is persisted.
- **N6 — harness stops double-dispatching.** `plan-ticket.sh` no longer
  constructs a workflow body or curls the Restate ingress (grep-clean:
  the only remaining `8080` is the `SALSA_RESTATE_INGRESS_URL` env
  handed to intake). Order is now: start planning-endpoint → register
  deployment (admin API, unchanged) → start `intake-server` with the new
  envs → POST → monitor-only loop (attribution progress + terminal
  evidence record via psql), with the same exit semantics as
  `salsa plan`.

## Acceptance criteria

1. **Met (unit-level).** Admission initiates the workflow with no
   further operator action; 202 carries `invocation_id`
   (`admission_initiates_the_workflow_and_surfaces_the_invocation_id`
   asserts the exact send URL and body against a mock ingress);
   Restate-send failure is fail-closed and non-admitted with a named
   initiation error (`unreachable_ingress_fails_closed_without_admitting`
   asserts 502 + follow-up GET 404).
2. **Met (config-level).** `intake` and `planning-endpoint` are
   persistent, healthchecked compose services; registration is automatic
   and idempotent across restarts (2xx/409); no secret literal in
   tracked files (all from `.env`); `docker compose config` validates.
   Live `docker compose up` is deliberately not run by the builder
   (rules of engagement: no compose up/down against the live stack).
3. **Met (code-complete; live run is operator validation).**
   `salsa plan` implements submit→watch→terminal with the specified exit
   semantics and `--no-watch`. Per ticket §6 the live end-to-end run is
   operator-run; paste admission→terminal output below.
4. **Met.** Defect-less exhaustion persists a schema-valid escalated
   envelope with the synthesized canonical entry
   (`defectless_exhaustion_synthesizes_canonical_defect_and_validates`);
   defect-ful exhaustion unchanged
   (`defectful_exhaustion_preserves_named_defects_unchanged`); no
   exhaustion path returns a bare `PlanningError`.
5. **Met (static; live harness run is operator validation).**
   `plan-ticket.sh` performs no direct ingress call and monitors the
   same observation path as `salsa plan`.
6. **Met.** DoD below; no locked file touched; no model-name literal
   outside `config/` added.

## Definition of done

From `crates/`:

- `cargo fmt --check` — clean.
- `cargo clippy --workspace --all-targets -- -D warnings` — clean.
- `cargo test --workspace` — 193 passed, 0 failed, 27 ignored (the
  ignored tests are the pre-existing disposable-PostgreSQL-gated suites,
  including the updated
  `happy_exhaustion_without_critique_defects_persists_synthesized_escalation`).

From `contracts/tests`: `npm test` — all suites green (71 + 71 + 5
checks across the three suites, 0 failed), untouched.

`docker compose config` (with placeholder env) — valid.

## Live validation (operator)

Per ticket §6: run `salsa plan` against a trivial ticket on the dev
stack and paste the admission→terminal output here. Note the composed
planning-endpoint pins its checkout at container start; restart it to
plan commits made after it came up.
