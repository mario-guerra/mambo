# Round 9 Critique — SOLO Factory Phase 0 (commit `b9a54bc`)

Scope: (1) verify every round-8 finding — including the gold-plating audit's
GP findings — was genuinely addressed, (2) roast the remainder with no mercy.

Suite re-run myself (`contracts/tests`, `npm test`): **57/57 pass** (two new
invariant tests, E9c/E9d).

---

## Part 1 — Verification of Round 8 findings

| # | Round-8 finding | Status | Evidence |
|---|---|---|---|
| 1 | 🟠 Independence check passes vacuously on an evaluator with zero recorded invocations (the empty set is disjoint from everything) | ✅ Fixed — **but the fix broke something else; see Part 2, Finding 1** | `evidence-envelope.v0.schema.json` gains the conditional `probabilistic ⇒ model_invocations required, minItems 1` with two new invariant tests (E9c absent, E9d empty); `risk-tiers.md` makes **non-empty** load-bearing inside the independence check itself, explicitly not leaning on the schema staying that way; ADR-0007's named test updated to match. Correct defense-in-depth layering. |
| 2 | 🟠 "Branch protection requires review per tier policy" claims a per-tier capability GitHub does not have, colliding with T0 auto-merge | ✅ Fixed | `ADR-0004` now states the platform facts plainly (protection/rulesets are per-branch, not per-PR-content; merge bypass is per-actor, all-or-nothing) and the honest mechanism: v1 keeps required review on **unconditionally** with no App bypass — GitHub enforces separation of duties for every tier, including T0. Activating T0 auto-merge grants bypass and moves enforcement for bypass merges to the factory policy engine, accepted only with its tripwire: any bypass merge whose envelope records tier ≠ T0 or lacks a policy-decision record is a security event — bypass revoked, merge reverted, ratchet frozen. Trust shift recorded in gap ledger #21; the T0 row in risk-tiers cross-references it. |
| GP-1 | 🟠 Eight rounds accumulated ~15 unbuilt verification deliverables, unsummed, mislabeled as "tracked in the ref-arch milestones" (which tracked nothing) | ✅ Fixed | `reference-architecture.md` §10 now enumerates the **verification bill** in a sequenced gates table: verify-chain et al. gate P1 exit; revocation checks gate the first mutating request; renderer fixtures gate the first rendered comment; the independence test gates the first ratchet promotion; the entire plane-B stack gates plane-B registration only. Named the largest top risk by build hours; the sequencing itself is the de-escalation (nothing blocks building features; each item blocks only the claim its feature makes). ADR-0007's false "tracked in the milestones" claim now points at the real ledger. |
| 3 | 🟡 Fixture-range residuals (operator in-range services reachable; range absent from contracts; out-of-range failure mode unnamed) | ✅ Dispositioned | ADR-0005 states the reserved-by-convention residual adversarially ("anything else the operator binds in 30000–31999 is reachable by a compromised agent *by design*"); out-of-range fixtures fail as PF timeouts and the stage runner's failure summary names the range as the first diagnostic; the range now lives in the stage-contract schema's `execution_plane` description — the artifact stage authors actually read. |
| 4 | 🟡 "Link to the full stored envelope" pointed at a compose-internal store no browser can reach | ✅ Dispositioned | PR comments end with request id + envelope content hash as a **reference, not a hyperlink**; the store stays compose-internal and will not be exposed to make a link work; retrieval is `solo evidence <request_id>` via the factory CLI. |
| 5 | 🟡 Revocation check quantified over "every mutating stage" — a set no recorded data defines | ✅ Dispositioned | Re-quantified over **mint audit rows** (every mint row has a revocation row or recorded exception) in both ADR-0004 and ADR-0007 — the checker enumerates its own domain from the store it audits. Round 3's `verdict_kind` medicine applied to its own checker. |
| GP-2 | 🟡 Plane-B stack mislabeled "Phase 1 prerequisites" (P1 exit runs entirely on plane A) | ✅ Dispositioned | Relabeled to **plane-B registration prerequisites**, bound to no phase; ADR-0005 states early milestones need none of the stack. |
| GP-3 | 🟡 Paging-grade ops vocabulary at n=1 | ✅ Dispositioned | ADR-0007 defines once for the package: "page the operator" = fail-closed action (the control) + local notification to the sole operator; no alerting infrastructure exists or is claimed; gap ledger #22. |

All eight real. Now the bad news — one of the fixes broke something, and the
repo's substrate shifted between rounds.

---

## Part 2 — New findings

### 1. 🟠 The vacuous-pass fix made a *mandated* behavior unrepresentable: a probabilistic stage refused at its first call now cannot be recorded

`ADR-0006` explicitly designs for this case: refusals happen "**before any
spend on that call**," and "a stage is refused at its first call only when the
assembled context plus one minimally useful completion no longer fits the
remaining budget." A probabilistic stage refused at its first call ends with
**zero model invocations by design** — so do a credential-mint failure and a
dispatch timeout. The new schema conditional
(`probabilistic ⇒ model_invocations minItems 1`) now **rejects that stage's
evidence record**.

The factory's options are all bad: write an invalid envelope (can't), omit the
stage from `stages[]` (the evidence-first thesis dies at its most
policy-relevant moment, and the span↔stage consistency test now has spans with
no stage record), or lie with a fabricated invocation.

The fix conflated two different propositions: "the *evaluator* must never pass
the independence check on an empty set" (correct — and already enforced inside
the check itself, which explicitly does not lean on the schema) and "no
probabilistic stage may ever legitimately end with zero invocations" (false by
ADR-0006's own text). This is precisely the "fixes themselves can introduce
defects and must survive a critique" scenario the freeze criterion was written
for.

**Fix:** scope the conditional — zero invocations permitted only when the
stage record carries the designed pre-invocation outcome (failing verdict plus
a typed exception of a named pre-invocation class, e.g.
`budget_admission_refused`, using the same `contains` conditional pattern the
schema already uses for exceptions); keep E9c/E9d and add the two new cases
(refusal-with-typed-exception valid; bare zero-invocation still invalid). The
independence check's non-empty requirement stays untouched.

### 2. 🟠 The history rewrite broke the package's own process-evidence claims — a normative citation now dangles and "retained deliberately" is no longer true

Between rounds 8 and 9, the repository's entire history was rewritten: every
commit hash changed, the reflog is empty, and the prior hashes are gone.
Consequences for the package's *own text*:

- `docs/architecture/adr/README.md` normatively cites "The 2026-11-16 freeze
  (commit `2452ca0`)" — `git cat-file -t 2452ca0` → *not a valid object
  name* — and declares "The git history of both corrections is **retained
  deliberately as evidence** of the critique loop," which is now factually
  false in the only sense that matters: the cited evidence doesn't resolve.
- Every fix commit's "against `<hash>`" line (e.g., `b9a54bc` says "against
  0a6eb9f") now points at a commit that doesn't exist.
- The critique rounds themselves — the acceptance evidence the freeze
  criterion runs on — live only in gitignored `.tmp/`, so the in-repo record
  of the loop is commit messages anchored to orphaned hashes.

For a package whose thesis is tamper-evident audit trails, its own
acceptance-evidence chain just demonstrated the failure mode it lectures
about. No judgment on the rewrite itself — that's the operator's call on a
local repo — but the collateral must be repaired:

**Fix:** (a) record the rewrite and its reason in the README's
process-corrections section (the section exists for exactly this); (b)
re-anchor citations to identifiers that survive message-only rewrites — tree
hashes (unchanged by this rewrite), tags, or date + subject; (c) decide where
critique-round artifacts live — commit them (e.g., `docs/critiques/`) or state
explicitly that commit messages are the sole in-repo record. Material because
a normative document now contains a dead citation and a false evidentiary
claim — the same genre as every platform-fact finding this series has raised.

### 3. 🟡 The fixture range is now normative in two unlinked places

"30000–31999" appears in `ADR-0005` and in the stage-contract schema's
`execution_plane` description, with nothing keeping them equal. Round 3's
mirror-block finding established the house rule: one list, not two lists that
happen to overlap — and the policy-consistency suite exists for exactly this.
Add a one-assertion check (both sources contain the same range token) or
designate one source and make the other point at it.

---

## Bottom line

Round 8's fixes are structurally excellent — the bypass honesty block and the
verification-bill table are the kind of text that survives enterprise due
diligence. But the round proved the freeze criterion right twice over: a
defensive schema tightening quietly outlawed a behavior another ADR mandates
(Finding 1), and the repo's substrate shifted under the package's own
evidentiary claims (Finding 2). Both fixes are small; neither is optional.

**Freeze criterion: not met — two 🟠s block (Findings 1 and 2); the 🟡 needs a
recorded disposition.** The trajectory is unmistakable though: findings are
now second-order (fix-interaction and process-substrate), not design defects.
One clean round away, if the fixes hold.
