# MAMBO-7-03 exit note — rebrand cutover redeploy and live verification

**Executed:** 2026-12-07, by the foreman, hands-on (not a lane), per
operator ruling 2 in `docs/operations/rebrand-plan.md` (brief teardown
approved). All probe outputs below are pasted verbatim from the live
cutover session.

## What was done

1. **`.env` key rename.** `infra/compose/.env` keys `SALSA_*` →
   `MAMBO_*` (six keys; values byte-identical, verified by comparison
   against a kept backup; the file is gitignored and no value was ever
   printed).
2. **Teardown.** `docker compose -p salsa-control-plane down` — volumes
   untouched. All three evidence-bearing volumes survived:

   ```text
   fab-control-plane_postgres-data
   fab-control-plane_restate-data
   fab-control-plane_verification-logs
   ```

3. **Cutover up.** `MAMBO_BUILD_GIT_SHA=$(git rev-parse HEAD) docker
   compose up -d --build` from `infra/compose/`, then
   `docker compose --profile dev up -d postgres-dev` for the loopback
   DB proxy. Ten services healthy under the `mambo-control-plane`
   project (`mambo-control-plane-{postgres,restate,intake,
   planning-endpoint,dashboard,alerter,backup,verify-chain,
   otel-collector,jaeger}-1` plus `postgres-dev`).
4. **Plane A.** Old `salsa-plane-a` project and its egress network
   removed; `mambo-plane-a` up (loopback registry on `127.0.0.1:5010`
   answering `/v2/` 200, `mambo-plane-a-egress` network created).

## Verification (acceptance criteria)

### AC1 — Restate registrations

Exactly one deployment, no stale old-name registrations (service names
are brand-neutral; the planning-endpoint re-registers idempotently on
start):

```text
deployments: 1
dp_12hNqJpNb6u49U3uFushOz7 http://planning-endpoint:9081/
```

Identity probe (`curl -s -X POST
http://127.0.0.1:8080/EndpointIdentity/identity`):

```json
{
    "build_sha": "f8422af088b45e340b408b7eb6babc66e95cc822",
    "wire_compat_revision": 2
}
```

`build_sha` matches the `MAMBO_BUILD_GIT_SHA` passed at image build.
The two commits on main after it (`902f07a` CI env fix, `8205662` gap
ledger) are docs/CI-only; the wire-compatibility revision is unchanged.

### AC2 — Dashboard and MCP under MAMBO naming, history preserved

Dashboard on `127.0.0.1:8088`: title `MAMBO runs — all`, live KPIs from
the preserved store (`your move: 7`, `first-pass yield: 8% (3 of 36
first reviews)`). Every remaining `SALSA` string in the rendered page
is a historical `SALSA-N-NN` ticket id inside preserved evidence rows
(bucket 2 of the rebrand plan), e.g. `SALSA-3-27-literal-aware-brace-guard`.

MCP operator surface (stdio, `list_runs` with `limit: 3` against the
live store):

```json
{
 "runs": [
  {
   "evidence_record_count": 2,
   "queue": "terminal",
   "request_id": "aff7ce81-13c6-7ccf-826f-167ed5409bb5",
   "stage": { "attempt": 3, "name": "review", "open": false, "verdict": "hold" },
   "sub_status": "rejected",
   "ticket_path": "docs/tickets/program-10/MAMBO-10-01-ai-video-call-evaluation-prototype.md",
   "workflow_type": "plan"
  }
 ],
 "total_runs": 170,
 "truncated": true
}
```

(abbreviated to the first row; 170 pre- and post-rename runs listed.)

### AC3 — Evidence chain across the rename boundary

The `verify-chain` service over the preserved store:

```json
{"status":"clean","records_checked":428,"last_seq":428,"chain_head":"a6a0e6278421235a43198f2374fe3b4d376b24e5a15e67717390fabda9cfde0f"}
```

### AC4 — Both named ignored live suites

`cargo test -p stage-runner --test execution_live -- --ignored`
(full sandbox topology under the renamed resources):

```text
running 2 tests
test live_code_stage_reaches_facade_and_exports_a_verified_bundle ... ok
test live_timeout_is_bounded_by_one_deadline_and_cleans_up ... ok
test result: ok. 2 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 46.00s
```

DB-backed intake suite (`cargo test -p intake -- --ignored`):

```text
tests/lint_refusal_postgres.rs: test result: ok. 1 passed; 0 failed
tests/postgres.rs:              test result: ok. 6 passed; 0 failed
```

### AC5 — Runbooks

`infra/compose/README.md`, `infra/plane-a/README.md`, and
`docs/operations/backup-restore.md` already carry the post-rename
service names, container names, project name, and verification
commands (landed in MAMBO-7-01/7-02); a scan for
`salsa-control-plane`, `salsa-plane-a`, and stale `SALSA_*` env keys in
those files returns nothing. No runbook edits were needed in this pass.

### AC6 — DoD

Full DoD run green from `crates/` on the cutover commit (fmt, clippy
`-D warnings`, workspace tests with zero failing suites).

## Incidents during the cutover (recorded, not hidden)

- **Disk exhaustion.** The image rebuild filled the Docker VM
  (`postmaster.pid: No space left on device`). Postgres data was
  unharmed. Freed ~24 GB by pruning build cache and dangling images.
- **The prune collected the pinned Plane A image.** The digest-pinned
  sandbox image was tag-less and got swept. Recovered without a
  rebuild: lane 7-01's registry volume still held the exact pinned
  manifest `sha256:3e688708…`; a temporary registry on that volume
  served `docker pull` by digest, and the image now carries a local
  `:pinned` tag so dangling-image prunes can never collect it again.
- **CI env-key drift** (`SALSA_*` scanner overrides in the locked CI
  workflow) surfaced on the first pushed CI run; fixed under a T3
  ruling and recorded as gap #101 in the enterprise gap ledger.

## Post-cutover state

The rebrand is complete: code, docs, surfaces, and the running
deployment all answer to MAMBO; the evidence chain, Restate state, and
all historical rows survived byte-for-byte. `scripts/brand-scrub.sh`
remains the mechanical gate proving zero unexempted `salsa` in the
tree.
