# SALSA-3-24 exit note — plan execution closure, live-proven

**Implementation:** merged earlier (`7fff03c`; discoveries `f942b49`,
`a3db7ba`). This note records the **live closure of AC5/AC6**, which the
ticket deferred to the first real dogfood (SALSA-3-25), completed
2026-12-02.

## AC5 — a real factory ticket member through the whole loop

- **Member:** SALSA-3-25 (consistency test-harness migration), the
  plan's single eligible member, dispatched with `salsa execute` from
  its converged, digest-bound, operator-approved plan.
- **Accepted run:** execution request
  `01a231ee-0864-76c9-b926-88143d919a2a` — code → review → test all
  green inside the loop (an earlier attempt,
  `01a22f27-49fc-7546-8173-33c370aeba62`, escalated on the stale
  `AGENTS.md` contradiction and is recorded as gap #39).
- **Published:** `salsa publish … --target local` → branch
  `salsa/01a231ee-0864-76c9-b926-88143d919a2a` at `4ae00f9`, admitted
  by the post-3-27 literal-aware guard and the pinned gitleaks /
  cargo-deny scanners.
- **Operator-merged:** `9c2c610` (`merge: SALSA-3-25 CLI test-fixture
  migration parity (publication 01a231ee)`). SALSA never merges.
- **Spend:** **$1.31** metered, attributed, and chain-recorded for the
  accepted run (`model_gateway_attribution`). The "equivalent D4
  dispatch" comparison the ticket asked for cannot be stated from
  factory records — architect-subagent dispatches left no spend
  evidence at all, which is precisely the defect this ticket retired
  (gap #35). For scale: the Phase-2 observed full-dogfood average was
  ~$10.72/request; the closure run cost an eighth of that, fully
  accounted.

## AC6 — ratification queue stops growing

`salsa runs` shows **zero** plans stuck in `awaiting-ratification`
among plans dispatched under this machinery. Five historical converged
plans (all first-activity 2026-11-30, pre-closure: 3-19, 3-22, 3-23,
and two 3-24 planning runs) remain in the queue as designed — gap #35's
figure is frozen, not retroactively rewritten.

## Gaps surfaced during the live closure (recorded, not fixed here)

- **#50** — run-centric observability: a freshly dispatched run is
  invisible until first evidence; no ticket-keyed rollup
  (fix vehicle SALSA-3-33).
- **#51** — a HumanVerdict accept of a *pre-test* escalation leaves no
  `request:result-tree:v1` claim, so the accepted candidate is
  unpublishable; no sanctioned test-only resume exists (SALSA-3-27
  take 17, operator merge `67bee9b`).
- **#52** — the publish declaration contract
  (`.salsa/deletion-declarations.toml`) is invisible to stage inputs;
  first candidate to touch `tests/` was refused post-acceptance
  (SALSA-3-28, operator merge `1475d33`).

## Verdict

The D4 carve-out is retired for everything the loop can execute:
SALSA-3-25, -3-27, and -3-28 all closed through
plan → approve → execute → (escalate/disposition) → publish → operator
merge, with every verdict, dollar, and artifact on the chain.
