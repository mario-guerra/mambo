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
| Restate ingress/admin | `restate:8080` / `restate:9070` | Compose network only |

The database is `factory`. `factory_migrate` is the future DDL role and
`factory_writer` is the runtime role. This ticket creates both as login roles
only; their precise object grants are applied with the evidence-store schema.

## Tear down

Stop the stack while retaining its data:

```bash
docker compose --profile dev down --remove-orphans
```

## Reset

Stop the stack and delete the PostgreSQL and Restate volumes:

```bash
docker compose --profile dev down -v --remove-orphans
```

The next `docker compose up -d` initializes a fresh database and recreates the
two application roles from `.env`.
