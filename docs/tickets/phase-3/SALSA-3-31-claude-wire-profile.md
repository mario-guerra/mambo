# SALSA-3-31 — Facade: frozen Claude Code wire profile

**Sprint:** 3 · **Priority:** P1 · **Effort:** M · **Status:** MERGED (`5042150`)
(rewritten clean 2026-12-02 per TKT010 after takes 6–7 exposed an
unexecutable capture-first shape; dispositions at evidence seq 177 and
182) — **LAUNCH-BLOCKING** (operator ruling 2026-12-02: the factory
does not ship publicly without two consumed harnesses). Precedes all
non-blocking backlog (SALSA-3-29, SALSA-3-30).

**Depends on:** nothing in-flight (model-gateway only). SALSA-3-32
depends on this ticket.

**Spec basis:** ADR-0003 (agent runtime: headless CLI agents,
vendor-swappable per stage; "each needs a small adapter, and
output-parsing contracts must be defended by tests"); ADR-0006
(model-routing policy); SALSA-2-10-01 / SALSA-2-20 (the frozen Codex
wire-profile precedent this ticket mirrors); operator ruling 2026-12-02
(two consumed harnesses before launch); operator runtime authorization
`docs/reports/phase-3/SALSA-3-31-runtime-authorization.md` (GRANTED,
request `01a237be-777a-7342-a310-4149195f40cf`).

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

## 1a. Verified facts — runtime authorization and execution split (binding)

- **Runtime authorization is GRANTED and recorded**
  (`docs/reports/phase-3/SALSA-3-31-runtime-authorization.md`). The
  approved artifact is Claude Code **2.1.331** (darwin-arm64 for this
  ticket's capture), operator-downloaded, checksum-verified against
  the GPG-signed manifest, installed at
  `~/.salsa-runtimes/claude-code-2.1.331/` (outside the repository;
  the binary is never committed). The exact permitted headless
  invocation and the environment-only credential rules are in that
  report §2 and are binding.
- **Execution split (report §3, binding on every plan).** The pinned
  runtime CANNOT execute inside stage sandboxes: they mount the
  workspace only and the egress allowlist excludes Anthropic hosts,
  both by design. Sandboxed workloads NEVER run the runtime and NEVER
  perform the capture. The OPERATOR executes the committed capture
  procedure on the host and commits the resulting fixtures. Absence
  of the runtime in-sandbox is the designed condition, not a missing
  dependency, and is never grounds to block or escalate.
- **Phase rule (how a single execution picks its deliverable).** The
  repository state at the pinned base determines the phase,
  deterministically:
  - If `crates/model-gateway/tests/fixtures/` contains no
    `claude-*` capture fixtures → **Phase A** (§2.A) is the entire
    deliverable of this execution. Phase B work is forbidden in the
    same take.
  - If committed `claude-*` capture fixtures exist → **Phase B**
    (§2.B) is the deliverable.
- **Planning requirement.** Plan member texts MUST carry these facts
  verbatim (version pin, invocation, execution split, phase rule):
  takes 6 and 7 failed solely because members omitted or contradicted
  them. A plan whose code-stage member cannot produce a commit is
  defective by construction.

## 1b. Discovery priors (operator research, 2026-12-02 — verify by capture, do not re-derive)

Documented facts from the official Claude Code docs, recorded so
capture starts from tests, not doc archaeology:

- **Transports exist and are environment-only:** `ANTHROPIC_BASE_URL`
  (custom endpoint), `ANTHROPIC_AUTH_TOKEN` (emits
  `Authorization: Bearer`; `ANTHROPIC_API_KEY` emits `x-api-key` —
  set ONLY the former and capture-verify exactly one auth header),
  `ANTHROPIC_CUSTOM_HEADERS` (newline-separated `Name: Value` pairs).
- **Pinned release: 2.1.331 (stable channel)** — past the v2.1.227
  header-validation floor; per-platform SHA-256 in a GPG-signed
  `manifest.json`
  (`downloads.claude.ai/claude-code-releases/<version>/`).
- **Headless shape:** `claude -p --bare --dangerously-skip-permissions
  --output-format stream-json --verbose --no-session-persistence
  --max-turns N`, cwd set by the spawning process (no `--cwd` flag);
  refuses bypass mode as root. `--bare` skips repo
  `.claude/settings.json` hooks and `.mcp.json` servers — REQUIRED
  for a governed subprocess (without it, workspace-controlled
  settings execute hooks: injection surface). CAPTURE-VERIFY `--bare`
  accepts `ANTHROPIC_AUTH_TOKEN`; if not, the authorized fallback is
  non-bare with `--setting-sources`/`CLAUDE_CONFIG_DIR` isolation,
  with the reason recorded in the capture report.
- **Endpoints:** `POST /v1/messages?beta=true` (streaming), optional
  `/v1/messages/count_tokens` (falls back to char estimate if absent),
  best-effort `HEAD /api/hello` probe (may be refused harmlessly).
  Some calls BYPASS the base URL to Anthropic hosts (fast-mode check,
  WebFetch safety, telemetry/feature flags): the procedure sets
  `CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC=1`, `DISABLE_TELEMETRY=1`,
  `DISABLE_ERROR_REPORTING=1`, `DISABLE_UPDATES=1`; capture asserts
  zero out-of-enumeration attempts against the listener.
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

## 2. Required change — tooling, operator capture, then freeze

### 2.A Phase A — capture tooling and operator procedure (sandbox-feasible)

1. **Capture listener tooling, in-repo.** A dev-only binary (e.g.
   `crates/model-gateway/src/bin/claude-capture.rs`), built with
   existing workspace dependencies only, that binds a loopback
   listener and: records every incoming request (method, path, query,
   headers with the authorization VALUE redacted, exact body bytes)
   as numbered fixture files; and replies to `POST /v1/messages` with
   a configurable, hand-authored Anthropic Messages SSE response
   (full event sequence including `ping`, terminal `message_stop`,
   and authoritative usage fields) so the pinned runtime can complete
   a turn against it. Non-enumerated paths are answered 404 AND
   recorded — out-of-enumeration traffic must be visible, not silent.
2. **Pin constant.** `CLAUDE_RUNTIME_PIN` constant (value `2.1.331`)
   beside `CODEX_RUNTIME_PIN`, with a unit test asserting the
   procedure doc and constant agree.
3. **Verbatim operator capture procedure** at
   `docs/reports/phase-3/SALSA-3-31-capture-procedure.md`: exact
   listener build/run commands, exact environment for the pinned
   runtime (base URL at the listener, inert placeholder token,
   identity headers via `ANTHROPIC_CUSTOM_HEADERS`, the §1b traffic
   kill-switches), the exact authorized invocation from the runtime
   authorization report §2, the prompt to use, where fixture files
   land, the redaction rule, and the exact
   `crates/model-gateway/tests/fixtures/claude-*` paths to commit.
   The procedure must be executable by the operator verbatim, no
   interpretation.

**Operator interleave (not workload work):** the operator runs the
procedure on the host against
`~/.salsa-runtimes/claude-code-2.1.331/claude-darwin-arm64` and
commits the redacted fixtures. This happens between takes.

### 2.B Phase B — freeze the profile from committed fixtures

4. **Freeze the profile** in `model-gateway` beside the Codex one:
   stable profile id (`claude-2.1.331-messages-sse-v1` pattern), wire
   API (`POST {base_url}/v1/messages`, streaming SSE), allowed
   top-level keys (fail closed on unknown keys, mirroring
   `ALLOWED_TOP_LEVEL_KEYS`), endpoint enumeration (an endpoint
   outside the enumeration is an unsupported shape), and parse
   functions with the same fixture-driven unit-test coverage the
   Codex profile has — all derived from the committed fixtures, never
   from documentation.
5. **Credential and identity transport, environment-only.** The bearer
   token travels via `ANTHROPIC_AUTH_TOKEN`, never argv or config
   files. The three identity headers (`x-salsa-request-id`,
   `x-salsa-stage-id`, `x-salsa-stage-name`) must reach the facade on
   every request via `ANTHROPIC_CUSTOM_HEADERS`, as proven by the
   fixtures. **If the fixtures show the pinned runtime cannot
   transport the bearer token and all three identity headers through
   the environment, STOP and escalate** — do not weaken facade
   identity enforcement to accommodate the harness.
6. **Budget and attribution parity.** Pre-call admission uses the
   factory's deterministic estimation rule (`len().div_ceil(4)` over
   the exact provider-bound serialized bytes); authoritative spend
   remains post-call gateway-metered accounting from the provider's
   usage events. `budget_clamp_truncation` semantics apply unchanged:
   a clamp-truncated completion is a policy/budget event, never a
   format repair.
7. **Live conformance test** mirroring `live_codex_conformance.rs`:
   opt-in (same environment-variable convention, hermetic suite
   unaffected), host-run by the operator, proving the pinned runtime
   completes a turn against the facade end-to-end.

## 3. Acceptance criteria

Phase A (first take):

1. [ ] Capture listener binary builds with existing workspace
   dependencies only; records all traffic (redacted authorization);
   serves a hand-authored conformant SSE reply on `/v1/messages`;
   404s AND records non-enumerated paths.
2. [ ] `CLAUDE_RUNTIME_PIN = "2.1.331"` constant with procedure-doc
   agreement test.
3. [ ] Committed verbatim operator capture procedure at
   `docs/reports/phase-3/SALSA-3-31-capture-procedure.md`, executable
   without interpretation.

Phase B (after the operator commits fixtures):

4. [ ] Frozen profile module with profile id, endpoint enumeration,
   allowed-key lists, and parse functions derived from committed
   `claude-*` fixtures; every unknown key, endpoint, or non-streaming
   request is rejected as an unsupported shape (fail closed).
5. [ ] Unit tests parse the committed fixtures; a deliberately
   perturbed fixture (extra key, wrong role, non-streaming) is
   refused in tests.
6. [ ] Identity/credential transport proven environment-only by the
   fixtures: the token value appears in no argv, config, log, or
   committed fixture.
7. [ ] Spend attribution rows for a facade-served Claude request carry
   gateway-metered usage and the stage identity, indistinguishable in
   schema from Codex-served rows.
8. [ ] Codex profile behavior is byte-for-byte unchanged (existing
   facade and wire-profile tests pass unmodified).
9. [ ] Opt-in live conformance test exists and the hermetic suite is
   unaffected.

Every take:

10. [ ] `cargo fmt --check`, `cargo clippy --workspace --all-targets
    -- -D warnings`, `cargo test --workspace` green from `crates/`.

## 4. Out of scope

- Executing the pinned Claude Code runtime inside stage sandboxes, or
  performing the wire capture from a sandboxed workload — operator
  host work by design (runtime authorization report §3).
- Stage-runner adapter, sandbox image packaging/distribution, or
  per-stage harness selection (SALSA-3-32).
- Any change to the Codex profile, including removal of the
  superseded chat profile.
- Website or documentation copy changes beyond the capture procedure
  and capture report named above.
- Supporting unpinned/auto-updating Claude Code versions.

## 5. Permitted new dependencies

None. The capture listener uses only dependencies already in the
workspace graph. JSON handling stays in-house, as with the Codex
profile. The pinned Claude Code binary is a runtime artifact on the
operator host, never a crate dependency and never committed
(packaging belongs to SALSA-3-32).
