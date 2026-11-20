# SALSA-2-12: Operator dispatch — intake initiates Restate, exhaustion envelope, persistent services, `salsa plan`

**Sprint:** 1 · **Priority:** P1 · **Effort:** M · **Status:** READY (SALSA-2-01 and SALSA-2-04 merged; hold dispatch until SALSA-2-05 merges — both edit `crates/salsa-cli`)
**Dispatch mode:** direct (no planning run). This ticket is prescriptive; N1–N6 are normative.

## 1. Overview

Today a planning run is dispatched by a dev harness
(`crates/orchestration/scripts/plan-ticket.sh`) that does the factory's
own job by hand: it builds and launches the intake server and
planning-endpoint as ad-hoc host processes, POSTs the request envelope
to intake, then **separately** constructs a workflow body and curls the
Restate ingress itself. That is Seed 2 item 1 — admission and initiation
are two unrelated steps, so an admitted request can silently never run.
Separately, Seed 2 item 3: when a critique/happy gate exhausts
`max_loops` and the final critique named no `DEFECT:` lines, the
workflow returns a bare `PlanningError` instead of persisting an
escalated evidence envelope — the one case that most needs evidence
produces none.

This ticket closes the operator loop:

1. intake initiates the Restate workflow itself — admission and
   initiation become one atomic, evidenced step (N1);
2. intake and the planning-endpoint become persistent compose services
   alongside postgres/restate (N2, N3);
3. `salsa plan <ticket-file>` is the operator verb: construct envelope,
   submit, watch (N4);
4. gate exhaustion always yields a persisted escalated envelope, even
   defect-less (N5);
5. the dev harness stops double-dispatching (N6).

## 2. Technical

### Verified facts (sources read 2026-11-20)

- `crates/intake` admits via `POST /requests` (bearer
  `SALSA_OPERATOR_TOKEN`, 202 + `SubmissionResponse { target_refs, … }`),
  pins targets, classifies tier; `serve_loopback` binds 127.0.0.1 only;
  the server is an **example** (`cargo build -p intake --example serve`),
  not a shippable binary.
- The harness constructs the workflow body as
  `{"request": {"request": <envelope>, "target_refs": <from intake>,
  "checkout_ref": "salsa", "context_budget_bytes": 262144}}` and POSTs
  `http://127.0.0.1:8080/PlanWorkflow/{request_id}/plan`, registering
  the endpoint deployment first via `POST :9070/deployments`.
- Compose stack (`infra/compose/docker-compose.yml`): postgres,
  postgres-dev, restate, otel-collector, jaeger, verify-chain — the
  last containerizes the `salsa` CLI via
  `infra/compose/Dockerfile.verify-chain` (the build pattern to reuse).
  `control-plane` is the bridge network.
- `crates/orchestration/src/workflow.rs`: `escalated(gate, iterations,
  defects)` returns `Err(PlanningError::Validation(…))` when `defects`
  is empty (the Seed 2.3 defect); `exhausted()` gates the loop counters.
- Frozen `evidence-envelope.v0` requires `outcome.escalation.defects`
  with `minItems: 1` — an empty defects array is **unrepresentable**;
  v1 (SALSA-2-01) carries the same escalation shape. Code conforms to
  the schema: the fix synthesizes a canonical defect entry, never
  relaxes the schema.
- Risk-tier policy (D4): plan-approval auto-advances T0/T1 and
  escalates T2+ — already enforced inside the workflow; initiation is
  tier-independent (admission classifies, the gate decides later).
- Planning-endpoint env today (post-2-04): `SALSA_MODEL_GATEWAY_BASE_URL`,
  `SALSA_ATTRIBUTION_DATABASE_URL`, `FACTORY_WRITER_DATABASE_URL`,
  `SALSA_ARTIFACT_DATABASE_URL`, `SALSA_OTLP_ENDPOINT`,
  `SALSA_CHECKOUT_ROOT`, `SALSA_REPOSITORY_ROOT`,
  `SALSA_STAGE_CONTRACT_ROOT`.

### Normative requirements

**N1 — Intake initiates the workflow.** After successful admission
(schema-valid, targets pinned, classified), intake constructs the
workflow body itself (it already owns every input: the envelope, its
own `target_refs`, configured `checkout_ref` and
`context_budget_bytes`) and submits the invocation to the Restate
ingress using the **durable async send** form
(`POST {SALSA_RESTATE_INGRESS_URL}/PlanWorkflow/{request_id}/plan/send`)
so admission does not block on plan completion. Atomicity, fail-closed:
if the send is not accepted by Restate, the request is **not** admitted
— intake returns an upstream-failure status and body naming the
initiation failure; no envelope is half-admitted. The 202 response
gains the Restate invocation id. `checkout_ref` and
`context_budget_bytes` become intake configuration
(`SALSA_CHECKOUT_REF`, `SALSA_CONTEXT_BUDGET_BYTES`) with the current
harness values as defaults. Idempotency: re-POSTing the same request id
must not start a second workflow (Restate keys the workflow by
`{request_id}`; surface its idempotent response, don't invent
deduplication).

**N2 — Intake as a persistent compose service.** Promote the serve
example to a real binary target (`crates/intake/src/bin/` or main —
builder's choice), listening on the container interface (bearer auth
retained; loopback-only binding replaced by explicit bind address
config, default safe). Compose service `intake` on the `control-plane`
network: image built via a Dockerfile following the
`Dockerfile.verify-chain` pattern, repo mounted **read-only** for
target pinning (`SALSA_REPOSITORY_PATH`), `SALSA_OPERATOR_TOKEN`
sourced from `infra/compose/.env` (never a literal in the compose
file), port published to the host loopback only
(`127.0.0.1:<port>:<port>`), `depends_on` restate + postgres healthy.

**N3 — Planning-endpoint as a persistent compose service.** Compose
service `planning-endpoint`: same image-build pattern, full env set
(verified-facts list) pointed at compose-internal hosts
(`postgres:5432`, `restate`, otel collector), repo mounted read-only
(`SALSA_REPOSITORY_ROOT`), a writable volume for
`SALSA_CHECKOUT_ROOT`, outbound internet for the model provider,
secrets from `.env`. On startup the endpoint (or a dedicated one-shot
registrar step — builder's choice, but it must be automatic and
idempotent) registers its deployment with the Restate admin API
(`http://restate:9070/deployments`, uri
`http://planning-endpoint:9081`); re-registration of an unchanged
deployment must not fail the service. Restate must be able to reach it
by that service name.

**N4 — `salsa plan <ticket-file>` verb.** New CLI subcommand:
1. validate the ticket file exists inside the repo;
2. construct a `request-envelope.v0` exactly as the harness does today
   (UUIDv7 id, requester principal from `SALSA_OPERATOR_PRINCIPAL` env
   — fail-closed if unset, type `plan`, targets pinned to the current
   repo HEAD commit, `paths` = ticket file plus optional
   `--path <extra>` repeats, T0/reversible risk defaults, budgets
   wall_time 3600 and `--budget-usd` defaulting to the routing
   `planning_budget_default_usd()`);
3. POST it to intake (`SALSA_INTAKE_URL`, `SALSA_OPERATOR_TOKEN`);
4. print request id + invocation id, then watch: poll the attribution
   table for completed model calls / spend (the harness's progress
   query) until the workflow's terminal evidence record for the request
   appears in the evidence store, then print the terminal outcome
   (status, gate, evidence seq) and exit 0 for a converged plan,
   nonzero for escalated/failed outcomes. `--no-watch` submits and
   exits 0 immediately after admission.
No model-name literals; no new crate dependencies (reuse the CLI's
existing HTTP/DB facilities; if the CLI has no HTTP client today, use
the workspace's existing `reqwest` dependency already used by sibling
crates).

**N5 — Exhaustion envelope, defect-less included.** Gate exhaustion
(critique or happy-gate) ALWAYS persists the stage's evidence envelope
with `outcome.status = escalated` and the `EscalationRecord`. When the
final critique named no `DEFECT:` lines, synthesize the single
canonical entry
`exhaustion-without-named-defects: <gate> exhausted after <n> iterations`
(deterministic, greppable prefix) instead of erroring. The
`PlanningError::Validation` path for empty defects is removed;
contract-violation errors (`route_on_hold`/`max_loops` misconfiguration)
remain errors. Unit test: defect-less exhaustion produces a
schema-valid escalated envelope carrying the synthesized entry;
defect-ful exhaustion is unchanged.

**N6 — Harness stops double-dispatching.** `plan-ticket.sh` no longer
curls the Restate ingress or constructs the workflow body: after intake
202 it only monitors (attribution progress + terminal evidence) — the
same observation path as `salsa plan`. It keeps launching its own
disposable intake/planning-endpoint processes for dev isolation (now
passing the new required envs). The other harnesses are untouched
unless they double-dispatch the same way.

### Out of scope

- Approval state machine / revocation (SALSA-2-05); execution-stage
  dispatch (2-10/2-11); GitHub App (2-13); escalation disposition verb
  (2-14).
- Any change to `contracts/schemas/*`, `contracts/tests/*`, or policy
  files. Auth beyond the existing bearer token. TLS. Multi-operator
  identity (2-06).
- Removing `plan-ticket.sh` (it remains the disposable-stack dev
  harness).

## 3. Acceptance criteria

1. `POST /requests` on the composed intake service admits a valid
   envelope and the plan workflow starts with **no further operator
   action**; the 202 body carries the invocation id; a Restate-send
   failure yields a non-admitted request with a named initiation error
   (fail-closed, tested with an unreachable ingress).
2. `docker compose up` brings up `intake` and `planning-endpoint` as
   healthy persistent services; endpoint deployment registration is
   automatic and idempotent across restarts; no secret literal appears
   in tracked compose/config files.
3. `salsa plan <ticket-file>` submits a live run end-to-end and watches
   it to terminal outcome with correct exit semantics (N4); `--no-watch`
   returns immediately after admission.
4. Defect-less gate exhaustion persists a schema-valid escalated
   envelope with the synthesized canonical defect entry (unit-tested);
   no exhaustion path returns a bare `PlanningError`.
5. `plan-ticket.sh` performs no direct Restate ingress call (grep-clean)
   and a full harness run still converges against the dev stack.
6. DoD green from `crates/`: `cargo fmt --check`, `cargo clippy
   --workspace --all-targets -- -D warnings`, `cargo test --workspace`;
   `npm test` in `contracts/tests` unchanged and green; no locked file
   touched; no model-name literal outside `config/`.

## 4. Dependencies

SALSA-2-01 (merged v1 envelope — exhaustion envelopes are written
through the current append path). Premise note: N3's env list assumes
SALSA-2-04 (CAS) is merged; dispatch this ticket only after both.

## 5. Permitted new dependencies

None. (Workspace-internal reuse only; HTTP via the `reqwest` version
already in the workspace lockfile.)

## 6. Validation

Builder DoD per acceptance criterion 6. Live validation: operator (or
builder, additively) runs `salsa plan` against a trivial ticket on the
dev stack and pastes admission→terminal output into the exit report at
`docs/reports/phase-2/`.
