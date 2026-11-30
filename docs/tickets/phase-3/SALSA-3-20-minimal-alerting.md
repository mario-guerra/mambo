# SALSA-3-20 — Minimal alerting: verify-chain, queue depth, daily spend

**Sprint:** 3 / W3 · **Priority:** P1 · **Effort:** M · **Status:**
PLANNED (discovery merged 04de6be; implementation re-plan pending)

**Depends on:** SALSA-3-17 (queue-depth derivation). Touches
`crates/**` (a new alerter binary), `infra/compose/` (new service),
`docs/audit/remediation-plan-2026-11-29.md` (rows 2.12 and 3.5 only),
and `docs/reports/phase-3/`.

**Spec basis:** `SCOPE.md §W3` Amendment A1 ("W3 additionally absorbs
minimal alerting (audit rows 2.12/3.5)"); remediation plan rows 2.12
("scheduled verify-chain + queue depth + daily spend, one notification
channel") and 3.5 (same-day spend alerts).

## 1. Why

The factory currently fails silent: a corrupted evidence chain, a
stalled queue, or runaway same-day spend is discovered only when the
operator happens to look. Audit rows 2.12 and 3.5 scored this ❌ —
"alerts fire before humans ask." The system must notice its own
distress without anyone watching it; this is the self-sufficiency
ruling applied to observability.

## 2. Required change

1. An **alerter** binary (new workspace crate) that on a fixed
   interval runs three checks and emits an alert on failure:
   - **chain integrity** — the same verification `salsa verify-chain`
     performs, invoked through the existing library seam (not by
     shelling out to the CLI);
   - **queue depth** — via the SALSA-3-17 read-model library: alert
     when `escalated` is non-empty or when `awaiting-ratification` or
     `in-flight` counts exceed configurable thresholds, and on any
     `unreadable` run;
   - **daily spend** — current UTC-day spend (the SALSA-3-04 ledger)
     against a configurable warning fraction of the ceiling, so the
     alert fires before the hard stop does.
2. Exactly one notification channel abstraction with two
   implementations: a **local sink** (append-only, line-delimited JSON
   alerts file on an operator-visible volume) as the zero-dependency
   default, and an optional **generic webhook** (POST of the same JSON
   to an env-configured URL). Channel selection and thresholds come
   from env; no model-name or secret literals in tracked files.
3. Alerts MUST be deduplicated per condition while the condition
   persists (fire on transition into alarm, re-fire only after a
   configurable reminder interval, record recovery) so a standing
   condition does not flood the channel.
4. Deployment: a compose service following the existing pattern
   (Dockerfile, env-injected config, healthcheck), runtime entered
   before store construction per the SALSA-3-16 lesson, with an
   offline boot regression test spawning the real binary.
5. The alerter is read-only toward every factory store except its own
   alerts file: no tables, no migrations, no database writes.
6. Remediation-plan rows 2.12 and 3.5 flipped to
   `REMEDIATED (pending re-audit)` with verification evidence, in the
   same commit, and no other edit to that file.

## 3. Acceptance criteria

1. [ ] All three checks run on the configured interval against the
   live stack and stay quiet when healthy (exit note: alerter logs
   over several intervals).
2. [ ] A **fired test alert** for each check is demonstrated without
   harming the factory: chain check against a scratch database with a
   deliberately broken chain; queue-depth threshold temporarily set
   below the live count; spend warning fraction temporarily set below
   current spend. Exit note shows all three alert JSON lines.
3. [ ] Deduplication verified by test: a persisting condition yields
   one alert plus reminders at the configured interval, and a recovery
   event when it clears.
4. [ ] Webhook channel exercised in a test against a local HTTP
   listener (no external service); local-sink channel is the default
   with zero configuration beyond the database URL.
5. [ ] Compose service healthy (`docker compose build alerter && up -d
   alerter`); offline boot regression test passes unconditionally.
6. [ ] Rows 2.12 and 3.5 flipped with evidence in the same commit.
7. [ ] DoD green from `crates/`: `cargo fmt --check`, `cargo clippy
   --workspace --all-targets -- -D warnings`, `cargo test --workspace`;
   ajv suite green from `contracts/tests`.
8. [ ] Exit note in `docs/reports/phase-3/`.

## 4. Out of scope

- Dashboards or rendering of alerts (SALSA-3-19 shows queue depths;
  alert history UI is future work).
- Paging/escalation integrations (PagerDuty, email, Slack-specific
  formatting) — the generic webhook is the only remote channel.
- Auto-remediation of any alerted condition.
- Changes to the spend ceiling enforcement itself (SALSA-3-04).
- Metrics/cycle-time analytics (audit row 2.12's metrics half stays
  open; only the alerting half is in W3 scope per Amendment A1).

## 5. Permitted new dependencies

None. Workspace-existing crates only: tokio for intervals and
`reqwest 0.12` (already a dependency of four workspace crates, e.g.
`crates/intake/Cargo.toml:17`) for the webhook channel.

## 6. Amendment

(amended 2026-11-30, architect approval of the discovery specification,
`docs/reports/phase-3/SALSA-3-20-discovery.md` §12/§14)

- **Specification approved.** The §12 Implementation Specification in
  the discovery report is accepted as binding for SALSA-3-20-02; the
  §14 approval gate is satisfied by this amendment.
- **Read-only credential (discovery §7 judgment call): approved.** The
  alerter connects as `factory_writer` with
  `default_transaction_read_only=on` set at the connection level — no
  new role, no DDL, matching the `verify-chain` read-only-transaction
  precedent. A dedicated read-only role is enterprise hardening, not
  W3 scope.
- **Journal/sink split: approved.** `state.jsonl` (dedup/reminder
  state, always written) is distinct from `alerts.jsonl` (local
  channel sink); exactly one channel backend is instantiated per
  process.
- **Spend basis: approved.** The daily-spend check reads
  `reserved + attributed` to match the ceiling's own refusal scale.
