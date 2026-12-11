# Verified facts — Rehearsal v2 authority search

**Ticket:** MAMBO-7528-01-01 (member ticket `MAMBO-7528-01`, epic
`MAMBO-20-01`). **Purpose:** record, before any behavioral semantics are
asserted in `state-matrix.md` or implied by `index.html`, exactly what
committed authority this repository contains for the six required state
categories (Loading, Empty, Error, Denied permission, Draining, Terminal
cap) across the three Rehearsal v2 screens (Landing, Live Session,
Results), and to record the absence of authority precisely where it is
absent instead of inferring it.

This file is searched-and-recorded fact only. It implements nothing and
authorizes nothing beyond what it cites.

## 1. Search scope and method

Searched the full committed repository tree at the pinned base commit
(no uncommitted or external material consulted):

- `docs/architecture/` (recursive listing: `adr/`,
  `execution-loop-defect-resolutions.md`, `reference-architecture.md`,
  `scaling-model.md`) — no file name or content references "Rehearsal",
  "video-call-evaluation-v2", "MAMBO-20-01", or "MAMBO-7528".
- `docs/tickets/` recursive `grep -ril "rehearsal"` and
  `grep -ril "7528"` — returns only the program-20 epic
  (`docs/tickets/program-20/MAMBO-20-01-rehearsal-v2-epic.md`), the nine
  `docs/tickets/01a262c5-47bc-7448-be7c-76f6d2291448/MAMBO-7528-0{1..9}.md`
  member tickets, and the program-10 v1 tickets
  (`docs/tickets/program-10/MAMBO-10-01-ai-video-call-evaluation-prototype.md`,
  `docs/tickets/program-10/MAMBO-10-02-video-call-evaluation-rework.md`).
- Repository-wide `grep -rln "Architecture Specification"` and
  `grep -rln "FR-1\|NFR-1\|Build Order 1"` (the exact spec-basis tokens
  named by member ticket `MAMBO-7528-01`) — the only hit is the member
  ticket's own "Spec basis" line; no document titled or containing a
  "Rehearsal v2 Architecture Specification" exists anywhere in the tree.
- Repository-wide `find . -iname "*prd*"` — the only hit is an unrelated
  factory-process ticket
  (`docs/tickets/phase-3/MAMBO-3-62-prd-named-invariants.md`); no
  Rehearsal v2 PRD document exists anywhere in the tree.
- `products/video-call-evaluation-v2/` did not exist before this commit
  (confirmed: `find . -iname "*video-call-evaluation-v2*"` returned
  nothing prior to this change).

**Conclusion of the search:** the "ratified PRD" and "Rehearsal v2
Architecture Specification" that member ticket `MAMBO-7528-01`'s
"Spec basis" line names (`FR-1, FR-2, NFR-1, Build Order 1`) are **not
committed to this repository**. No committed ratified authority found
for either document as a whole.

## 2. Related committed documents found (context, not state-machine authority)

These documents exist, are committed, and are read here for provenance,
but none of them specifies entry conditions, transitions, recovery
behavior, or terminal destinations for the six required state
categories on any of the three Rehearsal v2 screens, so none of them is
treated below as authority for those fields unless explicitly carved
out in §4:

- `docs/tickets/program-20/MAMBO-20-01-rehearsal-v2-epic.md` (the
  epic). Its header marks the epic itself `Status: PROPOSED — blocked
  on MAMBO-8-03 … and operator ratification of the model mapping and
  budget split`; it is the product mission and the v1-final contract
  pointer, not a UI state-machine specification. §3 ("UI quality bar")
  requires that loading/error/empty/denied-permission states be
  *designed* (never browser-default) but does not specify what
  triggers each state, how it recovers, or where it terminates.
- `docs/tickets/01a262c5-47bc-7448-be7c-76f6d2291448/MAMBO-7528-01.md`
  (this member ticket) — states the deliverable and acceptance
  criteria for this artifact; it is the ticket being executed, not a
  separate ratified authority for its own content.
- Sibling member tickets
  `docs/tickets/01a262c5-47bc-7448-be7c-76f6d2291448/MAMBO-7528-0{2..9}.md`
  — these are proposed, not-yet-built runtime members of the same
  epic (e.g. `MAMBO-7528-03` proposes a "draining or terminal state"
  for unpriceable spend, `MAMBO-7528-06` proposes rendering "all
  ratified loading, empty, error, permission-denied, draining, and
  terminal-cap states"). They are **sibling proposals awaiting their
  own build and review**, not committed ratified authority for this
  ticket's state matrix; citing a co-equal, not-yet-implemented
  proposal as if it were ratified ground truth would be exactly the
  kind of invented authority this file exists to prevent. They are
  recorded here as provenance only.
- `docs/tickets/program-10/MAMBO-10-01-ai-video-call-evaluation-prototype.md`
  and `docs/tickets/program-10/MAMBO-10-02-video-call-evaluation-rework.md`
  (the v1 product tickets) and
  `products/video-call-evaluation/README.md` (the shipped v1-final
  narrative) — epic §2 states "The PRD and member tickets MUST satisfy
  the v1-final contract" and pins these documents as binding context
  that "travel with this epic." Epic §3 is explicit that **v1's visual
  execution is superseded wholesale** ("v1's UI is rejected as the
  quality bar … v1's visual execution is NOT part of the contract …
  see §3, which supersedes v1's layouts wholesale"). So v1's layouts,
  copy, and state designs are not authority for *how a v2 state looks
  or behaves*. Two narrow, functional (non-visual) clauses of the
  v1-final contract are pinned as binding by epic §2 verbatim and are
  precise enough to cite exactly; they are carved out in §4 below and
  nowhere else.

## 3. Per-state-category finding (all three screens)

| State category | Entry condition authority | Transition/recovery authority | Terminal destination authority |
|---|---|---|---|
| Loading | No committed ratified authority found | No committed ratified authority found | No committed ratified authority found |
| Empty | No committed ratified authority found | No committed ratified authority found | No committed ratified authority found |
| Error | No committed ratified authority found | No committed ratified authority found | No committed ratified authority found |
| Denied permission | No committed ratified authority found | No committed ratified authority found | No committed ratified authority found |
| Draining | No committed ratified authority found | No committed ratified authority found | No committed ratified authority found |
| Terminal cap | See §4 exception (Live Session, Results only, **spend-cutoff path only**); duration-cap path and Landing: No committed ratified authority found | See §4 exception (Live Session, Results only, **spend-cutoff path only**); duration-cap path and Landing: No committed ratified authority found | See §4 exception (Live Session, Results only, **spend-cutoff path only**); duration-cap path and Landing: No committed ratified authority found |

## 4. The one narrow, exact exception (Terminal cap, Live Session and Results, spend-cutoff path only)

Epic §2 ("Product contract (v1-final, binding)") states, committed and
verbatim:

> "5. **Spend machinery**: reservation-backed, fail-closed on
> unpriceable usage; cutoff/ceiling defaults $4.50/$5.00,
> env-overridable."
> "6. **Caps** (as v1-final): 200 turns, 240 session frames, 48 eval
> frames, 6000-byte transcript chunks, `max_output_tokens: 1000`
> asserted on session echo, 15-minute session duration."

— `docs/tickets/program-20/MAMBO-20-01-rehearsal-v2-epic.md`, lines
57–61.

The mechanics those two clauses point at are stated in full in the
pinned v1-final contract document itself:

> "Spend cutoff (operator ruling, 2026-12-06): the enforced per-session
> spend cutoff is 4.50 USD … When accounted cost reaches or exceeds the
> cutoff during a live call, the application MUST immediately pause the
> session exactly as in the AC5 pause flow (stop capture, close the
> provider connection, surface a visible "spend cutoff" pause reason);
> no further billable provider call of any kind … is permitted for that
> session, the retained evidence remains viewable, and the Results
> screen states that the cutoff was reached."

— `docs/tickets/program-10/MAMBO-10-01-ai-video-call-evaluation-prototype.md`,
lines 149–166.

> "7. Cost guardrails: a configurable per-session duration cap (default
> 15 minutes) …"

— `docs/tickets/program-10/MAMBO-10-01-ai-video-call-evaluation-prototype.md`,
lines 372–374.

**Supported conclusion — spend-cutoff path only:** the first citation
(lines 149–166) is exact, committed, and binding on this epic's product
contract (epic §2 states member tickets MUST satisfy it), and it
describes one terminal mechanism — reaching the 4.50 USD spend cutoff —
precisely enough to state as the Live Session and Results "Terminal cap"
row's entry condition, recovery, and terminal destination **for the
spend-cutoff path specifically**, in `state-matrix.md`. This is the
**only** place in the eighteen-row matrix where a behavioral field is
stated as supported rather than marked `Requires ratification — no
committed authority found`. It is narrow in two ways:

- It does not extend to Landing's Terminal-cap row (no committed
  document describes a Landing-screen presentation of a prior session's
  cap), and it does not extend to any other state category.
- **It does not extend to the duration cap.** The second citation
  (lines 372–374) establishes only that a configurable per-session
  duration cap exists and defaults to 15 minutes — a committed *value*,
  not a committed *behavior*. Nothing in the pinned v1-final contract, or
  anywhere else searched in §1, states that reaching the duration cap
  triggers the same pause-flow mechanics (capture stop, connection
  close, "spend cutoff" pause reason, billing lockout, Results framing,
  or report finality) that lines 149–166 establish for the spend cutoff.
  Treating the duration cap as triggering identical behavior to the
  spend cutoff would be an invented, unratified inference — exactly
  what this file exists to prevent. `state-matrix.md` therefore states
  the duration-cap *value* as committed but marks every duration-cap
  *triggered-behavior* field (entry condition, recovery, terminal
  destination, and report finality) `Requires ratification — no
  committed authority found`, and marks both Terminal cap rows' status
  column `Mixed` rather than a bare `Ratified`.

The exact copy/visual presentation of the spend-cutoff mechanism in the
mockup remains this ticket's own illustrative design deliverable, not a
claim that the mockup implements it.

The ten evaluation-category *names* and the overall-/100-plus-ten-at-
/10 report *shape* shown in the Results mockup content are likewise
carried from this same binding, non-visual clause of the v1-final
contract ("Evaluation report: 10 categories scored /10 plus overall
/100", epic §2 item 3, `docs/tickets/program-20/MAMBO-20-01-rehearsal-v2-epic.md`
line 50) — this is report *content shape*, not a state-machine
transition, and is recorded here for completeness, not relied on in
§3's state-category table.

## 5. No-inference statement

Outside the single narrow exception recorded in §4 (the spend-cutoff
path of the Live Session and Results Terminal cap rows only — the
duration-cap path of those same rows is explicitly **not** part of the
exception), **no transition, recovery behavior, permission behavior,
retry behavior, timer behavior, spend behavior, or session-ending
behavior is implemented or represented in `index.html` or
`state-matrix.md` as ratified.** Every such field in every other row,
and every duration-cap-triggered-behavior field within the two Terminal
cap rows, carries the literal text `Requires ratification — no
committed authority found`. Visual
content that illustrates a plausible scenario for a state (for example,
sample denial copy on the Landing Denied-permission card, or a sample
"spend nearing the limit" banner on the Live Session Draining card) is
labeled in `index.html` as a static design representation and is never
asserted, in that file or in `state-matrix.md`, to be ratified runtime
behavior.

## 6. Cross-reference to state-matrix rows

Every row of `state-matrix.md` cites this file by section number in its
"Authority or ratification status" column:

- Rows for Loading, Empty, Error, Denied permission, and Draining (all
  three screens, 15 rows total) cite §3 of this file.
- The Landing / Terminal cap row cites §3 of this file.
- The Live Session / Terminal cap and Results / Terminal cap rows are
  `Mixed`: their spend-cutoff-path behavioral fields cite §4 of this
  file; their duration-cap-path behavioral fields cite §3 of this file
  (duration-cap *value* committed, triggered *behavior* not).
