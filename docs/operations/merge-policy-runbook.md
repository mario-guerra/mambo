# Merge-policy engine runbook (SALSA-3-26)

Operator procedures for the evidence-gated merge engine: how to author
and change the bars, how to read a verdict, how to work the
sampled-review queue, how to revert a merge, what demotion means, and
how the kill switch interacts with all of it.

The engine implements ADR-0011. Autonomy is **not** a property of the
engine; it is an outcome of (workflow type × risk tier) policy and a
chain-derived track record, with a permanent human-sampling floor. The
engine never asks a model anything — every input is a measured fact
from the evidence chain, the publication ledger, or git.

## 1. Where things live

| Thing | Path |
| --- | --- |
| Bar file (operator-authored) | `config/merge-bars.v1.toml` |
| Engine | `crates/merge` |
| Operator CLI | `mambo merge …` |
| Alerter tripwire | `crates/alerter/src/checks/merge.rs` |
| Spec | `docs/architecture/adr/ADR-0011-merge-policy-engine.md` |
| Tier policy | `docs/policies/risk-tiers.md` (`risk-tiers.v0`, locked) |

The engine consumes what `crates/gh` published; it never publishes, and
it never re-runs admission scanning. A request with no accepted
publication is refused before any git work happens.

## 2. The three pieces of a verdict

Every evaluation produces a `MergeVerdict` with:

- a **decision** — `merge`, `sample-merge`, or `hold-for-human`;
- an **effective autonomy** — the bar's grant after every gate has had
  a chance to lower it (gates only ever lower);
- the **unmet predicates**, named individually, when anything is
  missing;
- a **digest** (`sha256:…`) over every decided field.

The digest is the engine's unit of agreement. A human approval binds to
a digest, not to a request: if anything that fed the verdict changes,
the digest changes and the stale approval no longer releases anything.

### Reading a verdict

```bash
mambo merge <request-id> --dry-run --json
```

`--dry-run` evaluates and prints without appending anything to the
chain and without touching the repository. Drop `--dry-run` to have the
engine record the verdict and then act on it.

Fields worth reading first:

- `decision` / `effective_autonomy` — what will happen.
- `declared_tier` / `actual_tier` / `effective_tier` — the effective
  tier is the **higher** of what the envelope declared and what the
  result tree actually touches. An envelope that under-declares cannot
  buy autonomy.
- `unmet` — every predicate that failed, by name. A parked merge always
  names its reasons here.
- `track_record` — the trailing window the ratchet derived.

## 3. Authoring and changing bars

`config/merge-bars.v1.toml` is the only place autonomy is granted.
Changing a bar changes verdicts with **no code change**; the engine
reads the file on every evaluation.

Shape:

```toml
version = "merge-bars.v1"
target_branch = "main"

[bars.execution-loop.T1]
autonomy = "sampled"
predicates = [
  "terminal-outcome-accepted",
  "publication-accepted",
  "ci-green",
  "result-tree-bound",
  "base-is-current",
  "tier-not-escalated",
  "revert-ready",
]
```

Rules the loader enforces, fail-closed (a malformed file grants
nothing, it does not fall back to a default):

- `version` must be exactly `merge-bars.v1`.
- Every cell key must be a known workflow type and a known tier
  (`T0`–`T3`).
- Every predicate must be in the closed vocabulary documented in the
  file header. An unknown predicate name refuses the whole file — it is
  never silently ignored, because a silently ignored predicate is a
  silently granted merge.
- `autonomy` must be `mandatory`, `sampled`, or `auto`.
- **A cell the file does not name merges nothing.** Absence is not
  permission.

### Changing a bar

1. Edit `config/merge-bars.v1.toml`.
2. `mambo merge <request-id> --dry-run` against a real recent request
   and read the verdict delta. The dry run is the review artifact.
3. Commit the change like any other change. Bar aggressiveness is a T3
   operator act, not an engine feature — the engine will never edit its
   own bars.

### Shipped posture (ADR-0011 §8)

The shipped file grants `auto` in **no cell**. T0/T1/T2 are `sampled`;
T3 is `mandatory`. On top of that the engine applies an n=1 honesty
bound in code: T3 is pinned to `mandatory` and T2 is capped at
`sampled` regardless of what the bar says. Reaching real unattended
merge requires (a) an operator editing the bar to grant `auto` in a
T0/T1 cell, and (b) the trailing window independently justifying it.
Both, not either.

## 4. The sampled-review queue

A `sample-merge` verdict merges *and* queues the result for post-hoc
human review. The sampling decision is **mechanical, not random**: the
engine samples whenever doing so keeps the sampled share at or above
10 % for that (workflow × tier) cell. The floor therefore holds at
every prefix of history, not just on average.

```bash
mambo merge status --json          # posture and queue per cell
mambo merge review <request-id> --reviewer operator/<you> --accept
mambo merge review <request-id> --reviewer operator/<you> --reject \
  --reason "<named defect>" --reason "<another>"
```

A rejection requires at least one `--reason`: "it felt wrong" is not a
label, and unlabeled rejections make useless training data.

A review is chain-recorded as labeled data. A **rejection** is a policy
violation: it resets the cell's trailing window and demotes it (see
§6). Reviews are expected to lag merges; a growing queue is a signal to
slow down bar promotion, not a reason to stop reviewing.

## 5. Reverting a merge

The revert path is the reason any autonomy exists at all. If revert
does not work, every grant is withdrawn — `revert-ready` is a predicate
like any other, and the engine proves it by actually performing a merge
and a revert in a throwaway repository before trusting it.

```bash
mambo merge revert <request-id> --reason "<why>" --actor operator/<you>
```

What it does:

1. Fetches the target branch and refuses unless the merge commit is
   still the branch head. The engine will not rewrite history it does
   not own.
2. Reverts the merge commit with `-m 1` and verifies the resulting tree
   is byte-identical to the mainline parent's tree. A tree mismatch
   aborts before anything is pushed.
3. Pushes the revert. History is preserved, never rewritten — the merge
   stays reachable so the audit trail survives the undo.
4. Appends a revert record naming the reverted merge, the revert
   commit, the restored tree, the reason, and the actor.

If the merge is no longer the branch head, revert it by hand and then
record the fact; the engine refusing is correct, not a bug.

## 6. Demotion semantics

The ratchet is **derived from the chain on every evaluation**. There is
no mutable "autonomy level" table to drift, forge, or forget to reset.

For each (workflow × tier) cell the engine reads the trailing **30**
merges and computes:

- `accepted` — merged, reviewed-clean or soaked past the window;
- `soaking` — merged less than **14 days** ago and not yet reviewed;
  counts as neither accepted nor rejected (silence is not evidence);
- `reverts` and `policy_violations` — the demoting events.

Rules:

- Any revert or any sampled-review rejection **resets the window** to
  that event and demotes the cell.
- `auto` is only ever granted when the bar grants it *and* the window
  is clean *and* the acceptance rate is at or above **95 %**.
- Demotion is automatic and immediate. Promotion is not: it requires a
  fresh clean window plus an operator bar edit.
- The sampling floor is never removed by a good track record. A perfect
  record still samples at least 10 %.

`mambo merge status` prints the current track record per cell with its
demotion reasons.

## 7. Parked merges and digest-bound release

A `hold-for-human` verdict parks. The record names every unmet
predicate. To release it:

```bash
mambo merge <request-id> --dry-run --json      # read the verdict digest
mambo merge approve <request-id> \
  --approver operator/<you> --digest sha256:<…>
```

The approval authorizes **acting on a specific recorded verdict**. It
does not change the verdict. On release the engine re-evaluates and
refuses if the recomputed digest differs from the approved one — a
stale read can never be laundered into a merge. It also refuses if the
chain does not verify, if the approver lacks the `approve` action in
`config/identity.v1.toml`, or if the base drifted since the verdict.

The approval grant is reserved and consumed *before* the repository is
touched, so a crash mid-merge cannot leave a reusable grant behind.

## 8. Kill-switch interaction (SALSA-3-03)

The merge engine is halted by the global kill switch with everything
else; it has no separate switch and no bypass. While halted:

- no evaluation, no verdict record, no merge, no revert;
- parked merges stay parked, and approvals do not release;
- the alerter tripwire keeps running — observation is not an act.

To stop merging specifically without halting the factory, edit the bar
file to `mandatory` for the cells in question. That is a recorded,
reviewable change; the kill switch is for emergencies.

## 9. Tripwire

`crates/alerter` runs a `merge` check each cycle and raises:

- `MERGE_REVERTED` — a revert followed a merge, with the autonomy the
  merge was performed under (a revert after an *unattended* merge is
  the loudest signal the factory can produce);
- `MERGE_VERDICT_INCONSISTENT` — a merge event with no verdict record,
  a verdict record binding no well-formed digest, or an event the
  engine cannot reconcile.

In-chain tampering is not this check's job: the evidence record hash
already covers every byte, and `mambo verify-chain` is the instrument
for that.

## 10. Live acceptance (AC7 — operator-owned)

AC7 requires a real autonomous merge of a real factory result. The
engine does not self-authorize that, and this ticket does not perform
it. The procedure:

1. Pick a landed, published, accepted T0 or T1 `execution-loop`
   request. Confirm `mambo merge <id> --dry-run --json` shows no unmet
   predicates and `revert-ready: true`.
2. Confirm the trailing window for that cell is clean
   (`mambo merge status`).
3. Edit `config/merge-bars.v1.toml` to grant `autonomy = "auto"` for
   that single cell. Commit the edit.
4. Re-run the dry run and confirm the decision is now `merge` (or
   `sample-merge` if the sampling floor claims this one — that is a
   pass, not a failure; retry on the next request).
5. Run `mambo merge <id>` for real.
6. Verify on the chain: the verdict record precedes the merge record,
   the merge record carries the merge SHA, the target branch head
   equals that SHA, and any `redeploy.obligation=` measures are
   present and acted on.
7. `mambo verify-chain` must be clean.
8. Record the outcome in the phase-3 report directory.

If step 6 or 7 disagrees in any way, revert immediately (§5) and
restore the bar cell to `sampled`.
