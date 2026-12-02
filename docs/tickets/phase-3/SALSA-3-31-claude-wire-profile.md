# SALSA-3-31 — Facade: frozen Claude Code wire profile

**Sprint:** 3 · **Priority:** P1 · **Effort:** M · **Status:** PLANNED — **LAUNCH-BLOCKING** (operator ruling 2026-12-02: the factory does not
ship publicly without two consumed harnesses). Dispatch as soon as
SALSA-3-27 and SALSA-3-28 are MERGED; it precedes all non-blocking
backlog (SALSA-3-29, SALSA-3-30).

**Depends on:** nothing in-flight (model-gateway only). SALSA-3-32
depends on this ticket.

**Spec basis:** ADR-0003 (agent runtime: headless CLI agents,
vendor-swappable per stage; "each needs a small adapter, and
output-parsing contracts must be defended by tests"); ADR-0006
(model-routing policy); SALSA-2-10-01 / SALSA-2-20 (the frozen Codex
wire-profile precedent this ticket mirrors); operator ruling 2026-12-02
(the public category claim "consumes coding harnesses" requires at
least two consumed harnesses before launch).

## 1. Why — one harness is an instance, two is an architecture

The execution facade (`crates/model-gateway`, `facade.rs` +
`wire_profile.rs`) today accepts exactly one request shape: the frozen
Codex responses profile `codex-rust-v0.171.0-responses-sse-v1`. Every
other shape is rejected before any provider invocation — correctly,
fail closed. ADR-0003's central consequence ("agent vendors are
swappable per stage") is therefore implemented for a population of
one. Claude Code is the second harness. It speaks the Anthropic
Messages API, which the facade cannot parse, budget, or attribute
today. This ticket freezes that profile the same way SALSA-2-10/2-20
froze Codex's: capture first, then a validating, budgeting
pass-through that fails closed on every unexpected shape.

## 1a. Discovery priors (operator research, 2026-12-02 — verify by capture, do not re-derive)

Documented facts from the official Claude Code docs, recorded so the
discovery step starts from capture tests, not doc archaeology:

- **Transports exist and are environment-only:** `ANTHROPIC_BASE_URL`
  (custom endpoint), `ANTHROPIC_AUTH_TOKEN` (emits
  `Authorization: Bearer`; `ANTHROPIC_API_KEY` emits `x-api-key` —
  set ONLY the former and capture-verify exactly one auth header),
  `ANTHROPIC_CUSTOM_HEADERS` (newline-separated `Name: Value` pairs).
  The STOP condition in §2.3 is therefore not expected to fire.
- **Recommended pin: 2.1.331 (stable channel)** — past the v2.1.227
  header-validation floor; linux x64/arm64 binaries with per-platform
  SHA-256 in a GPG-signed `manifest.json`
  (`downloads.claude.ai/claude-code-releases/<version>/`). Re-fetch
  and re-verify checksums against the signed manifest at build time.
- **Headless shape:** `claude -p --bare --dangerously-skip-permissions
  --output-format stream-json --verbose --no-session-persistence
  --max-turns N`, cwd set by the spawning process (no `--cwd` flag);
  refuses bypass mode as root (the sandbox's non-root user satisfies
  this). `--bare` skips repo `.claude/settings.json` hooks and
  `.mcp.json` servers — REQUIRED for a governed subprocess (without
  it, workspace-controlled settings execute hooks: injection surface).
  CAPTURE-VERIFY `--bare` accepts `ANTHROPIC_AUTH_TOKEN` (docs only
  name the API key there); if not, fall back to non-bare with
  `--setting-sources`/`CLAUDE_CONFIG_DIR` isolation and record why.
- **Endpoints:** `POST /v1/messages?beta=true` (streaming), optional
  `/v1/messages/count_tokens` (falls back to char estimate if absent),
  best-effort `HEAD /api/hello` probe (may be refused harmlessly);
  check the model-discovery behavior at capture. Some calls BYPASS the
  base URL to Anthropic hosts (fast-mode check, WebFetch safety,
  telemetry/feature flags): set `CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC=1`,
  `DISABLE_TELEMETRY=1`, `DISABLE_ERROR_REPORTING=1`,
  `DISABLE_UPDATES=1`, and rely on the plane-A egress allowlist as the
  backstop — capture with egress restricted to the facade and assert
  zero out-of-enumeration attempts.
- **Facade burden (the main integration risk, bigger than Codex):**
  the runtime requires the full Anthropic SSE event sequence
  (including `ping`), tool_use/thinking blocks, and forwards
  `anthropic-beta`/`anthropic-version` headers;
  `CLAUDE_CODE_DISABLE_EXPERIMENTAL_BETAS=1` strips pre-release beta
  fields if the facade rejects them. Budget for SSE-shape conformance
  in the profile tests.
- **Policy caveat:** Anthropic documents gateway use but does not
  support routing Claude Code to non-Claude models — the routing
  policy should pair this harness with Claude-family models.

(amended 2026-12-02, operator ruling after take-6 execution self-block
— see `docs/reports/phase-3/SALSA-3-31-runtime-authorization.md`,
GRANTED, request `01a237be-777a-7342-a310-4149195f40cf`)

- **Runtime authorization is GRANTED and recorded.** The approved
  artifact is Claude Code **2.1.331** (darwin-arm64 for this ticket's
  capture), operator-downloaded, checksum-verified against the signed
  manifest, installed at `~/.salsa-runtimes/claude-code-2.1.331/`
  (outside the repository; the binary is never committed). The exact
  permitted headless invocation and the environment-only credential
  rules are in that report §2 and are binding.
- **Execution split (report §3, binding on every plan).** The pinned
  runtime CANNOT execute inside stage sandboxes: they mount the
  workspace only and the egress allowlist excludes Anthropic hosts, by
  design. Build-stage members therefore deliver, in-repo: (a) the
  loopback capture-listener tooling and (b) the exact, verbatim
  operator capture procedure. The OPERATOR executes that procedure on
  the host against the recorded runtime path; the resulting raw
  capture fixtures are committed; read-only members consume fixtures.
  A workload must never block awaiting a runtime it was never
  authorized to run; absence of the runtime in-sandbox is the designed
  condition, not a missing dependency.
- **Planning requirement.** Plan member texts MUST carry the
  authorization facts they need verbatim (version pin, digests,
  invocation, execution split): take 6's workload self-blocked solely
  because its member text omitted them while the report sat in-repo.

## 2. Required change — capture, freeze, serve

1. **Pin and capture (discovery-first, SALSA-3-09 discipline).** Pin
   one Claude Code release (binary version recorded as a
   `CLAUDE_RUNTIME_PIN` constant, mirroring `CODEX_RUNTIME_PIN`).
   Run the pinned runtime headless against a local capture listener
   and record, as committed fixtures, EVERY endpoint it invokes when
   `ANTHROPIC_BASE_URL` points at the facade — including auxiliary
   endpoints (e.g. token counting) if the runtime calls them. The
   frozen profile must enumerate every endpoint the pinned runtime
   requires to complete a stage; an endpoint outside the enumeration
   is an unsupported shape.
2. **Freeze the profile** in `model-gateway` beside the Codex one:
   stable profile id (`claude-<pin>-messages-sse-v1` pattern), wire
   API (`POST {base_url}/v1/messages`, streaming SSE), allowed
   top-level keys (fail closed on unknown keys, mirroring
   `ALLOWED_TOP_LEVEL_KEYS`), and parse functions with the same
   fixture-driven unit-test coverage the Codex profile has.
3. **Credential and identity transport, environment-only.** The
   bearer token travels via the environment variable the pinned
   runtime reads for bearer auth (e.g. `ANTHROPIC_AUTH_TOKEN`), never
   argv or config files. The three identity headers
   (`x-salsa-request-id`, `x-salsa-stage-id`, `x-salsa-stage-name`)
   must reach the facade on every request using the pinned runtime's
   custom-header mechanism (e.g. `ANTHROPIC_CUSTOM_HEADERS`),
   validated at discovery. **If the pinned runtime cannot transport
   the bearer token and all three identity headers through the
   environment, STOP and escalate** — do not weaken facade identity
   enforcement to accommodate the harness.
4. **Budget and attribution parity.** Pre-call admission uses the
   factory's deterministic estimation rule (`len().div_ceil(4)` over
   the exact provider-bound serialized bytes); authoritative spend
   remains post-call gateway-metered accounting from the provider's
   usage events. `budget_clamp_truncation` semantics apply unchanged:
   a clamp-truncated completion is a policy/budget event, never a
   format repair.
5. **Live conformance test** mirroring `live_codex_conformance.rs`:
   capture-based proof that the pinned runtime emits exactly the
   frozen profile, gated behind the same opt-in environment variable
   convention so `cargo test --workspace` stays hermetic.

## 3. Acceptance criteria

1. [ ] Frozen profile module with pinned-runtime constant, profile id,
   endpoint enumeration, allowed-key lists, and parse functions; every
   unknown key, endpoint, or non-streaming request is rejected as an
   unsupported shape (fail closed, no degradation).
2. [ ] Committed capture fixtures from the pinned runtime, with unit
   tests parsing them; a deliberately perturbed fixture (extra key,
   wrong role, non-streaming) is refused in tests.
3. [ ] Facade serves a complete headless Claude Code invocation
   end-to-end in the live conformance test (opt-in, hermetic suite
   unaffected), with token/identity transport proven
   environment-only: the token appears in no argv, config, log, or
   event fixture.
4. [ ] Spend attribution rows for a facade-served Claude request carry
   gateway-metered usage and the stage identity, indistinguishable in
   schema from Codex-served rows.
5. [ ] Codex profile behavior is byte-for-byte unchanged (existing facade
   and wire-profile tests pass unmodified).
6. [ ] `cargo fmt --check`, `cargo clippy --workspace --all-targets -- -D
   warnings`, `cargo test --workspace` green from `crates/`.

## 4. Out of scope

- Stage-runner adapter, sandbox image, or per-stage harness selection
  (SALSA-3-32).
- Any change to the Codex profile, including removal of the
  superseded chat profile.
- Website or documentation copy changes.
- Supporting unpinned/auto-updating Claude Code versions.

## 5. Permitted new dependencies

None in Rust code (JSON handling stays in-house, as with the Codex
profile). The pinned Claude Code binary itself is a runtime artifact,
not a crate dependency, and belongs to SALSA-3-32.
