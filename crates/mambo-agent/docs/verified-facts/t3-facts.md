# T3 verified facts — Harness ownership, adapter conventions, gateway facade, dashboard classifier, harness schema, and T1 CLI

**Ticket:** MAMBO-40175-03-F1 (verified facts and stage-runner adapter wiring)
**Base commit:** `c38bb51925286a8ac7dc16a3509cc93c366154bd`
**F2 amendment (MAMBO-40175-03-F2):** the facade audit recorded in §3
found the `/v1/chat/completions` route, lease-token verification, identity
gate, budget reservation, and `usage.cost` attribution already wired; F2
made only the missing pieces explicit — a shared handler response-shape
module for the auth rejection and verified budget-stop refusal, a committed
fixture pinning that verified shape, and the T1 placeholder budget-stop
mapping replaced by the verified shape. See §8 for the amendment record.
**Scope of this record:** every FR-1 fact consumed by the T3 integration
work, with exact `file:line` citations: `Harness` enum ownership (E-4a),
existing Claude/Codex env and argv convention, model-gateway
`/v1/chat/completions` route + lease-token gate + budget-stop response
shape + `usage.cost` attribution, the dashboard transcript classifier
vocabulary and seven-kind targets, the `harness.v1` schema and accepted
`[stages]` keys, the T1 `mambo-agent` CLI surface and the verified
budget-stop fixture, and the no-new-dependency lock check. Every fact
below was read from the working tree at the base commit; no fact is
assumed.

**Locked-file check:** none of this ticket's deliverable paths
(`crates/mambo-agent/docs/verified-facts/t3-facts.md`,
`crates/stage-runner/src/adapters.rs`,
`crates/stage-runner/src/execution.rs`) matches any non-comment glob in
`.lockedfiles`.

## 1. Harness enum ownership (E-4a) and live sites

**Ownership result: `Harness` is owned by the permitted path
`crates/stage-runner/src/adapters.rs:75-80`** (`pub enum Harness`), not by
`crates/orchestration/**`. Escalation E-4a is therefore **not triggered**.

| Fact | Location |
| --- | --- |
| `Harness` enum definition (`Codex` default, `Claude`) | `crates/stage-runner/src/adapters.rs:75-80` |
| `Harness::id` string serialization (`"codex"`, `"claude"`) | `crates/stage-runner/src/adapters.rs:85-90` |
| `Harness::parse` fail-closed string parsing | `crates/stage-runner/src/adapters.rs:94-102` |
| Existing round-trip tests (`harness_ids_parse_fail_closed`) | `crates/stage-runner/src/adapters.rs:1251-1260` |
| `harness.v1` registry imports the adapter enum | `crates/orchestration/src/execution/harness.rs:17` |
| Registry parses `[stages]` values through `Harness::parse` | `crates/orchestration/src/execution/harness.rs:89-97` |
| Registry serializes harness ids through `Harness::id` | `crates/orchestration/src/execution/harness.rs:116-120` |
| `ExecutionRequest.harness` (caller-selected runtime) | `crates/stage-runner/src/execution.rs:369-373` |
| Launch environment dispatch on `request.harness` | `crates/stage-runner/src/execution.rs:1441-1452` |
| Launch argv dispatch on `request.harness` | `crates/stage-runner/src/execution.rs:1742-1754` |
| `harness_selected` observability event | `crates/stage-runner/src/execution.rs:200-205, 323, 1736-1738` |
| Registry path resolution (`MAMBO_HARNESS_PATH` or `config/harness.v1.toml`) | `crates/orchestration/src/execution/wiring.rs:98-112` |
| Registry load (fail closed, absent file = empty registry) | `crates/orchestration/src/execution/wiring.rs:138-158` |
| Codex/OpenRouter compatibility gate (partial, only Codex matched) | `crates/orchestration/src/execution/wiring.rs:1824-1839` |

`Harness` has **no serde derive** in the current tree; its wire contract is
the existing `id()` / `parse()` string pair, and the `harness.v1` TOML
registry deserializes each value into a `String` before calling
`Harness::parse` (`crates/orchestration/src/execution/harness.rs:63-69,
89-97`). Adding `Harness::MamboAgent` needs only the `id`/`parse` arms in
`adapters.rs`; the registry then accepts `"mambo-agent"` unchanged.

## 2. Existing Claude/Codex adapter convention (env and argv)

All harness adapters live in `crates/stage-runner/src/adapters.rs` and use
`BTreeMap<OsString, OsString>` for the explicit container environment and
`Vec<String>` for shell-free `docker exec` argv.

| Convention | Location |
| --- | --- |
| Workspace mount point `CONTAINER_WORKSPACE = "/workspace"` | `crates/stage-runner/src/adapters.rs:37-38` |
| Codex env constructor `facade_environment(token, identity)` (base env: token + 3 identity values) | `crates/stage-runner/src/adapters.rs:118-140` |
| Codex argv constructor `codex_exec_argv` (`docker exec <container> codex exec --cd /workspace …`) | `crates/stage-runner/src/adapters.rs:151-184` |
| Codex `-c` model/base-URL overrides | `crates/model-gateway/src/wire_profile.rs:202-221` |
| Claude env constructor `claude_facade_environment` (env-only transport) | `crates/stage-runner/src/adapters.rs:197-236` |
| Claude argv constructor `claude_exec_argv` (`docker exec -w /workspace <container> claude …`) | `crates/stage-runner/src/adapters.rs:248-282` |
| Claude env constants (`ANTHROPIC_*`, kill switches) | `crates/model-gateway/src/wire_profile.rs:120-145` |
| Lease-token env var constant `TOKEN_ENV = "MAMBO_STAGE_TOKEN"` | `crates/model-gateway/src/wire_profile.rs:108-109` |
| Identity env constants (`MAMBO_REQUEST_ID`, `MAMBO_STAGE_ID`, `MAMBO_STAGE_NAME`) | `crates/model-gateway/src/wire_profile.rs:111-115` |
| Identity header constants (`x-mambo-request-id`, `x-mambo-stage-id`, `x-mambo-stage-name`) | `crates/model-gateway/src/wire_profile.rs:116-118` |
| Existing Claude launch integration test | `crates/stage-runner/tests/execution_runner.rs:971-1021` |

**Instructions transport convention:** both existing adapters pass the
whole assembled instructions string as one argv element and place an
end-of-options `--` separator before it, so leading `-` bytes (YAML
frontmatter `---`) are never parsed as flags; no shell ever interprets
the text (`crates/stage-runner/src/adapters.rs:178-182, 276-280`). The
same single-element, shell-free rule applies to
`mambo_agent_exec_argv`; because the T1 CLI takes instructions through the
`--instructions` option, the single-element form is `--instructions=<TEXT>`
(no shell, no metacharacter wrapper, leading-`-` safe).

**Token discipline:** the token travels only through the explicit
environment map (`facade_environment` at `adapters.rs:122-139` and
`claude_facade_environment` at `adapters.rs:210-231`); neither argv
constructor takes a token parameter, and existing tests assert the token
never appears in argv (`crates/stage-runner/src/adapters.rs:1086-1107,
1145-1151`).

## 3. model-gateway `/v1/chat/completions` route, lease, budget stop, and `usage.cost`

### 3.1 Route and request gate

| Fact | Location |
| --- | --- |
| `POST /v1/chat/completions` route registration | `crates/model-gateway/src/facade.rs:209-221` (route at `:220`) |
| `chat_completions` handler | `crates/model-gateway/src/facade.rs:877-1055` |
| Route is marked SUPERSEDED (E2-19) but retained | `crates/model-gateway/src/facade.rs:8-10, 877-880` |
| Bearer token extraction (`Authorization: Bearer <token>`) and 401 on missing/empty | `crates/model-gateway/src/facade.rs:886-895` |
| Lease-token verification: SHA-256 token digest compared constant-time (`ct_eq`) to each registration; unknown/revoked = 401 | `crates/model-gateway/src/facade.rs:896-912` |
| Identity gate: exactly one each of `x-mambo-request-id`, `x-mambo-stage-id`, `x-mambo-stage-name`, equal to the registration; else 403 | `crates/model-gateway/src/facade.rs:914-952` |
| Route-pin gate (only the provider matching the stage route may address the chat surface); else 403 | `crates/model-gateway/src/facade.rs:954-964` |
| Frozen wire-profile validation gate; malformed/unsupported shape = 400 | `crates/model-gateway/src/facade.rs:966-970` |
| Frozen chat request parser | `crates/model-gateway/src/wire_profile.rs:240-264, 283-312` |
| Chat parser requires `stream: true` | `crates/model-gateway/src/wire_profile.rs:252-257` |
| Chat parser rejects non-empty tool declarations | `crates/model-gateway/src/wire_profile.rs:259-264` |
| Chat parser accepts only `system`/`user`/`assistant` roles and plain-string content | `crates/model-gateway/src/wire_profile.rs:183-184, 294-306` |
| Budget admission/invocation through the admitted `GatewaySession` | `crates/model-gateway/src/facade.rs:1000-1022` |
| Success relay + request count | `crates/model-gateway/src/facade.rs:1024-1036` |
| Provider-bound request always sets `stream:true` and `stream_options.include_usage:true` | `crates/model-gateway/src/provider.rs:306-318` |
| Token accounting estimate `len().div_ceil(4)` on provider-bound bytes | `crates/model-gateway/src/facade.rs:987-997` |

**Verified compatibility gap (for the C5/C6 follow-up slice, not an F1
edit):** the existing `/v1/chat/completions` route is not yet compatible
with the C1 agent contract: it requires `stream: true` and rejects
non-empty `tools` and non-string message content, while `mambo-agent`
sends `stream: false` with tool declarations, tool-call and tool-role
messages (`crates/mambo-agent/src/gateway.rs:85-93, 163-179, 267-311`). The route exists and its lease-token gate is wired, but
the wire profile must be extended/replaced before end-to-end tool-calling
use; this is recorded here for the next T3 slice.

### 3.2 Budget-stop response shape

| Fact | Location |
| --- | --- |
| `BudgetStop` enum variants | `crates/model-gateway/src/budget.rs:12-27` |
| `StageBudget` shape (`cost_usd`, `wall_time_seconds`, `max_agent_turns`) | `crates/model-gateway/src/budget.rs:5-10` |
| Budget admission refusal (`BudgetStop::AdmissionRefused`) | `crates/model-gateway/src/budget.rs:51-75` |
| Mid-stage refusal checks (`WallTimeCapExceeded`, `TurnCapExceeded`, input/output cost) | `crates/model-gateway/src/budget.rs:77-115` |
| Chat route budget-stop branch: records `registration.budget_stop = Some(stop)` and returns **HTTP 429** with plain-text body `budget enforcement stopped invocation: {stop:?}` | `crates/model-gateway/src/facade.rs:1032-1043` (F2: calls `handler::budget_stop_response(&stop)`) |
| Shared verified response emitter (`BUDGET_STOP_STATUS`, `BUDGET_STOP_CONTENT_TYPE`, `BUDGET_STOP_BODY_PREFIX`, `budget_stop_body`, `budget_stop_response`) | `crates/model-gateway/src/handler.rs:36-71` |
| Shared existing auth-rejection responder (`AUTH_REJECTION_STATUS`, `MISSING_BEARER_BODY`, `UNKNOWN_TOKEN_BODY`, `auth_rejection`) | `crates/model-gateway/src/handler.rs:27-52` |
| Responses route has the same 429 plain-text budget-stop shape | `crates/model-gateway/src/facade.rs:633` |
| Messages route has the same 429 plain-text budget-stop shape | `crates/model-gateway/src/facade.rs:852` |

**Exact verified budget-stop response:** status `429 Too Many Requests`,
`Content-Type: text/plain; charset=utf-8`, body
`budget enforcement stopped invocation: <BudgetStop Debug>` (for example
`…: TurnCapExceeded` / `…: MidStageInputCostExceedsRemaining`). It is
**not** a JSON body and does **not** carry an `error.code` field. The body
prefix `budget enforcement stopped invocation: ` is the machine-checkable
discriminator the agent maps to `error{code:"budget_stop"}`. The verified
shape is pinned by `crates/mambo-agent/tests/fixtures/budget-stop.json` and
asserted jointly by the gateway emitter test
(`crates/model-gateway/src/handler.rs` unit tests) and the agent mapper test
(`crates/mambo-agent/tests/budget_stop_mapping.rs`).

### 3.3 `usage.cost` attribution

| Fact | Location |
| --- | --- |
| `ProviderUsage` (`input_tokens`, `cached_input_tokens`, `output_tokens`) and `ProviderResponse.reported_cost_usd` | `crates/model-gateway/src/provider.rs:16-29` |
| Chat-stream response parsing reads terminal `usage` and optional `usage.cost` | `crates/model-gateway/src/provider.rs:355-400` |
| `reported_cost` validates `usage.cost` is finite and non-negative | `crates/model-gateway/src/provider.rs:402-410` |
| `parse_usage` maps `prompt_tokens`, `completion_tokens`, `prompt_tokens_details.cached_tokens` | `crates/model-gateway/src/provider.rs:625-645` |
| Cost resolution: OpenRouter routes require provider-reported `usage.cost`; other routes compute from the routing price card | `crates/model-gateway/src/lib.rs:995-1009` |
| Price-card calculation (`uncached*input + cached*cached_input + output*output`) | `crates/model-gateway/src/lib.rs:979-993` |
| Per-invocation attribution row records `cost_usd: Some(cost_usd)` and `Accounting::GatewayMetered` | `crates/model-gateway/src/lib.rs:418-443` |
| Attributed spend is recorded against the budget session and reconciled to the daily ledger | `crates/model-gateway/src/lib.rs:693-710` |
| Chat SSE terminal event carries usage fields but no `cost` field | `crates/model-gateway/src/facade.rs:1057-1073` |

So `usage.cost` attribution is gateway-side (`ModelInvocation.cost_usd` and
the attribution store) and begins from the upstream provider's
`usage.cost`; the agent-facing SSE response exposes token usage only.

### 3.4 T1 budget-stop placeholder (amended by F2)

| Fact | Location |
| --- | --- |
| T1 placeholder heuristic (HTTP 402, budget-marked JSON body) — **removed by F2** | `crates/mambo-agent/src/gateway.rs` (no `body_marks_budget_stop` remains) |
| Verified mapping: HTTP 429 + body prefix `budget enforcement stopped invocation: ` + non-empty variant => `budget_stop` | `crates/mambo-agent/src/budget_stop.rs:17-34` |
| Gateway client applies the verified mapping to non-2xx responses | `crates/mambo-agent/src/gateway.rs:132-138` |
| Shared verified fixture (replaces `budget-stop-placeholder.json`/`.NOTE.md`) | `crates/mambo-agent/tests/fixtures/budget-stop.json:1-5` |
| Agent mapper process test (`error.code == "budget_stop"`, non-zero exit) | `crates/mambo-agent/tests/budget_stop_mapping.rs` |
| Loopback test consuming the verified fixture | `crates/mambo-agent/tests/loopback_protocol.rs:22, 570-588` |

F2 replaced the T1 placeholder heuristic and deleted the placeholder
fixture and its amendment note. Only the verified 429 plain-text shape maps
to `budget_stop`; HTTP 402, JSON budget-marked bodies, and other 429 shapes
map to `protocol`.

## 4. Dashboard transcript classifier vocabulary and 7-kind targets

The dashboard classifier has **no Rust enum**: the category is the
`&'static str` `TranscriptLine.kind` with an existing eight-value
vocabulary (`text`, `think`, `tool`, `result`, `error`, `meta`,
`milestone`, `raw`), documented at
`crates/dashboard/src/transcript.rs:483-492`.

| Fact | Location |
| --- | --- |
| Classifier entry point `classify_line` (pure, infallible) | `crates/dashboard/src/transcript.rs:624-807` |
| Recognized JSON object with no specific branch falls through to `meta` | `crates/dashboard/src/transcript.rs:779-795` |
| Claude assistant branch (expects `message.content[]`) | `crates/dashboard/src/transcript.rs:651-680` |
| Claude tool-result branch (result/error kinds) | `crates/dashboard/src/transcript.rs:681-707` |
| Claude result milestone/error branch | `crates/dashboard/src/transcript.rs:708-734` |
| Existing category values rendered as CSS classes | `crates/dashboard/src/transcript.rs:483-492` |
| Page classifier consumes the same classifier | `crates/dashboard/src/transcript.rs:449-476` |
| Agent event type tags (all seven kinds) | `crates/mambo-agent/src/events.rs:101-110` |
| Agent event payloads | `crates/mambo-agent/src/events.rs:17-89, 114-188` |

**Current behavior:** the `mambo-agent` lines are valid JSON objects whose
`type` values (`session_start`, `assistant`, `tool_call`, `tool_result`,
`compaction`, `session_end`, `error`) do not match the Claude/Codex
branches (the `assistant` key path `/message/content` is absent from
`mambo-agent`'s flat `assistant` event), so all seven currently reach the
`lines.is_empty()` fallback and render as `meta` with the `type` label
(`transcript.rs:779-795`). No `mambo-agent` branch exists yet (classifier
implementation is a later T3 slice).

**Seven-kind targets (all categories already exist):**

| `mambo-agent` type | Target category | Target exists? |
| --- | --- | --- |
| `session_start` | `milestone` | yes (`transcript.rs:486-489`, 708-733) |
| `assistant` | `text` | yes (`transcript.rs:486-489`, 659-662) |
| `tool_call` | `tool` | yes (`transcript.rs:486-489`, 612-620) |
| `tool_result` | `result` | yes (`transcript.rs:486-489`, 696-699) |
| `compaction` | `meta` | yes (`transcript.rs:486-489`, 779-795) |
| `session_end` | `milestone` | yes (`transcript.rs:486-489`, 708-733) |
| `error` | `error` | yes (`transcript.rs:486-489`, 690-698) |

`session_start` is the one kind omitted from the epic's six-kind mapping;
it maps to the existing `milestone` category (matching `session_end`), so
no R-10 fallback deviation is required for the seven kinds. The generic
`meta` fallback remains the classifier's existing catch-all for unknown
valid JSON objects.

## 5. `harness.v1` schema and accepted `[stages]` keys

| Fact | Location |
| --- | --- |
| `HARNESS_VERSION = "harness.v1"` | `crates/orchestration/src/execution/harness.rs:19` |
| `PROBABILISTIC_STAGES = ["code", "review", "fix"]` | `crates/orchestration/src/execution/harness.rs:21-23` |
| `RegistryFile` struct with `version: String`, `stages: BTreeMap<String,String>` | `crates/orchestration/src/execution/harness.rs:63-69` |
| `deny_unknown_fields` on the registry root | `crates/orchestration/src/execution/harness.rs:63-65` |
| Unknown version refused | `crates/orchestration/src/execution/harness.rs:85-87` |
| Unknown stage key refused (only `code`/`review`/`fix`) | `crates/orchestration/src/execution/harness.rs:89-92` |
| Unknown harness value refused via `Harness::parse` | `crates/orchestration/src/execution/harness.rs:93-96` |
| Absent stage resolves to Codex default | `crates/orchestration/src/execution/harness.rs:102-107` |
| Shipped `config/harness.v1.toml`: `version = "harness.v1"`, `[stages]`, `code = "claude"`, `fix = "claude"`, `review` commented | `config/harness.v1.toml:12-22` |
| Companion OpenRouter registry shape (must remain untouched) | `config/harness.openrouter.toml:14-19` |
| `HarnessError::UnknownHarness` message still names only codex/claude (outside F1 paths) | `crates/orchestration/src/execution/harness.rs:52-56` |

`harness.v1` accepts exactly the two top-level keys `version` (required)
and `stages` (optional table), with only the three probabilistic stage
keys; a new `config/harness.mambo-agent.toml` must use that same shape and
the new `"mambo-agent"` value.

## 6. T1 `mambo-agent` CLI surface and budget-stop fixture

### 6.1 CLI and env surface (verified from T1)

| Fact | Location |
| --- | --- |
| Lease token env `MAMBO_STAGE_TOKEN` | `crates/mambo-agent/src/config.rs:22` |
| Gateway base URL env `MAMBO_GATEWAY_BASE_URL` | `crates/mambo-agent/src/config.rs:24` |
| Model env `MAMBO_MODEL` | `crates/mambo-agent/src/config.rs:26` |
| Identity envs `MAMBO_REQUEST_ID`, `MAMBO_STAGE_ID`, `MAMBO_STAGE_NAME` | `crates/mambo-agent/src/config.rs:28-32` |
| Default `max_turns = 120` | `crates/mambo-agent/src/config.rs:35, 54-55` |
| Default `max_tool_output_bytes = 16384` | `crates/mambo-agent/src/config.rs:37, 60-61` |
| Default `compaction_threshold_pct = 75` | `crates/mambo-agent/src/config.rs:39, 63-64` |
| Default `command_timeout_seconds = 300` | `crates/mambo-agent/src/config.rs:41, 66-67` |
| Default `request_timeout_seconds = 120` | `crates/mambo-agent/src/config.rs:43, 69-70` |
| Required `--max-context-tokens` (no default) | `crates/mambo-agent/src/config.rs:56-58` |
| Optional `--model` flag | `crates/mambo-agent/src/config.rs:71-73` |
| Required `--workspace <DIR>` | `crates/mambo-agent/src/config.rs:74-76` |
| `--instructions <TEXT>` inline instructions | `crates/mambo-agent/src/config.rs:77-79` |
| `--instructions-file <PATH>` file instructions | `crates/mambo-agent/src/config.rs:80-82` |
| `--version` declared on the clap command | `crates/mambo-agent/src/config.rs:47-51`; test `crates/mambo-agent/tests/cli.rs:61-75` |
| Instructions source resolution: exactly one of inline/file; no stdin variant | `crates/mambo-agent/src/config.rs:329-367` |
| Env resolution into `AgentConfig` | `crates/mambo-agent/src/config.rs:100-113` |
| Process entry point resolves CLI/env before any session | `crates/mambo-agent/src/main.rs:26-45` |
| Process-level CLI test fixture env names | `crates/mambo-agent/tests/cli.rs:21-35` |
| Loopback test argv/env invocation | `crates/mambo-agent/tests/loopback_protocol.rs:220-235` |

**Verified instructions transport:** T1 implements `--instructions <TEXT>`
and `--instructions-file <PATH>` (mutually exclusive; one is required);
**there is no stdin instructions path** in the T1 implementation. The
adapter therefore transports the already-assembled instructions inline as
one shell-free argv element using the `--instructions=<TEXT>` form; it
never writes a credential or instructions through a shell and never uses
a `sh -c` wrapper.

**CLI flags verified present for adapter wiring:** `--workspace`,
`--max-turns`, `--max-context-tokens`, `--max-tool-output-bytes`,
`--compaction-threshold-pct`, `--command-timeout-seconds`,
`--request-timeout-seconds`, `--instructions`. The T1 runtime defaults for
the optional flags are the values in the table above; passing them
explicitly keeps the stage launch contract visible and pinned to the
verified T1 surface.

### 6.2 Budget-stop fixture (amended by F2)

- Fixture: `crates/mambo-agent/tests/fixtures/budget-stop.json:1-5`
  (`{"status":429,"content_type":"text/plain; charset=utf-8","body":"budget enforcement stopped invocation: TurnCapExceeded"}`).
- The placeholder fixture and its amendment note were deleted by F2.
- Consumed by `crates/mambo-agent/tests/budget_stop_mapping.rs` and
  `crates/mambo-agent/tests/loopback_protocol.rs:22, 570-588`; the verified
  mapping code is `crates/mambo-agent/src/budget_stop.rs` and
  `crates/mambo-agent/src/gateway.rs:132-138`.

The verified facade response is the 429 plain-text shape in §3.2; the
amendment required after the facade audit is complete, and the placeholder
mapping no longer ships.

## 7. No-new-dependency lock check

Baseline files at the base commit:

- `crates/Cargo.lock` SHA-256:
  `bcf5b958e506cd21d2627aa5f148997364d20c21d216ec000ec874106cf7c599`
  (445 `[[package]]` entries).
- `crates/Cargo.toml` SHA-256:
  `89234907a5d37f94c1610fd66ac186c52920d370e2c25aeced0ef0f915973fd9`.

The local `mambo-agent` entry contains only already-locked dependencies
(`clap`, `globset`, `regex`, `reqwest 0.12.28`, `serde`, `serde_json`,
`tokio`) at `crates/Cargo.lock:1871-1882`; the `stage-runner` entry is
`crates/Cargo.lock:3465-3482`. F1 adds no dependency to any `Cargo.toml`
and makes no `crates/Cargo.lock` change (`git diff -- crates/Cargo.toml
crates/Cargo.lock` is empty). The adapter and execution wiring use only
`std`, existing `model-gateway` types, and the existing
`stage_runner::adapters` surface. **No new external or direct dependency
is introduced.**

## 8. Summary of facts consumed by F1 implementation

- `Harness` enum lives in the permitted `crates/stage-runner/src/adapters.rs`
  (`:75-103`); add `MamboAgent` with wire id `"mambo-agent"`.
- Env map type is `BTreeMap<OsString, OsString>`; token env is
  `wire_profile::TOKEN_ENV` (`"MAMBO_STAGE_TOKEN"`); identity envs and
  header names are the `wire_profile` constants (`:108-118`).
- The lease `base_url` carries the Codex-shaped `/v1` suffix and must be
  reduced to its origin for consumers that append `/v1/...` themselves
  (same convention as `claude_facade_environment` at
  `adapters.rs:203-209`).
- T1 requires `MAMBO_GATEWAY_BASE_URL`, `MAMBO_STAGE_TOKEN`, `MAMBO_MODEL`,
  `MAMBO_REQUEST_ID`, `MAMBO_STAGE_ID`, `MAMBO_STAGE_NAME`
  (`crates/mambo-agent/src/config.rs:22-32`).
- T1's `--instructions` option is the verified inline instructions
  transport; the options `--workspace`, `--max-turns`,
  `--max-context-tokens`, and the runtime-default flags are all present in
  `crates/mambo-agent/src/config.rs:52-83`.
- Per-model context defaults required by this slice: both named open-weight
  models resolve to `128000`, every other model resolves to `100000`.

## 8. F2 amendment record (MAMBO-40175-03-F2)

Facade audit outcome: `/v1/chat/completions` already carried the frozen
chat route, lease-token gate (401 `missing bearer token` /
`token is not registered`), identity gate, budget admission/reservation,
budget-stop refusal, and post-call `usage.cost` attribution through
`GatewaySession::invoke_with_transport_retry` and the daily ledger. F2 wired
only the missing pieces additively:

| F2 fact | Location |
| --- | --- |
| Shared lease auth-rejection status/body constants and responder | `crates/model-gateway/src/handler.rs:27-52` |
| Shared verified budget-stop status/content-type/body discriminator and emitter | `crates/model-gateway/src/handler.rs:36-71` |
| Facade chat route uses the shared auth rejection and budget-stop emitter | `crates/model-gateway/src/facade.rs:889, 906, 917, 1042` |
| Chat route lease verification / budget stop / `usage.cost` agent-contract tests | `crates/model-gateway/tests/chat_completions_agent_contract.rs` |
| Verified fixture (gateway emitter test + agent mapper test) | `crates/mambo-agent/tests/fixtures/budget-stop.json:1-5` |
| Agent verified mapping module | `crates/mambo-agent/src/budget_stop.rs:17-34` |
| Agent mapper process test | `crates/mambo-agent/tests/budget_stop_mapping.rs` |
| Ledger exact-scale USD reconciliation unit test | `crates/model-gateway/src/ledger.rs` (`reconcile_keeps_a_sub_cent_reported_cost_at_its_exact_usd_scale`) |

No dependency was added (`crates/Cargo.toml` and `crates/Cargo.lock`
unchanged). A successful OpenRouter chat call settles the provider-reported
`usage.cost` verbatim in USD into the attribution row and the daily ledger's
attributed spend (releasing the matching reservation slice); the verified
chat budget-stop is HTTP 429, `text/plain; charset=utf-8`, body
`budget enforcement stopped invocation: <BudgetStop Debug>`.
