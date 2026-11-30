# SALSA-3-19 discovery — verified facts for the read-only operator dashboard

Member SALSA-3-19-01 of the converged plan (`plan-salsa-3-19.md`), executed
read-only against `build/salsa-3-19` at ref `e4d9493` ("phase-3: record
SALSA-3-18 live AC1-AC3 evidence from genesis run"). Every `file:line`
citation below is at that exact ref; no repository source, manifest,
lockfile, compose, or test file was modified. The only file this member
adds is this report.

**Verdict: GO** (§14). No frozen-contract, protected-path, credential,
topology, router, or encoding conflict was found.

---

## 1. The frozen `runs` library surface the dashboard consumes

Authoritative handoff: `docs/reports/phase-3/SALSA-3-18-dashboard-handoff.md`
(locked). Re-verified at source — all items exported from the crate root of
workspace member `runs` (`crates/Cargo.toml:17` lists `"runs"`), all `pub`,
no feature flags, no `#[non_exhaustive]`:

| Symbol | Citation (crates/runs/src/lib.rs) | Verified shape |
|---|---|---|
| `UNKNOWN` | :40 | `pub const UNKNOWN: &str = "unknown"` |
| `Queue` | :45–:55 | 4 variants: `InFlight`, `AwaitingRatification`, `Escalated`, `Terminal` (`Copy`, `Eq`) |
| `Queue::as_str` | :60–:68 | frozen kebab-case wire spellings `in-flight` / `awaiting-ratification` / `escalated` / `terminal` |
| `Queue: Deserialize` | :82–:104 | inverse of the frozen spellings (SALSA-3-18) |
| `SubStatus` | :108–:136 | 11 variants incl. `EscalationGate(String)`; `label()` at :139–:155 |
| `RunSummary` | :197–:209 | `request_id: String`, `workflow_type`, `ticket_path`, `risk_tier`, `queue: Queue`, `sub_status: SubStatus`, `first_activity_at`/`last_activity_at: DateTime<Utc>`, `evidence_record_count: i64`; serde field order frozen (:193–:195) |
| `RunsFilter` | :211–:214 | `{ queue: Option<Queue> }`, `Copy + Default`; `None` lists every run |
| `RunsError` | :217–:222 | `Database(sqlx::Error)` \| `Corrupt(String)`; malformed envelopes are never errors (classify `escalated/unreadable`) |
| `RunsStore` | :725–:727 | `{ pool: PgPool }` |
| `RunsStore::new` | :731–:733 | `pub fn new(pool: PgPool) -> Self` |
| `RunsStore::list` | :744 | `pub async fn list(&self, filter: &RunsFilter) -> Result<Vec<RunSummary>, RunsError>`; doc :735–:737: deterministic order, most recent activity first, request-id ascending tie-break |
| `RunsStore::show` | :826 | `pub async fn show(&self, request_id: &str) -> Result<Option<RunDetail>, RunsError>`; `Ok(None)` = not in the run universe (:842) |
| `RunsStore::spend` | :915 | `pub async fn spend(&self) -> Result<SpendReport, RunsError>` |
| `RunSpend` | :957–:966, `zero()` :969 | `cost_usd: f64`, `input_tokens`/`cached_input_tokens`/`output_tokens`/`invocations: i64` — SQL-produced aggregates, "never summed in Rust" (:955) |
| `RunDetail` | :993–:998 | `{ summary: RunSummary, events: Vec<TimelineEvent>, spend: RunSpend }` |
| `SpendReport` | :1002–:1006 | `{ groups: Vec<SpendGroup>, total: RunSpend }`; groups frozen-ordered, `unknown` last (:999–:1000) |
| `SpendGroup` | :1010–:1015 | `{ ticket_path: String, totals: RunSpend, requests: Vec<RequestSpend> }` |
| `RequestSpend` | :1019–:1022 | `{ request_id: String, totals: RunSpend }` — "attribution TEXT value, verbatim" (:1016–:1017) |
| `EscalationDisposition` | :1027–:1033 | `{ text, author, ruling, defect_digests }` |
| `TimelineEvent` | :1040– | internally tagged `#[serde(tag = "kind", rename_all = "kebab-case")]` (:1039); 7 variants: `Stage` (:1042, with `spend: Option<RunSpend>`, `artifacts: Vec<String>`, `schema_version`), `Approval` (:1061), `Consumption` (:1074), `Escalation` (:1083), `Disposition` (:1091), `UnreadableRecord` (:1099), `UnattributedStageSpend` (:1106) |

Every DTO derives `Debug, Clone, PartialEq, Serialize, Deserialize`
(e.g. `RunSummary` :196, `RunDetail` :992). `RunDetail.summary` is produced
by the same `summarize_run` pipeline as `list` entries
(lib.rs:893 vs :770), confirming handoff §5 (header reuse, no
reconciliation needed). Importability evidence: `crates/alerter` already
imports `runs::{RunsFilter, RunsStore}` as a sibling workspace dependency
(`crates/alerter/Cargo.toml:16` `runs = { path = "../runs" }`;
`crates/alerter/src/checks` uses `RunsStore::list`), and
`crates/salsa-cli/src/runs.rs:22–:24` imports `Queue, RunDetail, RunSpend,
RunSummary, RunsFilter, RunsStore, SpendReport, TimelineEvent` from the
same crate root (`crates/salsa-cli/Cargo.toml:27`). The dashboard
crate declares `runs = { path = "../runs" }` identically. **The handoff's
binding rule stands: the dashboard links the `runs` crate and never parses
`salsa runs` CLI text** (handoff §1).

Ordering guarantees the dashboard must preserve verbatim:
`list` order (lib.rs:735–:737), `RunDetail.events` total order
(handoff §3; assembled in lib.rs, never re-sorted by consumers),
`SpendReport.groups` ticket-path-ascending with `unknown` last and
requests request-id-ascending (lib.rs:1000–:1001, :1008–:1009).

## 2. Snapshot-consistency contract (same-instant queue counts)

`RunsStore::list` fetches the **entire run universe in one query** and
applies the queue filter **in Rust, after classification**:
`crates/runs/src/lib.rs:745–:752` (capability probe + one
`runs_query(projection)` fetch), :766–:775 — specifically :771:

```rust
if filter.queue.is_none_or(|queue| queue == summary.queue) {
```

Therefore one **unfiltered** `list(&RunsFilter::default())` call returns a
vector from which (a) all four queue-depth header counts and (b) any
queue-filtered row view can be derived by exact typed `Queue` equality,
with results *identical by construction* to what a filtered `list` call
would have returned over the same snapshot — satisfying ticket AC2
("queue filters and header queue depths agree with `salsa runs --queue …`
for the same instant") without a second read. The SALSA-3-20 alerter is the
approved precedent: exactly one `RunsStore::list(&RunsFilter::default())`
per cycle with all four queue conditions derived from that single result
(`docs/reports/phase-3/SALSA-3-20-exit-note.md` §2 "Checks";
`crates/alerter/src/checks/queue.rs`).

Approved per-request read contract:

- **Index** (`GET /` or `GET /?queue=<kebab-case>`): exactly one unfiltered
  `list`; counts = `summaries.iter().filter(|s| s.queue == q).count()` for
  each of the four `Queue` variants; displayed rows = same-vector typed
  filter, library order preserved; invalid `queue` value → 400 (parse
  against the four frozen `Queue::as_str` spellings only, lib.rs:60–:68).
- **Detail** (`GET /runs/{request_id}`): `show(request_id)` **plus** exactly
  one unfiltered `list`. Ordering: **sequential, `list` first, then `show`**
  (both on the same pool; concurrency buys nothing on a 2-read page and
  sequential keeps error handling deterministic). If *either* read fails →
  one 500 error page; a successful page without all four header counts is
  forbidden. `show` → `Ok(None)` → 404.
- **Spend** (`GET /spend`): `spend()` plus exactly one unfiltered `list`,
  same sequential pairing and all-or-nothing failure rule. Totals rendered
  verbatim (never re-summed — lib.rs:956, handoff §4).

## 3. HTTP server precedents (intake)

- Binary: `crates/intake/src/bin/intake-server.rs:17–:37` — env parse →
  **build Tokio runtime (:28–:30) → `runtime.enter()` guard (:31–:33) →
  state construction with `connect_lazy` inside the reactor → 
  `runtime.block_on(intake::serve(…))` (:35)**. The comment at :24–:26
  cites E3-08: `connect_lazy` spawns a pool maintenance task and panics
  without a Tokio reactor.
- Lazy pool: `crates/intake/src/lib.rs:286` (`.connect_lazy(&database_url)`)
  — never dials at construction, so boot requires no database.
- Router: `crates/intake/src/lib.rs:567–:573` — axum `Router::new()`
  `.route("/requests", post(…))`, `.route("/requests/{id}", get(…))`
  (axum 0.8 `{param}` path syntax), `.with_state(state)`.
- Serve/bind: lib.rs:577–:580 (`axum::serve(listener, router(state))`),
  loopback default documented at bin:…/intake-server.rs:5–:6
  (`SALSA_INTAKE_BIND_ADDR` default `127.0.0.1`); `serve_loopback`
  lib.rs:583–:589 binds `Ipv4Addr::LOCALHOST` only.
- Actual-router tests: `crates/intake/src/lib.rs:1247–:1265` — the
  `request(app, method, uri, body)` helper drives `app.oneshot(request)`
  via `tower::ServiceExt` (lib.rs:1065; dev-dependency
  `tower = { version = "0.5.2", features = ["util"] }`,
  `crates/intake/Cargo.toml` dev-dependencies). This is the technique the
  dashboard's router tests reuse (every registered path × POST/PUT/PATCH/
  DELETE/HEAD).
- Graceful shutdown: intake has none beyond process termination; the
  alerter adds SIGTERM/SIGINT handling (`crates/alerter/src/main.rs:1–:5`,
  tokio `signal` feature in `crates/alerter/Cargo.toml` dependencies). For
  the
  dashboard, plain `axum::serve(...).await` per intake is the precedent;
  signal-handling is optional and not required by the ticket.

Axum facts verified in the locked dependency source
(`axum 0.8.9`, `crates/Cargo.lock:168–:170`; registry source
`axum-0.8.9/src/routing/method_routing.rs`):

- **Unregistered methods → 405.** `MethodRouter::new()`'s default fallback
  responds `StatusCode::METHOD_NOT_ALLOWED` (method_routing.rs:749–:754).
  A GET-only route therefore rejects POST/PUT/PATCH/DELETE with 405 with
  no code written — the router test asserts it (ticket AC3).
- **GET implicitly serves HEAD.** "`get` routes will also be called for
  `HEAD` requests but will have the response body removed"
  (method_routing.rs:55–:56; dispatch order HEAD→head-handler→get-handler
  at :1157–:1158). **Approved HEAD ruling:** HEAD is a safe, read-only
  method with zero mutation surface; AC3's "any non-GET method is
  rejected" is interpreted as *any mutation method* (POST/PUT/PATCH/
  DELETE → 405, asserted per route). HEAD is explicitly tested as
  200-with-empty-body on every route, documenting the axum behavior rather
  than fighting it. Rejecting HEAD would require registering explicit
  `head()` handlers returning 405 — nonstandard HTTP, breaks `curl -I`
  probes, and adds a handler for no governance gain. The router test
  enumerates HEAD coverage explicitly, so the ruling is visible and
  testable.
- **`Path` extractor percent-decodes.** "Any percent encoded parameters
  will be automatically decoded" (axum-0.8.9/src/extract/path/mod.rs:23;
  decode test at :639).

## 4. Route table and drill-down link generation (encoding proof)

Approved routes (and nothing else — no POST/PUT/PATCH/DELETE registered
anywhere):

| Route | Method | Handler reads | Failure semantics |
|---|---|---|---|
| `/health` | GET | none (static 200, no state touch) | — |
| `/` | GET (`?queue=` optional) | 1× unfiltered `list` | invalid queue → 400; `RunsError` → 500 |
| `/runs/{request_id}` | GET | 1× unfiltered `list` + `show` | `Ok(None)` → 404; either read errors → 500 |
| `/spend` | GET | 1× unfiltered `list` + `spend` | either read errors → 500 |

**Encoding mechanism.** `RunSummary.request_id` is `String`
(crates/runs/src/lib.rs:198). Its proven producer format is lowercase
hyphenated UUID text (`crates/intake/src/store.rs:22–:23` — "Lowercase
hyphenated UUID text (the envelope id's `Display` form)"; the CLI parses
it as `Uuid`, `crates/salsa-cli/src/main.rs:219–:220` and
`crates/salsa-cli/src/runs.rs:384`). UUID text (`[0-9a-f-]`) consists
solely of RFC 3986 unreserved characters, so a UUID request id round-trips
a path segment byte-identically with **no** encoding required. However,
`RequestSpend.request_id` is documented as "the attribution TEXT value,
verbatim" (lib.rs:1017–:1018) and `show` accepts `&str` — the type system
does not forbid non-UUID text. The dashboard therefore uses a
framework-supported encoder rather than assuming the UUID invariant:

- **Selected mechanism: askama's built-in `|urlencode_strict` filter**
  (percent-encodes every reserved character *including* `/`, backed by the
  `percent-encoding` crate already in the lockfile,
  `crates/Cargo.lock:2208–:2210`). Each index-row anchor is rendered in the
  template as `href="/runs/{{ row.request_id|urlencode_strict }}"` — no
  manual path concatenation in Rust, no hand-rolled percent-encoding.
- **Round-trip agreement:** axum matches `{request_id}` against the raw
  (still-encoded) path — an encoded `%2F` cannot split the segment — and
  `Path<String>` then percent-decodes (axum path/mod.rs:23), yielding the
  exact original `request_id` string passed to `show`. Encoder (askama
  urlencode_strict) and decoder (axum Path) are inverse by construction.
- **Test case:** the link-correctness suite includes a fixture run whose
  request id contains a reserved character (e.g. `weird/id?x=1 y`),
  asserts the rendered anchor is correctly encoded, follows it through the
  actual router (`tower::ServiceExt::oneshot`), and asserts the resolved
  page corresponds to that row's `RunDetail` — plus the normal UUID case.

## 5. Templating decision: **askama** (sole new dependency)

Neither `askama` nor `maud` is anywhere in the dependency graph
(`grep -c "askama\|maud" crates/Cargo.lock` = 0). The ticket (§5
"Permitted new dependencies") allows exactly one of them. **askama is
selected** because:

1. **Automatic HTML escaping** for `.html` templates by default
   (compile-time, per-expression) — covers the handoff's untrusted content
   (evidence text, escalation gates, request ids, timeline details).
   maud also escapes, but:
2. **askama ships the `urlencode`/`urlencode_strict` filters in its
   default feature set** (crates.io metadata for askama 0.16.1:
   `default = ["config", "derive", "std", "urlencode"]`;
   `urlencode = ["dep:percent-encoding"]`). This supplies the §4 link
   mechanism as a framework feature; maud has no URL-encoding filter, which
   would force a manual `percent_encoding` call — exactly what the plan
   forbids.
3. Templates are plain HTML files under `templates/` — compile-time
   checked, no runtime template loading, no JavaScript, no external asset.

**Cargo.lock impact (mechanical, additive only):** askama 0.16.1 pulls
`askama` + `askama_macros` + `askama_derive` + `askama_parser` +
`basic-toml` (config feature). All other transitives are already locked:
`percent-encoding` 2.3.2 (:2208), `itoa` (:1617), `memchr` (:1849),
`proc-macro2` (:2372), `quote` (:2486), `rustc-hash` (:2894),
`serde` (:3077), and crucially `syn 3.0.10` (:3518–:3520, required by
askama_derive `syn ^3`) — already present. Expected lock delta: ~4–5 new
`[[package]]` entries plus the dashboard crate itself. No version bump of
any existing package is required.

Everything else is workspace-existing: `axum 0.8.9` (:168), `tokio`,
`sqlx 0.8.6` (postgres + runtime-tokio, as in `crates/runs/Cargo.toml:16`),
`serde`, `chrono`; dev-only `tower 0.5.x` (:3796, util feature per intake
dev-deps) and `uuid 1.29.3` (:4100, per runs dev-deps). `tower-http`
(:3812) and `http-body-util` (:1317) are also already locked if response
body collection is needed in tests (intake uses `axum::body::to_bytes`
instead — the dashboard follows intake).

## 6. Read-only enforcement (credential reality + approved mechanism)

**No dedicated reader role exists.** `infra/compose/postgres-init/01-roles.sh`
creates exactly two login roles: `factory_migrate` and `factory_writer`
(:9–:10). Every compose service receives
`FACTORY_WRITER_DATABASE_URL: postgresql://factory_writer:…@postgres:5432/factory`
(docker-compose.yml:66, :97, :148, :177). So the plan's question "is a
reader-role database URL available?" is answered: **no distinct reader
credential exists, and the ratified precedent for read-only consumers is
the SALSA-3-20 alerter**, which takes the writer URL and forces session
read-onlyness at the connection level:

- `crates/alerter/src/lib.rs:33–:41` — `read_only_pool`:
  `PgConnectOptions::from_str(url)?.options([("default_transaction_read_only", "on")])`
  + `PgPoolOptions::new().acquire_timeout(10s).connect_lazy_with(options)`.
  PostgreSQL itself rejects writes on every transaction the pool opens
  (lib.rs:24–:27).
- Approved and exit-noted: `docs/reports/phase-3/SALSA-3-20-exit-note.md`
  §2 "Read-only enforcement" — including the gated test proving an
  `INSERT` through this pool fails with `read-only transaction` while the
  same statement succeeds through an ordinary writer pool.

The dashboard adopts this mechanism verbatim (its own `read_only_pool`
building a lazily-connecting, session-read-only `PgPool` handed to
`RunsStore::new`), plus the same gated INSERT-rejection test, plus a
source-scan regression guard asserting no mutation SQL keyword appears in
dashboard production code (documented as a guard, not sole proof — the
runtime proof is the Postgres-enforced read-only session and the gated
test). **No mutation surface exists:** only the four GET routes of §4 are
registered; axum rejects everything else with 405 (§3); the only store
the state holds is `RunsStore`, whose three methods issue only SELECTs
(`runs` lib.rs:744–:954; handoff §6 "show/spend issue only SELECTs
(unit-test-enforced)"). Ticket requirement "holds no credentials beyond a
database URL" (§2.3) is met: the env matrix is
`SALSA_DASHBOARD_DATABASE_URL` (value: the factory-writer URL, read-only
forced) or reuse of `FACTORY_WRITER_DATABASE_URL` per alerter precedent,
plus bind/port vars. Logs and error pages never echo the URL (alerter
redaction precedent, exit-note §2).

## 7. Boot order, offline health boot, and the SALSA-3-16 pattern

- **Lesson (E3-08):** `docs/reports/phase-3/SALSA-3-16-exit-note.md`:1–:26
  — runtime must exist before `connect_lazy`; post-fix flow "parse env →
  build runtime → enter runtime → from_env (connect_lazy inside the
  reactor) → serve".
- **Binary precedents:** intake-server.rs:24–:35 (runtime → `enter()` →
  lazy store → `block_on(serve)`); alerter main.rs:32–:41 (runtime before
  any SQLx resource), :61–:90 (pool built inside `runtime.enter()`).
- **Dashboard boot sequence (approved):** parse env → build multi-thread
  runtime → `runtime.enter()` → `read_only_pool` (connect_lazy, no dial)
  → `RunsStore::new(pool)` → `runtime.block_on(axum::serve(listener,
  router(state)))`.
- **Database-independent health: feasible and proven by construction.**
  `connect_lazy`/`connect_lazy_with` never dials at construction
  (intake/tests/boot.rs:7–:9; alerter/tests/boot.rs:9–:10), and the
  `/health` handler touches no state, so the server binds and answers
  `/health` 200 with an unreachable database URL. Unlike intake (whose
  healthcheck repurposes an authenticated route's 401,
  docker-compose.yml:72–:75, intake/tests/boot.rs:57–:60), the dashboard
  registers a real unauthenticated `/health` route — it has no auth layer
  at all (single-operator loopback per ADR-0010; ticket §4 excludes
  auth).
- **Offline boot regression test (3-16 pattern, reused verbatim):**
  `crates/intake/tests/boot.rs:76–:119`
  (`compiled_binary_boots_with_lazy_unreachable_store`, :77) — spawn the
  real compiled binary via `env!("CARGO_BIN_EXE_…")` with
  `UNREACHABLE_DATABASE_URL = "postgres://factory_boot_probe@127.0.0.1:1/void"`
  (:21), ephemeral loopback port via bind-port-0 (:39–:46), bounded
  30 s/50 ms poll, raw-TCP HTTP probe (:61–:75), `ChildGuard` drop
  kill+reap on every exit path (:28–:34), stderr sanitized so the URL
  never appears (:49–:56), unconditional (not `#[ignore]`d), zero residue. Alerter
  repeats the pattern (alerter/tests/boot.rs). The dashboard copies this
  shape, asserting `/health` → `HTTP/1.1 200`.

## 8. Compose service and Dockerfile design

Conventions verified in `infra/compose/docker-compose.yml` and
`infra/compose/Dockerfile.{intake,alerter}`:

- Build: `context: ../..`, `dockerfile: infra/compose/Dockerfile.<name>`
  (compose :55–:56, :174–:175). Dockerfile grammar (Dockerfile.alerter,
  the newest SALSA-3-20 precedent): `rust:1.85-alpine` builder +
  `apk add build-base`, `COPY crates`, `COPY contracts/schemas`,
  `COPY contracts/stages` (required because salsa-cli/intake build scripts
  consume them — per commit 56a9579), `cargo build --release --package
  <crate> --bin <bin>`, runtime `alpine:3.20`, `COPY --from=builder`,
  `ENTRYPOINT`. The dashboard image needs `curl` in the runtime stage
  (like Dockerfile.intake, unlike Dockerfile.alerter) because its
  healthcheck is an HTTP probe.
- **Loopback-only ingress:** every host-exposed service publishes as
  `"127.0.0.1:<host>:<container>"` (compose :28, :41–:42, :70, :127,
  :139). Dashboard: `ports: ["127.0.0.1:8088:8088"]` (8088 is free in
  `infra/compose/README.md`'s port table :38–:43), container bind
  `0.0.0.0` inside the network namespace with the compose port mapping
  pinned to loopback — identical to intake (:62 `SALSA_INTAKE_BIND_ADDR:
  0.0.0.0` + :70 `127.0.0.1:3000:3000`). ADR-0010 compliance:
  operator-owned, single-tenant, local-first
  (`docs/architecture/adr/ADR-0010-deployment-topology.md:44–:48, :73–:79`).
- Healthcheck grammar: `test: ["CMD", "curl", "-sf",
  "http://127.0.0.1:8088/health"]`, `interval: 2s`, `timeout: 3s`,
  `retries: 30` (restate precedent :43–:48; intake timing :71–:79).
- `depends_on: postgres: condition: service_healthy` (:163–:165 alerter
  precedent — restate is *not* a dashboard dependency), `networks:
  [control-plane]` (:202), env-injected database URL exactly as :177.
  No volumes needed (the dashboard reads nothing from the repo mount and
  persists nothing).
- `infra/compose/README.md` gains an operator section + port-table row
  (additive, per the SALSA-3-20 exit-note precedent §2 "Compose").

## 9. Database-backed test harness

Disposable-PostgreSQL convention (E3-06): every DB test provisions a
scratch database from `SALSA_TEST_ADMIN_DATABASE_URL`, migrates via
`SALSA_TEST_MIGRATE_DATABASE_URL`, exercises via
`SALSA_TEST_WRITER_DATABASE_URL`, drops it, asserts zero residue, and
refuses any database named `factory` —
`crates/runs/tests/runs_postgres.rs:1–:44` (harness :27–:115;
`#[ignore = "requires a disposable PostgreSQL (SALSA_TEST_*_DATABASE_URL)"]`
:358). The dashboard's integration/parity tests reuse this harness shape
to prove index/detail/spend output corresponds to
`list`/`show`/`spend` over the same fixtures, all four queue counts
(including zeros), 400/404/500 statuses, and the paired-read
all-or-nothing rule.

## 10. UI/UX conventions

No existing template/view pattern exists in the workspace (askama/maud
absent; intake renders JSON only) — the dashboard establishes the first
one, hence the ticket's explicit templating-dependency allowance. Display
decisions grounded in frozen presentation facts:

- Queue labels: the four frozen kebab-case spellings (lib.rs:60–:68);
  header counts labeled with them on every page.
- Timestamps: RFC 3339 / `DateTime<Utc>` `Display` (the CLI prints these
  verbatim, salsa-cli/src/runs.rs:57–:66); render as-is.
- Spend: `cost_usd` with `{:.2}` (CLI precedent, handoff §1); token
  counts/invocations as plain integers; totals verbatim, never re-summed
  (lib.rs:956).
- Empty states: index "no runs"; spend zero-group report still renders the
  SQL-produced zero grand total (`spend`'s Q6 yields "one row even over
  zero input rows", lib.rs:943; `show`'s empty-attribution grouping set
  likewise yields one all-zero total row, lib.rs:866–:868); detail unknown
  id → 404 page.
- Errors: one generic 500 page, no database URL or sqlx detail in the body
  (redaction discipline per alerter exit-note §2).
- Accessibility: each index row's drill-down is a real `<a href>` anchor
  (§4); navigation links between `/`, `/spend` on every page.
- Styling: one local inline/static CSS block in the base template; **no
  JavaScript, no CDN, no remote stylesheet, no runtime external asset**
  (ticket §2.1, §5).
- Unreadable records and `unknown` buckets render as data, never crash
  (handoff §3).

## 11. Prospective changed/new paths — `.lockedfiles` audit

`.lockedfiles` at e4d9493 contains the 13 original globs plus per-file
report locks (SALSA-3-01…3-18, 3-20, 3-21 reports; `escalations.md`;
`injection-defense-model.md`). Audit of every path SALSA-3-19-02 would
touch:

| Path | Matching glob? | Result |
|---|---|---|
| `crates/dashboard/**` (new: Cargo.toml, src/main.rs, src/lib.rs, src/routes…, templates/**, tests/**) | none | **WRITABLE** |
| `crates/Cargo.toml` (add workspace member) | none | **WRITABLE** (3-20 precedent) |
| `crates/Cargo.lock` (mechanical) | none | **WRITABLE** (3-20 precedent) |
| `infra/compose/docker-compose.yml` | none (`infra/plane-b/*` only) | **WRITABLE** (3-20 precedent) |
| `infra/compose/Dockerfile.dashboard` (new) | none | **WRITABLE** |
| `infra/compose/README.md` | none | **WRITABLE** (3-20 precedent) |
| `docs/reports/phase-3/SALSA-3-19-discovery.md` (this file) | not listed | **WRITABLE** |
| `docs/reports/phase-3/SALSA-3-19-exit-note.md` (future) | not listed | **WRITABLE** |

No locked path is touched. `contracts/schemas/*`, `contracts/tests/*`,
ADRs, policies, and all frozen reports remain untouched. No frozen `runs`
DTO/API/semantic change is needed anywhere (§1–§2 consume the surface
as-is).

## 12. Data-flow trace

```
PostgreSQL (factory DB, session forced read-only via
default_transaction_read_only=on)
  → sqlx::PgPool (connect_lazy_with, built inside runtime.enter())
  → runs::RunsStore::{list, show, spend}   [crates/runs/src/lib.rs:744/:826/:915]
  → axum GET handler (one unfiltered list per request + page-specific read)
  → typed view model (four Queue counts + page rows, same vector)
  → askama template (auto-escaped HTML, urlencode_strict link filter)
  → axum Response (text/html; 200/400/404/500 per §4)
```

## 13. Exact-ref revalidation

This report was prepared in a single pass at the builder's exact
implementation ref `e4d9493` on `build/salsa-3-19` (worktree
`fab-wt/salsa-3-19`; `git status` clean apart from this report). No
prepared-at/implemented-at diff exists to reconcile. If SALSA-3-19-02
begins at any later ref, the delta gate of the SALSA-3-20 exit-note §1
pattern applies: diff `e4d9493..<impl-ref>` over every cited file and
re-cite anything changed before implementation.

## 14. Verdict

**GO.**

- Frozen contracts: the dashboard consumes `runs` exactly as exported — no
  DTO, API, ordering, or query-semantic change needed (§1–§2).
- Credential: no reader role exists, but the ratified SALSA-3-20 mechanism
  (writer URL + `default_transaction_read_only=on`) covers the requirement
  with an existing, exit-noted precedent (§6) — not an escalation.
- Topology: loopback-only compose publication matches ADR-0010 and every
  existing service (§8).
- Router: axum 0.8.9 provides 405-by-default for mutation methods and
  documented HEAD-on-GET behavior; HEAD ruling recorded (§3).
- Encoding: askama `urlencode_strict` → axum `Path` percent-decode is a
  framework-supported inverse pair; UUID ids need no encoding, arbitrary
  text ids survive the round-trip; test case defined (§4).
- Dependencies: exactly one new dependency (askama, ticket-permitted),
  additive-only lockfile delta (§5).
- Protected paths: zero locked-glob hits across the full prospective file
  list (§11).
- Health/boot: database-independent `/health` is feasible with
  `connect_lazy` and the 3-16 runtime-first order; offline boot test
  pattern exists and is reusable verbatim (§7).

No blocking contract or repository fact was found. SALSA-3-19-02 may
proceed at this ref subject to architect review of this report.
