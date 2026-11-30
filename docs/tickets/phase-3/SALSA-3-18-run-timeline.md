# SALSA-3-18 — Per-request timeline and spend roll-ups

**Sprint:** 3 / W3 · **Priority:** P1 · **Effort:** M · **Status:**
PLANNED (discovery merged 96e6747; implementation re-plan pending)

**Depends on:** SALSA-3-17 (runs read model) and SALSA-3-21 (declared
ticket path persisted at intake — required for spend-by-ticket).
Touches `crates/**` (the runs read-model library and
`crates/salsa-cli`) and `docs/reports/phase-3/`.

**Spec basis:** `SCOPE.md §W3` — "per-request timeline: stages,
verdicts, defects, spend, artifacts" and "spend roll-ups per
ticket/phase — the data the operator currently extracts with psql by
hand".

## 1. Why

Once SALSA-3-17 surfaces request IDs, the operator's next question is
always "what happened inside this run, and what did it cost?" Today
answering it takes raw psql against `evidence_records` plus manual
joins against `model_gateway_attribution`, and cost-per-ticket numbers
are assembled by hand for every status report. The factory holds all
of this data already; nothing presents it.

## 2. Verified facts (verified live 2026-11-30)

- `model_gateway_attribution` columns include `request_id` (text),
  `stage_id`, `provider`, `model`, `input_tokens`,
  `cached_input_tokens`, `output_tokens`, `cost_usd`, `recorded_at`.
- Evidence envelopes carry an ordered stage history (stage id, verdict
  or report, artifact hashes) — the same data the operator reads today
  by dumping `envelope` JSON by hand.
- Ticket attribution joins through `intake_records` on
  `declared_ticket_path` — the column SALSA-3-21 adds (amended
  2026-11-30: discovery `docs/reports/phase-3/SALSA-3-17-discovery.md`
  §6.2 refuted the earlier claim that `target_refs` carries the
  declared path; it stores `repo@sha` pins only). Runs admitted before
  SALSA-3-12, and rows predating SALSA-3-21, MUST roll up under
  `unknown`.

## 3. Required change

1. Extend the SALSA-3-17 read model with a per-request **timeline**
   derivation: the ordered list of stages with, per stage, verdicts
   (e.g. critique go/hold), defects where recorded, artifact hashes
   produced, approval gates touched (from `approvals`), per-stage
   spend (joined from `model_gateway_attribution` by `request_id` +
   `stage_id`), and timestamps.
2. A `salsa runs show <request-id>` CLI verb rendering that timeline
   plus the run's header fields from SALSA-3-17, with `--json` output.
   Artifact hashes MUST be printed in the exact form
   `salsa artifact get` accepts, so drill-down is copy-paste.
3. A **spend roll-up** derivation and `salsa runs spend` CLI verb:
   total `cost_usd` and token counts grouped by declared ticket path
   (via `intake_records`), with per-run subtotals, an `unknown` bucket
   for unattributed runs, and a grand total. `--json` output included.
4. All of it strictly read-only, through the same library seam as
   SALSA-3-17 (`SCOPE.md §W3`: "zero new write paths"); the dashboard
   (SALSA-3-19) consumes the library, not the CLI.
5. Unreadable envelopes degrade the same way as SALSA-3-17: the
   timeline renders what parses and marks what does not; no panics.

## 4. Acceptance criteria

1. [ ] `salsa runs show <id>` for a real converged plan run renders
   every stage with verdicts, artifacts, approvals, per-stage spend,
   and timestamps (exit note shows the real output for one such run).
2. [ ] `salsa runs spend` totals agree with a direct SQL sum over
   `model_gateway_attribution` for the same database (exit-note
   evidence: both numbers side by side).
3. [ ] Pre-SALSA-3-12 runs appear under the `unknown` ticket bucket
   rather than being dropped (verified against live history).
4. [ ] `--json` variants emit the same data machine-readably through
   the shared library seam.
5. [ ] No new write statements; scratch-database tests per the
   normative harness in `crates/README.md`; fixture coverage for a
   multi-stage run, an escalated run, and an unattributed run.
6. [ ] DoD green from `crates/`: `cargo fmt --check`, `cargo clippy
   --workspace --all-targets -- -D warnings`, `cargo test --workspace`;
   ajv suite green from `contracts/tests`.
7. [ ] Exit note in `docs/reports/phase-3/` with the live outputs of
   AC1–AC3.

## 5. Out of scope

- Any web/HTML surface (SALSA-3-19).
- Alerting thresholds or notifications (SALSA-3-20).
- Changes to how attribution is recorded (read side only).
- New tables, migrations, or write paths.
- Phase-level roll-ups beyond grouping by ticket path (ticket paths
  encode phase; no new metadata is invented).

## 6. Permitted new dependencies

None. Workspace-existing crates only.
