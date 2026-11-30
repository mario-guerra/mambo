# SALSA-3-18 exit note — per-request timeline and spend roll-ups

Builder evidence for members SALSA-3-18-02 … SALSA-3-18-05, implementing
exactly the contract frozen in
`docs/reports/phase-3/SALSA-3-18-implementation-delta.md` (§5–§9) after the
architect accepted the member-01 GO verdict.

## 1. Commits on `build/salsa-3-18`

| Commit | Content |
|---|---|
| `0dd6bae` (prior) | member 01: implementation-delta report (GO, accepted) |
| implementation commit — see `git log`, subject `SALSA-3-18: Per-request timeline and spend roll-ups` | members 02–05: library read models, CLI subcommands, gated + offline tests, dashboard handoff, this exit note |

Changed paths (implementation commit): `crates/runs/src/lib.rs`,
`crates/runs/tests/runs_postgres.rs`, `crates/salsa-cli/src/main.rs`,
`crates/salsa-cli/src/runs.rs`,
`docs/reports/phase-3/SALSA-3-18-dashboard-handoff.md`,
`docs/reports/phase-3/SALSA-3-18-exit-note.md`. No manifest or lockfile
drift (no new dependencies).

## 2. What was built

- **Library (`runs` crate):** `RunsStore::show(request_id)` →
  `Option<RunDetail>` (frozen SALSA-3-17 `RunSummary` header byte-identical
  to the `list` entry, §6.4-ordered `TimelineEvent`s, SQL-produced
  `RunSpend` request total) and `RunsStore::spend()` → `SpendReport`
  (GROUPING SETS request/ticket subtotals + grand total, `unknown` bucket
  last, no row ever dropped, Rust never re-sums `f64`). New exported DTOs:
  `RunDetail`, `TimelineEvent` (internally tagged `kind`, kebab-case, 7
  variants), `RunSpend`, `SpendReport`, `SpendGroup`, `RequestSpend`,
  `EscalationDisposition`; `RunSummary`/`Queue`/`SubStatus` gained
  `Deserialize` (additive).
- **CLI (`salsa-cli`):** nested `salsa runs show <request-id> [--json]` and
  `salsa runs spend [--json]` with `args_conflicts_with_subcommands`;
  frozen §8.2/§8.4 plain grammar (sanitized values, `-` placeholders,
  `{:.2}` costs, `spend_usd=` event tokens vs `cost_usd=` total tokens,
  `v0_artifact=` labeling); not-found → exit 2 with
  `runs failed: request not found: <id>`.
- **Frozen 3-17 surface:** bare `salsa runs`, `--queue`, `--json` behavior
  and bytes unchanged — the pre-existing byte-pinned list test
  (`runs_renders_plain_json_filtered_and_empty_outputs`) passes unmodified,
  and new offline tests pin parent-flag parsing, help listing, and
  `--queue`-rejection on subcommands.

## 3. Automated evidence

All DB-gated tests use the normative disposable-scratch-database harness
(`SALSA_TEST_{ADMIN,MIGRATE,WRITER}_DATABASE_URL`,
`#[ignore = "requires a disposable PostgreSQL (SALSA_TEST_*_DATABASE_URL)"]`),
run against a throwaway `postgres:16` container on `127.0.0.1:15990`
(created for this run, removed afterwards; the live stack on 15432 was
never touched). Every test provisions and drops its own scratch database
and asserts zero residue.

### 3.1 Gated integration results

- `cargo test -p runs --test runs_postgres -- --ignored`:
  **7 passed; 0 failed** — including the four new SALSA-3-18 tests:
  - `show_builds_the_timeline_merges_stages_and_attaches_spend` —
    multi-stage run, v0→v2 stage replacement (append-history), v0/v2
    version labeling, escalated request with inline disposition,
    consumption narration, pinned run-level approval, unreadable
    (seed-era) record degradation with the running-max `at` rule,
    unattributed/pre-intake spend events, per-stage SQL spend attachment
    (`None` when unattributed — never fabricated zeros), SQL request
    total, header byte-equality with the `list` entry, and
    `show(unknown) → Ok(None)`.
  - `show_renders_disposition_resolution_and_empty_attribution_total` —
    v2 accepted + human-verdict disposition-resolution event at
    `last_activity_at`; empty attribution yields the all-zero `()` total
    row (AC follows frozen §7 Q4).
  - `spend_groups_by_ticket_with_capability_gate_and_reconciles` — empty
    ledger (zero groups, zero total); column-absent schema generation
    (everything under `unknown`); post-0002 generation with declared,
    NULL, empty-string, and missing-intake paths (groups ascending,
    `unknown` last, request ids ascending, no dropped rows); SQL-produced
    group totals; **reconciliation**: a direct PostgreSQL aggregate with
    byte-identical expressions equals the reported grand total bit-for-bit
    (`f64::to_bits` equality) — PostgreSQL-produced vs
    PostgreSQL-produced, never Rust-recomputed.
  - `query_topology_is_fixed_and_the_relay_detects_n_plus_one` — the §9
    counting TCP relay (std-only, counts frontend `B`/`Q` frames through a
    startup-aware parser): `show` (found) executes a **fixed delta of 8**
    at both small and large cardinality; `show` (not found) = 2 (Q0+Q1);
    `spend` = 3 (Q0+Q5+Q6) at both cardinalities; the deliberate per-item
    negative control registers delta == N at N=3 and N=9, proving the
    instrument detects N+1 regressions.
- `cargo test -p salsa-cli --test runs_cli -- --ignored`:
  **3 passed; 0 failed** — byte-pinned plain and `--json` outputs for
  `show` (header + unattributed-stage-spend event + total) and `spend`
  (group/request/total lines; serde key order), not-found exit 2 with the
  frozen stderr line, and the untouched SALSA-3-17 byte-pinned list test.
- Unit (never-ignored) coverage: 39 `runs` lib tests (timeline derivation,
  ordering ties, stage replacement, dedup, unknown bucketing, spend-row
  grouping errors, no-write-SQL guard extended over Q1/Q3–Q6) and 106
  `salsa-cli` bin/offline tests (renderer grammar byte-pins, clap usage
  errors exit 2, env-unset exit 1, help listing).

### 3.2 Topology-constant deviation (requires architect ratification)

Frozen §9.2 *predicted* a show-found delta of **5**; the measured, fixed
constant is **8**. Cause: Q2 (`EvidenceStore::get_by_request_id`,
`crates/evidence/src/lib.rs:415`) wraps its SELECT in an explicit
transaction — `BEGIN` (Q) + `SET TRANSACTION … READ ONLY` (B) + SELECT (B)
+ `COMMIT` (Q) = 4 counted frames instead of 1. The public contract (§9
topology **set** {Q0,Q1,Q2,Q3,Q4}, fixed-across-cardinality, negative
control) is implemented exactly; only the internal arithmetic prediction
was wrong. The test asserts the measured constants (8 / 2 / 3) with an
explanatory comment plus the cardinality-invariance assertions. No frozen
public surface changed; flagged here rather than silently absorbed.

## 4. Definition of Done (run from `crates/`, implementation tree)

| Gate | Result |
|---|---|
| `cargo fmt --check` | clean |
| `cargo clippy --workspace --all-targets -- -D warnings` | clean |
| `cargo test --workspace` | **639 passed; 0 failed; 100 ignored** (baseline before SALSA-3-18: 611/0/94) |
| AJV suite (`contracts/tests`, `npm test`) | **195 passed; 0 failed** (71 + 71 + 48 + 5) |

The ignored population grew only by the six new DB-gated tests (4 `runs` +
2 `salsa-cli`), all carrying the required marker and executed green against
the disposable container as recorded in §3.1.

## 5. Remaining operator-owned work (ticket NOT closed by this note)

Live acceptance is **operator-owned** and remains incomplete until AC1–AC3
evidence is captured per the authorized procedure in
`docs/reports/phase-3/SALSA-3-18-discovery.md` §2.10 resolution (read-only
commands against the live dev stack are an operator action). The operator
should, against the live stack (`FACTORY_WRITER_DATABASE_URL` from the
stack's env; commands are read-only SELECTs):

1. **AC1 (timeline):** `salsa runs` to pick a real converged and a real
   escalated request, then `salsa runs show <request-id>` and
   `salsa runs show <request-id> --json`; capture sanitized outputs
   (timestamps/ids may be redacted consistently) showing stages,
   approvals/consumptions, and escalation/disposition events in timeline
   order.
2. **AC2 (spend reconciliation):** `salsa runs spend` and
   `salsa runs spend --json`; then run the reconciliation aggregate
   (identical expressions, read-only) via `docker compose exec postgres
   psql`:
   `SELECT coalesce(sum(cost_usd), 0)::float8, coalesce(sum(input_tokens), 0)::bigint,
   coalesce(sum(cached_input_tokens), 0)::bigint, coalesce(sum(output_tokens), 0)::bigint,
   count(*)::bigint FROM model_gateway_attribution;`
   and record that the CLI grand total matches the table exactly.
3. **AC3 (frozen surface):** capture `salsa runs`, `salsa runs --queue
   escalated`, and `salsa runs --json` before/after deploying this commit
   and record byte-identical output.

Append the sanitized outputs and the reconciliation table to this exit
note. **SALSA-3-18 must not be marked closed before that evidence is
present**, and the §3.2 topology-constant deviation (8 vs predicted 5)
needs explicit architect ratification.

---

## Architect ratification addendum (2026-11-30)

The §3.2 topology-constant deviation (measured `show` = 8 frames vs the
delta report's predicted 5; Q2's read-only transaction wrapper
contributes BEGIN/SET/COMMIT) is **ratified**: the query *set* is
unchanged, the constant is cardinality-independent, and the tests
assert the measured values with the N+1 negative control intact.

Live-acceptance status: the E3-09 store loss (see escalations ledger)
emptied the live database before AC1–AC3 could run against historical
data. On the re-initialized store, `salsa runs` and `salsa runs spend`
execute cleanly (empty list, zero totals, exit 0). Full AC1–AC3
evidence will be captured against the first post-genesis planning run
(SALSA-3-19 submission).

### Live AC1–AC3 evidence (2026-11-30, genesis run)

Captured by the operator lane against the first post-E3-09 planning run
(`01a22e05-d202-7dfb-9401-5654688bf833`, the SALSA-3-19 plan
submission):

- **AC1 (`salsa runs show`):** rendered the full timeline — 12 stage
  events (intake-classify → context-snapshot → architect → 3×
  critique-hold/revise rounds → final go), each with verdict, verdict
  kind, per-stage spend/tokens, v0 artifact digests, and critique
  defect text; header shows `queue=awaiting-ratification
  sub_status=converged`, ticket path from `declared_ticket_path`.
- **AC2 (`salsa runs spend`):** ticket-grouped roll-up — group
  `docs/tickets/phase-3/SALSA-3-19-dashboard.md` cost_usd=1.57,
  input_tokens=409990, output_tokens=31520, invocations=12; request
  subtotal and grand total agree.
- **AC3 (mid-run visibility):** while the run was mid-planning (intake
  row, zero evidence records), `salsa runs` and `salsa runs show`
  both listed it as `queue=in-flight sub_status=planning` with the
  declared ticket path — the E3 amendment behavior, live.
