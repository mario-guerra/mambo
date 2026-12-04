# SALSA-3-42 exit note — live agent transcript window

**Ticket:** SALSA-3-42 — Live agent transcript window (streamed,
redacted, bounded); operator request 2026-12-03: "some kind of window
into what the agent is doing" during probabilistic execution stages.
Completed on branch `work/salsa-3-42`. Surfaces touched:
`crates/stage-runner/**`, `crates/orchestration/**` (plumbing only),
`crates/dashboard/**`, one additive migration, `crates/salsa-cli`
migration registry, this report.

## What landed

- `stage_runner::transcript` (new module) — the supervisor-side tail.
  `drain_with_tail` replaces the plain stdout drain in
  `DockerExecSupervisor`: it returns the raw bytes exactly as read (the
  evidence-path workload transcript is untouched, byte-identical) while
  teeing each line — redacted — into a per-stage `TranscriptSink` at a
  bounded cadence. Discovery-chosen constants: flush on **32 lines or
  2 seconds** (`FLUSH_LINES`/`FLUSH_INTERVAL`; a 200 ms ticker thread
  honors the interval while the agent is silent), monotonic gapless
  `seq` from 0. Only probabilistic stages open a sink; the
  deterministic test stage never does. The no-capture `NoTranscripts`
  store preserves pre-ticket behavior bit-identically.
- Redaction before persistence (§2.3): `TranscriptRedactor` scrubs the
  exact value of every credential the runner knows — the facade lease
  token plus every stage-environment value whose name ends in
  `_API_KEY`/`_TOKEN` or contains `PASSWORD` — longest value first (so
  substring credentials cannot survive a partial mask), then masks
  `Bearer <value>` patterns. Mask is `[REDACTED]`.
- Size bound (§2.4): `TRANSCRIPT_CAP_BYTES = 8 MiB` of persisted
  transcript per stage attempt. On overflow the tail flushes what fits,
  appends one terminal truncation-marker chunk, and stops persisting;
  the agent, the stage verdict, and the evidence-path transcript are
  unaffected. Truncation is a bound, not a degradation event.
- Fire-and-forget posture (§2.1): the first sink error latches a
  `stopped` flag (no retries, no blocking) and records a diagnostic in
  a degradation slot the runner surfaces as a span event
  (`transcript_write_degraded`, detail = persistence diagnostic, never
  content). A store that cannot even connect opens no sink. Stage
  outcome and timing are never affected.
- Migration `orchestration/0003_stage_transcripts.sql` (additive only):
  `stage_transcripts(request_id TEXT, stage_id TEXT, seq BIGINT,
  captured_at timestamptz DEFAULT now(), content TEXT)` with
  `PRIMARY KEY (request_id, stage_id, seq)`; grants `SELECT, INSERT`
  only to `factory_writer` (append-only; no UPDATE/DELETE). Registered
  in the `salsa-cli` embedded migration registry after
  orchestration/0002. Observability data, not evidence: no hash
  linkage, prunable (ADR-0002 posture); no existing table altered.
- `orchestration::execution::transcripts::PostgresTranscripts` — the
  production store the execution wiring hands to the runner: one
  dedicated `tokio_postgres` connection per opened stage sink against
  the same factory-writer URL as attribution; connect failure logs one
  URL-free diagnostic and disables capture.
- Dashboard (§2.5/§2.6): new `dashboard::transcript` module (SELECT-only,
  capability-gated via `to_regclass`, same read-only pool). The run
  detail page gains an "Agent transcripts" links section (one batched
  query over the page's run ids; LEFT JOIN to `execution_operations`
  for stage name/attempt/open state). New GET-only route
  `/runs/{request_id}/stages/{stage_id}/transcript` (UUID-validated,
  404 otherwise) renders the newest `TAIL_CHUNK_LIMIT = 200` chunks
  tail-first (newest line on top): assistant text as text (Claude
  stream-json and Codex JSONL), tool use summarized one per line (tool
  name + first line of input), any other JSON as a labeled meta line,
  raw JSON behind `<details>`, unparseable lines raw — never an error.
  Auto-refresh is the existing meta-refresh mechanism (10 s) and
  applies only while the stage's operation row is open; a closed stage
  renders a static snapshot. Schemas without the tables render the
  existing layout unchanged and 404 the route.

## Tests

- 8 unit tests in `stage_runner::transcript` (every credential class
  redacted, longest-first scrub, Bearer masking, flush cadence by lines
  and by stale interval, cap + truncation marker, degradation latch,
  no-tail passthrough) and 4 integration tests through the shipping
  `run_execution_stage` in `execution_runner.rs` (AC2 redacted stream +
  gapless seq, AC3 cap with normal stage completion, AC4 failing sink →
  stage unaffected + span event + byte-identical raw stdout,
  deterministic stage never opens a sink).
- 3 gated tests in `orchestration/tests/transcript_postgres.rs`
  (disposable-DB idiom): AC1 — a real supervised `/bin/sh` workload's
  rows visible in `stage_transcripts` while it still runs, ordered,
  redacted, raw bytes intact, append-only grants enforced; AC4 —
  revoked INSERT degrades silently with zero rows; unreachable database
  disables capture.
- 9 unit tests in `dashboard::transcript` (line classifier, tail-first
  ordering, display clipping, SQL shape) and 2 gated tests in
  `tests/dashboard_postgres.rs` (AC5 full-page render + links +
  refresh-while-open + 404s; clean degradation without the tables).

## Notes

- `WorkloadSupervisor::start` gained a `transcript:
  Option<TranscriptTail>` parameter — the supervisor already holds the
  stdout pipe, so capture lives exactly at that seam. stderr keeps the
  plain drain (out of scope).
- The transcript page uses the plain meta-refresh (the dashboard's
  existing no-JS refresh mechanism); the SALSA-3-41 fingerprint client
  remains index/detail-only.

## Known residue (outside this ticket's surface)

- The phase-3 ticket corpus lint (`ticket_lint_cli::phase3_corpus_lints_clean`)
  failed at the base commit 46d64af: the SALSA-3-41/3-42 tickets shipped
  with `Status: READY`, which is outside TKT003's closed vocabulary.
  Fixed here minimally (3-41 → `MERGED (46d64af)`, 3-42 → `BUILDING`) so
  `cargo test --workspace` is green.
- The `--ignored` sweep's failures in backup (pg_dump/pg_restore v17
  client vs older server: `transaction_timeout`), consistency, evidence
  grants/postgres, gh credential-store/publication/scanners,
  orchestration decomposition/planning/live_restate, salsa-cli runs_cli
  spend, and stage-runner `execution_live` (egress proxy connect refusal)
  reproduce identically — plus two more — on the untouched main checkout
  with the same environment, so they are pre-existing environment
  residue, not introduced by this ticket. All transcript-surface gated
  suites (`transcript_postgres` 3/3, `dashboard_postgres` 14/14,
  dispatch/execution-state, runs, migrate flows) are green.
