# Production-readiness audit — 2026-11-29

Structured audit of the SALSA software factory against the 9 operational
categories in [audit_criteria.md](./audit_criteria.md), organized into the
three maturity tiers that document prescribes. Every verdict is grounded in
repository evidence (code, config, contracts, CI), not documentation claims
alone.

**Scoring key:**

- ✅ **Pass** — implemented and enforced in code/config
- ⚠️ **Partial** — designed/documented but not enforced, or deliberately
  n=1-scoped (usually with a [gap-ledger](../enterprise-gap-ledger.md) entry)
- ❌ **Fail** — gap; not implemented anywhere

---

## Tier 1 — Safe to Turn On (Categories 3, 5, 6)

*Gate: no automated PR touches a real repo until every row passes.*

| # | Control | Pass criteria | Red flags | Verdict | Evidence / gap |
|---|---|---|---|---|---|
| 1.1 | Sandbox isolation | Ephemeral per-task sandbox from pinned image, destroyed on completion | Reused containers; floating tags; shared state | ✅ | `config/plane-a.toml` pins the sandbox image by manifest digest; `crates/sandbox` loader is fail-closed on unpinned references and unknown stage names |
| 1.2 | Egress control | Outbound allowlist per stage; denials logged as policy events | Open internet from sandbox; silent denials | ⚠️ | Plane A: squid forward proxy with per-stage exact-hostname allowlists ✅. Plane B (macOS): internet egress open, user-space UID isolation only — ledger #17, #19 |
| 1.3 | Branch/merge locks | Write locked to a single working branch; zero merge permissions for the factory | Bot can push `main` or approve its own PR | ✅ | GitHub App with minimum permissions and no bypass; branch protection enforces human review for every tier (ADR-0004, ledger #21) |
| 1.4 | Execution timeouts & retry caps | Hard wall-time per run; bounded retries and verdict loops | Unbounded loops; overnight runaways | ✅ | `wall_time_seconds`, `max_attempts: 1–2`, `max_loops: 2` in every `contracts/stages/*.json` |
| 1.5 | Spend caps | Per-run **and per-day** hard caps | Only per-request caps; invoice-time discovery | ⚠️ | Per-request budgets ($5 planning / $15 execution) + expected-case admission with safety factor in `config/routing.v2.toml`. **No daily/global factory-wide cap in `crates/model-gateway/src/budget.rs`** |
| 1.6 | Kill switch | Global stop for all active runs + per-run kill from the ticket | Kill switch "planned", not implemented | ❌ | Deferred to Phase 3 (README); no kill verb in `crates/salsa-cli` |
| 1.7 | Dry-run mode | Full workflow executes with no external side effects | Cannot rehearse without posting PRs | ❌ | No dry-run mode anywhere in crates |
| 1.8 | Credential hygiene | No long-lived credentials in the sandbox; scoped tokens actively revoked | Standing PATs; unrevoked tokens | ✅ | Per-stage installation tokens scoped to the single repo in the request envelope, actively revoked; failed revocation is a typed security event (`crates/gh/src/credentials.rs`, ADR-0004) |
| 1.9 | Secret scanning on diffs | Automated scan on every generated diff | No gitleaks/trufflehog-class check | ❌ | No scanner found anywhere in repo or CI |
| 1.10 | Protected-file rules | Human sign-off for CI configs, auth, migrations, factory settings | Agent can edit its own guardrails | ✅ | `.lockedfiles` T3 freeze for the factory repo; per-ticket path allowlists in sprint tickets |
| 1.11 | PII/secret scrubbing of inputs | Tickets/comments scrubbed before the agent reads them; `.env`/secret files read-blocked | Agent prompt contains secrets or PII | ❌ | No scrub/PII module in crates; redaction exists only ad-hoc in the `gh` crate |
| 1.12 | Prompt-injection defenses | Defenses on tickets, comments, READMEs feeding prompts | Untrusted text passed verbatim to models | ❌ | No injection handling found |
| 1.13 | Dependency & package verification | Vulnerability scanning + hallucinated-package/typosquat checks per PR | No cargo-audit/deny or dependabot | ❌ | None of `cargo-deny`, `cargo-audit`, dependabot present |
| 1.14 | Deterministic checks before LLM review | Lint/type/test run as plain code; CI is the source of truth | Trusting the agent's "tests pass" claim | ⚠️ | Deterministic `test` stage (`contracts/stages/test.v0.json`) + `config/test-commands.v1.toml` ✅. **But the only GitHub workflow (`.github/workflows/contracts.yml`) covers `contracts/**` — `cargo fmt/clippy/test` never run in CI** |
| 1.15 | Test-deletion guard | Agent cannot delete failing tests to go green | Delete-only diffs pass review | ❌ | Not implemented (execution loop is Phase 2, in design) |
| 1.16 | Evaluator independence | Reviewer never grades its own work | Self-grading verdicts | ✅ | Enforced at the schema level and conformance-tested (`contracts/tests`, risk-tiers policy) |
| 1.17 | Audit trail | Complete what-ran/changed/approved record, tamper-evident | Mutable or gap-prone logs | ✅ | SHA-256 hash-chained evidence store, grant-level immutable rows, `salsa verify-chain` on a daily timer and before autonomy decisions (ADR-0007). Best-in-class |

**Tier 1 score: 7 ✅ / 3 ⚠️ / 7 ❌**

---

## Tier 2 — Reliable & Repeatable (Categories 1, 2, 7)

| # | Control | Pass criteria | Red flags | Verdict | Evidence / gap |
|---|---|---|---|---|---|
| 2.1 | Spec & ticket readiness | Self-contained tickets, testable acceptance criteria, human-approved spec and plan | Agent guesses requirements | ✅ | Request envelope schema; 19 executed Phase 1 tickets with binary acceptance criteria, dependency graph, per-ticket allowlists |
| 2.2 | Triage gate / human routing | Vague tickets bounce to humans; open questions escalate instead of improvising | Model improvises on ambiguity | ⚠️ | `intake-classify` stage + proven critique-escalation-to-human-disposition path (Phase 1 exit). No vagueness-bounce rule at intake itself |
| 2.3 | Trigger hygiene | Idempotent triggers; webhook signature verification; fallback poller | Duplicate runs; unauthenticated triggers | ⚠️ | `idempotency_key` on every stage contract ✅. Intake is CLI-only today — webhook verification and poller are an untested surface that becomes ❌ the day a tracker is wired in |
| 2.4 | Repository hygiene | Clean build from fresh checkout; deterministic setup | Laptop-state dependencies | ✅ | Pinned `rust-toolchain.toml`, committed lockfiles, compose stack, `crates/Makefile` |
| 2.5 | ADRs & domain rules | Documented and accessible to the agent | Relitigating past decisions | ✅ | 8 accepted ADRs + frozen reference architecture + versioned skills in `.agent/workflows/` |
| 2.6 | Code map & context slicing | Queryable dependency/AST map; relevant-slice prompts | Whole-repo prompt stuffing | ⚠️ | `repomap.v2` scoped two-tier map, digest-addressed and replayable ✅. No call-graph ("what calls what I'm changing") — ledger #14, #24 |
| 2.7 | Prompts version-controlled | In git, peer-reviewed, version stamped per run | Prompts in a dashboard; no lineage | ✅ | Skills library in git; routing-table version stamped on every attribution row |
| 2.8 | Golden set + adversarial evals | Curated historical set; ugly-edge-case evals; deployment gates on eval failure | Prompt/model changes ship unevaluated | ❌ | Explicitly deferred — ledger #12. No eval suite, no deployment gates, no silent-model-update playbook |
| 2.9 | Tracing & lineage | Self-hosted full traces; unbroken request→stage→PR chain; cross-checks | Divergent cost/trace/evidence stories | ✅ | OTel GenAI spans, attribution rows, `crates/consistency` joins evidence ↔ spans ↔ attribution so the three stories cannot diverge silently |
| 2.10 | Durable run state | Real database + checkpointing; resume without double-billing | Ephemeral agent memory | ✅ | Restate + Postgres (ADR-0001) |
| 2.11 | Log sanitization | Zero secrets/PII in traces and logs, tested | Tokens in spans | ⚠️ | Redaction exists in the `gh` crate; no systematic, invariant-tested sanitization layer across gateway traces |
| 2.12 | Backlog alerts & cycle metrics | Alerts fire before humans ask; metrics derived from trace chains | Silent stalls | ❌ | No alerting infrastructure exists or is claimed — ledger #22 |

**Tier 2 score: 6 ✅ / 4 ⚠️ / 2 ❌**

---

## Tier 3 — Production Scale (Categories 4, 8, 9)

| # | Control | Pass criteria | Red flags | Verdict | Evidence / gap |
|---|---|---|---|---|---|
| 3.1 | Central gateway, provider keys isolated | All model calls via one gateway; keys never leave it | Direct vendor SDK calls | ⚠️ | Metered gateway is real (`crates/model-gateway`), but CLI agents bypass it with post-hoc cost reconciliation — ledger #7 |
| 3.2 | Models in config, not code | Swap models with no code deploy | Hardcoded model names | ✅ | `config/routing.v2.toml`; changes are versioned policy bumps |
| 3.3 | Fallback providers & deprecation playbook | Automated failover; written vendor-migration plan | Single-provider hard dependency | ❌ | One provider per route, fail-closed; routing history shows manual swaps; no playbook |
| 3.4 | Rate limiting & scoped budgets per team | A noisy repo cannot starve others | Shared unmetered pool | ❌ | n=1; no per-team keys or limits (acceptable now, required for the product claim) |
| 3.5 | Same-day spend alerts + unit economics | Alert before the invoice; cost per merged PR | Raw token counts only | ⚠️ | Cost-per-accepted-outcome computed from attribution actuals ✅; no alerting → no same-day alerts ❌ |
| 3.6 | Config-driven adapters | Tracker/git-host/CI adapters swappable | Single-host hardwiring | ⚠️ | Contracts are plane/host-neutral by design, but only a GitHub adapter exists |
| 3.7 | Ownership & portability | Infrastructure you own; builds without the AI vendor | Vendor-hosted orchestration | ✅ | Local-first compose stack; self-hosted Restate/Postgres/OTel; codebase builds with zero AI-vendor dependency |
| 3.8 | Local AI tool governance | Policy for local agents (Cursor/Claude/Codex); seat telemetry; MDM | Ungoverned local agents with repo access | ❌ | Nothing; moot at n=1 but a stated product gap |
| 3.9 | Factory IaC + environment isolation | dev/staging/prod for the factory itself | Testing prompts in prod | ❌ | Single local environment; compose files are versioned but one-env |
| 3.10 | Factory CI/CD + orchestration tests | Factory ships with product-grade pipeline; LLM-free unit tests | No CI on the factory's own code | ⚠️ | Rich local per-crate test suites ✅; **the only GitHub workflow covers `contracts/**` — fmt/clippy/test never run in CI** |
| 3.11 | On-call, runbooks, postmortems | Rotation + "factory opened 40 broken PRs" runbook | Fail-closed-and-hope | ❌ | Ledger #22: paging = local notification to the sole operator; `docs/operations/` has one document |
| 3.12 | Human sign-off, role separation, bus factor > 1 | Every merge human-approved; distinct roles; company-owned accounts | One person is requester/approver/sampler | ⚠️ | Merge sign-off enforced for every tier ✅; but a single operator fills all roles (ledger #8, #25) and identity is asserted strings, not authenticated |
| 3.13 | Changelog & internal docs | Engineers know when and why factory behavior changed | Silent behavior drift | ⚠️ | Versioned configs + formal amendment discipline serve partially; no operator-facing changelog |

**Tier 3 score: 2 ✅ / 6 ⚠️ / 5 ❌**

---

## Gap analysis — what blocks "production-worthy"

The project is exceptionally strong where most prototypes are weakest
(tamper-evident evidence, frozen contracts, budgets with admission control,
evaluator independence, credential discipline) and weak in conventional
operational hygiene. The [enterprise gap ledger](../enterprise-gap-ledger.md)
honestly covers 25 deliberate cuts, but several Tier 1 gaps below are **not
in the ledger** and are prerequisites for Phase 2 — the first phase that
writes code against a real repository.

### Must fix before Phase 2 turns on (Tier 1 blockers)

1. **No Rust CI** (1.14, 3.10). `cargo fmt/clippy/test` run only on the
   operator's laptop; the definition-of-done is honor-system. One workflow
   file fixes this — the highest-ROI item in this audit.
2. **No secret scanning on generated diffs** (1.9) and **no dependency
   vulnerability scanning** (1.13). Add `gitleaks` + `cargo-deny`/
   `cargo-audit` to CI and as a deterministic verification stage.
3. **No kill switch** (1.6). Currently scheduled for Phase 3; it should land
   *before* the execution loop, not after. A `salsa kill --all` that fences
   Restate invocations is the minimum viable form.
4. **No prompt-injection or input-scrubbing layer** (1.11, 1.12). The
   execution loop will feed repository content (READMEs, code comments,
   issue text) into coding agents — the classic attack path.
5. **No test-deletion guard** (1.15). Should be a deterministic rule in the
   `review`/`test` stage, not a prompt instruction.
6. **No daily/global spend cap** (1.5). Per-request caps do not stop a queue
   of requests; add a factory-wide daily ceiling in the gateway budget
   module.
7. **No dry-run mode** (1.7). Needed to rehearse the execution loop against
   a real repo without external side effects.

### Should fix during Phase 2 (Tier 2)

8. **Eval pipeline** (2.8) — the largest ledger-acknowledged gap: no golden
   set, no adversarial cases, no gate on prompt/routing changes.
   Sampling-floor labels are already accumulating; start consuming them.
9. **Minimal alerting** (2.12, 3.5). Even single-operator, a scheduled job
   checking `verify-chain`, queue depth, and daily spend with one
   notification channel closes three audit rows.
10. **Systematic log/trace sanitization** (2.11). Make it a tested invariant
    like the consistency checks, not ad-hoc redaction.

### Required for the product claim (Tier 3)

11. **Factory environment isolation + deployment pipeline** (3.9, 3.10) —
    you cannot safely change the factory that is running jobs.
12. **Provider fallback + deprecation playbook** (3.3). Fail-closed is safe,
    but a single-vendor outage halts the factory.
13. **Bus factor / role separation / authenticated identity** (3.12).
    Ledger #25's IdP swap is the scaling path; sequence it before any n>1
    adoption.
14. **Runbooks and on-call** (3.11). Write the "factory opened 40 broken
    PRs" runbook now, while failure modes are fresh from dogfooding.

---

*Method: criteria from [audit_criteria.md](./audit_criteria.md); evidence
gathered 2026-11-29 by direct inspection of `crates/`, `config/`,
`contracts/`, `infra/`, `.github/workflows/`, `.lockedfiles`, and
`docs/` (ledger, policies, operations).*
