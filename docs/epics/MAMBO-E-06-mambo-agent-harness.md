# MAMBO-E-06 — Lightweight Native Agent Harness (`mambo-agent`) Epic

**Status: AUTHORIZED FOR DISPATCH** (authorized by operator `operator/mario-guerra` on 2026-12-31 after Dashboard v2 landed).

## Purpose

Replace proprietary interactive coding CLIs (`claude` and `codex`) inside Plane A execution sandboxes with a lightweight, purpose-built, open-source Rust headless agent binary (`mambo-agent`).

Today, Plane A sandboxes bake SHA-256-pinned third-party interactive binaries (`infra/plane-a/Dockerfile.sandbox`) while MAMBO already enforces all real isolation externally (Linux container boundary, egress proxy allowlist, single-stage gateway lease tokens, and deterministic verify/test guards). Running interactive CLIs headless against OpenRouter open-weight models (`deepseek/deepseek-v4.1-flash-1214`, `z-ai/glm-5.3-flash`) introduces wire-protocol incompatibilities (Codex `additional_tools` HTTP 400), telemetry spam (`thinking_tokens` ticks exhausting the `8 MiB` transcript cap), misleading stderr warnings (`[claude-code:unrecognized_model]`), bloated container layers, unguarded multi-hundred-turn tool doom loops, and third-party binary redistribution blockers.

`mambo-agent` solves all five by speaking plain OpenAI-compatible Chat Completions (`/v1/chat/completions`) directly to MAMBO's local model-gateway facade, emitting clean typed JSONL observability events, and matching or beating Claude Code's cost and pass rate through deliberate prompt-cache prefix stability, automatic context compaction, and bounded tool ergonomics.

## Scope and deliverables

Permitted target paths for this epic:

- `crates/Cargo.toml` (workspace member registration for `mambo-agent` only)
- `crates/mambo-agent/**` (new workspace crate producing the static Linux/macOS binary `mambo-agent`)
- `crates/model-gateway/src/**` (only if OpenAI `/v1/chat/completions` facade passthrough needs explicit route/accounting wiring)
- `crates/stage-runner/src/adapters.rs`
- `crates/stage-runner/src/execution.rs`
- `crates/stage-runner/src/transcript.rs`
- `crates/dashboard/src/transcript.rs`
- `config/harness.openrouter.toml` (or a new opt-in `config/harness.mambo-agent.toml` for side-by-side A/B benchmarking)
- `infra/plane-a/Dockerfile.sandbox`
- `docs/reports/MAMBO-E-06-benchmark-plan.md`

No locked files (`.lockedfiles`, `contracts/schemas/*`, `contracts/tests/*`, `docs/policies/*`, `docs/architecture/adr/*`, `.agent/workflows/*`, `.github/workflows/*`, `infra/plane-b/*`, `AGENTS.md`) may be modified. Keep `claude` and `codex` adapters intact until A/B benchmark runs confirm `mambo-agent` parity or superiority.

## Architecture and DAG structure

To keep every member ticket within a single execution container's turn and context ceiling, planning MUST decompose this epic into **four focused tickets**:

1. **Ticket 1 — `crates/mambo-agent` core protocol loop, prompt-cache prefix stability & typed JSONL events (foundation):**
   - Create workspace crate `crates/mambo-agent` with zero heavy framework dependencies (reuse existing workspace crates: `reqwest`, `serde`, `serde_json`, `tokio`, `clap`, `tracing`).
   - Implement the headless OpenAI-compatible `/v1/chat/completions` client talking exclusively to `MAMBO_GATEWAY_BASE_URL` with `Authorization: Bearer <lease_token>`, custom stage identity headers (`X-Mambo-Request-Id`, `X-Mambo-Stage-Id`, `X-Mambo-Stage-Name`), and `MAMBO_MODEL`. Never read external provider API keys directly; never write credentials to stdout, stderr, or disk.
   - **Prompt-cache prefix stability:** Keep system prompt, tool schemas, and prior message history strictly append-only and byte-identical across turns (with explicit cache-control breakpoint support where the gateway/provider honors it) so multi-turn coding sessions maintain high cache hit rates (>= 90% cached input tokens on long runs, derived: matches observed 99.4% Claude Code cache efficiency on 244-turn sessions).
   - **Typed JSONL observability stream on stdout:** Emit one compact JSON line per meaningful event (`session_start`, `assistant`, `tool_call`, `tool_result`, `compaction`, `session_end`, `error`) — zero per-token spinner ticks, zero ANSI escapes. Exit `0` only on clean model completion; exit non-zero with a structured `error` JSON line on stdout and concise stderr message on turn cap, protocol failure, or transport exhaustion.
   - Enforce `--max-turns <N>` (default `120`, operator-stated: bounded single-slice turn ceiling, overridable via CLI flag) and `--max-context-tokens <N>` (configurable per model).
   - **Doom-loop circuit breaker (Gap #130):** Track a sliding window of the last `10` tool calls (operator-stated: doom-loop detection window); if the same `(tool_name, normalized_command_prefix)` repeats `5` times within the window (operator-stated: nudge threshold), inject a single corrective system/tool warning telling the model it is repeating a failing pattern; if it reaches `8` repeats (operator-stated: abort threshold), terminate non-zero with a structured `doom_loop` `error` JSONL event instead of burning remaining turns and spend.

2. **Ticket 2 — `crates/mambo-agent` battle-tested coding tools, output truncation & automatic context compaction (depends on Ticket 1):**
   - Implement a focused, workspace-confined tool set inside `crates/mambo-agent`:
     - `read_file` (line-ranged slices with line numbers, bounded max lines per call)
     - `edit_file` (exact target-and-replacement with uniqueness check and clear diff error on mismatch; batch edits supported)
     - `write_file` (create/overwrite within workspace root)
     - `search_files` (ripgrep/regex search with bounded match count and line length)
     - `list_files` (glob/tree listing ignoring `.git` and `target/`/`node_modules/` by default)
     - `run_command` (subprocess execution inside workspace with configurable per-command timeout, default `300` seconds, operator-stated: bounds runaway build/test processes)
   - **Bounded tool output truncation:** Cap every tool result placed into model context at a configurable byte limit (default `16384` bytes, derived: preserves compiler error head + tail without blowing the context window on 50,000-line test logs), keeping head + tail with an explicit `[truncated N bytes]` marker.
   - **Automatic mid-run context compaction:** When cumulative prompt token estimate crosses a configurable threshold (default `75%` of `--max-context-tokens`, derived: leaves safe headroom for final tool outputs and summary generation), summarize older completed turns into a concise pinned state block (files modified, tests run, remaining objectives) while keeping the system prompt, original task instructions, and the most recent turns verbatim so sessions never crash mid-flight with context-length HTTP 400 errors.
   - **Tool-call argument resilience:** Gracefully return structured tool-error messages back to the model (rather than crashing the process) on malformed JSON arguments, missing files, or non-unique edit targets so open-weight models self-correct on the next turn.
   - Deterministic unit tests covering every tool, path traversal refusal outside workspace root, output truncation, malformed tool-call recovery, and context compaction against a local loopback fake `/v1/chat/completions` server.

3. **Ticket 3 — `stage-runner` & `dashboard` integration (`Harness::MamboAgent` + clean transcript rendering; depends on Ticket 1):**
   - Add `Harness::MamboAgent` (`"mambo-agent"`) to `crates/stage-runner/src/adapters.rs`, with `mambo_agent_facade_environment` and shell-free `mambo_agent_exec_argv` (passing `--max-turns`, workspace path, and instructions without leaking lease tokens in argv).
   - Wire `Harness::MamboAgent` in `crates/stage-runner/src/execution.rs` alongside `Harness::Claude` and `Harness::Codex`, and ensure `crates/model-gateway` serves `/v1/chat/completions` on the stage facade with full lease-token verification, budget reservation, and post-call `usage.cost` attribution (or reuse the existing OpenAI chat-completions route if already wired).
   - Teach `crates/dashboard/src/transcript.rs` to classify `mambo-agent`'s typed JSONL events (`tool_call` → `tool`, `tool_result` → `result`, `assistant` → `text`, `error` → `error`, `compaction` → `meta`, `session_end` → `milestone`) cleanly.
   - Add opt-in `config/harness.mambo-agent.toml` (leaving `config/harness.openrouter.toml` and `config/harness.v1.toml` working untouched for side-by-side A/B comparison).

4. **Ticket 4 — Plane A sandbox image integration & A/B benchmark runbook (depends on Tickets 2 and 3):**
   - Build and install `/usr/local/bin/mambo-agent` in `infra/plane-a/Dockerfile.sandbox` (cross-compiled or multi-stage built for target arch, verified with `/usr/local/bin/mambo-agent --version`), keeping `claude` and `codex` present until the A/B benchmark passes.
   - Add deterministic conformance tests verifying `mambo-agent` executes a real multi-turn edit-and-test loop inside a loopback fake-gateway harness, respects turn caps and budget stops, and produces clean git diffs and `stage_transcripts`.
   - Commit `docs/reports/MAMBO-E-06-benchmark-plan.md` defining the exact A/B comparison protocol (same 3–5 historical tickets run under `config/harness.openrouter.toml` vs `config/harness.mambo-agent.toml`, comparing first-pass yield, total spend, cache hit rate, wall-clock duration, and transcript size) required before removing `claude` and `codex` from `Dockerfile.sandbox`.

## Critical product statements

- **P0-01 — Universal OpenAI Chat Completions wire protocol:** `mambo-agent` talks exclusively to MAMBO's local gateway over `/v1/chat/completions` using stage lease tokens and identity headers, with zero vendor-proprietary CLI assumptions.
- **P0-02 — Cost parity via cache stability & compaction:** Strict append-only prefix stability preserves >= 90% prompt caching on multi-turn runs, and automatic context compaction prevents context-window crashes on long coding sessions.
- **P0-03 — Clean observability by construction:** `mambo-agent` emits compact typed JSONL events (`tool_call`, `tool_result`, `assistant`, `compaction`, `error`) with zero spinner noise and clean non-zero error diagnostics.
- **P0-04 — Workspace-confined, bounded coding tools:** All file and shell tools stay inside the workspace root, enforce timeouts, truncate oversized output cleanly (head + tail), and return recoverable tool errors rather than crashing.
- **P0-05 — Non-breaking drop-in `Harness` adapter:** `mambo-agent` plugs in as `Harness::MamboAgent` behind `config/harness.mambo-agent.toml` without breaking existing `claude` or `codex` harnesses, enabling rigorous A/B benchmarking before retiring external CLIs.

## Invariants

- **INV-01:** Lease tokens and credentials NEVER appear in argv, stdout JSONL, stderr, or workspace files; transport credentials travel solely via environment variables and HTTP `Authorization` headers to the local gateway facade.
- **INV-02:** Every file tool rejects path traversal outside the configured workspace root fail-closed.
- **INV-03:** Every `mambo-agent` model call passes through MAMBO's model-gateway facade and carries full metered `usage.cost` attribution and budget-stop enforcement.
- **INV-04:** Existing `Harness::Claude` and `Harness::Codex` paths remain 100% functional until explicitly retired after A/B validation.

## Dependency policy

Zero new external Cargo dependencies outside `crates/Cargo.lock` (the Plane A execution sandbox is offline). Reuse only crates already locked in `crates/Cargo.lock` (`tokio`, `reqwest`, `serde`, `serde_json`, `clap`, `tracing`, `regex`, `globset`, `ignore`). Zero proprietary third-party CLI binaries or Node/Python runtimes required by `mambo-agent`.

## Acceptance criteria and traceability

- **AC-01 [P0-01, INV-01, INV-03]:** `crates/mambo-agent` executes headless multi-turn `/v1/chat/completions` loops against a loopback fake gateway, passes lease token + stage identity headers without leaking tokens in argv/logs, stops cleanly on `--max-turns` or gateway budget-stop responses, and triggers its sliding-window doom-loop circuit breaker (nudge then abort) on repeated identical tool loops.
- **AC-02 [P0-02]:** Prompt-prefix serialization is verified byte-stable across consecutive turns by unit tests, and automatic context compaction triggers cleanly at the configured context threshold without losing the system prompt, task brief, or recent turns.
- **AC-03 [P0-04, INV-02]:** `read_file`, `edit_file`, `write_file`, `search_files`, `list_files`, and `run_command` enforce workspace containment, command timeouts, head+tail output truncation, and recoverable error returns on malformed tool calls.
- **AC-04 [P0-03]:** `mambo-agent` stdout emits only typed JSONL events (`session_start`, `assistant`, `tool_call`, `tool_result`, `compaction`, `session_end`, `error`) with zero spinner ticks, and `crates/dashboard/src/transcript.rs` classifies every event kind cleanly.
- **AC-05 [P0-05, INV-04]:** `Harness::MamboAgent` wires cleanly into `stage-runner` via `config/harness.mambo-agent.toml`, `Dockerfile.sandbox` builds `/usr/local/bin/mambo-agent`, and existing `claude`/`codex` unit and conformance tests remain green.
- **AC-06 [INV-01, INV-02, INV-03, INV-04]:** `cargo fmt --check`, `cargo clippy --workspace --all-targets -- -D warnings`, and `cargo test --workspace` all pass from `crates/`.

## Budget and authorization

- The total epic budget envelope is **$12 USD overall** (operator-stated: 4-ticket native harness epic budget), covering planning, execution, review, and verification.
- Each member ticket carries a sub-envelope of at most **$4 USD** (operator-stated: bounded single-ticket execution ceiling).
- **Acceptance & merge authority:** Governed by `config/merge-bars.v1.toml` and `config/identity.v1.toml` (`operator/mario-guerra` is the accountable human acceptance authority for final acceptance and any `HoldForHuman` or `T3` approval; `operator-agent/antigravity` governs Gate P PRD ratification, Gate D DAG ratification, and reversible escalations).

## Out of scope

- Removing `claude` or `codex` from `infra/plane-a/Dockerfile.sandbox` (deferred until post-merge A/B benchmark confirms parity).
- Interactive terminal UI (TUI), human permission prompts, local session persistence, or MCP client support inside `mambo-agent` (headless factory worker only).
- Direct provider SDKs (Anthropic SDK, Google SDK, etc.) — `mambo-agent` speaks one universal protocol (`/v1/chat/completions`) to MAMBO's gateway.
