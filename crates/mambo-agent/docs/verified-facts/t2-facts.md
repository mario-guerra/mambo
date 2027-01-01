# T2 verified facts — shared tool core, lock verification, and advisory decisions

**Ticket:** MAMBO-40175-02-F1 (verified facts and shared tool core for MAMBO-40175-02)
**Base commit:** `efde9388c6eca4441970227078b61129132e3aad`
**Scope of this record:** every T1 symbol consumed by T2 with exact `file:line`
citations, the `globset` lock verification and pinned version, the exact
`crates/Cargo.lock` diff produced by the F1 dependency declaration, the fixed
constants of the shared tool core, the `run_command` environment allow/deny
list, and the advisory-4/6/1 decisions. Every fact below was read from the
working tree at the base commit; no fact is assumed.

**Locked-file check:** none of the F1 deliverable paths
(`crates/mambo-agent/docs/verified-facts/t2-facts.md`,
`crates/mambo-agent/Cargo.toml`, `crates/Cargo.lock`,
`crates/mambo-agent/src/tools/mod.rs`, `crates/mambo-agent/tests/tool_core.rs`)
matches any `.lockedfiles` glob.

## 1. Consumed T1 symbols (`file:line` citations)

Line numbers are from the base commit `efde9388c6eca4441970227078b61129132e3aad`.
`crates/mambo-agent/src/tools.rs` (T1) is relocated without content change to
`crates/mambo-agent/src/tools/mod.rs` by F1; the T1 symbols below are cited in
the T1 baseline file.

### T1TurnLoopDispatch — existing T1 tool-call dispatch hook

| Symbol | Location |
| --- | --- |
| `ToolResultPayload` (call_id, ok, content, bytes, truncated) | `crates/mambo-agent/src/tools.rs:11-29` |
| `ToolDispatcher` trait | `crates/mambo-agent/src/tools.rs:46-50` |
| `ToolDispatcher::dispatch` | `crates/mambo-agent/src/tools.rs:49` |
| `UnavailableToolDispatcher` (T1 default) | `crates/mambo-agent/src/tools.rs:55-68` |
| T1 turn loop iterating assistant `tool_calls` | `crates/mambo-agent/src/protocol.rs:160` |
| T1 turn loop calling `self.dispatcher.dispatch(call)` | `crates/mambo-agent/src/protocol.rs:185` |
| T1 tool-result event emitted from dispatch result | `crates/mambo-agent/src/protocol.rs:187-193` |
| T1 tool message appended to prompt history | `crates/mambo-agent/src/protocol.rs:194-197` |
| Public re-export of T1 dispatch seam | `crates/mambo-agent/src/lib.rs:30` |

The T2 `ToolRegistry` implements `ToolDispatcher` and is therefore invoked by
the unchanged T1 turn loop through `protocol.rs:185`.

### T1EventEmitter — existing JSONL event emitter

| Symbol | Location |
| --- | --- |
| `Event` enum | `crates/mambo-agent/src/events.rs:17` |
| `Event::ToolCall` | `crates/mambo-agent/src/events.rs:37-46` |
| `Event::ToolResult` | `crates/mambo-agent/src/events.rs:48-59` |
| `Event::Compaction` (carries `turn`, `epoch`, `before_tokens`, `after_tokens`, `kept_turns`) | `crates/mambo-agent/src/events.rs:61-79` |
| `Event::Error` | `crates/mambo-agent/src/events.rs:83-88` |
| `Event::type_name` wire tags (`tool_call`, `tool_result`, `compaction`, `error`) | `crates/mambo-agent/src/events.rs:101-110` |
| `EventSink` trait | `crates/mambo-agent/src/events.rs:292-295` |
| `JsonlEventSink` (one compact JSON line + flush) | `crates/mambo-agent/src/events.rs:300-323` |

### T1PrefixEpochReset — prompt-prefix epoch reset

**Verified gap:** T1 ships **no** prompt-prefix epoch-reset API. `PromptPrefix`
(`crates/mambo-agent/src/prompt.rs:137`) has no epoch field and exposes only
`new` (`prompt.rs:150`), `append_message` (`prompt.rs:164`), `prefix_bytes`
(`prompt.rs:171`), `history_entry_bytes` (`prompt.rs:182`), and `to_request`
(`prompt.rs:189`). The `epoch` field exists only on the `Event::Compaction`
payload (`crates/mambo-agent/src/events.rs:61-70`). Therefore the compaction
stage must add the prefix epoch-reset API to `prompt.rs` before using it; F1
does not claim or fabricate this T1 seam (out of F1 deliverable paths).

### T1Redaction — existing redaction entry point

| Symbol | Location |
| --- | --- |
| `Redactor` struct | `crates/mambo-agent/src/redaction.rs:15-17` |
| `Redactor::new` | `crates/mambo-agent/src/redaction.rs:22-24` |
| `Redactor::redact` (exact-substring replacement with `[REDACTED]`) | `crates/mambo-agent/src/redaction.rs:31-37` |
| `Redactor::redact_value` | `crates/mambo-agent/src/redaction.rs:41` |
| `AgentError::redacted` | `crates/mambo-agent/src/error.rs:67-70` |

T1's turn loop already redacts tool-call arguments and tool result content
before emitting events and appending history (`protocol.rs:113-118`,
`protocol.rs:186-188`); T2 tool error messages are therefore redacted at the
existing boundary.

### T1ConfigFields — existing config for caps and timeout

| Symbol | Location |
| --- | --- |
| `DEFAULT_MAX_TURNS = 120` | `crates/mambo-agent/src/config.rs:35` |
| `DEFAULT_MAX_TOOL_OUTPUT_BYTES = 16_384` | `crates/mambo-agent/src/config.rs:37` |
| `DEFAULT_COMPACTION_THRESHOLD_PCT = 75` | `crates/mambo-agent/src/config.rs:39` |
| `DEFAULT_COMMAND_TIMEOUT_SECONDS = 300` | `crates/mambo-agent/src/config.rs:41` |
| `Cli::max_context_tokens` | `crates/mambo-agent/src/config.rs:58` |
| `Cli::max_tool_output_bytes` | `crates/mambo-agent/src/config.rs:61` |
| `Cli::compaction_threshold_pct` | `crates/mambo-agent/src/config.rs:64` |
| `Cli::command_timeout_seconds` | `crates/mambo-agent/src/config.rs:67` |
| `Cli::workspace` | `crates/mambo-agent/src/config.rs:76` |
| `AgentConfig::max_turns` | `crates/mambo-agent/src/config.rs:147` |
| `AgentConfig::max_context_tokens` | `crates/mambo-agent/src/config.rs:149` |
| `AgentConfig::max_tool_output_bytes` | `crates/mambo-agent/src/config.rs:151` |
| `AgentConfig::compaction_threshold_pct` | `crates/mambo-agent/src/config.rs:153` |
| `AgentConfig::command_timeout_seconds` | `crates/mambo-agent/src/config.rs:155` |
| `AgentConfig::workspace` | `crates/mambo-agent/src/config.rs:159` |
| `AgentConfig` struct | `crates/mambo-agent/src/config.rs:137` |

### LockedCrates — existing `crates/Cargo.lock` entries

| Crate | Pinned version | Location at base commit |
| --- | --- | --- |
| `globset` | `0.4.21` | `crates/Cargo.lock:1255-1263` (checksum `f98b0d85522dc0a824cfebbc9594ff4a9b289c568bea0370319dfbdf20ccdd2d`) |
| `ignore` | `0.4.25` | `crates/Cargo.lock:1607-1622` |
| `regex` | `1.13.1` | `crates/Cargo.lock:2789-2798` (shifts to `:2790` after the F1 edge insertion below) |

## 2. `globset` lock verification

- **Presence:** `globset` **is present** in `crates/Cargo.lock`
  (`crates/Cargo.lock:1255`), version **`0.4.21`**, source
  `registry+https://github.com/rust-lang/crates.io-index`.
- **Decision (present branch):** declare `globset = "0.4.21"` in
  `crates/mambo-agent/Cargo.toml` at that exact lock-pinned version. No new
  package entry is added to `crates/Cargo.lock`; only the existing local
  `mambo-agent` package entry gains a `"globset"` dependency edge.
- **Fallback branch (not taken):** the `ignore` + `regex` fallback and the
  reduced `list_files` capability are **not** activated; `list_files` keeps
  full glob matching via `globset`. F1 consumes `globset` through the shared
  `compile_glob_matcher` helper, which rejects malformed glob patterns with a
  structured `invalid_arguments` tool error.

## 3. Exact `crates/Cargo.lock` diff

The F1 code commit adds exactly the `globset` dependency edge under the
existing local `mambo-agent` package entry:

```diff
diff --git a/crates/Cargo.lock b/crates/Cargo.lock
index b80e37cd..08828a7d 100644
--- a/crates/Cargo.lock
+++ b/crates/Cargo.lock
@@ -1873,6 +1873,7 @@ name = "mambo-agent"
 version = "0.1.0"
 dependencies = [
  "clap",
+ "globset",
  "reqwest 0.12.28",
  "serde",
  "serde_json",
```

`LOCK_DIFF_CONFINED: true`

Why true: the delta is one added dependency line inside the existing local
`mambo-agent` package entry (`crates/Cargo.lock:1872`); it adds no external
package entry, version change, checksum change, or edge under any other
package. `globset 0.4.21` was already locked. The matching
`crates/mambo-agent/Cargo.toml` diff is one dependency line
(`globset = "0.4.21"`) under `[dependencies]`.

## 4. Fixed constants (shared tool core)

All constants below are defined in `crates/mambo-agent/src/tools/mod.rs`.

| Constant | Value |
| --- | --- |
| `T2_TOOL_NAMES` | `["read_file", "edit_file", "write_file", "search_files", "list_files", "run_command"]` |
| `PATH_OUTSIDE_WORKSPACE_CODE` | `"path_outside_workspace"` |
| `INVALID_ARGUMENTS_CODE` | `"invalid_arguments"` |
| `UNKNOWN_TOOL_CODE` | `"unknown_tool"` |
| `WORKSPACE_INVALID_CODE` | `"workspace_invalid"` |
| `NOT_FOUND_CODE` | `"not_found"` |
| `IO_ERROR_CODE` | `"io_error"` |
| `INVALID_TOOL_NAME_CODE` | `"invalid_tool_name"` |
| `DUPLICATE_TOOL_CODE` | `"duplicate_tool"` |
| `TOOL_ERROR_MESSAGE_MAX_BYTES` | `4096` |
| `KEEP_RECENT_TURNS` | `2` |
| `READ_FILE_MAX_LINES` | `2000` |
| `SEARCH_FILES_MAX_MATCHES` | `200` |
| `SEARCH_FILES_MAX_LINE_BYTES` | `512` |
| `LIST_FILES_MAX_ENTRIES` | `500` |

Truncation contract (`truncate_head_tail(text, max_bytes)`):

- If `text.len() <= max_bytes`, return `text` unchanged.
- Otherwise split the remaining budget into head
  (`floor(budget / 2)` bytes) and tail (`ceil(budget / 2)` bytes), adjust
  each end to a UTF-8 character boundary, and insert the exact marker
  `[truncated N bytes]` where `N = original byte length - (head bytes + tail
  bytes)` is the exact number of omitted bytes.
- The total returned length never exceeds `max_bytes` whenever the marker
  fits; the marker length is bounded by the digit count of `text.len()`
  before the head/tail budget is split, so the returned string stays within
  the cap.
- For degenerate caps smaller than the shortest marker (`[truncated 1 bytes]`
  is 21 bytes), return the longest UTF-8 prefix that fits in `max_bytes` with
  no marker; the length cap is still never exceeded.

Workspace containment contract (`WorkspaceContainment`):

- The workspace root is canonicalized once at construction
  (`std::fs::canonicalize`); a missing or non-directory root is rejected with
  `workspace_invalid`.
- Paths are lexically normalized (resolving `.` and `..`) and must remain
  under the canonical root; `..` escapes and absolute paths outside the root
  are rejected with `path_outside_workspace`.
- Existing paths are canonicalized and rejected with
  `path_outside_workspace` when the canonical target escapes the root
  (symlink escape).
- Create paths walk each existing component from the root; any symlink
  component is canonicalized and rejected with `path_outside_workspace` when
  it escapes the root, and any dangling symlink (canonicalize returns
  `NotFound`) is rejected fail-closed with `path_outside_workspace`.
- Missing non-symlink paths return `not_found` (existing-path resolution) or
  are returned lexically inside the root (create-path resolution).

## 5. `run_command` environment allow/deny list

`run_command` runs shell-free with `argv[]`, cwd at the canonical workspace
root, and default timeout `300` seconds (`config.rs:41`). It never inherits
the process environment wholesale. The policy is an allow list with deny
patterns that take precedence.

`RUN_COMMAND_ENV_ALLOW` (exact variable names):

`PATH`, `HOME`, `TMPDIR`, `TMP`, `TEMP`, `LANG`, `LC_ALL`, `LC_CTYPE`,
`TERM`, `USER`, `LOGNAME`, `CARGO_HOME`, `RUSTUP_HOME`,
`RUSTUP_TOOLCHAIN`, `CARGO_NET_OFFLINE`, `XDG_CACHE_HOME`,
`XDG_CONFIG_HOME`

`RUN_COMMAND_ENV_DENY_PATTERNS` (evaluated case-insensitively, deny wins even
if a name also matches the allow list):

`MAMBO_*`, `*TOKEN*`, `*SECRET*`, `*PASSWORD*`, `*PASSWD*`, `*API_KEY*`,
`*PRIVATE_KEY*`, `*CREDENTIAL*`, `AWS_*`, `OPENAI_*`, `ANTHROPIC_*`,
`OPENROUTER_*`, `GITHUB_*`, `GH_*`

In particular `MAMBO_STAGE_TOKEN` (`config.rs:22`) can never reach a child
process.

## 6. Advisory decisions (advisory 4, 6, 1)

### Advisory 4 — `read_file` range clipping vs `range_out_of_bounds`

**Decision:** 1-based inclusive line ranges. Invalid requests fail with the
structured tool error code `range_out_of_bounds`; valid requests that exceed
the file tail are clipped, never an error.

- `start_line == 0`, `end_line == 0`, `end_line < start_line`, or
  `start_line > total_lines` (including a non-empty request on an empty file)
  → `range_out_of_bounds` tool error.
- Missing `start_line` defaults to `1`; missing `end_line` defaults to the
  last line of the file.
- `end_line > total_lines` → clip to `total_lines` (the output header notes
  the clipped range).
- The span is capped at `READ_FILE_MAX_LINES = 2000`; a longer valid span is
  clipped at `start_line + 2000 - 1` rather than rejected.

Rationale: a request that cannot return any line is a caller error the model
must correct; an end line past EOF is an ordinary off-by-one from reading a
file that changed, so clipping keeps the tool recoverable.

### Advisory 6 — definition of "turn" for `KEEP_RECENT_TURNS` / `kept_turns`

**Decision:** a **turn** is one assistant message plus every immediately
following `tool` message answering that assistant message's `tool_calls`
(i.e. one `Event::Assistant` and its contiguous tool results). The system
prompt and original task instructions are not turns.

`KEEP_RECENT_TURNS = 2`: compaction preserves the most recent two complete
turns verbatim after the pinned state block. The `compaction` event's
`kept_turns` field (`events.rs:61-70`) is the count of preserved assistant
turns (0..=2), not the count of messages.

### Advisory 1 — post-compaction re-trigger steady-state

**Decision:** compaction fires at most once per assistant turn and only on a
new-growth boundary. The deterministic estimator is checked before each
gateway request; when it exceeds `75%` of `--max-context-tokens`
(`config.rs:39`, `config.rs:153`) and the message ledger has grown since the
last compaction, compaction runs, rewrites older turns into the pinned state
block, increments the cache epoch, emits `Event::Compaction`, and the session
proceeds to the gateway request. If the post-compaction estimate is still
above the threshold, the session does **not** compact again in a loop: the
next compaction can only fire after at least one new message is appended
(growth guard). This is the steady state: one compaction per growth step,
monotone epoch increments, and no compaction loop without progress.

## 7. F4 deterministic automatic compaction facts

**Ticket:** MAMBO-40175-02-F4 (deterministic automatic compaction slice of
MAMBO-40175-02). Every fact below was read from the working tree after the F4
implementation; no fact is assumed.

**Locked-file check:** none of the F4 deliverable paths
(`crates/mambo-agent/src/compaction.rs`, `crates/mambo-agent/src/ledger.rs`,
`crates/mambo-agent/tests/compaction.rs`,
`crates/mambo-agent/docs/verified-facts/t2-facts.md`) nor the supporting
integration edits (`crates/mambo-agent/src/prompt.rs`,
`crates/mambo-agent/src/protocol.rs`, `crates/mambo-agent/src/lib.rs`) matches
any `.lockedfiles` glob.

### Estimator calibration constants

- Bytes per token: `ESTIMATOR_BYTES_PER_TOKEN = 3`
  (`crates/mambo-agent/src/compaction.rs:23`).
- Per-message overhead: `ESTIMATOR_MESSAGE_OVERHEAD_TOKENS = 8`
  (`crates/mambo-agent/src/compaction.rs:25`).
- Formula (`TokenEstimator::estimated_tokens`,
  `crates/mambo-agent/src/compaction.rs:46`):
  `estimated_tokens = ceil(total_utf8_bytes / 3) + 8 * message_count`, with
  ceiling division and saturating arithmetic.
- `total_utf8_bytes` is the sum of canonical UTF-8 JSON bytes
  (`Message::canonical_bytes`) of the outbound messages: the system prompt
  message, the task-instructions message, and every appended history message.
  `message_count` counts those same messages, so the two fixed prefix messages
  are included and every history entry adds one message.
- A real tokenizer is not in the lockfile set; this byte heuristic is the
  documented estimator contract from architecture §C5.

### Trigger boundary constants

- Default threshold percentage: `COMPACTION_THRESHOLD_PCT = 75`
  (`crates/mambo-agent/src/compaction.rs:27`); `--compaction-threshold-pct`
  defaults to the same `75` (`config.rs:39`, `config.rs:153`) and
  `CompactionTrigger::from_config` feeds it to the trigger.
- Threshold: `threshold_tokens = (max_context_tokens * threshold_pct) / 100`
  with integer floor and widened `u128` multiplication
  (`crates/mambo-agent/src/compaction.rs:130`).
- Strict comparison: `should_trigger(estimated_tokens)` is
  `estimated_tokens > threshold_tokens`
  (`crates/mambo-agent/src/compaction.rs:137`). Exactly 75% does not trigger;
  `(100_000 * 75) / 100 = 75_000`, so `75_000` is false and `75_001` is true.

### Compaction and pinned-state constants

| Constant | Value | Location |
| --- | --- | --- |
| `PINNED_STATE_MARKER` | `"[pinned-state]"` | `compaction.rs:29` |
| `PINNED_STATE_RECENT_COMMAND_LIMIT` | `5` | `compaction.rs:31` |
| `PINNED_STATE_PREVIEW_BYTES` | `512` | `compaction.rs:33` |
| `PINNED_STATE_MAX_COMMAND_ARGS` | `32` | `compaction.rs:35` |
| `KEEP_RECENT_TURNS` | `2` | `tools/mod.rs:67` |

- A turn is one assistant message plus every immediately following contiguous
  tool message (advisory 6). Compaction keeps the most recent
  `KEEP_RECENT_TURNS` turns verbatim; if the post-compaction estimate is still
  above the threshold it drops older kept turns one at a time down to a
  minimum of one recent turn, and only keeps `0` turns when the history has no
  assistant turn at all.
- `PinnedStateBlock::from_ledger` (`compaction.rs:164`) projects, in fixed
  field order: `epoch`, `kept_turns`, `modified_files` (sorted, deduplicated
  successful `edit_file`/`write_file` paths), `recent_commands` (up to the last
  five `run_command` outcomes in call order), and `last_assistant_statement`.
  Every preview is bounded through the T2.1 `truncate_head_tail` truncation
  function (`PINNED_STATE_PREVIEW_BYTES = 512`), and argv beyond 32 entries is
  elided. Rendering (`compaction.rs:202`) is the marker plus compact JSON with
  fixed field order; no model-generated summary or gateway call is involved.
- `ToolLedger` (`ledger.rs:105`) is per-session and in-memory; each tool call
  appends a `ToolLedgerEntry` carrying the redacted call id, tool name, parsed
  arguments, and the T2.1 `ToolResultEnvelope` parsed from the dispatch payload
  (plain T1 content is wrapped as success/failure so every entry has a
  structured envelope).
- New cache epoch: `PromptPrefix` starts at epoch `0` and exposes
  `open_new_cache_epoch` (`prompt.rs:214`), which replaces the history with
  the pinned state block plus kept turns and increments the epoch monotonically.
  `CompactionOutcome::event` (`compaction.rs:236`) emits `Event::Compaction`
  with the exact `before_tokens`, `after_tokens`, `kept_turns`, and `epoch`.
  The protocol loop checks compaction before each gateway request
  (`protocol.rs:116`) and emits the event through the T1 event sink; no extra
  gateway request is made.
- Post-compaction steady state (advisory 1): `CompactionController::maybe_compact`
  (`compaction.rs:277`) requires both `estimated_tokens > threshold` and a
  history length greater than the length recorded at the last compaction. After
  a compaction it proceeds directly to the gateway request; another compaction
  can only fire after at least one new message is appended. Epochs are
  monotone and no compaction loop without progress is possible.

### Compaction boundary and behavior tests

All committed in `crates/mambo-agent/tests/compaction.rs`:

- `token_estimator_matches_ceil_bytes_and_message_overhead` (`:91`) – formula
  at 0/1/2/3/4 bytes, message overhead, canonical message bytes.
- `compaction_trigger_is_strictly_above_the_75_percent_boundary` (`:132`) –
  `75_000` false / `75_001` true at `max_context_tokens = 100_000`, integer
  floor case (`101` → `75`), custom percentage, clamp to 100.
- `ledger_records_structured_envelopes_and_redacts_secrets` (`:156`) –
  structured `ToolResultEnvelope` recording, plain-content envelope wrapping,
  and redaction of secrets out of ledger entries and pinned state.
- `pinned_state_block_is_deterministic_sorted_and_bounded` (`:214`) – identical
  snapshot yields identical block/render, sorted dedup modified files, failed
  edits excluded, recent-command limit/order, truncation marker, fixed field
  set with no summary field.
- `compaction_preserves_prefix_and_recent_turns_and_emits_accurate_epoch`
  (`:334`) – system prompt/task brief/prefix bytes preserved, last two turns
  verbatim, older turns dropped, epoch increment, accurate token accounting and
  `Event::Compaction` payload.
- `compaction_drops_to_one_recent_turn_when_still_above_threshold` (`:436`) –
  adaptive drop down to the minimum of one recent turn.
- `compaction_with_no_assistant_turns_keeps_zero_turns` (`:476`) – `kept_turns`
  is `0` only when no assistant turn exists.
- `post_compaction_growth_guard_allows_one_compaction_per_growth_step` (`:497`)
  – post-compaction estimate above threshold does not loop without growth;
  growth permits the next compaction with a higher epoch.
- `protocol_loop_compacts_without_a_gateway_request_and_emits_accurate_event`
  (`:719`) – end-to-end loop: four gateway requests only, exact compaction
  event `turn`/`epoch`/`before_tokens`/`after_tokens`/`kept_turns`, outbound
  request after compaction carries system prompt, task brief, pinned block, and
  only the kept turns; every tool call recorded in the session ledger.
- `protocol_loop_honors_the_growth_guard_across_turns` (`:840`) – one
  compaction per growth step across turns, monotone epochs `1` then `2`, no
  adjacent compaction events, and one gateway request per turn.
