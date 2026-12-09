# MAMBO-5-08 — Operator MCP server: read-only pipeline access for operator agents

**Sprint:** 5 · **Priority:** P1 · **Effort:** M · **Status:** MERGED (`f16b412`)

**Depends on:** SALSA-3-41 (status rollups), SALSA-3-42 (stage
transcripts). Reuses, never forks: the `runs` crate's rollup queries,
the transcript read path and its redaction/bounding posture, and the
evidence/artifact read queries the dashboard already exercises.
Touches a NEW crate `crates/mcp-operator/**` plus workspace manifest
registration only.

**Spec basis:** operator directive (2026-12-04): the operator pattern
observed through programs 3 and 10 is an AI agent monitoring runs,
reading escalations, verifying findings against evidence, and
answering operator questions — today via raw SQL plus a fragile env
recipe and hard-won tribal knowledge (publish recipe, escalation
decision tree, re-arm eligibility). That knowledge should be platform
API, not session lore. MCP (Model Context Protocol) is the integration
surface: any MCP-capable agent gets safe, documented, bounded access.

## 1. Why

Operating MAMBO splits into mechanical access (~80% of interaction
volume: status, heartbeat, spend, escalations, evidence, transcripts)
and judgment (dispositions, finding verification). The mechanical part
currently requires database credentials, exact SQL against internal
tables, and knowledge of operational folklore encoded nowhere
(gaps #62, #85: which defect taxonomies are re-armable and which are
not). An MCP server turns that folklore into tool contracts: an
operator agent unfamiliar with MAMBO internals can answer "what is the
builder doing right now", "why did this run escalate", and "what did
this cost" with zero schema knowledge and zero credentials beyond the
server's own. This also completes the platform story: the factory's
builders, reviewers, AND operators are agents governed by the same
evidence regime.

## 2. Required change

1. **New crate `crates/mcp-operator`** (workspace member, binary):
   an MCP server speaking the protocol over stdio, configured by the
   existing `FACTORY_READER_DATABASE_URL`-style env (a read-only
   database role; never the writer role). One brain: every query is
   either a reuse of a `runs`/dashboard query function or a SELECT
   mirroring one — no new semantics invented in this crate.
2. **Read-only source guard,** same idiom as the dashboard crate:
   the crate source (comments included) must not contain the
   substrings "update ", "insert ", "delete "; SELECT-only SQL; no
   model routing names in source; guard enforced by a unit test.
3. **Tool surface (all read-only, all bounded):**
   - `list_runs(limit, queue?)` — recent runs with queue, sub-status,
     stage, verdict, timestamps (the run-list rollup).
   - `get_run(request_id)` — one run's full progress model: stage,
     attempt counters, last-evidence age, liveness tier (quiet /
     stalled per the 5-04 thresholds), spend vs stage and daily
     budgets, terminal envelope summary when terminal.
   - `list_escalations(open_only?)` — escalation records with defect
     string, taxonomy, stage, and disposition state.
   - `get_escalation(request_id)` — full escalation detail INCLUDING
     a computed `rearm_eligibility` field that encodes the decision
     tree: `retry` only for the literal Tooling taxonomy (gap #62),
     `accept-resume` where a completed patch operation exists
     (SALSA-3-39), `resubmit-only` for budget refusals (gap #85),
     each with a one-line reason.
   - `get_evidence(request_id, since_seq?, limit)` — envelope
     summaries in seq order (kind, stage, digest, timestamp), with
     `get_evidence_record(seq)` returning one full envelope.
   - `get_artifact(digest, max_bytes)` — artifact content, hard
     byte-capped, refusing (not truncating silently) binary content
     that fails UTF-8 with a typed error naming the artifact kind.
   - `get_transcript(request_id, tail_lines)` — the SALSA-3-42
     stage-transcript tail through the SAME redaction and bounding
     path the dashboard uses; never a raw-table read.
   - `get_costs(request_id?, utc_date?)` — attribution rollup: calls,
     cost, per-stage split, daily-ledger position vs ceiling.
4. **Tool descriptions carry the operational contract.** Each tool's
   MCP description documents its semantics and the relevant invariant
   (e.g. `get_escalation` explains the three disposition paths and
   that budget refusals are never re-armable). The decision tree
   lives in code and description together so an agent cannot read a
   stale copy.
5. **Bounded everything:** every tool has a hard row/byte ceiling
   with explicit `truncated: true` markers; no tool can return an
   unbounded result. Secrets posture: connection strings and env
   never echo in any output or error.
6. **Operator ergonomics:** a `mambo mcp-operator` launch path or a
   documented one-line stdio invocation suitable for agent host
   configuration (VS Code / Claude-style `mcpServers` entry),
   documented in the crate README with the read-only role setup.

**Blast radius:** LOW — additive crate, zero changes to
orchestration, CLI verbs, schemas, or policies. **Rollback:** delete
the crate from the workspace; no stored data, no migration.

## 3. Acceptance criteria

1. [ ] An MCP client (the repo's test harness acting as one) can
   list tools and invoke every tool above against the Postgres test
   fixture; unknown `request_id`/`seq`/`digest` inputs return typed
   not-found errors, never empty-success.
2. [ ] `get_escalation` returns the correct `rearm_eligibility` for
   fixture cases covering: literal Tooling defect (retry), budget
   refusal (resubmit-only), pre-test gate with completed patch
   (accept-resume) — each asserted with its reason string.
3. [ ] `get_transcript` output is byte-for-byte the dashboard
   transcript path's output for the same fixture (shared function,
   proven by test), redaction included.
4. [ ] Every tool enforces its bound: oversized fixture data comes
   back capped with `truncated: true`; `get_artifact` refuses binary
   content with the typed error.
5. [ ] Read-only source guard test passes (no write-verb substrings,
   SELECT-only); the crate links only the read-side database role in
   docs and examples.
6. [ ] Full DoD green from `crates/`: `cargo fmt --check`,
   `cargo clippy --workspace --all-targets -- -D warnings`,
   `cargo test --workspace`, plus the crate's Postgres integration
   suite under the existing `--ignored` gating convention.

## 4. Out of scope (binding)

- **All write verbs** — submit, escalation resolve, retry, publish,
  kill. These are MAMBO-5-09 material and require the policy-tier
  gating and principal-attributed evidence writes that this ticket
  deliberately does not touch. The read-only server must be shippable
  and safe with zero governance review.
- HTTP/SSE transport, authentication, multi-tenant concerns (stdio
  only; the host process boundary is the auth boundary).
- Any dashboard, orchestration, or CLI change.
- Prompt templates, "resources", or MCP sampling features — tools
  only.

## 5. Permitted new dependencies

`rmcp` (the official Rust MCP SDK), pinned, in the new crate only.
Everything else (tokio, serde, sqlx) is already in the workspace.

## 6. Validation

From `crates/`: the full DoD plus
`cargo test -p mcp-operator -- --ignored` against the compose
Postgres. Manual smoke: configure the server in an MCP-capable agent
host, ask "what is run <id> doing right now", and get a grounded
answer with zero database credentials in the agent's hands.
