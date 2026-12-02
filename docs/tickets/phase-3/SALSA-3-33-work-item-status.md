# SALSA-3-33 — Work-item status: ticket-centric rollup and dispatch-time visibility

**Sprint:** 3 (backlog) · **Priority:** P2 · **Effort:** M · **Status:** PROPOSED
— dispatch after the launch-blocking pair (SALSA-3-31, SALSA-3-32).

**Depends on:** SALSA-3-17 (runs index), SALSA-3-18 (run timeline),
SALSA-3-21 (persist ticket path) — all MERGED.

**Spec basis:** gap ledger row #50; operator question 2026-12-02 ("how
can I see what's actually running? what if I want to track where 3-27
is?") — asked by the system's own operator and unanswerable without
grepping request ids; SALSA-3-17/3-18/3-19 (the run-centric surfaces
this ticket rolls up).

## 1. Why — users think in work items, the system thinks in runs

The runs index, timeline, and dashboard are keyed by `request_id`.
Answering "where is SALSA-3-27?" today means listing all runs,
grepping `ticket_path`, and mentally selecting the latest attempt —
and some records carry `ticket_path=unknown`, breaking even that. A
second defect compounds it: an execution run is invisible to the index
and to `salsa runs show` until its FIRST evidence record lands, so a
freshly dispatched run spends real money while the CLI answers
"request not found" (observed live on SALSA-3-27 take 17, 2026-12-02).
The operator's workaround is ad-hoc watcher shell scripts. The first
question any operator or demo audience asks must be answerable by the
product.

## 2. Required change

1. **`salsa status <ticket-path-or-id>`** — a work-item rollup
   accepting either a ticket path or the short ticket id (e.g.
   `SALSA-3-27`, matched against `ticket_path`). Output: every run for
   the ticket in dispatch order with per-run queue/sub_status/verdict
   trail, the CURRENT run highlighted (take number = ordinal of
   execution runs), its current stage and attempt, cumulative
   attributed spend across all the ticket's runs (from the existing
   attribution rows), and any open escalation. `--json` mirrors the
   human output, following the existing `runs --json` conventions.
2. **Dispatch-time index visibility.** The runs index gains a row at
   workflow DISPATCH (submission accepted), with a pre-evidence
   sub_status (e.g. `dispatched-awaiting-evidence`), upgraded in place
   when the first evidence record lands. `salsa runs show` on a
   dispatched-but-evidence-less run reports that state instead of
   "request not found". No evidence-chain semantics change: the
   evidence chain remains append-only and untouched; this is an index
   row only.
3. **Kill `ticket_path=unknown` where knowable.** Every record created
   in a context that knows the ticket (escalation records created from
   an execution run, fix/disposition records) carries the ticket path
   forward. Records genuinely created without a ticket remain
   `unknown`; the rollup lists them only under an explicit
   `--orphans` flag on `salsa runs`.
4. **Dashboard parity.** The dashboard gains a ticket-keyed view
   backed by the same query as `salsa status` (shared query logic, not
   a parallel implementation), linking each run to its existing
   timeline view.

## 3. Acceptance criteria

1. [ ] `salsa status SALSA-3-27` (and the path form) lists all historical
   runs for the ticket, identifies the current take and its current
   stage/attempt, shows cumulative spend, and surfaces open
   escalations. Unit/integration tests cover: multi-run tickets, a
   ticket with zero runs (clean "no runs" answer), and ambiguous short
   ids (refused with the candidate paths named).
2. [ ] A run is visible in `salsa runs`, `salsa runs show`, and `salsa
   status` immediately after dispatch, with a distinct pre-evidence
   sub_status, and upgrades in place at first evidence. Covered by an
   integration test; no change to evidence-record schemas or hashing.
3. [ ] Escalation-created records for a known execution run carry the
   run's ticket path; the postgres test tier proves the join.
4. [ ] Dashboard renders the ticket-keyed view from the shared query; the
   existing run-keyed views are unchanged.
5. [ ] `--json` output is stable and documented in the CLI help text.
6. [ ] `cargo fmt --check`, `cargo clippy --workspace --all-targets -- -D
   warnings`, `cargo test --workspace` green from `crates/`.

## 4. Out of scope

- Any change to evidence-record content, hashing, or chain
  verification.
- Backfilling `ticket_path` on historical records (read-side rollup
  only; history stays as written).
- Alerting changes (SALSA-3-20 untouched).
- Live log streaming / stage transcript tailing (watcher-script
  replacement beyond index visibility is a later decision).

## 5. Permitted new dependencies

None.
