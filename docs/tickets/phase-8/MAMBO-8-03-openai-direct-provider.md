# MAMBO-8-03 — OpenAI-direct provider config: run the factory on api.openai.com

**Sprint:** 8 · **Priority:** P0 · **Effort:** S · **Status:** CLOSED — REVERTED

**Outcome (2026-12-10):** the swap landed (a671e2f), but the client
demo key expired upstream (`expired_secret_key`) before AC5's probe
could pass. Operator directive: route/harness pins restored to the
pre-swap state; the probe, env-swap docs, and test generalizations
remain.

**Depends on:** nothing open. Blocks program-20 (the Rehearsal v2
rebuild), whose pipeline runs MUST execute against the operator's
OpenAI demo key. Unrelated to and not blocked by MAMBO-8-02 (Google
Vertex), which remains parked by operator direction.

**Spec basis:** operator directive (2026-12-10): rebuild the
video-call-evaluation product as program-20 "using OpenAI...
endpoint and the key that was given to me for the demo...
a hundred dollar budget... using their spend." The
$100 grant (operator-stated: operator answer 2, 2026-12-10) funds
BOTH the factory's build-time model spend and the product's runtime
spend during live validation.

## 1. Why

Every active route points at the operator's existing hosted resource.
Program-20 must burn the client demo key on api.openai.com so the
build cost is attributable to that grant. Reconnaissance (2026-12-10)
confirms the gateway's `OpenAiCompatibleClient` already authenticates
with a standard `Authorization: Bearer` header — api.openai.com's
native convention — so this is a configuration-and-verification
ticket, not a provider implementation. The pinned Codex CLI's native
target is api.openai.com, simplifying the execution harness relative
to the current hosted-endpoint override.

## 2. Required change

### 2.1 Routing policy (config/routing.v2.toml)

1. Repoint every active route at OpenAI-platform models, following the
   file's in-place edit precedent (dated operator-authorization
   comment per change; this directive is the authorization). Proposed
   mapping — **operator ratifies this table before dispatch; the
   builder treats the ratified version as binding**:

   | Stage class | Stages | Proposed model |
   |---|---|---|
   | Deep work / authoring | `pm`, `product`, `architect`, `revise`, `tickets` | `gpt-6.1-terra` |
   | Gates / evaluation | `critique`, `happy-gate`, `review` | `gpt-6.2-sol` |
   | Code / fix | `code`, `fix` | `gpt-5.3-codex` |

   Rationale: gpt-6.2-sol is the strongest evaluator precedent we hold
   (it is v1's evaluation model, verified live); gpt-5.3-codex is
   codegen-specialized and preserves **different-model independence**
   (review model ≠ code/fix model); gpt-6.1-terra continues the
   terra-class authoring lineage. The program-10 verifier-gaming
   pathology was observed on gpt-5.6-terra builders — the codex-class
   builder is a deliberate variable change, reviewed under the same
   gates.

   **Ratified:** operator, 2026-12-10 — model mapping as proposed
   above ("looks good").
2. Seed price cards from https://openai.com/api/pricing/ at
   implementation time, dated-snapshot comment per card, marked
   operator-seeded pending ADR-0006 recalibration. `expected_case_usd`
   values carry over from the current cards.

### 2.2 Execution harness (config/harness.v1.toml)

3. `code`/`fix` move to the `codex` harness with
   `codex_config_overrides(base_url, model)` pointed at
   api.openai.com and the ratified builder model. The `claude` harness
   profile and the Anthropic relay env remain intact (supported, not
   active).

### 2.3 Environment and operations

4. Active-provider env swap, documented in `.env.example` and
   `infra/compose/README.md`: `MAMBO_MODEL_GATEWAY_BASE_URL` →
   `https://api.openai.com`, `MAMBO_MODEL_GATEWAY_API_KEY` → the demo
   key (operator pastes it; the builder NEVER writes credentials
   anywhere tracked). `MAMBO_ANTHROPIC_*` untouched. Restart per the
   5-05 procedure.
5. The builder verifies the relay's request paths against the real
   `/v1/responses` surface (fixture-level): if any provider-specific
   path/query segment (deployments, api-version) is currently
   constructed, generalize it behind the base URL with fixture tests;
   if none exists, record that finding in the stage report.

### 2.4 Live probe (the program-20 gate)

6. A scripted live check (pattern: v1's `probe:openai`), runnable by
   the operator with the real key in env, that performs ONE minimal
   real call per active path — gateway relay (planning-class route)
   and codex harness mint (builder route) — printing model, usage,
   and attributed cost on success; non-zero exit and provider error
   classification on failure. No offline test invokes the network.

### Demo-grant fencing (operator ratifies)

7. Partition of the $100 demo-key grant (operator-stated: operator directive, 2026-12-10):
   - $90 program envelope, passed as `--budget-usd 90` (operator-stated: "We can go as high as 90 for the program envelope", 2026-12-10).
   - $10 product runtime validation headroom, live v2 sessions (derived: remainder of the grant; v1 sessions cost well under $1 each, so this covers ~10+ real sessions).

   **Ratified:** operator, 2026-12-10 — $90 program envelope / $10 live-validation headroom (operator-stated: 2026-12-10). The
   factory-wide daily ceiling is NOT raised for this program; if the
   envelope exhausts, the pipeline stops honestly and the operator
   decides whether to spend buffer. No code change — this is a
   documented operating decision, and the envelope is operator-
   overridable at submission time via `--budget-usd`.

## 3. Acceptance criteria

1. [x] Routing table repointed per the operator-ratified mapping with
   dated authorization comments and snapshot-dated price cards;
   review model ≠ code/fix model.
2. [x] `code`/`fix` on the codex harness against api.openai.com; the
   claude harness profile and Anthropic env untouched and still
   passing their existing tests.
3. [x] Path-shape finding recorded (fixture-backed fix, or verified
   no-change); no gateway auth code change (bearer already native).
4. [x] `.env.example` + compose README document the swap; no secret
   appears in any tracked file (gitleaks clean as part of DoD).
5. [ ] Live probe script exists, documented, excluded from offline
   suites; operator executes it green with the demo key before
   program-20 dispatch (operator post-commit validation, evidence
   recorded in the run, not committed).
6. [x] DoD: `cargo fmt --check`, `cargo clippy --workspace
   --all-targets -- -D warnings`, `cargo test --workspace` green from
   `crates/`.

## 4. Out of scope

- Google Vertex work (MAMBO-8-02, parked).
- Any new provider client, auth mechanism, or crate.
- Multi-provider simultaneous routing (env swap is the mechanism;
  the previous provider remains configured-but-inactive).
- Raising the daily ceiling or any budget-code change.
- Any file in `products/`.

## 5. Permitted new dependencies

None.

## Live seams

1. **Gateway relay vs real api.openai.com** — fixtures stub the wire;
   live check: §2.4 probe's planning-route call with the real key,
   spend attributed in the ledger.
2. **Codex harness vs real api.openai.com** — the override seam is
   config; live check: §2.4 probe's harness mint, then program-20's
   first real code stage as the full-depth confirmation.
3. **Price-card accuracy** — seeded from the public pricing page; live
   check: the probe prints attributed cost for a known small call, and
   the operator eyeballs it against the pricing snapshot. Formal
   recalibration stays with ADR-0006 (out of scope).

## 6. Validation

From `crates/`: targeted `cargo test -p model-gateway` plus workspace
DoD. Operator: paste key, restart stack, run the §2.4 probe green.
Program-20 dispatch is gated on AC5.
