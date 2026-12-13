# Control-plane development stack

This Compose project starts the control-plane dependencies: PostgreSQL 16
and Restate, plus the intake, verify-chain, alerter, backup, and dashboard
services. The workflow endpoint itself is a supervised **host process**
(ADR-0014 S1), not a container — see *Host endpoint supervision (launchd)*
below. The diagnostics trace plane (Jaeger + OTel collector) was cut per
ADR-0014 S3; OTLP export stays compiled in and re-enables by setting
`MAMBO_OTLP_ENDPOINT` and pointing it at any OTLP/HTTP collector.

## Configure

Create the local password file and replace every placeholder. The file is
ignored by Git and should remain local.

```bash
cp .env.example .env
chmod 600 .env
```

### Model provider

The model provider is selected by two values in `.env` — an
OpenAI-compatible base URL (the gateway appends `/v1/chat/completions`
and `/v1/responses`) and its key. `MAMBO_ANTHROPIC_*` configures the
Anthropic Messages relay used by the claude builder harness.

```bash
MAMBO_MODEL_GATEWAY_BASE_URL=<provider base URL>
MAMBO_MODEL_GATEWAY_API_KEY=<provider key>
```

Never write a real key into any tracked file. After editing `.env`,
restart everything with one command from the repository root:

```bash
./scripts/control-plane-up.sh
```

It rebuilds what changed, recreates the containers (a plain
`docker compose restart` would NOT reload `.env`), restarts the host
execution endpoint in the required order, verifies the serving build
identity, and smoke-checks the stack. The manual steps it automates are
the *Endpoint restart procedure* below.

No harness ever receives a provider key: the stage container is injected
with a scoped facade lease token as `MAMBO_STAGE_TOKEN` at container
creation, the pinned agent runtime calls the facade with that token, and
only the gateway process authenticates upstream with the provider
credentials.

Verify the live seam with the operator probe — ONE minimal real call per
applicable path (gateway relay on a planning-class route always; the
codex-mint shape only while the builder route is OpenAI-pinned,
otherwise that leg reports SKIPPED), printing model, usage, and
attributed cost; it exits non-zero with a provider error classification
on failure. It is not part of any offline test suite and is the only
script here that touches the network:

```bash
# Source the key from .env rather than typing it (keeps it out of
# shell history):
set -a; . infra/compose/.env; set +a
cd crates && cargo run -q -p model-gateway --bin probe-openai-direct
```

## Bring up and check

Start the default stack, in which PostgreSQL and Restate are reachable only
inside the Compose network:

```bash
docker compose up -d
./smoke.sh
```

For direct development access to PostgreSQL, opt into the `dev` profile. It
adds a loopback-only TCP proxy without exposing the database in the default
profile:

```bash
docker compose --profile dev up -d
./smoke.sh
```

| Endpoint | Address | Exposure |
|---|---|---|
| PostgreSQL (`dev` only) | `127.0.0.1:15432` | Loopback |
| Restate ingress/admin | `127.0.0.1:8080` / `127.0.0.1:9070` | Loopback |
| Intake (`POST /requests`) | `127.0.0.1:3000` | Loopback |
| Dashboard (`GET /`) | `http://127.0.0.1:8088` | Loopback |

The database is `factory`. `factory_migrate` is the future DDL role and
`factory_writer` is the runtime role. This ticket creates both as login roles
only; their precise object grants are applied with the evidence-store schema.

## Planning dispatch services

`intake` (SALSA-2-12) makes operator dispatch persistent: it admits request
envelopes on `127.0.0.1:3000` (bearer `MAMBO_OPERATOR_TOKEN` from `.env`)
and initiates the plan workflow on Restate in the same atomic step, with
the repository mounted read-only at `/srv/repo`. The workflow itself is
served by THE host endpoint (`scripts/execution-endpoint-host.sh`,
ADR-0014 S1), which registers its deployment with the Restate admin API
automatically and idempotently on every start. The host endpoint pins its
working checkouts to the repository `HEAD` at startup; restart it to plan
commits landed after it came up. Dispatch runs with
`mambo plan <ticket-file>`.

## Host endpoint supervision (launchd)

The host endpoint must survive crashes and reboots without a manual step.
`infra/host/com.mambo.endpoint.plist` is a launchd template that runs
`scripts/execution-endpoint-host.sh` at login and restarts it on any exit
(10 s throttle), logging to `.tmp/host-endpoint.log` in the repository.

**Install** (one time, after building the endpoint binary — see
*Endpoint restart procedure* step 1):

```bash
REPO_ROOT="$(pwd)"   # run from the repository root
mkdir -p "$REPO_ROOT/.tmp"
sed "s|__REPO_ROOT__|$REPO_ROOT|g" infra/host/com.mambo.endpoint.plist \
  > ~/Library/LaunchAgents/com.mambo.endpoint.plist
launchctl bootstrap "gui/$(id -u)" ~/Library/LaunchAgents/com.mambo.endpoint.plist
launchctl print "gui/$(id -u)/com.mambo.endpoint" | grep state
```

**Restart with a rebuilt binary** (also what `control-plane-up.sh` does
when the job is installed):

```bash
launchctl kickstart -k "gui/$(id -u)/com.mambo.endpoint"
```

**Uninstall:**

```bash
launchctl bootout "gui/$(id -u)/com.mambo.endpoint"
rm ~/Library/LaunchAgents/com.mambo.endpoint.plist
```

If the stack is down when the job starts, registration fails and launchd
retries on its throttle interval until Restate answers — no ordering step
for the operator to remember.

## Endpoint restart procedure (version-skew recovery)

> **Quick path:** `./scripts/control-plane-up.sh` from the
> repository root performs this entire procedure in the correct order —
> rebuild, recreate, host-endpoint restart, identity verification, smoke
> check. It serves cold start and restart alike (a first-ever boot on
> empty volumes additionally needs the one-time steps under *Configure*
> and the launchd install above). The manual steps below remain the
> authoritative reference for debugging a run the script reports as
> failed.

This is the single authoritative procedure for bringing the registered
endpoint up to the current source tree (MAMBO-5-05). Run it when the
CLI's version-skew guard refuses a submission, when an alert reports a
terminal failed invocation, or after pulling commits that change any wire
shape. The guard refuses because the serving binary is older than the CLI
on the wire-compatibility revision; restarting without rebuilding does not
clear it. One rule the script encodes and manual runs MUST respect:
containers must be **recreated** (`up -d`), not restarted —
`docker compose restart` does not reload `.env`.

1. **Rebuild the endpoint binary from the current checkout:**

   ```bash
   cd crates && MAMBO_BUILD_GIT_SHA=$(git -C .. rev-parse HEAD) \
     cargo build --release -p orchestration --bin planning-endpoint && cd ..
   ```

2. **Restart the host endpoint** so the rebuilt binary is the one serving
   (re-registration is idempotent — an unchanged URI re-registers without
   error):

   ```bash
   launchctl kickstart -k "gui/$(id -u)/com.mambo.endpoint"
   ```

   Without the launchd job, stop the old process and re-run
   `./scripts/execution-endpoint-host.sh` by hand.

3. **Verify the serving build identity before declaring the restart
   complete.** The identity handler is read-only; compare `build_sha` with
   the SHA you built in step 1:

   ```bash
   # No Content-Type header: the handler takes no input and the ingress
   # rejects a non-empty content type on empty-input calls.
   curl -s -X POST http://127.0.0.1:8080/EndpointIdentity/identity | jq .
   git rev-parse HEAD
   ```

   The restart is complete only when `build_sha` equals `git rev-parse
   HEAD` (a binary built without `MAMBO_BUILD_GIT_SHA` reports `unknown`,
   which never verifies — rebuild with the arg) and
   `wire_compat_revision` is at least the CLI's (the CLI prints both in
   its refusal message). The endpoint also logs the serving identity
   after registration (`.tmp/host-endpoint.log`).

## The local golden path (publish without GitHub)

Local is the default publication target (ADR-0010): a single operator gets
from clone to a reviewable local branch with zero GitHub credentials.

1. **Clone the repository** and install the toolchain pinned by
   `crates/rust-toolchain.toml`.
2. **Configure the model endpoint secret** in `.env` (the
   `MAMBO_MODEL_GATEWAY_API_KEY` placeholder), as described under
   *Configure* above.
3. **Start the control plane**: `./scripts/control-plane-up.sh` from the
   repository root. One command builds the binaries, starts every
   container, starts and registers the host execution endpoint (without
   which nothing can execute), verifies the serving identity, and runs
   the smoke check.
4. **Submit work** through intake and the planning dispatch flow described
   under *Planning dispatch services*; drive the request through its
   stages until it converges with an accepted result tree.
5. **Publish and review the local branch.** Point the publisher at any
   local Git repository — bare or working clone — that contains the
   request's pinned base commit, then publish:

   ```bash
   # One-time, per target repository: let the publisher fetch the pinned
   # base commit by sha, exactly as GitHub does.
   git -C /path/to/target/repo config uploadpack.allowAnySHA1InWant true
   git -C /path/to/target/repo config uploadpack.allowTipSHA1InWant true

   export MAMBO_LOCAL_PUBLISH_REPO=/path/to/target/repo
   mambo publish <request-id>
   ```

   All publication guards run unchanged on this path — evidence-chain
   verification, identity policy, the deletion guards, and the secret and
   dependency scanners — and the verified result lands as the non-forced
   branch `mambo/<request-id>`. The target repository is touched only as a
   Git remote: its worktree, index, `HEAD`, and every pre-existing ref
   stay untouched. The evidence envelope that a GitHub publication posts
   as a PR comment is written to `mambo-publication-<request-id>.md` in
   the directory you ran the command from. Review the branch:

   ```bash
   # Inside the target repository:
   git diff main...mambo/<request-id>

   # Or from any other clone:
   git fetch "$MAMBO_LOCAL_PUBLISH_REPO" mambo/<request-id>
   git diff main...FETCH_HEAD
   ```

6. **Merge through your normal Git workflow** (for example
   `git merge --no-ff mambo/<request-id>`). The publish verb never
   merges; the publication branch is the hand-off point.

Re-running `mambo publish` for the same request replays the durable
publication facts without pushing again; a `mambo/<request-id>` branch
that already exists with different content is a refused conflict.

## Optional team operation: publishing to GitHub

GitHub publication is opt-in for teams that review through pull requests;
it is not required for the golden path. It needs the GitHub App identity
material (the committed `github-app` configuration plus the App private
key on the publishing host) and publishes the same verified branch as a
draft PR with the evidence envelope as a comment:

```bash
mambo publish <request-id> --target github
```

Credential minting, scoped tokens, and immediate revocation apply only to
this target; the local target performs zero credential operations and
zero GitHub API calls.

## Evidence-chain verification

The `verify-chain` service runs `mambo verify-chain --json` when the stack starts
and every 24 hours thereafter. Each result is retained in the
`verification-logs` volume and emitted to the service log. The stable JSON
fields are `status`, `records_checked`, `last_seq`, and `chain_head` for a
clean chain; a broken chain instead reports `first_broken_seq` and `reason`.
A nonzero service exit is the P1 fail-closed signal: freeze the ratchet
manually (P1 has no automated ratchet control) and stop all evidence export
until the break is investigated. Inspect it with `docker compose logs
verify-chain`; do not attempt a repair with verification tooling.

## Minimal alerting

The `alerter` service (SALSA-3-20) runs four checks on a fixed interval
(default 300 s): evidence-chain verification (`chain_broken`), queue state
from the runs index (`queue_escalated`, `queue_unreadable`, and the two
depth thresholds), and daily spend — `reserved + attributed` for the
current UTC day — against the `[daily_ceiling]` in
`config/routing.v2.toml` (`daily_spend_warning` at the warn fraction,
default 0.8), all over read-only database connections; plus backup
staleness (SALSA-3-23: `backup_stale`, `backup_verification_failed`) read
purely from the backup manifest on its read-only mount — see the backup
section below. A failing check raises its own
`check_failed:<check>` condition instead of silently skipping. Each
condition fires once, reminds every `MAMBO_ALERTER_REMINDER_SECS` (default
6 h) while still active, and emits exactly one `recovered` when it clears.

Exactly one notification channel is active per process. The default is the
local JSONL sink; set `MAMBO_ALERTER_CHANNEL=webhook` plus
`MAMBO_ALERTER_WEBHOOK_URL` (a secret — set it only in `.env`) to POST each
event instead. In webhook mode `alerts.jsonl` is not written. Non-secret
overrides (`MAMBO_ALERTER_INTERVAL_SECS`, `MAMBO_ALERTER_REMINDER_SECS`,
`MAMBO_ALERTER_IN_FLIGHT_MAX`, `MAMBO_ALERTER_AWAITING_RATIFICATION_MAX`,
`MAMBO_ALERTER_SPEND_WARN_FRACTION`, `MAMBO_ALERTER_BACKUP_MANIFEST_PATH`,
`MAMBO_ALERTER_BACKUP_MAX_AGE_SECS`) pass through from `.env`.

Both the dedup journal (`state.jsonl`, written regardless of channel) and
the local sink (`alerts.jsonl`) live in the `alerter-alerts` volume at
`/var/lib/mambo/alerts`. Read the alerts:

```sh
docker compose exec alerter tail -f /var/lib/mambo/alerts/alerts.jsonl
# or without a running service:
docker run --rm -v mambo-control-plane_alerter-alerts:/alerts:ro alpine:3.20 \
  cat /alerts/alerts.jsonl
```

The healthcheck probes the readiness marker
(`/var/lib/mambo/alerts/alerter-ready`), written after boot and before the
first database call, so the service goes healthy even when the database is
unreachable — that situation surfaces as `check_failed:*` alerts, never as
a crash loop. Delivery is at-least-once: after a crash or an unacknowledged
webhook delivery, one duplicate event per affected condition is possible
(the journal fails toward re-firing, never toward silence). Log lines and
alert payloads are secret-redacted; no URL or credential ever appears.
Deploy with `docker compose build alerter && docker compose up -d alerter`;
roll back by stopping the service (`docker compose rm -sf alerter`) — it
owns no factory state, so removal is side-effect-free.

## Off-VM backups with verified restore

The `backup` service (SALSA-3-23) dumps the factory database on a fixed
interval (default 6 h, `MAMBO_BACKUP_INTERVAL_SECS`) with `pg_dump
--format=custom`, restores each dump into a throwaway
`mambo_backup_verify_*` scratch database, runs the evidence-chain
verification library against the restore, and only then publishes the dump
atomically next to an appended `manifest.jsonl` record (`verified`,
`dump_failed`, or `verification_failed`). Everything lands on a **host
bind mount** — set `MAMBO_BACKUP_HOST_DIR` in `.env` to a directory
outside the VM failure domain (required; compose refuses to start without
it). The alerter mounts the same directory read-only and raises
`backup_stale` when the newest verified dump is older than
`MAMBO_ALERTER_BACKUP_MAX_AGE_SECS` (default 24 h) and
`backup_verification_failed` when the latest attempt did not verify.

Retention keeps the newest `MAMBO_BACKUP_RETAIN_VERIFIED` (default 7)
verified dumps and never deletes the only verified dump. The service's
superuser connection exists solely for the scratch-database lifecycle and
the dump read; the URL is confined to this one service and a code-level
guard refuses to create or drop any database outside the
`mambo_backup_verify_` prefix. The healthcheck probes `/tmp/backup-ready`,
written before the first database call. Restore procedure, RPO/RTO, and
the restore-drill checklist live in `docs/operations/backup-restore.md`.

## Operator dashboard

The `dashboard` service (SALSA-3-19) is a read-only, server-rendered HTML
view over the typed `runs` read model — the same library surface `mambo
runs` uses. Open `http://127.0.0.1:8088` for the runs index (filter with
`?queue=in-flight|awaiting-ratification|escalated|terminal`), click a run
for its per-request timeline and spend, and `http://127.0.0.1:8088/spend`
for the factory-wide spend roll-up. Every page shows the four queue-depth
counts, derived from the same single query as the page body.

The service is GET-only (mutating methods get 405) and connects with
`default_transaction_read_only=on`, so PostgreSQL itself rejects any write
on its connections. It binds loopback-only on the host (`127.0.0.1:8088`)
and needs no volume: templates are compiled into the binary. `/health` is
database-independent — the container goes healthy even while PostgreSQL is
unreachable; pages then render a generic 500 until it returns. Deploy with
`docker compose build dashboard && docker compose up -d dashboard`; roll
back with `docker compose rm -sf dashboard` — it owns no factory state.

## Preserved pre-rename volumes

The Compose project is now `mambo-control-plane`, but its three top-level
volumes are pinned to the existing `fab-control-plane_*` names. Those volumes
contain the Phase 1 evidence chain, Restate state, and verification logs; never
recreate or reinitialize them during the rename.

### Operator transition procedure

Before restarting, discover and record the running project's effective Compose
files, working directory, services, profiles, environment files, and overrides.
Do not assume that only this repository's base file was used:

```bash
docker compose ls --all --format json
export OLD_PROJECT='<running pre-rename project from the listing>'
docker ps --filter "label=com.docker.compose.project=${OLD_PROJECT}" \
  --format 'table {{.Names}}\t{{.Label "com.docker.compose.project.config_files"}}\t{{.Label "com.docker.compose.project.working_dir"}}\t{{.Label "com.docker.compose.project.environment_file"}}'
```

From that output and the operator's deployment configuration, construct
`COMPOSE_ARGS` with every effective file in the same order and `PROFILE_ARGS`
with every active profile. Compare `docker compose "${COMPOSE_ARGS[@]}"
--project-name "$OLD_PROJECT" ps --services` with the `profiles:` declarations
in those files to confirm the active set. The `dev` profile is mandatory during
this transition because the post-rename database smoke uses
`127.0.0.1:15432`.

Carry the discovered files, overrides, environment, working directory, and
profiles into both sides of the operator-controlled restart; this example must
not be run until its placeholders match the discovery output:

```bash
COMPOSE_ARGS=(-f /effective/docker-compose.yml -f /effective/operator.override.yml)
PROFILE_ARGS=(--profile dev) # append every other active profile discovered above

cd /effective/working-directory
docker compose "${COMPOSE_ARGS[@]}" --project-name "$OLD_PROJECT" \
  "${PROFILE_ARGS[@]}" down --remove-orphans
docker compose "${COMPOSE_ARGS[@]}" --project-name mambo-control-plane \
  "${PROFILE_ARGS[@]}" up -d
```

After the restart, confirm all three pinned volumes are attached and run the
chain and request-level evidence smokes before resuming writes. Never add `-v`
to the transition commands.

## Tear down

Stop the stack while retaining its data:

```bash
docker compose --profile dev down --remove-orphans
```

## Reset

Do not use `docker compose down -v` for this renamed stack. The pinned
`fab-control-plane_*` volumes preserve the Phase 1 evidence chain and must not
be deleted or reinitialized.
