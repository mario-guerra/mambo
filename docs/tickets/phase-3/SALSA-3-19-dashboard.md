# SALSA-3-19 — Read-only operator dashboard

**Sprint:** 3 / W3 · **Priority:** P1 · **Effort:** M · **Status:**
PROPOSED

**Depends on:** SALSA-3-17 and SALSA-3-18 (runs read model, timeline,
spend roll-ups). Touches `crates/**` (a new dashboard server binary),
`infra/compose/` (new service), and `docs/reports/phase-3/`.

**Spec basis:** `SCOPE.md §W3` — "browsable runs index … each row a
drill-down into the full run detail", "queue views", "spend roll-ups",
"explicitly read-only in Phase 3"; ADR-0010 (local compose canonical,
operator-owned single-tenant instance).

## 1. Why

The CLI verbs from SALSA-3-17/3-18 answer point questions; a browsable
surface answers the standing one — "show me the factory" — and is what
`SCOPE.md §W3` means by dashboard. It is also the surface the Phase 3
exit criterion walks a non-operator user through. Everything it shows
already exists in the read model; this ticket is presentation plus
deployment, not new data.

## 2. Required change

1. A read-only HTTP server binary (new workspace crate) that renders
   server-side HTML from the SALSA-3-17/3-18 read-model library — no
   client-side framework, no JavaScript build toolchain, no external
   assets at runtime.
2. Pages: (a) **runs index** — the SALSA-3-17 listing, most recent
   first, filterable by the four queues, each row linking to (b)
   **run detail** — the SALSA-3-18 timeline (stages, verdicts,
   defects, artifact hashes, approvals, per-stage spend); and (c)
   **spend** — the roll-up by ticket with grand total. A small header
   on every page shows queue depths (in flight / awaiting ratification
   / escalated / terminal).
3. Strictly read-only: the server mounts no mutating routes, issues no
   write statements, and holds no credentials beyond a database URL.
   Ratification and escalation rulings stay in the CLI
   (`SCOPE.md §W3`).
4. Deployment: a compose service in `infra/compose/docker-compose.yml`
   following the existing service pattern (image built from a
   `Dockerfile.dashboard`, env-injected database URL, healthcheck),
   binding only to the loopback interface by default per ADR-0010's
   operator-owned local topology.
5. The binary MUST construct and enter its async runtime before any
   store construction (the SALSA-3-16 lesson,
   `docs/reports/phase-3/SALSA-3-16-exit-note.md`), and a boot
   regression test MUST spawn the real compiled binary offline and
   probe an HTTP endpoint, per the SALSA-3-16 pattern.

## 3. Acceptance criteria

1. [ ] With the stack up, the dashboard serves the runs index over
   loopback showing the same rows as `salsa runs`; each row links to a
   detail page showing the same content as `salsa runs show <id>`;
   the spend page matches `salsa runs spend` (exit note: screenshots
   or saved HTML for all three against live data).
2. [ ] Queue filters and header queue depths agree with
   `salsa runs --queue …` output for the same instant.
3. [ ] The server exposes no route that mutates any store (test
   enumerates the router; any non-GET method is rejected).
4. [ ] Offline boot regression test spawns the real binary with an
   unreachable database URL and gets an HTTP response (no live
   database, no residue, unconditionally run).
5. [ ] `docker compose build dashboard && docker compose up -d
   dashboard` yields a healthy service on the operator's machine
   (exit note records the ps output and the port).
6. [ ] DoD green from `crates/`: `cargo fmt --check`, `cargo clippy
   --workspace --all-targets -- -D warnings`, `cargo test --workspace`;
   ajv suite green from `contracts/tests`.
7. [ ] Exit note in `docs/reports/phase-3/`.

## 4. Out of scope

- Any write action, form, or authenticated mutation path (Phase 3
  non-goal: "Write actions in the dashboard").
- Authentication/authorization (single-operator loopback instance per
  ADR-0010; multi-user identity is W4).
- Alerting (SALSA-3-20).
- Exposing the dashboard beyond loopback, TLS, or reverse-proxy
  configuration.
- Live-updating/streaming UI; plain request/response rendering only.

## 5. Permitted new dependencies

Only if the plan requires them: `askama` (or `maud`) for compile-time
HTML templating. Everything else (axum, tokio, sqlx, serde) is already
in the workspace. No JavaScript or CSS framework dependencies of any
kind.
