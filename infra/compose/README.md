# Control-plane development stack

This Compose project starts the Phase 1 dependencies: PostgreSQL 16, Restate,
an OpenTelemetry collector, and a Jaeger trace UI. Jaeger is used instead of
Tempo plus Grafana because it provides the required local trace UI with one
lighter-weight container.

## Configure

Create the local password file and replace every placeholder. The file is
ignored by Git and should remain local.

```bash
cp .env.example .env
chmod 600 .env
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
| OTLP/HTTP | `127.0.0.1:4318` | Loopback |
| Jaeger UI | `http://127.0.0.1:16686` | Loopback |
| Restate ingress/admin | `127.0.0.1:8080` / `127.0.0.1:9070` | Loopback |
| Intake (`POST /requests`) | `127.0.0.1:3000` | Loopback |

The database is `factory`. `factory_migrate` is the future DDL role and
`factory_writer` is the runtime role. This ticket creates both as login roles
only; their precise object grants are applied with the evidence-store schema.

## Planning dispatch services

`intake` and `planning-endpoint` (SALSA-2-12) make operator dispatch
persistent. Intake admits request envelopes on `127.0.0.1:3000` (bearer
`SALSA_OPERATOR_TOKEN` from `.env`) and initiates the plan workflow on
Restate in the same atomic step; the planning-endpoint serves the workflow
and registers its deployment with the Restate admin API automatically and
idempotently on every start. Both mount the repository read-only at
`/srv/repo`. The planning-endpoint pins its working checkout (in the
`planning-checkouts` volume) to the repository `HEAD` at container start;
restart the service (`docker compose restart planning-endpoint`) to plan
commits made after it came up. Dispatch runs with
`salsa plan <ticket-file>`.

## Evidence-chain verification

The `verify-chain` service runs `salsa verify-chain --json` when the stack starts
and every 24 hours thereafter. Each result is retained in the
`verification-logs` volume and emitted to the service log. The stable JSON
fields are `status`, `records_checked`, `last_seq`, and `chain_head` for a
clean chain; a broken chain instead reports `first_broken_seq` and `reason`.
A nonzero service exit is the P1 fail-closed signal: freeze the ratchet
manually (P1 has no automated ratchet control) and stop all evidence export
until the break is investigated. Inspect it with `docker compose logs
verify-chain`; do not attempt a repair with verification tooling.

## Preserved pre-rename volumes

The Compose project is now `salsa-control-plane`, but its three top-level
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
docker compose "${COMPOSE_ARGS[@]}" --project-name salsa-control-plane \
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
