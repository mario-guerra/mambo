# MAMBO-8-02 — Google Vertex provider: move the active LLM stack to Gemini

**Sprint:** 8 · **Priority:** P0 · **Effort:** L · **Status:** BUILDING

**Depends on:** nothing open. Blocks the MAMBO-8-01 dogfood run, which
the operator has directed to execute on Google models.

**Spec basis:** operator directive (2026-12-09): "I want to transition
the MAMBO platform off of the current hosted provider and onto Google Vertex, to use
Neon or Carbon/Argon for the deep work and Hydrogen for the
coding/fixes. If the pipeline needs a classification or routing model,
then Flash-lite can be used. ... the entire LLM stack needs to be
moved off of the current provider, although it will remain a supported provider,
and onto Google's model family."

## 1. Why

Every active route in `config/routing.v2.toml` points at the
operator's current hosted resource through two provider clients
(`openai-compatible`, `anthropic-messages`). The operator is moving
the platform's active inference to Google Vertex AI (Gemini family).
Current-provider support is retained — clients, env plumbing, and harness
profiles stay functional — but no active route references it after
this ticket. Provider portability is itself a product claim for an
enterprise-facing factory: this ticket proves the model layer swaps
without touching stage contracts or orchestration.

## 2. Required change

### 2.1 New provider: `google-vertex` (crates/model-gateway)

1. Add a `google-vertex` provider to the model gateway speaking
   Google's key-authenticated Gemini surface. Two wire-identical
   deployments exist; the base URL is operator-configurable and the
   builder verifies which one serves the assigned models under the
   operator's key, defaulting to whichever does:
   - Vertex AI **express mode** (`aiplatform.googleapis.com`) — plain
     API key, no project/location plumbing;
   - the Gemini Developer API
     (`generativelanguage.googleapis.com/v1beta`), including its
     OpenAI-compatible endpoint (`/openai/`) where the key is a
     standard Bearer token.
   Reuse the existing OpenAI-compatible request/response/usage
   handling wherever it genuinely matches the wire; divergences get
   fixture-backed tests, not assumptions.
2. **Auth is a static API key — operator friction must match the
   existing provider pattern (paste one key into `.env`, done).** No
   gcloud, no OAuth, no ADC required. Env surface (names final at
   implementation, documented in `.env.example`):
   `MAMBO_GOOGLE_API_KEY` (required),
   `MAMBO_GOOGLE_BASE_URL` (optional endpoint override),
   `MAMBO_GOOGLE_ACCESS_TOKEN` (optional OAuth bearer override for
   full project-scoped Vertex setups — supported as a pass-through,
   never required; MAMBO performs no token minting or refresh).
   Key injection per endpoint convention (`x-goog-api-key` header or
   Bearer), covered by wire fixtures.
3. Existing providers are untouched and remain selectable: the current hosted provider
   stays a supported provider with its env plumbing intact.

### 2.2 Routing policy update (config/routing.v2.toml)

4. Repoint every active route to Gemini on the `google-vertex`
   provider, following the file's in-place edit precedent (dated
   operator-authorization comment per change; this directive is the
   authorization). Stage mapping per the operator:
   - Deep work — `product`, `architect`, `revise`, `tickets`, `pm`,
     `critique`, `happy-gate`, `review`: the strongest available of
     gemini-4-neon / gemini-4-carbon / gemini-4-argon (builder
     verifies availability in the operator's project and documents
     the choice in the route comment).
   - Coding — `code`, `fix`: gemini-4-hydrogen.
   - Classification/routing stages: Gemini Flash-Lite is the
     designated model IF such a route exists or is added; today none
     does (`intake-classify` and `context-snapshot` are deterministic)
     — record this in a comment so the designation is durable.
   - **Different-model independence holds:** review (Neon/Carbon/
     Argon) differs from code/fix (Hydrogen).
5. Price cards: seed per-token prices from current public Vertex list
   prices, marked operator-seeded pending ADR-0006 recalibration, like
   every existing card. `expected_case_usd` values carry over.

### 2.3 Execution harness (config/harness.v1.toml + stage-runner)

6. Route `code`/`fix` through the existing `codex` harness pointed at
   Google's OpenAI-compatible endpoint via the existing
   `codex_config_overrides(base_url, model)` seam, with
   `MAMBO_GOOGLE_API_KEY` supplied as the harness's API key (the
   OpenAI-compatible surface accepts it as a Bearer token). If the
   pinned Codex CLI cannot
   complete a real stage against Vertex (wire or auth incompatibility
   discovered during live validation), STOP and escalate with the
   captured evidence — do not build a new harness inside this ticket.
7. The `claude` harness profile remains intact (current-provider support).

### 2.4 Operations (infra/compose, doctor)

8. `.env.example` documents the new variables; `infra/compose/README.md`
   gains the Google credential procedure (where to create the API
   key, paste into `.env`, restart per the 5-05 pattern — one
   paragraph, same friction as the existing provider keys). The real `.env` is
   operator-managed and untracked — the builder NEVER writes
   credentials anywhere tracked.
9. `mambo doctor` gains Google checks following the standard doctor
   pattern: key present, endpoint reachable with the key, configured
   models resolvable.

## 3. Acceptance criteria

1. [ ] `google-vertex` provider lands in model-gateway with
   fixture-backed wire tests (request shape, response parse, usage
   extraction, error taxonomy incl. 401-refresh path) — same test
   discipline as the existing providers in `tests/facade.rs`.
2. [ ] Auth: wire fixtures cover key injection per endpoint
   convention (header and Bearer), the 401/403 error taxonomy, and
   the optional bearer-token pass-through; no new crate deps, no
   token minting or refresh logic anywhere.
3. [ ] All active routes in `config/routing.v2.toml` point at
   `google-vertex` Gemini models per the §2.2 mapping, with dated
   authorization comments and seeded price cards; review model ≠
   code/fix model.
4. [ ] `code`/`fix` harness path configured for Vertex via the codex
   overrides seam; `claude` harness profile untouched.
5. [ ] The current provider remains functional: existing provider
   unit/fixture tests still pass unmodified.
6. [ ] `.env.example` + compose README document setup; `mambo doctor`
   validates the Google prerequisites (key present, endpoint
   reachable, models resolvable) and fails informatively when absent.
7. [ ] Live validation (operator-credentialed): one real planning
   stage and one real execution stage complete against Vertex with
   spend attributed in the ledger (evidence sequence cited in the
   stage report).
8. [ ] DoD: `cargo fmt --check`, `cargo clippy --workspace
   --all-targets -- -D warnings`, `cargo test --workspace` green from
   `crates/`.

## 4. Out of scope

- Removing or deprecating the existing providers, env vars, or the
  `claude` harness (the current provider remains supported).
- New harness implementations (escalate instead, §2.3.6).
- Stage contract, schema, or orchestration changes — the swap must
  land entirely in gateway + config + ops surfaces.
- ADR-0006 price recalibration (seeded prices only).
- Streaming, multimodal, or Gemini-specific features beyond what the
  pipeline uses today.

## 5. Permitted new dependencies

None (crates), no new host tools. The only new operator prerequisite
is a Google API key pasted into the untracked `.env` — identical
friction to the existing provider keys. The pinned Codex CLI version
does not change.

## Live seams

1. **Fixture-backed wire tests vs the real Vertex endpoint** — live
   check: AC7's operator-credentialed run of one planning stage and
   one execution stage against the real endpoint, spend visible in
   the ledger.
2. **Key auth against the real endpoint** — fixtures simulate the
   401/403 taxonomy; live check: the AC7 run authenticates with the
   operator's real key, and the doctor check proves endpoint
   reachability + model resolution with that key.
3. **Codex harness ↔ Vertex compatibility** — assumed via the
   overrides seam; live check: the AC7 execution stage runs the real
   pinned Codex CLI against Vertex end-to-end, with escalation (not
   workaround) on incompatibility.

## 6. Validation

- `cargo test -p model-gateway` (new provider + auth fixtures), then
  workspace DoD from `crates/`.
- `mambo doctor` with and without `MAMBO_GOOGLE_API_KEY` configured.
- AC7 live run with operator credentials; evidence sequence cited.
