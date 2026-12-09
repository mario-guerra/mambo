# MAMBO-6-02 — Operator action banners: who moves next, in plain language

**Sprint:** 6 · **Priority:** P1 · **Effort:** M · **Status:** MERGED (`b611185`)

**Depends on:** MAMBO-5-12 (the unified pipeline page is the surface).
Touches `crates/dashboard/**` only.

**Spec basis:** gap #94 in `docs/enterprise-gap-ledger.md` — "Dashboard
states are chain jargon, not operator guidance." A run sat in
`awaiting-ratification` for ~20 minutes because nothing said the one
thing that matters: this state is WAITING ON A HUMAN, and here is the
exact next step.

## 1. Why

Queue names (`in-flight`, `awaiting-ratification`, `escalated`,
`terminal`) and sub-statuses (`converged`, `resolution-accepted`)
classify evidence, which is correct for audit and useless for
operations. The operator's question is always: is automation working,
am I owed an action, or is this over — and if I owe an action, what is
the command. This is a presentation layer over the existing
classification; the audit semantics stay frozen.

## 2. Required change

1. **Exactly one banner per run.** Every run page (the unified
   pipeline view) renders exactly one of three plain-language banners
   at the top:
   - (a) **"System working — no action needed"** with the active stage
     named (and plane), for runs where automation is in flight.
   - (b) **"Waiting on operator"** with the specific next step rendered
     inline as a copyable command, for runs owed a human action:
     - awaiting-ratification: "plan converged; ratify and dispatch
       with `mambo execute <request-id>`" (the literal request id,
       not a placeholder).
     - escalated: "review the defects below and resolve with
       `mambo escalation resolve <request-id> --accept|--reject ...`",
       plus a link to the escalation detail already on the page.
   - (c) **"Ended"** with outcome and reason (published, rejected,
     killed, failed — whatever the existing classification renders,
     restated in one sentence).
2. **Derivation, not new state.** The banner is a pure function of
   data the page already loads (queue, sub-status, active stage,
   escalation presence). No new queries beyond what a single
   additional read of already-joined data justifies; no
   classification, evidence, or schema change.
3. **The index advertises owed actions.** Runs-index rows in a
   waiting-on-operator state carry a compact visual marker (e.g., a
   "YOUR MOVE" chip) so the operator can scan for owed actions without
   opening each run. Tallies at the top of the index gain a
   waiting-on-operator count.
4. **Jargon stays, demoted.** The existing queue/sub-status strings
   remain visible (they are the audit vocabulary) but subordinate to
   the banner — the banner answers "what now", the chips answer "what
   exactly is recorded".
5. **Honest edge cases.** An orphan execution, a run mid-kill, a
   budget-dead take awaiting disposition: each maps to the most honest
   of the three banners with a specific line; none may render zero or
   two banners. Enumerate the mapping in one place in code with a unit
   test over every reachable queue/sub-status combination.

## 3. Acceptance criteria

1. [ ] A fixture per queue state (in-flight, awaiting-ratification,
   escalated with and without execution, terminal
   published/rejected/killed) renders exactly one banner, and the
   waiting-on-operator banners embed the literal request id in the
   command string — asserted in the dashboard Postgres suite.
2. [ ] The banner mapping function has a unit test covering every
   queue/sub-status combination the classifier can emit; unreachable
   combinations are documented in the test.
3. [ ] The runs index marks waiting-on-operator rows and the tally
   row counts them; fixture-asserted.
4. [ ] No evidence, classification, or schema change; the
   mutation-rejection guard still passes; no new routes.
5. [ ] Full DoD green from `crates/`, plus
   `cargo test -p dashboard -- --ignored` against compose Postgres.

## 4. Out of scope

- Any change to queue classification or evidence semantics.
- Notifications, email, or anything beyond the dashboard page.
- MCP server surfaces (the MCP catalog reads the same stores and can
  grow a banner verb later).
- Restyling beyond what the banner needs; the brand system is frozen.

## 5. Permitted new dependencies

None.

## 6. Validation

From `crates/`: the full DoD plus
`cargo test -p dashboard -- --ignored` against compose Postgres.
Manual smoke: open a converged-awaiting-ratification run and confirm
the banner states the exact `mambo execute` command; open a published
run and confirm "Ended"; open the index and spot the owed-action
marker.

## 7. Escalation path

Any apparent need to touch a `.lockedfiles` glob or change
classification semantics: STOP and record the conflict in the lane
report instead of working around it.
