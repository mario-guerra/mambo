# MAMBO-E-06 — A/B benchmark and retirement plan (`mambo-agent` vs `claude`)

**Ticket:** MAMBO-40175-04-BENCHMARK (MAMBO-E-06 A/B benchmark retirement plan)
**Status:** PLAN ONLY — not yet executed. This document defines the protocol;
it does not run the benchmark and does not remove `claude` or `codex`.
**Plan commit base:** `mario-guerra/mambo` @ `fe52e6f7d2316348d81d6b5c1fb29cf090f6cc30`
**Authority:** `config/merge-bars.v1.toml` and `config/identity.v1.toml`;
final acceptance authority `operator/mario-guerra`
(`docs/epics/MAMBO-E-06-mambo-agent-harness.md` §"Budget and authorization").
**Locked-file check:** `docs/reports/MAMBO-E-06-benchmark-plan.md` matches no
non-comment glob in `.lockedfiles`.

## 1. Purpose and scope

The epic requires an evidence-based A/B comparison of the existing `claude`
harness against the new native `mambo-agent` harness before either `claude` or
`codex` is removed from the Plane A sandbox image
(`docs/epics/MAMBO-E-06-mambo-agent-harness.md` §Scope, Ticket 4). This
document defines the exact comparison protocol, the five comparison measures,
the retirement gate, and the result-capture location for the future execution
report.

Out of scope here: executing the benchmark, removing `claude` or `codex`,
editing the arm configurations, or changing any locked file. Those remain
separate, gated work (§9).

## 2. Consumed seams and preconditions

| Seam | Value consumed by this plan | Location |
| --- | --- | --- |
| `t4-facts.build_path_available` | `true` (gate: `offline_build_path: prebaked-dependency-layer`, `decision: PROCEED`) | `crates/mambo-agent/docs/verified-facts/t4-facts.md:22-35` |
| Arm A reference config | `version = "harness.v1"`; `code = "claude"`, `fix = "claude"`, `review = "claude"` | `config/harness.openrouter.toml:14-19` |
| Arm B reference config | `version = "harness.v1"`; `code = "mambo-agent"`, `fix = "mambo-agent"`, `review = "mambo-agent"` | `config/harness.mambo-agent.toml:26-31` |

**Execution gate.** The benchmark may execute only while
`build_path_available: true` holds in the committed T4 facts record
(`crates/mambo-agent/docs/verified-facts/t4-facts.md`). If that gate is ever
`false` or the record is absent at execution time, the benchmark is not
executed and no retirement may be proposed.

**Offline ticket checks.** Every pre-registered ticket's acceptance,
verification and test checks are deterministic and require no external
network: they run through the repository's Rust verification profile against
the image's prebaked dependency layer
(`crates/mambo-agent/docs/verified-facts/t4-facts.md` §5.1). The only network
traffic in a benchmark run is model traffic from the Plane A gateway facade to
the configured OpenRouter route, and that route is identical for both arms
(§4). Opt-in `#[ignore]`d live tests and any live-seam test are excluded — the
protocol runs only the default `cargo fmt --check`,
`cargo clippy --workspace --all-targets -- -D warnings`, and
`cargo test --workspace` checks.

## 3. Pre-registered historical tickets

**Pre-registration.** The four ticket ids below (within the required 3–5) are
recorded in this committed plan **before execution** and are frozen for the
benchmark of record. No ticket may be added, removed, or substituted after any
result is observed;
a change to the set requires a new committed plan revision before execution.
Every ticket is an already-merged historical ticket on this repository's main
line (each merge commit below is an ancestor of the plan commit), each has
deterministic offline acceptance checks, and none requires a `.lockedfiles`
edit.

| # | Exact ticket id | Historical ticket file | Merged at commit | Pinned repo ref (base commit, parent of merge) |
| --- | --- | --- | --- | --- |
| 1 | `SALSA-3-32` | `docs/tickets/phase-3/SALSA-3-32-claude-harness-adapter.md` | `cea9fb9a177d7c1467df9648e76dfb6d882bfb79` | `5042150ec2a98d8e4f7a60549400e42c09b7548d` |
| 2 | `SALSA-3-45` | `docs/tickets/phase-3/SALSA-3-45-review-budget-grant-and-attribution.md` | `42a495a6d1bcf2161413ecbd5bb64ac9c008262f` | `4b821f519327858803ca5c1de693e7467dfe1845` |
| 3 | `MAMBO-3-49` | `docs/tickets/phase-3/MAMBO-3-49-verify-stage.md` | `ab9c77c55f5e2cf6b4e36cafce664cdec2b7b696` | `5f59b6cdf904e5961466dad9972abb1f7907f97d` |
| 4 | `MAMBO-3-50` | `docs/tickets/phase-3/MAMBO-3-50-test-integrity-guards.md` | `2a4d8e605e4ab5a9b071ab9db23b1677d1c17807` | `f0a193e708c0ed8728a5edb4a7923d5bc3719874` |

**Why these four qualify:**

- **Already merged** — each ticket's status is `MERGED` in its ticket file at the plan
  commit, and each merge commit above is an ancestor of the plan commit
  `fe52e6f7d2316348d81d6b5c1fb29cf090f6cc30` (verified with
  `git merge-base --is-ancestor`).
- **Deterministic, offline acceptance checks** — each ticket's acceptance
  criteria are exercised by offline Rust unit/workflow tests and closed by
  the same deterministic DoD profile (`cargo fmt --check`,
  `cargo clippy --workspace --all-targets -- -D warnings`,
  `cargo test --workspace` from `crates/`):
  - `SALSA-3-32` — shell-free `claude_exec_argv` / config fail-closed unit
    tests; its live Claude reachability test is `#[ignore]`d and never runs
    in `cargo test --workspace`.
  - `SALSA-3-45` — unit, machine, refusal, consistency and CLI-help tests; no
    live database dependency.
  - `MAMBO-3-49` — verification-profile loader and state-machine workflow
    tests, explicitly fixture-based with no live database dependency.
  - `MAMBO-3-50` — guard and ticket-lint tests, all offline.
- **No external network and no locked files** — none of the four requires a
  live provider, GitHub, Docker or external network check; none declares a
  `.lockedfiles` deliverable.

**Ticket input bytes.** For each replay both arms receive the ticket file
byte-identical to its version at that ticket's pinned repo ref (the recorded
base commit above), recorded by content digest in the results report. The
replay is an execution loop only: the ticket is consumed as the `implement`
work item; no planning stages are re-run and no ticket text is rewritten.

## 4. Controlled variables — identical in both arms

| Control | Definition for both arms | Source |
| --- | --- | --- |
| Repo ref | For each ticket, both arms check out the **same** pinned base commit recorded in §3; no arm may use a different SHA or advance the ref mid-run. The control-plane/factory commit is also one recorded SHA for every run. | §3; `request-envelope.v0` targets ref |
| Routing table | Both arms use `MAMBO_ROUTING_TABLE_PATH=config/routing.openrouter.toml`: `code`/`fix` route to `deepseek/deepseek-v4.1-flash-1214`, `review` to `z-ai/glm-5.3-flash` (preserving author/evaluator model disjointness). | `config/routing.openrouter.toml` |
| Acceptance bar | Same ticket acceptance criteria; same stage contracts (`contracts/stages/*.v0.json` at the recorded control-plane commit); same verification profile `config/verification-profiles.v1.toml` (Rust profile); same test command `config/test-commands.v2.toml` (`cargo test --workspace`, cwd `crates`); same review rubric `docs/rubrics/code-review-rubric.v1.md`; same `config/merge-bars.v1.toml` cell for the ticket's declared risk tier (same declared target paths ⇒ same tier under `docs/policies/risk-tiers.md`). | cited paths |
| Sandbox class | Same Plane A Linux-container sandbox class for every run: one digest-pinned T4-built image containing all three binaries (`claude`, `codex`, `/usr/local/bin/mambo-agent`) and pinned by `config/plane-a.toml` `[sandbox_image].reference`; same digest-pinned proxy, per-stage egress allowlists, gateway host, toolchain manifest, and `linux-container` execution plane. No arm-specific image or profile. | `config/plane-a.toml`; `infra/plane-a/Dockerfile.sandbox` |
| Wall-clock boundary | Same per-stage wall-clock boundary from the stage contracts at the recorded control-plane commit: `code` 2700 s, `fix` 1800 s, `review` 900 s, `verify` 1800 s, `test` 1800 s; same `max_agent_turns` ceilings (`code` 250, `fix` 150, `review` 80); the stage runner sets exactly one deadline per stage immediately before launch. No review-budget-grant or review-loop extension, no re-arm, no manual retry in either arm. Same request-envelope budget values (recorded in the results report). | `contracts/stages/{code,fix,review,verify,test}.v0.json`; `crates/stage-runner/src/execution.rs:1516` |
| Retry / loop policy | Same stage retry and loop limits from the same stage contracts (`review`/`test`/`verify` `max_loops = 3`; transport retries unchanged). | `contracts/stages/*.v0.json` |
| Credentials | Same existing capped OpenRouter credential delivered only through the control plane's existing gateway configuration; lease tokens travel only through the stage environment (`MAMBO_STAGE_TOKEN`), never argv, transcripts, or the results report. | `crates/stage-runner/src/adapters.rs`; INV-01 |

**The single experimental variable is `MAMBO_HARNESS_PATH`:**

- **Arm A (`claude`, baseline)** — `MAMBO_HARNESS_PATH=config/harness.openrouter.toml`
  selects `claude` for `code`, `fix`, and `review`.
- **Arm B (`mambo-agent`, candidate)** — `MAMBO_HARNESS_PATH=config/harness.mambo-agent.toml`
  selects `mambo-agent` for `code`, `fix`, and `review`.

Both binaries exist in the same T4-built Plane A image, so the sandbox class
and image digest are identical across arms.

## 5. Execution protocol

1. **Freeze and record preconditions.** Verify `build_path_available: true`
   in `crates/mambo-agent/docs/verified-facts/t4-facts.md`; record the
   control-plane commit SHA, the Plane A image digest (the T4-built image
   containing both harnesses), the SHA-256 of both harness registries, the
   routing table, the verification profile, the test-command registry, and the
   proxy image digest; confirm the two harness registries differ only in
   stage-harness assignment. Record all values in the results report.
2. **Prepare paired inputs.** For each of the four pre-registered tickets, use
   the recorded pinned base commit from §3 as the target repo ref and the
   ticket bytes from that same commit. Provision a clean target checkout per
   `(ticket, arm)` run; no state is shared between runs.
3. **Dispatch paired runs.** For each ticket, dispatch exactly one `implement`
   request for Arm A and one for Arm B (8 runs total) with the fixed request
   budgets and the frozen ticket bytes. Alternate arm order across tickets
   (tickets 1 and 3: A then B; tickets 2 and 4: B then A) to reduce
   time-of-day/provider drift. Neither arm is re-run after seeing the other's
   result.
4. **Do not intervene.** Let each run reach its terminal outcome
   (`converged`, `escalated`, or `refused`) under the identical acceptance bar
   and wall-clock boundary. Budget stops, escalations and failures are
   recorded as outcomes — never retried, re-armed, or excluded.
5. **Validate the harness actually took effect.** Read the terminal evidence
   envelope's free-form `outcome.measures` for each run (written by
   `HarnessRegistry::measures()`); Arm A must carry
   `harness.code=claude`, `harness.fix=claude`, `harness.review=claude`, and
   Arm B `harness.code=mambo-agent`, `harness.fix=mambo-agent`,
   `harness.review=mambo-agent` (`crates/orchestration/src/execution/harness.rs`).
   A run whose measures do not match its arm is invalid: fix the cause, record
   the invalidation, and re-run that pair before any result is used. It is
   never counted as a data point.
6. **Capture raw measures.** By each run's recorded `request_id`, read the
   durable sources of §7 and write the per-run raw capture of §8.
7. **Commit the results report.** Aggregate paired results into
   `docs/reports/MAMBO-E-06-benchmark-results.md` (§8) and submit it for the
   acceptance review defined by §9.

## 6. Arms

| Arm | `MAMBO_HARNESS_PATH` | Effective probabilistic stages | Role |
| --- | --- | --- | --- |
| **A** | `config/harness.openrouter.toml` | `code=claude`, `fix=claude`, `review=claude` | baseline (`claude`) |
| **B** | `config/harness.mambo-agent.toml` | `code=mambo-agent`, `fix=mambo-agent`, `review=mambo-agent` | candidate (`mambo-agent`) |

Both arms run the same workflow version, same stage contracts, same
deterministic `verify`/`test` stages, same review protocol and same acceptance
authority. The harness changes only how the probabilistic agent process is
launched (ADR-0003 seam).

## 7. Measures

Every measure is reported **per ticket, per arm**, and aggregated over the
same four-ticket set per arm. All sources are the durable factory records for
the run's `request_id`; nothing is hand-estimated and no missing value is
imputed. The five required measures are defined exactly as follows.

### 7.1 First-pass yield

**Definition.** The repository's standing first-pass-yield definition
(`crates/dashboard/src/kpi.rs`): for a run, take the **first completed review
attempt** (lowest `attempt` where `stage_name = 'review'` and
`state = 'completed'` in `execution_operations`) and record whether its
`stage_verdict` is `go`.

- Per-ticket value: `1` when the first completed review verdict is `go`, `0`
  otherwise.
- Aggregate arm value: `Σ(first-pass go) / Σ(first completed reviews)`, the
  same ratio the dashboard KPI computes.
- **Honesty companion:** also report `no_review_reached` (runs with no
  completed review row) and the conservative all-runs figure
  `Σ(first-pass go) / 4` over the fixed four-ticket set per arm, so a harness that
  fails before review cannot flatter its rate by shrinking the denominator.
  Both figures appear in the results report; neither is omitted.

```sql
-- run for each benchmark request_id and aggregate the four per-arm values
WITH first_review AS (
  SELECT DISTINCT ON (request_id) request_id, stage_verdict
  FROM execution_operations
  WHERE request_id = $1::uuid
    AND stage_name = 'review'
    AND state = 'completed'
  ORDER BY request_id ASC, attempt ASC
)
SELECT COUNT(*) FILTER (WHERE stage_verdict = 'go') AS first_pass_go,
       COUNT(*)                                   AS first_reviews
FROM first_review;
```

### 7.2 Total spend (sum of `usage.cost`)

**Definition.** Total model spend for the run is the **sum of the provider's
reported `usage.cost`** recorded by the model gateway for that request. The
gateway parses `usage.cost` from each provider response fail-closed
(`crates/model-gateway/src/provider.rs` `reported_cost`) and persists it as
`model_gateway_attribution.cost_usd`; stage accounting reads the same rows
into the evidence envelope's `model_invocations.cost_usd` and
`economics.model_cost_usd` (`crates/orchestration/src/execution/wiring.rs`
`query_stage_attribution`). List-price estimates and daily-ledger reservations
are **not** used. Missing or invalid `usage.cost` fails that call closed and is
recorded as an error outcome, never as zero spend.

**Formula (USD):**

```sql
SELECT COALESCE(SUM(cost_usd), 0.0)::float8 AS total_spend_usd
FROM model_gateway_attribution
WHERE request_id = $1::text;
```

Report per ticket and as the sum across the four-ticket set per arm.

### 7.3 Cache hit rate (cached input tokens / total input tokens)

**Definition.** For a run, `cache_hit_rate = cached_input_tokens /
input_tokens`, using the gateway's normalized usage semantics where
`input_tokens` is **total input** (including cached tokens) and
`cached_input_tokens ⊆ input_tokens` (OpenAI `prompt_tokens` +
`prompt_tokens_details.cached_tokens`; Anthropic
`input_tokens + cache_creation_input_tokens + cache_read_input_tokens` with
`cache_read_input_tokens` cached — `crates/model-gateway/src/provider.rs`,
`crates/model-gateway/src/lib.rs:981-982`). This is the same ratio the gateway
itself logs.

```sql
SELECT COALESCE(SUM(input_tokens), 0)::bigint                    AS total_input_tokens,
       COALESCE(SUM(COALESCE(cached_input_tokens, 0)), 0)::bigint AS total_cached_input_tokens
FROM model_gateway_attribution
WHERE request_id = $1::text;
```

- `cache_hit_rate = total_cached_input_tokens / total_input_tokens`; report
  `0` (with the token totals and a `no_input_tokens` flag) when
  `total_input_tokens = 0` rather than dividing by zero.
- Report per ticket (`cached / total input` over all of that ticket's
  requests in the arm) and for the arm as a whole.
- **Per-epoch diagnostic (spec C2, Risk R-3):** for Arm B, also report the
  same ratio per cache epoch — segmenting `model_gateway_attribution` rows in
  `invocation_id` order at each `compaction` event in the stage transcript —
  because a compaction rewrites the prefix and opens a new epoch; the ≥90%
  target is an aim measured per epoch, not a guarantee across a rewrite
  (`docs/tickets/01a2cee5-7115-7629-8a75-6c80fe438e2f/spec.md` §C2, R-3). The
  cross-arm comparison uses the whole-run formula above for both arms.

### 7.4 Wall-clock duration (stage start to terminal event)

**Definition.** For each stage attempt, wall-clock duration is measured from
the **stage start** — `execution_operations.created_at` for the attempt (the
durable dispatch record written before launch) — to the **terminal event** —
the attempt's terminal state transition, `execution_operations.completed_at`
(the schema's completion marker; fallback to the terminal evidence record's
stage `ended_at` if no completed row exists). This is measured in seconds and
uses only durable timestamps present for both harnesses.

```sql
SELECT stage_name, attempt,
       EXTRACT(EPOCH FROM (completed_at - created_at))::float8 AS stage_wall_seconds
FROM execution_operations
WHERE request_id = $1::uuid AND state = 'completed'
ORDER BY created_at ASC, stage_name ASC, attempt ASC;
```

- Report every stage's duration per ticket/arm (especially the probabilistic
  `code`, `fix`, `review` stages), plus the ticket's end-to-end wall-clock
  from the first stage start (`code` `created_at`) to the last stage terminal
  event.
- **Boundary check:** flag any attempt whose duration reached its contract
  `budgets.wall_time_seconds` boundary (recorded as a
  `BudgetWallTimeCap` outcome). The boundary is identical for both arms (§4);
  a boundary hit is a recorded outcome, never retried.

### 7.5 Transcript size (JSONL bytes and event count)

**Definition.** For each probabilistic stage attempt, the captured workload
transcript is the stage's `stage_transcripts` rows
(`request_id`, `stage_id` = the attempt's `execution_operations.stage_id`
UUID as text), read in ascending `seq` order
(`crates/orchestration/migrations/0003_stage_transcripts.sql`; rows are the
redacted, per-stage-capped JSONL stream teed from the agent's stdout/stderr by
`crates/stage-runner/src/transcript.rs`). Reconstruct the stream by splitting
the concatenated `content` on newlines and keeping the non-empty lines whose
trimmed text parses as a JSON object; these are the JSONL events for both
harnesses (`claude --output-format stream-json` in Arm A; `mambo-agent`'s
typed JSONL event stream in Arm B).

- **`jsonl_bytes`** — sum of the UTF-8 byte lengths of those JSONL event lines
  plus one byte per terminating newline (the on-disk JSONL byte size).
- **`event_count`** — number of those JSONL event lines (one event = one
  line).
- Report both per stage and summed per ticket/arm, with the raw captured
  content byte count and an explicit **`transcript_truncated`** flag when the
  stage hit the 8 MiB `TRANSCRIPT_CAP_BYTES` cap (the terminal truncation
  marker row is excluded from `jsonl_bytes`/`event_count` and reported
  separately). A capped transcript is reported honestly as capped, never as
  its true untruncated size.

```sql
SELECT seq, content
FROM stage_transcripts
WHERE request_id = $1::text AND stage_id = $2::text
ORDER BY seq ASC;
```

### 7.6 Measures summary

| Measure | Source | Unit |
| --- | --- | --- |
| First-pass yield | `execution_operations` first completed `review` verdict (`go`) | ratio / per-ticket 0–1 |
| Total spend | `SUM(model_gateway_attribution.cost_usd)` = sum of provider `usage.cost` | USD |
| Cache hit rate | `SUM(cached_input_tokens) / SUM(input_tokens)` (`model_gateway_attribution`) | ratio |
| Wall-clock duration | `execution_operations.completed_at - created_at` (stage start → terminal event) | seconds |
| Transcript size | `stage_transcripts` JSONL lines | `jsonl_bytes` and `event_count` |

## 8. Result capture location

The authoritative result-capture location for the future execution report is:

**`docs/reports/MAMBO-E-06-benchmark-results.md`** (committed).

In addition to that report, per-run raw captures are committed under
**`docs/reports/MAMBO-E-06-benchmark-results/<ticket-id>/<arm>.json`** (for
example `docs/reports/MAMBO-E-06-benchmark-results/MAMBO-3-49/arm-a.json` and
`arm-b.json`), one JSON object per run with at least these keys:

```
ticket_id, ticket_file, ticket_file_sha256, repo_ref, arm, harness_config,
harness_config_sha256, routing_table_sha256, control_plane_commit,
sandbox_image_digest, request_id, terminal_status, harness_measures,
first_pass_go, first_review_present, no_review_reached,
total_spend_usd, total_input_tokens, total_cached_input_tokens,
no_input_tokens, cache_hit_rate, cache_hit_rate_by_epoch (Arm B, optional),
stage_wall_seconds,
run_wall_seconds, transcript_jsonl_bytes, transcript_event_count,
transcript_truncated, captured_at
```

Durable sources remain the factory records keyed by the `request_id`s and
`stage_id`s recorded in the report: `execution_operations`,
`model_gateway_attribution`, `stage_transcripts`, and the evidence store's
chain records (including each run's terminal `outcome.measures`). Raw
extracts are derived from those records; the report must cite the request ids
and digests so every number is independently re-derivable.

The results report must contain: the frozen §3 ticket list; all recorded
control-plane/image/config digests; the per-ticket/per-arm table for all five
measures with `no_review_reached` and `transcript_truncated`; the aggregate
per arm; the raw capture paths; and the acceptance decision (§9). A report
may state "not executed" with the blocking reason (for example the T4 gate
false); an unexecuted or incomplete benchmark cannot satisfy the retirement
gate.

## 9. Retirement gate

**`claude` and `codex` are not removed from `infra/plane-a/Dockerfile.sandbox`
(or from their adapters/configurations) until the benchmark is executed and
reviewed under the epic's acceptance authority.** This is a hard gate; the
standing default is to keep both harnesses.

Retirement requires **all** of the following, in order:

1. The execution gate holds at run time: `build_path_available: true` in
   `crates/mambo-agent/docs/verified-facts/t4-facts.md`.
2. All eight pre-registered runs (four tickets × two arms, §3) have executed
   under this protocol, each with verified harness measures (§5 step 5) and a
   recorded terminal outcome.
3. The results report at `docs/reports/MAMBO-E-06-benchmark-results.md` is
   committed with the complete per-ticket/per-arm measures and raw captures
   (§8), including first-pass yield, total spend (sum of `usage.cost`), cache
   hit rate, wall-clock duration, and transcript size (JSONL bytes and event
   count).
4. The results report has been **reviewed and accepted under the epic's
   acceptance authority**: `operator/mario-guerra` is the accountable human
   acceptance authority for final acceptance and any `HoldForHuman`/`T3`
   approval (`docs/epics/MAMBO-E-06-mambo-agent-harness.md` §"Budget and
   authorization"; `config/identity.v1.toml`
   `[[principals]] operator/mario-guerra`), acting on the acceptance/merge bar
   in `config/merge-bars.v1.toml` and the risk-tier approvals in
   `docs/policies/risk-tiers.md`. `operator-agent/antigravity` participates
   only in the gates the epic assigns it (Gate P/D ratification and reversible
   escalations); it is not the final acceptance authority for retirement.
5. The accepted decision explicitly authorizes the removal change. No
   automatic threshold triggers removal: the authority assesses the paired
   results against the epic's parity-or-superiority intent, and must name any
   measure on which Arm B is worse than Arm A. A missing, rejected, or
   inconclusive review leaves `claude` and `codex` in place.

If any condition is unmet — benchmark not executed, partial results, gate
false, report not committed, or review not accepted — `claude` and `codex`
remain present in the image and the factory continues running both. Partial
removal is not permitted.

## 10. References

- `docs/epics/MAMBO-E-06-mambo-agent-harness.md` — epic authority, Ticket 4,
  acceptance authority.
- `crates/mambo-agent/docs/verified-facts/t4-facts.md` — T4 build-path gate
  (`build_path_available: true`, prebaked dependency layer).
- `config/harness.openrouter.toml` — Arm A (`claude`) reference config.
- `config/harness.mambo-agent.toml` — Arm B (`mambo-agent`) reference config.
- `config/routing.openrouter.toml` — shared model routes and budget defaults.
- `config/plane-a.toml`, `infra/plane-a/Dockerfile.sandbox` — sandbox class
  and image.
- `contracts/stages/{code,fix,review,verify,test}.v0.json` — stage budgets
  (wall-clock boundary, turns, loop limits).
- `config/verification-profiles.v1.toml`, `config/test-commands.v2.toml` —
  deterministic acceptance commands.
- `config/merge-bars.v1.toml`, `config/identity.v1.toml`,
  `docs/policies/risk-tiers.md`, `docs/rubrics/code-review-rubric.v1.md` —
  acceptance bar, principals and risk tiers.
- `crates/dashboard/src/kpi.rs` — first-pass-yield definition.
- `crates/model-gateway/src/provider.rs`,
  `crates/model-gateway/src/lib.rs` — `usage.cost` and token/cache semantics.
- `crates/orchestration/src/execution/harness.rs` — harness registry measures.
- `crates/orchestration/migrations/0003_stage_transcripts.sql`,
  `crates/stage-runner/src/transcript.rs` — transcript capture and caps.
- `crates/stage-runner/src/execution.rs` — stage deadline and terminal
  observation.
- `docs/tickets/01a2cee5-7115-7629-8a75-6c80fe438e2f/spec.md` §C2, R-3 —
  per-epoch cache measurement.
