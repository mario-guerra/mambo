# Remediation plan — production-readiness audit 2026-11-29

Operator-approved disposition of every non-passing row in
[audit-report-2026-11-29.md](./audit-report-2026-11-29.md). This is the
auditor's re-verification document: each row names its remediation, the
owning workstream/ticket, and the **verification evidence** the auditor
should check once the row flips. Status values: `OPEN`,
`IN REMEDIATION`, `REMEDIATED (pending re-audit)`, `VERIFIED` (auditor
only), `DEFERRED (ledger #N)`, `DISPUTED`.

Authority: Phase 3 scope Amendment A1
(`docs/tickets/phase-3/SCOPE.md`), ratified 2026-11-29 by
operator/mario-guerra. W0 = hardening sprint preceding all other
Phase 3 workstreams.

## Context corrections to the audit

Two findings the factory asserts back to the auditor; verdicts remain
theirs to flip:

- **Audit framing "must fix before Phase 2 turns on" is already moot:**
  Phase 2 completed and a factory-authored PR (#1) merged to this repo
  on 2026-11-29. The Tier-1 gate is in breach *now*; W0 is sequenced
  first for exactly that reason.
- **Row 1.15's family has a live incident:** merging PR #1 silently
  deleted `infra/compose/.env.example` (tracked-but-ignored file lost
  by result-tree construction; escalation **E2-22**). Review GO, test
  PASS, and publish admission all missed it. W0-5 remediates both the
  audit row and the incident.
- **Row 1.7 (dry-run) is disputed as ❌, claimed ⚠️:** execution is
  fully sandboxed with no external side effects, and publication is a
  separate operator-invoked verb — the dogfood ran 8 full pipelines
  before anything touched GitHub. The unremediated residue is publish
  rehearsal, scoped as W0-6.

## Tier 1 rows

| Row | Finding | Disposition | Owner | Status | Verification evidence (for auditor) |
|---|---|---|---|---|---|
| 1.2 | Plane B egress open | DEFERRED — pre-existing ledger #17/#19; Plane B is not used by the execution loop | — | DEFERRED (ledger #17, #19) | Ledger rows; no Plane B stage contracts |
| 1.5 | No daily/global spend cap | Global daily ceiling in gateway budget module; admission refuses at ceiling | W0-4 | REMEDIATED (pending re-audit) | `[daily_ceiling] usd = 50.0` in `config/routing.v2.toml` (startup rejects missing/zero/negative); durable UTC-day ledger `model_gateway_daily_spend` (migration 0002) with atomic reserve-at-admission; typed `BudgetStop::DailyCeilingReached` refusal before any provider work; refusal/no-attribution/span-event tests in `crates/model-gateway/tests/gateway.rs`, pool-backed concurrency (64 tasks), restart-durability, and UTC-rollover proofs in `crates/model-gateway/tests/ledger_postgres.rs` (all green against the SF-1-04 stack); `factory-daily-ceiling:` defect + `budget-admission-refused` typing on the evidence chain (`crates/orchestration/src/workflow.rs` tests); live refusal evidence record pending next dogfood — see `docs/reports/phase-3/SALSA-3-04-exit-note.md` |
| 1.6 | No kill switch | `salsa kill <id>` / `--all`: fence Restate, kill sandboxes, typed evidence record | W0-3 | REMEDIATED (pending re-audit) | `salsa kill` in `crates/salsa-cli/src/kill.rs` (unit + fake-admin integration tests); live kill record seq 164 for request `01a22937-614d-7d55-8158-e43782f645ef` with green `verify-chain` — see `docs/reports/phase-3/SALSA-3-03-exit-note.md` |
| 1.7 | No dry-run | DISPUTED ❌→⚠️ (see above); residue: publish rehearsal | W0-6 | REMEDIATED (pending re-audit) | `salsa publish --dry-run` (SALSA-3-06) runs the real read-only admission prefix (`crates/gh/src/publish.rs::plan_publish`) for both targets and renders branch/delta/commit/PR/envelope intent instead of executing; zero-side-effect proofs (no mint via credential audit, no ref moved, no publication record) in `crates/gh/tests/dry_run.rs` + gated `crates/gh/tests/publication.rs`; live rehearsal with before/after `credential_mints` = 2/2 — see `docs/reports/phase-3/SALSA-3-06-exit-note.md` |
| 1.9 | No secret scanning on diffs | gitleaks in CI + deterministic publish-admission guard | W0-2 | REMEDIATED (pending re-audit) | Pinned gitleaks 8.30.1 (sha256-verified) `gitleaks` CI job over the full tree + fail-closed `crates/gh::scan` secret guard at publish admission; seeded synthetic-secret refusal test (`crates/gh/tests/scanners.rs`, path + rule id only); red/green CI run URLs pending operator push (see `docs/reports/phase-3/SALSA-3-02-exit-note.md`) |
| 1.11 | No PII scrubbing of inputs | DEFERRED — n=1, operator-authored tickets, no regulated data | ledger (new row) | DEFERRED | New gap-ledger row 26 with scaling path |
| 1.12 | No prompt-injection defenses | Documented structural defense model + provenance labeling + injection-aware stage skills; no scanner claims | W0-7 | REMEDIATED (pending re-audit) | `docs/reports/phase-3/injection-defense-model.md`; hostile-ticket delimiter unit test; repinned code/review/fix skill hashes |
| 1.13 | No dependency verification | cargo-deny (advisories, sources, licenses) in CI + publish-admission guard on manifest changes | W0-2 | REMEDIATED (pending re-audit) | `deny.toml`; pinned cargo-deny 0.18.9 `cargo-deny` CI job (advisories/bans/licenses/sources, advisory-db pinned at `ea5dfbd1`, fetch disabled) + fail-closed advisory guard on Cargo deltas at publish admission; RUSTSEC-2020-0071 refusal fixture (`crates/gh/tests/scanners.rs`); run URLs pending operator push (see `docs/reports/phase-3/SALSA-3-02-exit-note.md`) |
| 1.14 | DoD not in CI | Rust CI: fmt, clippy `-D warnings`, workspace tests, ajv suite on every PR/push | W0-1 | REMEDIATED (pending re-audit) | `.github/workflows/rust-ci.yml`; local DoD and ajv suite green; red/green run URLs pending operator push |
| 1.15 | No test-deletion guard | Deterministic publish-admission guards: unexplained deletions (incl. tracked-but-ignored, = E2-22 fix) and test deletion/weakening | W0-5 | REMEDIATED (pending re-audit) | `crates/gh` deterministic tree guard tests; tracked-but-ignored publication regression; E2-22 closure citing `e3b0192` |

## Tier 2 rows

| Row | Finding | Disposition | Owner | Status | Verification evidence |
|---|---|---|---|---|---|
| 2.2 | No vagueness-bounce at intake | Remediated by W1 ticket lint: intake rejects non-conforming tickets fail-closed | W1 | OPEN | `salsa ticket lint`; intake rejection test |
| 2.3 | Webhook surface untested | In scope with the first non-CLI intake: signature verification + poller land with W2, not after | W2 | OPEN | Webhook sig-verify code + tests in the W2 adapter |
| 2.6 | No call-graph context | DEFERRED — pre-existing ledger #14/#24 (code-index service) | — | DEFERRED (ledger #14, #24) | Ledger rows |
| 2.8 | No eval pipeline | DEFERRED to Phase 4 with named precondition: sampling-floor labels accumulating since Phase 2 become the golden-set seed | ledger (new row) | DEFERRED | New gap-ledger row 27 |
| 2.11 | Ad-hoc log sanitization | Systematic invariant: sanitization test suite over gateway traces/logs, same posture as consistency checks | W3 | OPEN | Invariant tests in `crates/consistency` or gateway; seeded-secret trace test |
| 2.12 | No alerting | Minimal alerting absorbed into W3: scheduled verify-chain + queue depth + daily spend, one notification channel | W3 | REMEDIATED (pending re-audit) | Alerting half (SALSA-3-20): `alerter` compose service (`crates/alerter`, `infra/compose/Dockerfile.alerter`) runs all three checks on a 300 s interval over read-only connections (`default_transaction_read_only=on`) with a durable dedup/reminder/recovery journal and exactly one channel (local JSONL default, generic webhook opt-in); fired `chain_broken`/queue/`daily_spend_warning` test alerts from the gated suite (`crates/alerter/tests/alerter_postgres.rs`), offline boot/channel/engine suites green; live compose fired-alert verification pending operator run — see `docs/reports/phase-3/SALSA-3-20-exit-note.md`. Metrics/cycle-time half of this row stays open (deferred per ticket Amendment A1) |

## Tier 3 rows

| Row | Finding | Disposition | Owner | Status | Verification evidence |
|---|---|---|---|---|---|
| 3.1 | CLI agents bypass gateway | DEFERRED — pre-existing ledger #7 (post-hoc reconciliation is the n=1 design) | — | DEFERRED (ledger #7) | Ledger row; attribution reconciliation tests |
| 3.3 | No provider fallback/playbook | DEFERRED — written deprecation/migration playbook added as docs; automated failover deferred | ledger (new row) | DEFERRED | New gap-ledger row 28; playbook doc |
| 3.4 | No per-team limits | DEFERRED — n=1 by design | ledger (new row) | DEFERRED | New gap-ledger row 29 |
| 3.5 | No same-day spend alerts | Folded into W3 alerting (see 2.12) | W3 | REMEDIATED (pending re-audit) | `daily_spend_warning` fires when `reserved_usd + attributed_usd` for the current UTC day reaches the warn fraction (default 0.8) of `daily_ceiling_usd` from `config/routing.v2.toml`, with exact-boundary unit coverage and a fired + recovered E2E in the gated suite (`crates/alerter/tests/alerter_postgres.rs`) — see `docs/reports/phase-3/SALSA-3-20-exit-note.md` |
| 3.6 | GitHub-only adapters | Partially remediated by W2 (second intake adapter proves the seam); git-host/CI adapters stay single | W2 | OPEN | W2 adapter behind config |
| 3.8 | No local-AI-tool governance | DEFERRED — moot at n=1 | ledger (new row) | DEFERRED | New gap-ledger row 29 (shared) |
| 3.9 | One environment | DEFERRED — staging environment for the factory deferred until n>1 adoption | ledger (new row) | DEFERRED | New gap-ledger row 30 |
| 3.10 | No factory CI | Same remediation as 1.14 | W0-1 | REMEDIATED (pending re-audit) | `.github/workflows/rust-ci.yml`; local DoD and ajv suite green; red/green run URLs pending operator push |
| 3.11 | No runbooks/on-call | Runbook doc ("factory opens broken PRs", "kill and recover", "chain verification fails") written during W0 while dogfood failure modes are fresh; on-call rotation deferred | W0 (doc) + ledger | OPEN | `docs/operations/runbooks.md` exists with the three scenarios |
| 3.12 | Single operator, asserted identity | DEFERRED to W4 (multi-user identity is the ratified scaling path; ledger #25 names the IdP swap) | W4 | OPEN | W4 identity work; ledger #25 |
| 3.13 | No operator changelog | Lightweight `CHANGELOG.md` for factory behavior changes, started at W0, maintained per merge | W0 (doc) | OPEN | Changelog exists and covers W0 merges |

## Standing rule

Every ticket that flips a row updates this file's Status column in the
same commit (the factory's own publish-admission guards do not apply to
status flips here — this file is remediation bookkeeping, not evidence;
the evidence is the chain, CI, and the tests named above).
