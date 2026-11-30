# SALSA-3-16 discovery — intake-server startup ordering (E3-08)

Read-only verified-facts report for SALSA-3-16-01. All citations are
against `main` @ 580f8ad (the pre-fix tree).

## 1. Defect mechanism (current `main`)

- `crates/intake/src/bin/intake-server.rs:16` — `fn main() ->
  Result<(), Box<dyn std::error::Error>>` is synchronous.
- `crates/intake/src/bin/intake-server.rs:25` — `main` calls
  `intake::IntakeState::from_env(...)` **before** any Tokio runtime
  exists.
- `crates/intake/src/lib.rs:254-255` — `from_env` builds the store via
  `sqlx::postgres::PgPoolOptions::new().connect_lazy(&database_url)`.
  sqlx's pool constructor spawns a background maintenance task with
  `tokio::spawn`, which panics (`this functionality requires a Tokio
  context`, sqlx-core `pool/inner.rs:529`) when no reactor is entered.
- `crates/intake/src/bin/intake-server.rs:27-30` — the runtime is only
  built *after* `from_env`, then `block_on(intake::serve(...))`.
- Result: the rebuilt container binary panics before binding its
  socket (escalation E3-08).

## 2. Exact signatures

- `crates/intake/src/lib.rs:248` —
  `pub fn from_env(local_repositories: HashMap<String, PathBuf>) ->
  Result<Self, IntakeError>`. Synchronous; returns `IntakeError`
  (implements `std::error::Error`, so `?` in `main` works).
- `crates/intake/src/lib.rs:530` —
  `pub async fn serve(state: IntakeState, address: SocketAddr) ->
  io::Result<()>`; binds `tokio::net::TcpListener` (lib.rs:544-546)
  and runs `axum::serve` (lib.rs:532).

## 3. Store laziness / database-dial behavior

- `connect_lazy` (lib.rs:255) parses the URL and constructs the pool
  without dialing; connection errors surface only on first query. The
  only startup-time failure modes are an unparsable URL
  (`IntakeError::Environment`, lib.rs:256-258) and the missing-reactor
  panic above. Therefore a syntactically valid but unreachable URL
  lets the fixed binary boot fully offline. Precedent:
  `crates/gh/tests/publication.rs:1038` uses
  `PgPool::connect_lazy("postgres://nobody@127.0.0.1:1/void")` in an
  unconditional test.

## 4. Required environment (`from_env`, lib.rs:248-289, binary 17-24)

| Variable | Requirement |
|---|---|
| `SALSA_REPOSITORY_SLUG` | required by the binary (intake-server.rs:17) |
| `SALSA_REPOSITORY_PATH` | required by the binary (intake-server.rs:18); stored in the map, not validated at construction |
| `SALSA_INTAKE_PORT` | optional, default 3000 (intake-server.rs:19-21) |
| `SALSA_INTAKE_BIND_ADDR` | optional, default 127.0.0.1 (intake-server.rs:22-24) |
| `SALSA_OPERATOR_TOKEN` | required, non-empty (lib.rs:249-250, 216-217) |
| `FACTORY_WRITER_DATABASE_URL` | required, must parse (lib.rs:251-258) |
| `SALSA_RESTATE_INGRESS_URL` | required; stored as a string, never dialed at startup (lib.rs:260-262, 274-278) |
| `SALSA_CHECKOUT_REF`, `SALSA_CONTEXT_BUDGET_BYTES` | optional with defaults (lib.rs:263-273) |
| `SALSA_CONFIG_ROOT` | optional; when unset, `IntakeState::new` loads `.lockedfiles` from `CARGO_MANIFEST_DIR/../..` (lib.rs:195), which exists in any workspace checkout — so tests must leave it unset |

## 5. Health behavior — no `/health` route exists

- `crates/intake/src/lib.rs:520-526` — the router registers exactly
  two routes: `POST /requests` and `GET /requests/{id}`, behind the
  bearer-auth middleware (lib.rs:548-557 returns 401 without a token).
- Search for a `/health` route in `crates/intake/src`: **zero
  results**. The ticket's "/health" wording is aspirational; AC2
  explicitly permits "at minimum does not exit within a bounded
  window".
- The deployed health contract is the compose healthcheck
  (`infra/compose/docker-compose.yml:75`): `GET
  /requests/health-probe` without auth must return **401**. The boot
  regression uses this same probe — strictly stronger than
  "process alive" while changing no HTTP surface.

## 6. Test conventions and compiled-binary mechanism

- `CARGO_BIN_EXE_<name>` precedent:
  `crates/salsa-cli/tests/ticket_lint_cli.rs:55` uses
  `Command::new(env!("CARGO_BIN_EXE_salsa"))`. Cargo builds and
  exposes bin targets to integration tests of the same package, so
  `env!("CARGO_BIN_EXE_intake-server")` works under
  `cargo test --workspace` with no new crate.
- Existing intake integration tests (`crates/intake/tests/postgres.rs`)
  are `#[ignore]`d and env-gated; the new boot test is a separate,
  unconditional file (`crates/intake/tests/boot.rs`).
- No existing child-cleanup helper exists in the workspace (search for
  `ChildGuard`/kill-on-drop utilities: zero results); the test carries
  its own small kill-and-reap drop guard.
- Port collision: the test binds `127.0.0.1:0` via `std::net` to pick
  a free port, then passes it via `SALSA_INTAKE_PORT`.
- Offline guarantees: unreachable `FACTORY_WRITER_DATABASE_URL`
  (`postgres://factory_boot_probe@127.0.0.1:1/void`, no credentials)
  plus never-dialed `SALSA_RESTATE_INGRESS_URL`. No containers, no
  database, no residue; the child is killed and reaped on every path.
  Per E3-06, the live `factory` database is never touched.

## 7. Search record

| Term | Result |
|---|---|
| `IntakeState::from_env` | lib.rs:248 (def), intake-server.rs:25 (only call) |
| `pub async fn serve` | lib.rs:530, lib.rs:536 (`serve_loopback`) |
| `connect_lazy` | lib.rs:255; gh/tests/publication.rs:1038 |
| `FACTORY_WRITER_DATABASE_URL` | lib.rs:251-257 plus salsa-cli/orchestration/evidence consumers (unchanged) |
| `/health` in crates/intake | **zero results** |
| `CARGO_BIN_EXE_intake-server` | **zero results** (new in this ticket) |
| runtime construction | intake-server.rs:27-29 (only production-path construction) |

## 8. Path protections and scope

- Candidate paths `crates/intake/src/bin/intake-server.rs`,
  `crates/intake/tests/boot.rs`,
  `docs/reports/phase-3/SALSA-3-16-discovery.md`,
  `docs/reports/phase-3/SALSA-3-16-exit-note.md`: none match any
  `.lockedfiles` glob (locked globs cover contracts, policies, ADRs,
  phase-1 tickets, workflows, infra/plane-b, dotfiles).
- "Touches `crates/intake` only" vs. the mandated exit note: resolved
  — `docs/reports/phase-3/**` is an explicitly builder-writable
  deliverable path (SALSA-3-08 precedent); the statement scopes the
  *code* diff.
- No dependency, manifest, contract, schema, migration, store,
  admission, idempotency, or HTTP-surface change is needed.

## 9. End-to-end trace (post-fix target)

binary startup → parse env (slug/path/port/bind) → **build Tokio
runtime (enter)** → `IntakeState::from_env` (connect_lazy inside the
runtime context) → `block_on(intake::serve(state, addr))` → listener
bind → serves `/requests*` (401 unauthenticated = boot probe).

No escalation required.
