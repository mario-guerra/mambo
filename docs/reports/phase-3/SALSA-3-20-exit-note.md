# SALSA-3-20 exit note — minimal alerting

Builder exit evidence for SALSA-3-20 (`docs/tickets/phase-3/
SALSA-3-20-minimal-alerting.md`), implemented against the approved
specification in `docs/reports/phase-3/SALSA-3-20-discovery.md` §12
(binding per the ticket §6 Amendment). One builder commit on
`build/salsa-3-20`.

## 1. Target-ref delta gate (SALSA-3-20-01)

The discovery verified ref `feeb373`; the implementation base is
`a555b66`. The range `feeb373..a555b66` contains five commits, all
docs-only: gap-ledger row #35, the SALSA-3-18 and SALSA-3-20 discovery
reports, and ticket status flips. No `crates/`, `contracts/`, `infra/`,
or locked-path change exists in the range; every frozen seam the
discovery verified (`evidence::verify_chain(&PgPool)`,
`runs::RunsStore::list(&RunsFilter)`, the `model_gateway_daily_spend`
ledger and `RoutingTable::daily_ceiling_usd()`, compose/Dockerfile
conventions, remediation rows 2.12/3.5, `.lockedfiles`) is unchanged.

**Result: PASS — no material conflict; implementation authorized. No
repository file was modified by the gate.**

## 2. What was built (SALSA-3-20-02)

New workspace member `crates/alerter` (binary `alerter`), workspace-
existing dependencies only (tokio, reqwest 0.12, sqlx, serde,
serde_json, chrono; dev-only uuid). Mechanical `Cargo.lock` update for
the new member.

- **Checks (direct library seams, §12.2):** evidence-chain verification
  via `evidence::verify_chain(&pool).await` (never the CLI); queue state
  via exactly one `RunsStore::list(&RunsFilter::default())` per cycle
  with all four queue conditions derived from that single result
  (`queue_escalated`, `queue_unreadable`, and strict-`>` depth
  thresholds for awaiting-ratification and in-flight); daily spend via a
  fixed SELECT of `reserved_usd + attributed_usd` for the
  server-calculated current UTC day against
  `RoutingTable::daily_ceiling_usd()` with
  `spent >= fraction × ceiling` (inclusive) semantics.
- **Tri-state observations (§12.2):** each check yields successful
  active, successful inactive, or unknown/error. Unknown/error preserves
  every underlying condition's state and reminder timing, activates only
  `check_failed:<check>`, and never recovers anything; only a successful
  inactive observation recovers.
- **Event contract (§12.3):** `salsa-alert.v1` serialized with frozen
  key order (`schema`, `kind`, `condition`, `check`, `at`, `detail`),
  golden-line + round-trip tested. No file added to `contracts/schemas/`
  (locked); the schema is defined by `crates/alerter/src/event.rs`.
- **Durable state machine (§12.4):** fired on inactive→active, duplicate
  suppression while active, reminder only after the configured interval,
  exactly one recovered. `state.jsonl` journal (written regardless of
  channel): pending appended before every delivery attempt, ack appended
  only after channel acceptance, per-line flush, startup replay
  reconstructs active/reminder state and unacknowledged pending events
  (retried before reminder processing). Malformed/truncated journal
  history taints toward re-alerting, never silence.
- **Channels (§12.6):** exactly one per process via object-safe
  boxed-future dispatch — local JSONL sink by default
  (`alerts.jsonl`, one compact event per line) or generic webhook
  (reqwest JSON POST, 2xx = success, configured timeout,
  classification-only error strings so the URL never leaks). In webhook
  mode the alerts sink is never created.
- **Boot/scheduling (§12.7):** config → Tokio runtime → stale-marker
  removal → journal replay/channel/pool construction inside the runtime
  (E3-08 lesson) → readiness marker written before the first database
  call → non-overlapping interval loop with delayed missed ticks →
  SIGTERM/SIGINT stop the loop after the current cycle and remove the
  marker. Checks run concurrently within a cycle; the pool bounds
  acquisition at 10 s so an unreachable database degrades to
  `check_failed:*` on a prompt cadence rather than a stalled cycle.
- **Read-only enforcement (§7, ticket Amendment):** the pool sets
  connection-level `default_transaction_read_only=on` as
  `factory_writer`; no DDL, migrations, schema changes, or factory
  writes anywhere. A gated test proves an attempted `INSERT` through the
  alerter's pool is rejected with `read-only transaction` while the same
  statement succeeds through an ordinary writer pool.
- **Env matrix (§12.5):** `FACTORY_WRITER_DATABASE_URL` required;
  everything else defaulted (`local` channel, 300 s interval, 21 600 s
  reminder ≥ interval, 10 s webhook timeout, in-flight max 10,
  awaiting-ratification max 5, spend fraction 0.8 finite in (0, 1],
  webhook URL required only in webhook mode, empty string = unset).
  Secrets (database URL, webhook URL) are redacted from every log line,
  error, and payload.
- **Cycle log (§12.8):** exactly one secret-redacted structured JSON
  line per cycle with cycle number, timestamp, per-check status,
  transitions, channel, and aggregate `attempted`/`acknowledged`/
  `failed`/`pending` delivery counts (replayed + new).
- **Compose (§12.9):** `infra/compose/Dockerfile.alerter`
  (rust:1.85-alpine builder → alpine:3.20 runtime, no curl/git);
  `alerter` service with the inline writer DB URL,
  `SALSA_ALERTER_CONFIG_ROOT=/srv/repo`, `${VAR:-}` pass-through for
  non-secret overrides, `../..:/srv/repo:ro` + new `alerter-alerts`
  volume at `/var/lib/salsa/alerts`, marker-file healthcheck
  (2 s/3 s/30), `depends_on: postgres: service_healthy`,
  `networks: [control-plane]`, **no ports**. Operator section added to
  `infra/compose/README.md` (config, local/webhook operation, readiness
  semantics, volume read recipes, redaction, at-least-once/duplicate
  note, deploy/rollback). `docker compose config` validates.
- **Remediation rows:** exactly rows 2.12 and 3.5 of
  `docs/audit/remediation-plan-2026-11-29.md` flipped to
  `REMEDIATED (pending re-audit)` with evidence references; row 2.12
  notes its metrics/cycle-time half stays open per ticket Amendment A1.

### Modified-file inventory

- `crates/alerter/**` (new: Cargo.toml, src/{lib,main,config,event,
  state,channel}.rs, src/checks/{mod,chain,queue,spend}.rs,
  tests/{common/mod,engine,channels,boot,alerter_postgres}.rs)
- `crates/Cargo.toml` (workspace member), `crates/Cargo.lock`
  (mechanical)
- `infra/compose/Dockerfile.alerter` (new),
  `infra/compose/docker-compose.yml` (additive service + volume),
  `infra/compose/README.md` (additive section)
- `docs/audit/remediation-plan-2026-11-29.md` (rows 2.12 and 3.5 only)
- `docs/reports/phase-3/SALSA-3-20-exit-note.md` (this note)

## 3. Test evidence

Suites (all green):

- **Unit (31):** config matrix defaults + every validation failure +
  redaction; event golden line/key order/round trip; chain/queue/spend
  condition derivation incl. strict-`>` boundary (== vs >) and the exact
  spend boundary `40.0 = 0.8 × 50.0`; state-machine fired/suppress/
  reminder-timing/one-recovered/unknown-preservation/re-fire-after-
  recovery; journal record round trip.
- **`tests/engine.rs` (10):** pending-before-delivery and
  ack-after-success on the journal; crash-simulated replay retrying
  pending before reminder processing with duplicate-fired suppression;
  reminder suppression surviving replay; durable recovery across
  restart; missing/malformed-interior/truncated-final journal replay
  accounting; malformed-history taint → standing condition re-fires
  (never silence); delivery aggregation for total success, total
  failure, and partial success; the binding tri-state regression
  sequence for each of chain, queue, and spend; `assemble` status +
  redacted-error embedding.
- **`tests/channels.rs` (5):** webhook POSTs exactly the event line
  with `Content-Type: application/json` against a loopback listener;
  2xx success; non-2xx failure retained; connection-failure
  classification with no URL/path leakage; webhook mode never creates
  `alerts.jsonl`; local default appends one event per line.
- **`tests/boot.rs` (2):** real-binary offline boot
  (`CARGO_BIN_EXE_alerter`, unreachable loopback-port-1 URL): stale
  marker replaced by the boot-written marker before any database
  contact, survival, graceful SIGTERM exit with marker removal; with a
  1 s interval the default local channel receives fired
  `check_failed:{chain,queue,spend}` events with redacted details and
  the journal shows the pending/ack split.
- **`tests/alerter_postgres.rs` (4, `#[ignore]`d):** disposable
  scratch-database harness (SALSA_TEST_*_DATABASE_URL convention,
  factory-name guard, DROP WITH (FORCE), zero-residue assert) against a
  throwaway `postgres:16` container on `127.0.0.1:15990` (roles created
  per `infra/compose/postgres-init/01-roles.sh`; container removed
  after the run; the live stack on 15432 was never touched). Result:
  `4 passed; 0 failed`.

Fired alert lines captured from the gated run (exit-note evidence; the
`at` timestamps are the scratch run's clock):

```json
{"schema":"salsa-alert.v1","kind":"fired","condition":"chain_broken","check":"chain","at":"2026-11-30T18:53:32.537251Z","detail":{"reason":"record_hash_mismatch","seq":2}}
{"schema":"salsa-alert.v1","kind":"fired","condition":"queue_in_flight_depth","check":"queue","at":"2026-11-30T18:53:32.533411Z","detail":{"count":1,"max":0}}
{"schema":"salsa-alert.v1","kind":"fired","condition":"queue_unreadable","check":"queue","at":"2026-11-30T18:53:32.533411Z","detail":{"count":1,"request_ids":["01a22dce-1d73-709a-8bbb-0bfebcf38097"]}}
{"schema":"salsa-alert.v1","kind":"fired","condition":"daily_spend_warning","check":"spend","at":"2026-11-30T18:53:32.491902Z","detail":{"ceiling_usd":50.0,"spent_usd":45.0,"utc_day":"2026-11-30","warn_fraction":0.8}}
{"schema":"salsa-alert.v1","kind":"recovered","condition":"daily_spend_warning","check":"spend","at":"2026-11-30T18:53:32.532437Z","detail":{}}
```

The read-only proof: `INSERT INTO model_gateway_daily_spend …` through
the alerter's pool fails with `cannot execute INSERT in a read-only
transaction`; the identical statement through the plain writer pool
succeeds, isolating the rejection to the connection-level
`default_transaction_read_only=on` option.

## 4. Definition of Done

From `crates/` at the implementation commit:

| Command | Result |
|---|---|
| `cargo fmt --check` | clean |
| `cargo clippy --workspace --all-targets -- -D warnings` | clean |
| `cargo test --workspace` | 659 passed; 0 failed; 98 ignored |
| `contracts/tests` → `npm test` | 195 passed (71 + 71 + 48 + 5); 0 failed |

Gated suite (not part of workspace defaults):
`SALSA_TEST_*_DATABASE_URL… cargo test -p alerter -- --ignored` →
4 passed; 0 failed (throwaway postgres:16, port 15990, removed).

## 5. Known limitations

- At-least-once delivery: a crash between remote acceptance and the
  durable ack, or a tainted journal, can produce one duplicate event per
  affected condition (documented in the compose README; by design —
  fail toward re-alerting, never silence).
- The webhook channel is a generic JSON POST only; no provider-specific
  authentication or integrations (out of scope by ticket).
- Row 2.12's metrics/cycle-time half remains open (ticket Amendment A1);
  only the alerting half is remediated here.

## 6. Operator-owned remaining work (SALSA-3-20-03)

Not performed by the builder (requires the live stack / production
approval):

1. `docker compose build alerter && docker compose up -d alerter` on the
   live stack; confirm the service reaches `healthy` via the marker
   healthcheck and that no port is published.
2. Fired-test-alert verification with controlled transient thresholds
   (e.g. `SALSA_ALERTER_SPEND_WARN_FRACTION` lowered or
   `SALSA_ALERTER_IN_FLIGHT_MAX=0`): observe the fired line in
   `alerts.jsonl` (read recipes in `infra/compose/README.md`), quiet
   healthy cycles, reminder/recovery behavior, and absence of secrets in
   `docker compose logs alerter`.
3. Record the transcripts and production-deployment approval per
   SALSA-3-20-03; re-audit of rows 2.12/3.5 consumes this note plus that
   evidence.
