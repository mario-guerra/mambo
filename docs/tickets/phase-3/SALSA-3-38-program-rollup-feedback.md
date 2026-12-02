# SALSA-3-38 — Program layer: rollup, completion, and disposition feedback

**Sprint:** 3 (launch-blocking) · **Priority:** P0 · **Effort:** M ·
**Status:** PROPOSED — fifth and last of the ADR-0012 chain.

**Depends on:** SALSA-3-37 (dispatch workflow — the state this ticket
rolls up), SALSA-3-33 (work-item status — the per-ticket view this
extends; co-schedulable if 3-33 lands first).

**Spec basis:** ADR-0012 §Decision items 7–8; gap ledger rows #50 and
#53; operator question 2026-12-02 ("how can I see what's actually
running? what if I want to track where 3-27 is?") extended to program
scale.

## 1. Why — a program you cannot see is a program you cannot trust

Dispatch (SALSA-3-37) makes the machine own the queue; this ticket
makes the machine answer for it. The operator, a demo audience, and an
enterprise buyer all ask the same two questions: "where is my program?"
and "what did the system learn while building it?" Today the first is
answerable only per-run (gap #50) and the second only in the
architect's head. Both answers must come from evidence.

## 2. Required change

1. **Program rollup view.** `salsa status <program-id>` (extending the
   SALSA-3-33 surface): the DAG rendered with per-ticket state
   (PENDING / READY / PLANNING / EXECUTING / MERGED / PARKED / CUT),
   current in-flight member and its stage, cumulative attributed spend
   vs. envelope, open escalations, retry counts, and the critical path
   to completion. `--json` mirrors the human output. Dashboard gains
   the same program-keyed view.
2. **Disposition feedback into unstarted tickets.** After any member
   merge or escalation disposition, the program workflow runs a
   bounded **revision pass**: a decomposition-revision stage receives
   the disposition/exit context and the still-unstarted tickets, and
   may emit amended ticket text (lint-conformant, same ids). Changes
   are ratified at a **delta Gate D**: machine half re-lints and
   re-validates the DAG; human approval is required only if scope
   changed (new/removed tickets, edge changes, tier changes) —
   text-only amendments within existing scope auto-ratify with an
   evidence record. Published ticket files are updated through the
   same digest-checked publication path as SALSA-3-36.
3. **Program completion.** A program completes when every non-CUT
   member is MERGED. Completion narrates a terminal evidence record
   and generates a **program exit note** artifact: per-member outcome
   table (takes, spend, escalations, dispositions), envelope
   consumption, P0 requirement → merged-ticket traceability, and
   evidence-chain references — stored in CAS and published to
   `docs/reports/<program-id>/`.
4. **Ticket-state vocabulary.** Member ticket Status lines in
   published files are flipped by the machine (PROPOSED → BUILDING →
   MERGED / PARKED / CUT) through the publication path, keeping the
   repo view consistent with evidence.

## 3. Acceptance criteria

1. [ ] Live: on the running sample program, `salsa status <program-id>`
   renders DAG state, spend vs. envelope, and critical path matching
   the evidence chain (spot-asserted by an integration test comparing
   JSON output against independently queried evidence).
2. [ ] Feedback: a workflow test injects a member disposition containing a
   correction relevant to an unstarted ticket; the revision pass emits
   an amended, lint-clean ticket; text-only amendment auto-ratifies
   with an evidence record, while a scope-changing fixture (added
   edge) parks awaiting human delta approval (both paths tested).
3. [ ] Completion: when the last member merges, the terminal record and
   exit-note artifact exist; the exit note's member table reconciles
   exactly with ledger attribution rows (test).
4. [ ] Status flips: published ticket files show machine-flipped Status
   transitions, each digest-checked and evidence-linked (test against
   the local publish repo).
5. [ ] `salsa status` on a plain ticket (non-program) is unchanged —
   SALSA-3-33 behavior preserved (regression test).
6. [ ] DoD: `cargo fmt --check`, `cargo clippy --workspace --all-targets
   -- -D warnings`, `cargo test --workspace` green from `crates/`.

## 4. Out of scope

- Cross-program portfolio views; historical analytics; forecasting.
- Feedback into ALREADY-STARTED members (their lineage is immutable;
  retries already carry dispositions via SALSA-3-37).
- Any new human gates beyond the scope-change delta approval.
- Dashboard redesign beyond adding the program-keyed view.

## 5. Permitted new dependencies

None. Status surfaces, evidence queries, publication, and the ledger
are existing machinery.
