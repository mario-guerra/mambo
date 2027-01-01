# MAMBO-E-06 — Architecture Specification (Decomposition Run)

**Artifact:** decomposition architecture spec (feeds Gate D DAG ratification)
**Epic:** `docs/epics/MAMBO-E-06-mambo-agent-harness.md` (pinned epic-brief is binding product authority; ratified-PRD narrative explains intent only)
**Target repo/ref:** `mario-guerra/mambo` @ `33ef98bbc582c88388b69b744a2c42d3f4dd5432`
**Status:** DRAFT — awaiting Gate D ratification by `operator-agent/antigravity`; final acceptance authority `operator/mario-guerra`
**Risk tier (envelope):** T0 · reversible · `rollout_profile: plan-only`
**Locked-file status (verified from `.lockedfiles`):** none of the epic's permitted target paths match a `.lockedfiles` glob; no locked file is proposed for modification.
**Standard-schema mapping:** this run is governed by the decomposition contract's five required headings. Standard sections map as follows — Security/Invariants → *Contracts §C7 + Risks*; Resilience/timeouts → *Contracts §C2/C4 + Risks*; Observability → *Contracts §C3*; Cross-Boundary Impact → *Data Flows + Component Boundaries*; Plan/estimates → *Build Order Rationale*.

**Budget restatement (verbatim epic authority):**
- Epic budget envelope is **$12 USD overall** across four focused member tickets.
- Each member ticket sub-envelope is at most **$4 USD**.
- `Budget envelope: $2.00 USD` is this planning run's model-spend ceiling only and replaces no product/delivery budget.

---

## Pre-Flight Verification Status (Phase 0)

Available inputs: repo map (paths, sizes, symbol skeleton), `crates/Cargo.toml`, every crate's `Cargo.toml`, `.lockedfiles`, and the epic document body. **File bodies of the files to be modified are NOT in inputs.** Per the unverifiable-obligation rule, no verification is deferred to an addendum; every gap is folded into the first member that touches the area, and that member's first committed act is a facts report at `crates/mambo-agent/docs/verified-facts/<ticket>-facts.md` (inside the permitted `crates/mambo-agent/**` path — deliberately *not* a new `docs/reports/*` file, since only `docs/reports/MAMBO-E-06-benchmark-plan.md` is in the epic's permitted path list).

| # | Phase-0 obligation | Status from inputs | Discharged by (committed report) |
|---|---|---|---|
| 1 | Read every file to be modified | **Unmet** for `crates/stage-runner/src/{adapters,execution,transcript}.rs`, `crates/dashboard/src/transcript.rs`, `crates/model-gateway/src/**`, `infra/plane-a/Dockerfile.sandbox`, `config/harness.openrouter.toml`. Met for `crates/Cargo.toml` and all member `Cargo.toml`s. | T1 (`cargo/Cargo.lock` facts), T3 (adapter/transcript/facade facts), T4 (Dockerfile facts) |
| 2 | Read every referenced file (lockfile, gateway sources, `harness.v1.toml`) | **Unmet** — `crates/Cargo.lock` contents, `model-gateway/src/{facade,wire_profile,json}.rs`, `config/harness.v1.toml` not provided. | T1 (lock facts: `globset`, `regex`, `ignore`, `clap`, `tracing` pinned versions), T3 (gateway + config facts) |
| 3 | Confirm imports at call sites | **Unmet** — no grep of `Harness`, `facade_environment`, `exec_argv`, transcript-classifier call sites. | T3 |
| 4 | Trace data flows end-to-end | **Partially derivable only** (paths exist: `stage-runner/src/transcript.rs`, `dashboard/src/transcript.rs`, `model-gateway/src/facade.rs`). | T3 (transcript + accounting flow), T4 (image build flow) |
| 5 | Check `.lockedfiles` | **Met** — no permitted E-06 path is locked. | — |

**Sourced facts carried into this spec (not from memory):**
- Workspace: `resolver = "3"`, `edition = "2024"`, `[workspace.lints.rust] unsafe_code = "forbid"`, `version = "0.1.0"`, `license = "MIT"` → the new crate must be edition 2024, publish = false, `[lints] workspace = true`, and contain zero `unsafe`.
- `crates/model-gateway/Cargo.toml` declares **no `serde`/`serde_json`** and ships `src/json.rs` → any gateway wiring must follow the existing hand-rolled JSON path, not introduce serde there.
- `ignore = "=0.4.25"` is locked and used by `context-snapshot`; `regex = "1.12.2"` by `stage-runner`; `clap = "4.5.53"`, `tracing = "0.1.44"`, `reqwest 0.12` (`json`, `rustls-tls`) appear in multiple member manifests. **`globset` is not declared in any provided manifest** — it can only be a transitive lock entry, expected via `ignore`, and the epic's dependency policy explicitly names `globset` as reuse-permitted.
- `crates/orchestration/src/execution/harness.rs` exists. The `Harness` enum may therefore be owned by `orchestration`, **not** `stage-runner` (see Escalation E-4).

---

## Component Boundaries

| ID | Component | Path | Owns | Explicitly does NOT own |
|---|---|---|---|---|
| **C1** | Agent core (protocol loop, prefix builder, JSONL emitter, turn cap, doom-loop breaker) | `crates/mambo-agent/**`, `crates/Cargo.toml` | Headless `/v1/chat/completions` loop; byte-stable prompt prefix; typed JSONL on stdout; `--max-turns`; sliding-window doom-loop guard; exit-code discipline | Any provider credential; any direct provider endpoint; streaming token output; session persistence |
| **C2** | Coding tools + output truncation | `crates/mambo-agent/src/tools/**` | `read_file`, `edit_file`, `write_file`, `search_files`, `list_files`, `run_command`; workspace containment; per-command timeout; head+tail truncation with `[truncated N bytes]`; recoverable tool-error returns | Network access; escaping the workspace root; assuming `rg` or `node` exist |
| **C3** | Context compaction | `crates/mambo-agent/src/context/**` | Token estimation; threshold trigger (default 75% of `--max-context-tokens`); deterministic pinned-state block; epoch rewrite | Model-generated summaries (deterministic extraction only — see Contracts §C5) |
| **C4** | Harness adapter | `crates/stage-runner/src/adapters.rs` | `Harness::MamboAgent` registration; env construction; shell-free argv; instructions transport | Credential materialization into files or argv; event parsing |
| **C5** | Gateway facade route | `crates/model-gateway/src/**` (only if audit fails) | `/v1/chat/completions` route, lease-token verification, budget reservation/settlement, `usage.cost` attribution, budget-stop response shape | Provider-agnostic agent logic; new wire profiles unless required for chat completions |
| **C6** | Dashboard transcript classifier | `crates/dashboard/src/transcript.rs` | Classification of the 7 event kinds into existing transcript categories | Transcript storage; agent event emission |
| **C7** | Opt-in harness config | `config/harness.mambo-agent.toml` | Per-model defaults (`max_context_tokens` for each named open-weight model), caps, timeouts | Editing `config/harness.openrouter.toml` or `config/harness.v1.toml` (untouched) |
| **C8** | Sandbox image integration + conformance | `infra/plane-a/Dockerfile.sandbox`, `crates/mambo-agent/tests/**` | Multi-stage build + install of `/usr/local/bin/mambo-agent` **alongside** `claude`/`codex`; loopback fake-gateway end-to-end test; Dockerfile text-invariant test | Removing `claude`/`codex`; running Docker in the default `cargo test` path |
| **C9** | A/B benchmark protocol doc | `docs/reports/MAMBO-E-06-benchmark-plan.md` | Retirement gate definition (3–5 historical tickets; first-pass yield, total spend, cache hit rate, wall-clock, transcript size) | Executing the benchmark |

**Out of boundary (epic non-goals):** TUI, human permission prompts, local session persistence, MCP client support, direct provider SDKs, removal of `claude`/`codex` from the sandbox image, any locked file.

---

## Contracts

### C1 — CLI, environment, and transport (INV-01)

```
mambo-agent [--version]
mambo-agent --workspace <DIR> --max-turns <N=120> --max-context-tokens <N>
            [--max-tool-output-bytes <N=16384>] [--compaction-threshold-pct <N=75>]
            [--command-timeout-seconds <N=300>] [--model <ID>]
            (--instructions <TEXT> | --instructions-file <PATH> | stdin)
```
- `--version` prints the binary version and exits 0 with no other flags required; C8's build-stage check `RUN /usr/local/bin/mambo-agent --version` (§C8) depends on it.
- The exact instructions transport MUST match the convention the existing Claude/Codex adapters use (verified by C4). No variant may require a shell, and **no variant may carry a lease token** (INV-01).
- Env (credentials never in argv): `MAMBO_GATEWAY_BASE_URL`; lease token env var = the existing facade lease-token env var used by `claude`/`codex` adapters (verified name, not assumed); `MAMBO_MODEL`; `MAMBO_REQUEST_ID`, `MAMBO_STAGE_ID`, `MAMBO_STAGE_NAME`.
- Hard rule: the process never reads `OPENROUTER_API_KEY` / `OPENAI_API_KEY` / `ANTHROPIC_API_KEY`, never writes env values to stdout, stderr, or disk, and redacts any occurrence of the token value from all emitted strings before serialization.
- HTTP: `POST {MAMBO_GATEWAY_BASE_URL}/v1/chat/completions`, headers `Authorization: Bearer <token>`, `Content-Type: application/json`, `X-Mambo-Request-Id`, `X-Mambo-Stage-Id`, `X-Mambo-Stage-Name`. Body: `{model, messages[], tools[]?, tool_choice?}` with `stream:false`. Request timeout is explicit and configurable; non-2xx and timeout are distinct error codes (no infinite retry).
- Budget stop: the gateway's budget-exhaustion response shape is **verified from `model-gateway/src/facade.rs` by T3** and mapped to error code `budget_stop` (non-zero exit). Until verified, the agent treats any 4xx with a budget-marked body field as `budget_stop`, else `protocol`. **Amendment owner:** T3 amends the C1 mapping in `crates/mambo-agent/**` to the verified shape and commits the corresponding test fixture as part of T3's acceptance criteria, immediately after its facade audit; the heuristic is a placeholder that MUST NOT ship unamended to the sandbox, and the amendment gates T4.

### C2 — Prompt-cache prefix stability (P0-02)

- Serialization order is fixed: `[system prompt (constant, byte-stable)] + [tool schemas (constant, stable key order)] + [task instructions] + [message history]`.
- Non-compaction turns **append only**; the serialized bytes of every prior element are asserted byte-identical across consecutive turns by a unit test.
- A compaction turn deliberately rewrites older completed turns into the pinned state block and **opens a new cache epoch**; byte-stability is asserted per epoch. The ≥90% cached-input-token target is measured per epoch, not across the rewrite.
- `cache_control` breakpoints are emitted only behind a config flag defaulting **off**, and only if T3 verifies the gateway forwards them without altering the OpenAI body shape. Absence of provider-side caching is a measurement unknown (see Risks R-3), not a failure of this contract.

### C3 — Typed JSONL event stream (P0-03, AC-04)

One compact JSON object per line on stdout; no ANSI; no per-token events; no pretty-printing. Every line carries `type` and `ts` (RFC 3339 UTC). Terminal line is **exactly one** of `session_end` (exit 0) or `error` (exit non-zero).

| `type` | Payload fields | Dashboard category |
|---|---|---|
| `session_start` | `model`, `max_turns`, `max_context_tokens`, `turn:0` | `milestone` |
| `assistant` | `turn`, `text` (possibly empty), `tool_call_ids[]` | `text` |
| `tool_call` | `turn`, `call_id`, `tool`, `arguments_preview` (bounded) | `tool` |
| `tool_result` | `call_id`, `ok`, `bytes`, `truncated`, `preview` (bounded) | `result` |
| `compaction` | `turn`, `epoch`, `before_tokens`, `after_tokens`, `kept_turns` | `meta` |
| `session_end` | `turn`, `reason:"completed"`, `usage?` | `milestone` |
| `error` | `code` ∈ {`doom_loop`,`turn_cap`,`budget_stop`,`protocol`,`transport`,`tool_fatal`,`config`}, `message` (redacted) | `error` |

The epic's mapping table lists six event kinds (`tool_call`→`tool`, `tool_result`→`result`, `assistant`→`text`, `error`→`error`, `compaction`→`meta`, `session_end`→`milestone`) and **omits `session_start`** — the epic mapping is not exhaustive. `session_start` is classified to `milestone` (the nearest existing category, matching its terminal sibling `session_end`), provisional on T3 verifying the existing category enum in `crates/dashboard/src/transcript.rs` and recording the confirmed category (or the R-10 fallback deviation) in `t3-facts.md` before implementing the classifier; any kind with no existing category MUST be recorded in the facts report before implementation.

Doom-loop guard (C1): sliding window of 10 tool calls; normalization = leading program token + first subcommand token when present, paths reduced to basenames, flags/arguments elided; for non-command tools the normalized primary argument. 5 repeats in window → exactly one corrective warning injected into context; 8 repeats → terminate non-zero with `error.code = "doom_loop"`.

### C4 — Tool contracts (P0-04, INV-02)

OpenAI-style function tools; every invocation validates arguments and returns a structured tool-error string back to the model (never a crash) on malformed JSON, missing file, or non-unique edit target.

| Tool | Args | Bounds |
|---|---|---|
| `read_file` | `path`, `start_line?`, `end_line?` | Max lines per call enforced; output numbered |
| `edit_file` | `edits[{path, target, replacement}]` | Uniqueness check; diff on mismatch; atomic per file |
| `write_file` | `path`, `content` | Create/overwrite inside root |
| `search_files` | `pattern` (regex), `path?`, `max_matches?` | `regex` crate only — **no `rg` binary assumed** (offline sandbox); bounded match count and line length |
| `list_files` | `glob?`, `max_entries?` | Ignores `.git`, `target/`, `node_modules/`; glob via `globset` at the lock-pinned version (epic-authorized reuse; T2 verifies the lock entry) else `ignore`+`regex` fallback |
| `run_command` | `argv[]` (no shell string), `timeout_seconds?` | cwd = workspace root; default timeout 300 s; bounded output |

Containment: every path resolved (canonicalized where it exists; lexical normalization for create paths) and rejected fail-closed if it escapes the workspace root, including symlink targets. Truncation: every tool result placed in model context is capped at `--max-tool-output-bytes` (default 16384), preserving head + tail with an explicit `[truncated N bytes]` marker.

### C5 — Compaction contract

Estimator is deterministic and documented (its calibration constants are committed in the facts report; a real tokenizer is not in the lockfile set, so the estimator is a documented byte/word heuristic with a conservative safety factor). Trigger: estimate > 75% of `--max-context-tokens`. Pinned block is built **deterministically** from the event/tool ledger — files modified, commands run with outcomes, task brief verbatim, last assistant statement — no extra model call, so compaction is free, metering-neutral, and unit-testable. This is not a reinterpretation of the epic: the epic's own state-block definition is the parenthetical enumeration "files modified, tests run, remaining objectives", every item of which is a deterministic projection of the tool/event ledger; a model-generated summary would add a metered gateway round-trip and nondeterminism without adding any content the epic requires. Preserved verbatim: system prompt, original task instructions, most recent K turns.

### C6 — Harness adapter contract

- `Harness::MamboAgent` serialized/parsed as `"mambo-agent"`; `mambo_agent_facade_environment(...) -> Map<String,String>` (C1 env vars only; token value present in env, never in argv); `mambo_agent_exec_argv(...) -> Vec<String>` (shell-free; `--workspace`, `--max-turns`, instructions transport).
- Existing `Harness::Claude` and `Harness::Codex` constructors and their tests remain untouched and green (INV-04).

### C7 — Config contract (`config/harness.mambo-agent.toml`)

New file only; `config/harness.openrouter.toml` and `config/harness.v1.toml` untouched. Fields: harness name, `max_turns = 120`, per-model `max_context_tokens` entries for `deepseek/deepseek-v4.1-flash-1214` and `z-ai/glm-5.3-flash`, `compaction_threshold_pct = 75`, `max_tool_output_bytes = 16384`, `command_timeout_seconds = 300`, `cache_control = false`. Schema mirrors the existing harness TOML shape (verified by C4/C7 member before writing).

### C8 — Global gate (AC-06)

From `crates/`: `cargo fmt --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace` all pass. Default test path invokes **no Docker and no network**; Dockerfile correctness is asserted by file-content invariants plus a build-stage `RUN /usr/local/bin/mambo-agent --version` line.

---

## Data Flows

### Context (C4 boundary view)

```
        ┌────────────────────────────┐
        │  Operator / acceptance     │
        │  authority (mario-guerra)  │
        └─────────────┬──────────────┘
                      │ reads transcripts, spend, A/B measures
                      ▼
   ┌──────────────────────────────────────────────────────────┐
   │ MAMBO control plane (outside sandbox)                    │
   │  ┌──────────────┐   ┌───────────────┐  ┌──────────────┐  │
   │  │ stage-runner │──▶│ model-gateway │  │  dashboard   │  │
   │  │ (C4)         │   │ facade (C5)   │  │ transcript(C6)│ │
   │  └──────┬───────┘   └───────┬───────┘  └──────▲───────┘  │
   └─────────┼───────────────────┼──────────────────┼─────────┘
             │ env + argv (no    │ lease-token      │ JSONL
             │ token in argv)    │ verify, budget,  │ transcript
             ▼                   │ usage.cost       │
   ┌──────────────────────────────┴──────────────────┴─────────┐
   │ Plane A sandbox container                                 │
   │   [ mambo-agent (C1+C2+C3) ]──HTTP /v1/chat/completions──▶│ (to facade)
   │            │                                              │
   │            └─▶ workspace files, subprocesses (workspace-rooted)
   └───────────────────────────────────────────────────────────┘
```

### Component view (`mambo-agent` crate)

```
   ┌────────────────────────────┐
   │ cli/config (flags, env)    │
   └───────┬─────────────┬──────┘
           │             │
           ▼             ▼
  ┌────────────────┐  ┌──────────────────────────┐
  │ wire client    │  │ event emitter (JSONL)    │──▶ stdout
  │ (C1, reqwest)  │  │ redaction filter (INV-01)│
  └───┬────────┬───┘  └────────────▲─────────────┘
      │        │                   │
      ▼        ▼                   │
 ┌─────────┐ ┌──────────────┐      │
 │ prefix  │ │ doom-loop    │──────┤
 │ store   │ │ guard (C1)   │      │
 └────┬────┘ └──────────────┘      │
      │                           │
      ▼                           │
 ┌────────────────────────────────┴──┐
 │ turn loop (C1) ──▶ tool dispatch  │
 └───────┬───────────────┬───────────┘
         │               │
         ▼               ▼
  ┌─────────────┐  ┌──────────────┐   ┌───────────────────┐
  │ tools (C2)  ├─▶│ truncation   │   │ compaction (C3)   │
  │ workspace-  │  │ (head+tail)  │   │ token est + pinned│
  │ confined    │  └──────────────┘   │ state + new epoch │
  └─────────────┘                     └───────────────────┘
```

### Sequence — one session (sync = solid, failure paths shown)

```
Stage Runner        mambo-agent        model-gateway facade       workspace/subproc
     │                   │                      │                       │
     │ env+argv(no tok)  │                      │                       │
     ├──────────────────▶│                      │                       │
     │                   │ emit session_start   │                       │
     │                   │──▶ POST /chat/compl. │                       │
     │                   │   (Bearer, X-Mambo-*)│                       │
     │                   ├─────────────────────▶│ verify lease, reserve │
     │                   │                      │ budget, call provider │
     │                   │◀─── choices[tool] ───┤ (usage.cost att.)     │
     │                   │ emit assistant+tool_call                     │
     │                   ├── tool dispatch ─────────────────────────────▶│
     │                   │◀── result (bounded, truncated?) ──────────────┤
     │                   │ emit tool_result     │                       │
     │                   │                      │                       │
     │   ── alt A: malformed args ──▶ structured tool-error appended to context,
     │              loop continues (no crash, no error event)
     │   ── alt B: estimate > 75% ──▶ emit compaction; pinned block; new epoch;
     │              continue with byte-stable new prefix
     │   ── alt C: 5 repeats in 10 ──▶ single corrective warning injected
     │   ── alt D: 8 repeats in 10 ──▶ emit error{doom_loop}; exit != 0
     │   ── alt E: facade budget stop ─▶ emit error{budget_stop}; exit != 0
     │   ── alt F: turn == max_turns ──▶ emit error{turn_cap}; exit != 0
     │   ── alt G: transport exhaustion / non-2xx ─▶ emit error{transport|protocol}; exit != 0
     │                   │                      │                       │
     │                   │ clean completion     │                       │
     │                   │ emit session_end; exit 0                     │
     │◀──────────────────┤                      │                       │
     │ capture JSONL transcript → dashboard classifier (C6)              │
```

---

## Risks

| ID | Risk | Impact | Mitigation (owned by) |
|---|---|---|---|
| **R-1** | `globset` is not declared in any manifest but is expected lock-pinned transitively via `ignore = "=0.4.25"` (`context-snapshot`), and the epic's dependency policy explicitly names `globset` as reuse-permitted | `list_files` glob unimplementable only if the lock lacks a `globset` entry | T2 verifies `crates/Cargo.lock` first, commits the pinned version to `t2-facts.md`; if present, declares `globset` at that exact version (epic-authorized reuse, no lock change); if absent, falls back to `ignore`+`regex` and records the reduced capability (**Escalation E-2**, a verification-first note, not a halt) |
| **R-2** | `/v1/chat/completions` on the facade may already exist, be partial, or be absent; budget-stop body shape unknown | Agent's error mapping and INV-03 metering unverifiable | C5 audits and commits `file:line` facts first; wires only what is missing; reuses existing route and its `usage.cost` path (INV-03 never re-implemented in the agent). T3 then amends C1's budget-stop mapping + test fixture to the verified shape (C1 amendment-owner clause; gates T4) |
| **R-3** | Provider may not honor prompt caching; ≥90% is an aim, not a guarantee | Cost-parity claim overstated | Contract §C2 states the measurement is per compaction epoch and empirical; benchmark plan (C9) measures cache hit rate before any retirement conclusion |
| **R-4** | Token estimator is heuristic (no tokenizer in lockfile) | Wrong threshold → late or early compaction | Conservative safety factor + documented constants committed in facts report; threshold and estimator both unit-tested at boundary |
| **R-5** | `Dockerfile.sandbox` is built in an offline Plane A environment; multi-stage cargo build may need registry access | Image build breaks | C8 must reuse the prebaked-dependency-layer pattern already in the sandbox build; evidence committed as Dockerfile line citations; if the vendored-copy path is unavailable the member stops and reports (**Escalation E-4**). Text-invariant tests prove intent only — buildability evidence is the build-stage `RUN /usr/local/bin/mambo-agent --version` line, and T4 claims no build success it cannot substantiate |
| **R-6** | Instruction transport and lease-token env-var name in adapters are unknown | Mismatched env/argv → broken runs or token leakage | C4 reads `adapters.rs`, `execution.rs` and reuses the exact existing names; INV-01 test asserts token absent from argv and from all emitted lines |
| **R-7** | `crates/Cargo.lock` will change mechanically when the workspace member is registered, but it is not in the permitted path list | Possible scope violation per deterministic lint | T1 verifies first: captures the exact `crates/Cargo.lock` diff after registration and commits it to `t1-facts.md`; proceeds only if the diff is confined to the single local `mambo-agent` package entry plus the workspace member list (the mechanical consequence of the permitted `crates/Cargo.toml` edit), and halts without further implementation if any external-package entry changes (**Escalation E-1**, discharged in-member) |
| **R-8** | Default `cargo test` invoking Docker or network would fail offline | AC-06 red | All default-path tests use loopback fake gateway / file-invariant assertions only; Dockerfile correctness asserted textually |
| **R-9** | `Harness` enum may live in `crates/orchestration/src/execution/harness.rs` (not a permitted path) | Adapter member cannot add the variant in scope | C4 verifies ownership first (T3's first committed act) and stops for escalation rather than editing outside scope (**Escalation E-4b**) |
| **R-10** | Transcript category enum may lack `meta`/`milestone` targets implied by the mapping | Classifier contract unsatisfiable as stated | C6 commits the existing enum + classifier signature before coding; unmapped kinds fall back to the nearest existing category and the deviation is recorded (`session_start` is one such kind — the epic's six-kind table omits it, so it falls under this rule) |
| **R-11** | T3 (C4→C5→C7→C6) spans three unread live files (`stage-runner/src/{adapters,execution}.rs`, `dashboard/src/transcript.rs`, `model-gateway/src/**`) against a $4 sub-envelope; the epic's binding four-ticket DAG forbids splitting it | T3 overruns budget or surfaces an unexpected gateway/enum constraint late | Verification-first ordering: T3's first committed act is the E-4b enum-ownership check plus `t3-facts.md`; the facade audit (C5) precedes config (C7); if a scope or escalation halt occurs, T3 stops at the smallest verified unit rather than pushing on |

### Escalations (frozen-contract conflicts — do not plan around)

1. **E-1 — `crates/Cargo.lock` scope (discharged in-member).** Workspace member registration mechanically rewrites `crates/Cargo.lock`, which is not in the epic's permitted path list (`crates/Cargo.toml` is). Resolution without an operator gate: the interpretation — the mechanical local-package entry is an authorized consequence of the permitted `crates/Cargo.toml` registration; any external-package entry is a violation — is verified rather than assumed. T1 commits the exact `crates/Cargo.lock` diff to `t1-facts.md` first, and the member halts without further implementation if the diff exceeds the single local-package entry plus workspace member list.
2. **E-2 — `globset` direct dependency (downgraded to a verification-first note).** The epic's dependency policy explicitly names `globset` as a reuse-permitted crate, and `ignore = "=0.4.25"` (used by `context-snapshot`) depends on it, so a `globset` entry is expected in `crates/Cargo.lock`. Declaring `globset` at the lock-pinned version is normal, epic-authorized reuse — not an escalation. The only residual branch is verification: if T2 confirms the lock contains no `globset` entry, the member falls back to `ignore`+`regex`, records the reduced `list_files` glob capability in `t2-facts.md`, and does not add the crate.
3. **E-3 — gateway schema boundary.** If wiring `/v1/chat/completions` requires changing anything under `contracts/schemas/*` or `contracts/tests/*` (both locked), the member escalates as T3 rather than editing.
4. **E-4 — `Harness` enum ownership (4a) and offline Docker build (4b).** If the enum lives in `crates/orchestration/**` (outside permitted paths), or the sandbox image cannot build the binary without new external dependency state, escalate — do not widen paths or dependencies. T3's first committed act is the 4a ownership check, before any adapter code.

---

## Build Order Rationale

**Explicit linear build order over components:**

```
C1 ──▶ C2 ──▶ C3 ──▶ C4 ──▶ C5 ──▶ C7 ──▶ C6 ──▶ C8 ──▶ C9
```

**Dependency edges derived from that order (the decomposition stage should emit exactly these):**

| Edge | Justification |
|---|---|
| `C1 → C2` | Tools are dispatched by C1's turn loop and emit C1's event types; C2's argument and truncation tests need C1's loop and event schema to exist. |
| `C2 → C3` | The pinned state block is a deterministic projection of the tool ledger (files modified, commands executed); C3 has no ledger to project until C2 exists. |
| `C1 → C4` | The adapter must construct env/argv for a binary whose flags and env contract are fixed by C1; argv cannot be tested before the CLI exists. |
| `C4 → C5` | C4 fixes the exact request path and header set the agent will send; C5's audit then verifies exactly that route, lease-token check, and `usage.cost` attribution rather than an assumed one. |
| `C5 → C7` | The config file names models and thresholds whose gateway-side acceptance is known only after C5; config is written against a verified route, not a hoped-for one. |
| `C7 → C6` | C6's tests classify event streams produced by a config-selected run; classifying before the opt-in config exists means testing against hand-fabricated config. |
| `{C2,C3,C4,C5,C6,C7} → C8` | The Dockerfile installs the completed binary and the end-to-end loopback conformance test requires tools (C2), compaction (C3), and a working adapter/env contract (C4, C5). |
| `{C2,C3,C4,C5,C6,C7} → C9` | The benchmark protocol compares the current config against the finished opt-in harness and its transcript classification; writing it earlier risks codifying behavior that does not exist. |

**Mapping to the epic-mandated four member tickets** (the epic's DAG is binding: T1 → T2, T1 → T3, T2 → T4, T3 → T4):

- **T1 = C1** (foundation; also commits `crates/mambo-agent/docs/verified-facts/t1-facts.md` discharging Phase-0 obligations 1–2 for the lockfile/workspace-manifest area, including the exact `crates/Cargo.lock` diff per E-1).
- **T2 = C2 → C3** (tools, truncation, compaction; commits `t2-facts.md`, whose first items are the `globset` lock-entry verification and the `ignore`/`regex` fallback branch per R-1/E-2).
- **T3 = C4 → C5 → C7 → C6** (integration; commits `t3-facts.md` discharging adapter, gateway facade, transcript classifier, and config-form obligations). T3's **first committed act** is the `Harness` enum-ownership verification (E-4a) recorded in `t3-facts.md`. Immediately after its facade audit, T3 **amends C1's budget-stop mapping** in `crates/mambo-agent/**` to the verified response shape and commits the matching test fixture — this amendment is a T3 acceptance criterion and gates T4 (the heuristic mapping must not ship). Internal order is chosen so each step verifies the live file it depends on before the next step assumes it.
- **T4 = C8 → C9** (sandbox image integration, conformance, benchmark plan; commits `t4-facts.md` plus the permitted `docs/reports/MAMBO-E-06-benchmark-plan.md`). T4 verifies the offline build path first (R-5) and stops without claiming buildability it cannot substantiate; its Dockerfile text-invariant tests assert intent, not build success.

**Ordering rationale:** verification flows forward, never backward — every member that touches an unread file first commits its `file:line` facts under the permitted `crates/mambo-agent/**` path, so no ticket ever depends on a later addendum or on an operator-held artifact. C5's gateway audit precedes the config because the config may only encode behavior the facade actually supports. The end-to-end conformance test lives in `crates/mambo-agent/tests/` (where `CARGO_BIN_EXE_mambo-agent` is available) rather than `stage-runner`, keeping `cargo test --workspace` self-contained and offline. All four members are commit-only: each terminates in committed source, tests, config, Dockerfile, or documentation — no read-only members, no out-of-band approvals, and no acceptance criterion requiring an operator action. The epic's DAG permits T2 and T3 to execute in parallel after T1; the linear component order above is one valid topological order used for edge derivation, not a mandate to serialize T2 before T3.

**Estimate confidence:** T1 medium (route/flag design fixed by epic; risk in workspace-lock delta, discharged in-member per E-1), T2 medium-high (tools well-specified; `globset` verification is the only branch), T3 medium (three live files unread, R-11 breadth risk; gateway audit outcome unknown; budget-stop amendment obligation), T4 medium-low (Dockerfile offline build path unverified, R-5). Each member stays within the epic's **$4 USD** sub-envelope and the total within **$12 USD**.

```verdict
REPORT
```