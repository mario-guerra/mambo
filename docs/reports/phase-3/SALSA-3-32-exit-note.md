# SALSA-3-32 exit note — Claude harness, production-proven

**Ticket:** SALSA-3-32 — Claude Code execution harness adapter, dual-runtime
sandbox image, per-stage harness selection. Completed 2026-12-04 on branch
`work/salsa-3-32`, merged as `cea9fb9`.

## What landed

- `config/harness.v1.toml` — per-stage harness selection (`code`, `fix`,
  `review`), fail-closed load at every stage launch; an absent stage entry
  selects the `codex` default, an unknown harness id refuses the launch.
- `orchestration::execution::harness` — `HarnessRegistry` with the frozen
  Claude profile (`claude-2.1.331-messages-sse-v1`, SALSA-3-31):
  `claude_exec_argv` / `claude_facade_environment` adapters (base-URL
  override, facade token, kill-switch env so the CLI can never contact
  `api.anthropic.com`), plus `measures()` for terminal narration.
- AC4 terminal narration: every execute terminal envelope now carries
  `harness.code=…`, `harness.review=…`, `harness.fix=…` in
  `outcome.measures` (schema-conformant; no envelope schema change).
- Dual-runtime sandbox image: `Dockerfile.sandbox` pins Claude Code
  2.1.331 beside Codex CLI 0.46.0; image digest re-pinned in
  `config/plane-a.toml` (built via `infra/plane-a/build.sh` only).
- Facade wiring: `wiring.rs` attaches the Anthropic Messages provider to
  the execution gateway when `SALSA_ANTHROPIC_BASE_URL`/`_API_KEY` are both
  present (consts exported from `model-gateway::provider`); absent env
  leaves the Codex-only facade byte-identical.
- `live_claude_reachability.rs` — gated live-probe test for the Azure/OpenAI/Anthropic routes.

## Dogfood proof — first Claude-builder production run, 2026-12-04

Execution request `d319d597-a84f-7712-8835-afb8639f4314` (MAMBO-10-02-01,
planning request `01a23efc-de1d-7066-8750-0927b7984427`) ran with
`harness.code=claude`, `harness.fix=claude`, `harness.review=codex`
(routing: `claude-sonnet-5` via the Anthropic Messages facade; all 371+
model calls attributed, zero direct-provider egress). The terminal
envelopes (evidence seq 325 escalated, seq 328 accepted after test-stage
resume) both carry the AC4 harness measures. Outcome: two review rounds,
15 blocking findings, all real engineering defects, zero verifier-gaming
findings — against four consecutive gamed `gpt-5.6-terra` executions of
the same ticket. The run was published (`salsa/d319d597-…`, publication
commit `9b3554b`) and merged to main (`fbe67b7`).

## Notes

- The budget escalation at review round 3 was economic, not a harness
  defect (Claude-harness burn ~$0.26/min; `execution_usd` raised 15 → 30
  in `a86d01c`).
- One commit, full DoD green (fmt, clippy -D warnings, workspace tests,
  205 orchestration unit tests at merge).
