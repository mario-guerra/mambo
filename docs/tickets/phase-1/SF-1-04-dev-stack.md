# SF-1-04: Control-plane dev stack (docker compose)

**Sprint:** 1 · **Priority:** P0 · **Effort:** S · **Status:** DEFERRED UNTIL SF-1-01

## 1. Overview

One `docker compose up` brings up the Phase 1 control plane dependencies:
Postgres, Restate server, and an OTLP collector with a trace UI. Everything
compose-internal by default — the evidence store is never exposed to the
host network beyond what development requires.

## 2. Technical

Spec: ADR-0007 (store compose-internal; OTel; Grafana/dashboards later),
ADR-0005 (port discipline: factory service ports assigned outside the
fixture range 30000–31999).

- `infra/compose/docker-compose.yml` (new path — `infra/plane-b/*` is
  locked, do not touch it): services `postgres` (pinned major version),
  `restate` (pinned image), `otel-collector` + `jaeger` (or Grafana Tempo —
  pick the lighter one, state choice in a comment).
- Host port bindings: loopback only (`127.0.0.1:…`), all outside
  30000–31999. Postgres exposed to host only under a `dev` profile;
  default profile keeps it compose-internal.
- Two Postgres roles created by init script: `factory_migrate` (DDL) and
  `factory_writer` (runtime; grants arrive precisely in SF-1-05 — here it
  exists with LOGIN and nothing else). Passwords from `.env` file;
  `.env.example` committed, `.env` gitignored (verify `.gitignore` covers
  it — if not, STOP: `.gitignore` is locked).
- `infra/compose/README.md`: bring-up, teardown, reset instructions.

## 3. Validation

- `docker compose up -d` then a scripted smoke check (`infra/compose/
  smoke.sh`): Postgres accepts connections as both roles, Restate admin
  API answers, collector accepts an OTLP ping. `docker compose down -v`
  leaves nothing running.

## 4. Acceptance criteria

- [ ] Single-command bring-up/teardown; smoke script green.
- [ ] All host ports loopback-only and outside the fixture range.
- [ ] Evidence-store service compose-internal in the default profile.
- [ ] Images and Postgres major version pinned (no `latest`).
- [ ] `.env` not committed; `.env.example` is.

## 5. Dependencies

- Blocked by: SF-1-01. Blocks: SF-1-02 (server to spike against),
  SF-1-05, SF-1-08, SF-1-10.

## 6. Cross-boundary impact

Port and role names consumed by SF-1-05/06/07/08/10/12. Changing them later
means touching every consumer — get them right here, document them in the
compose README.

## 7. Permitted new dependencies

None (infrastructure only; no Rust changes).

## 8. Out of scope

Grafana dashboards (Phase 3); plane-B anything; TLS between compose
services (loopback/compose-internal in v1 per ADR-0005/0007); production
deployment.
