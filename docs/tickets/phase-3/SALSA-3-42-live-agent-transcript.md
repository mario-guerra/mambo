# SALSA-3-42 — Live agent transcript window (streamed, redacted, bounded)

**Sprint:** 3 / W3 · **Priority:** P2 · **Effort:** M · **Status:** BUILDING

**Depends on:** SALSA-3-41 (heartbeat; lands the live-rendering
surface this ticket extends), SALSA-3-32 (both harnesses emit
structured stdout). Touches `crates/stage-runner/**`,
`crates/orchestration/**` (plumbing only), `crates/dashboard/**`, a
new additive migration under the existing migrations home, plus
`docs/reports/phase-3/`.

**Spec basis:** `SCOPE.md §W3`; operator request 2026-12-03: "Ideally
I'd like to see some kind of window into what the agent is doing"
during probabilistic execution stages. ADR-0002 (evidence posture):
the transcript is observability, not evidence.

## 1. Why

Both pinned harnesses already emit a structured, line-delimited
narration of everything the agent does — Codex CLI JSONL and Claude
Code `stream-json` (assistant text, tool invocations, tool results) —
but the stage runner captures stdio only at stage close, as the
workload transcript inside the terminal evidence flow. During the
30–40 minutes a stage runs, that narration exists nowhere an operator
can see. SALSA-3-41 answers "is it alive"; this ticket answers "what
is it doing": a durable, append-only, redacted, size-bounded
transcript stream with a live tail on the run detail page.

## 2. Required change

1. **Incremental capture (stage-runner).** The supervisor tails the
   agent's stdout as it is produced (it already holds the pipe) and
   appends chunks to a new `stage_transcripts` table at a bounded
   cadence (flush on N lines or T seconds, discovery picks constants).
   Capture must be non-fatal: any transcript write error degrades to
   the current behavior (stage proceeds, final workload transcript
   unchanged) and is surfaced as a span event, never a stage failure.
2. **New table, additive migration.** `stage_transcripts(request_id,
   stage_id, seq, captured_at, content)` with `(request_id, stage_id,
   seq)` unique and append-only semantics (no UPDATE/DELETE grants to
   the writer role beyond what existing operational tables use). The
   table is operational/observability data: it is NOT part of the
   evidence chain, carries no hash linkage, and is prunable. No
   evidence schema is touched (contracts/schemas/ stays frozen).
3. **Redaction before persistence.** Each chunk passes the same
   secret-scrubbing posture as the SALSA-3-31 capture tooling before
   it is written: exact-value scrub of every credential the runner
   knows (facade token, any `*_API_KEY`/`*_TOKEN`/password env values
   present in the stage environment) plus `Bearer <...>` pattern
   redaction. A unit test proves a chunk containing each credential
   class persists only redacted bytes.
4. **Size bounds.** Per-stage transcript storage is capped (constant,
   suggested 8 MiB). On overflow the runner writes one terminal
   truncation marker chunk and stops persisting (the agent and the
   final evidence-path transcript are unaffected). Boundary test.
5. **Dashboard live tail.** The run detail page links each open or
   closed probabilistic stage to a transcript view (new read-only
   route under the existing `/runs/{id}` namespace) rendering the
   most recent chunks (tail-first, bounded page size), parsed
   minimally: assistant text rendered as text, tool-use lines
   summarized one-per-line (tool name + first line of input), raw
   JSON behind a `<details>` element. The view participates in the
   existing auto-refresh mechanism while the stage is open and stops
   refreshing once the stage closes. Unparseable lines render raw,
   never error the page.
6. **Read model.** Dashboard gains a SELECT-only batched read of the
   tail window; same read-only pool and posture as every other read.

## 3. Acceptance criteria

- [ ] AC1: During a live-gated integration test driving a scripted
  fake agent through the supervisor, transcript chunks appear in
  `stage_transcripts` before the stage closes, in order, with
  monotonic `seq`.
- [ ] AC2: Redaction test per §2.3: no credential byte sequence known
  to the runner survives into a persisted chunk; `Bearer` values are
  masked.
- [ ] AC3: Overflow test per §2.4: storage stops at the cap with a
  truncation marker as the final chunk; the stage completes normally.
- [ ] AC4: A transcript write failure (fixture: revoked table grant or
  closed pool) does not fail the stage; the final evidence-path
  workload transcript is byte-identical to today's behavior.
- [ ] AC5: The transcript route renders tail-first bounded output for
  a fixture transcript, summarizes tool-use lines, tolerates
  unparseable lines, auto-refreshes only while the stage is open,
  and is reachable from the run detail page.
- [ ] AC6: The migration is additive-only (no ALTER of existing
  tables), applies cleanly to a database at current head, and the
  evidence chain verifier output is unchanged before/after a run
  with transcripts enabled.
- [ ] AC7: Full DoD green from `crates/` including gated DB suites;
  ajv contract suite untouched and green (no contract edits).

## 4. Out of scope

- Websockets/SSE (the existing refresh mechanism suffices);
  transcript search, retention policy automation, or pruning jobs
  (manual `DELETE` by the operator role is acceptable for now);
  capturing stderr; planning-stage (in-process) call transcripts;
  any evidence-chain or contract change; exposing transcripts
  anywhere but the loopback dashboard.

## 5. Permitted new dependencies

None. Existing workspace crates (tokio, sqlx/tokio-postgres as
already used per crate, askama) suffice.

## 6. Validation

From `crates/`: `cargo fmt --check`, `cargo clippy --workspace
--all-targets -- -D warnings`, `cargo test --workspace` including the
gated DB suites and the live-gated supervisor test. Operator validates
against a real in-flight stage after redeploy.
