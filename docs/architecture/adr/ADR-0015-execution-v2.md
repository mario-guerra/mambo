# ADR-0015: Execution v2 — Coherent Feature Sessions under the Governance Shell

**Status:** Accepted · **Date:** 2026-12-15 (operator T3 authorization:
Mario Guerra authorized the creation of this file by name in the
execution-v2 design session of 2026-12-15, per the ADR-0013 precedent;
acceptance basis: the independent critique of the design document
returned **GO at Rev 6** after six rounds — Rev 1: 17 defects, Rev 2: 5,
Rev 3: 4, Rev 4: 3, Rev 5: 1, Rev 6: zero material findings — satisfying
the freeze criterion in `docs/architecture/adr/README.md`) ·
**Owner:** Mario Guerra
**Specification:** `docs/architecture/execution-v2-coherent-sessions.md`
(Rev 6) — that document is the full, critiqued specification; this ADR
records the decision and its governance consequences, and does not fork
the spec text.
**Evidence basis:** `docs/reports/post-mortem-2026-12-15.md` (failure
modes F1–F6, measured on program runs 331 and 20) ·
**Critique record:**
`docs/architecture/execution-v2-coherent-sessions-critique.md` (all six
rounds, newest-first; Appendix A of the spec maps every finding to its
disposition).
**Amends:** ADR-0012 (program layer) — **feature tickets replace
sub-ticket decomposition as the dispatch unit**; ADR-0013 (verification
profiles) — referenced as the sole source of `dod` clauses, not amended
in substance.
**Keeps:** ADR-0011 **unamended** (no merge predicate added, deleted, or
redefined; evaluator gates retained), ADR-0002, ADR-0005, ADR-0006,
ADR-0014, the evidence-envelope schemas **as frozen** (v2 fits the
existing stage vocabulary and open `outcome.measures` strings; no
`contracts/schemas/*` or `contracts/tests/*` edit), and the
budget-envelope governance primitives.

## Context

The post-mortem's measured verdict on v1: 67 takes dispatched → 7
merges (~10% conversion), $232.78 for 5 merged sub-tickets
(~$46.6/merged sub-ticket, ~$140 per feature-equivalent), with the
dominant failure shape being **decomposition itself** — sub-ticket
boundaries forced interface guesses across seams no single session
owned, and fresh-context review loops flagged new issues each round
instead of converging. The SOLO protocol's success with the same
models demonstrated the alternative: one session owning a whole
feature, with governance around it rather than fragmentation inside
it.

## Decision

Adopt **Execution v2 — Coherent Feature Sessions** as specified in
`docs/architecture/execution-v2-coherent-sessions.md` (Rev 6):

1. **The feature session is the dispatch unit.** One agent session
   owns a whole feature end-to-end through five stages —
   `code` → `verify` → `review` → `fix` → `test` (QA) — inside MAMBO's
   unchanged governance shell (evidence envelopes, budget envelopes,
   merge engine, hash-chained evidence store).
2. **Evidence bar.** Merge is gated on `bar-met`: all QA-class clauses
   pass **and** a passing verify record whose patch digest matches the
   candidate tree (verify detail grammar extended additively with
   `,patch=<digest>`).
3. **One blocking review round.** Every blocking finding carries a
   `basis_ref` citing a ratified intent, ticket requirement, frozen
   invariant, or probe-fidelity obligation. The verify-fix pass
   re-examines only the cited findings (closed set); unresolved
   findings escalate to the operator. Findings without a basis are
   recorded non-blocking and auto-proposed as bar clauses for the next
   ratification cycle.
4. **Agentless QA.** The `test` stage runs the bar deterministically;
   raw clause failures return to the session's `fix` stage.
   Provenance-conditioned routing: QA-findings fixes route
   fix → verify → QA, never through review.
5. **One flat measure channel.** All v2 measures live at
   `outcome.measures` with stage-and-attempt-scoped key prefixes as
   the only attribution mechanism; stage records remain closed
   objects. Large values ride the CAS; the measure carries the digest.
6. **Cost governance.** Pre-registered, non-negotiable bound: **$140
   per merged feature** (v1 parity). Operating threshold fixed in
   writing before validation dispatch:
   `min($140, 1.25 × calibrated mean)`. Exhaustion rate > 20% on the
   validation workload is a v2 **failure verdict**.

## Operator rulings recorded (2026-12-15)

- **R1 — T3 authorization (spec §12 Q1):** this file's creation is
  authorized; it is the **only** locked path v2.0 touches.
- **R2 — Standing auto-grant policy (spec §7, §12 Q1):** ratified. The
  generalization of Ruling #3 becomes standing policy: within a
  **program-ratified ceiling**, the engine grants and records session
  sub-envelope raises without parking. At the ceiling, the session
  checkpoints and parks with work preserved; the operator chooses
  raise-and-resume, split, or abandon.
- **R3 — `basis_ref` enforcement (spec §12 Q2):** **procedural for
  v2.0** — the review stage prompt contract requires the citation, and
  the verify-fix pass and merge sampling check it; an uncited finding
  cannot block. A `review-findings` schema in locked
  `contracts/schemas/*` is **deferred to v2.1**, to be shaped by
  evidence from the calibration run rather than frozen on
  speculation.

## Consequences

- Largest code change: `crates/orchestration/src/execution/machine.rs`
  together with its mandatory counterpart `resume.rs` (machine/resume
  parity is a DoD requirement; the resume lane reconstructs every
  machine counter from envelope evidence).
- Unlocked changes: stage contracts
  `contracts/stages/{review,fix,test}.v0.json` and their conformance
  test, planner prompt/contract, stage runner (bar runner,
  continuity-ledger enrichment, fix-round input packaging),
  orchestration program dispatch, `config/merge-bars.v1.toml` (one
  cell: `path-agreement` restored to T2 after fidelity lands),
  runs/dashboard per-session view.
- Validation is two-workload and decontaminated: a calibration
  workload (remainder of MAMBO-69249, explicitly a smoke test, not
  evidence) and a fresh validation workload planned without v1
  hindsight, on which all spec §11 claims are scored.
- If any later v2 ticket discovers a locked edit the spec's
  locked-surface section does not name, that ticket **escalates before
  work starts**.
