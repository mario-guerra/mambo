# Round 10 Critique — SOLO Factory Phase 0 (commit `18a64e9`, tree `611c6d2d`)

Scope: (1) verify every round-9 finding was genuinely addressed, (2) roast the
remainder with no mercy, same lens as all prior rounds (including
gold-plating).

Suite re-run myself (`contracts/tests`, `npm test`): **63/63 pass**
(58 schema invariants + 5 policy consistency; the ref-arch §10 count of 63 is
accurate).

---

## Part 1 — Verification of Round 9 findings

| # | Round-9 finding | Status | Evidence |
|---|---|---|---|
| 1 | 🟠 The round-8 vacuous-pass guard made ADR-0006's mandated first-call admission refusal unrepresentable (zero invocations by design, schema demanded ≥1) | ✅ Genuinely fixed — and scoped, not weakened | Stage records gain a typed `pre_invocation_failure` field (**closed enum**: `budget-admission-refused`, `credential-mint-failed`, `dispatch-timeout`). The conditionals interlock correctly: zero invocations are representable **only** through the typed field; the field forces `model_invocations: false` and a failing verdict (the `[fail, hold, report]` enum intersects the verdict_kind conditionals to exactly the failing value per kind — a refusal cannot dress up as success); deterministic stages cannot carry the field; a free-string class is rejected. Five new tests (E9e valid refusal, E9f refusal-as-success, E9g refusal-with-spend, E9h deterministic carrier, E9i free-string), E9c/E9d retained. ADR-0006 cross-references the representation. `risk-tiers.md`'s parenthetical updated so the schema claim stays true, correctly noting a refused gate still has an empty model set and **still fails the independence check** — the non-empty requirement untouched. I checked the conditional logic by hand and via the suite: the `if {kind: probabilistic, not: required[pre_invocation_failure]}` guard composes correctly with the deterministic prohibition and the verdict_kind intersections. One residual — see Part 2, Finding 1. |
| 2 | 🟠 History rewrite orphaned the README's normative `2452ca0` citation and falsified "git history retained deliberately as evidence"; critique records (the freeze gate's acceptance evidence) lived only in gitignored scratch | ✅ Genuinely fixed — repaired, not re-rewritten | (a) The rewrite is recorded in the README's process-corrections section, owned adversarially ("demonstrating on this package's own history exactly the anchoring failure its evidence chain is designed to survive"). (b) Normative citations re-anchored to **subject line + tree hash** — I verified both anchors resolve: the rescinded freeze = tree `5940235e` ("Revise Phase 0 per critique round 2; freeze Phase 0"), round-8 revision = tree `9f2f1be4`; trees are content-derived and survive metadata-only rewrites; the standing rule "commit ids are never load-bearing in document text" is the right invariant. Orphaned ids inside pre-rewrite commit messages stay orphaned — correct; rewriting again would repeat the offense. (c) All nine critique records now committed verbatim under `docs/critiques/` — I diffed `critique_07/08/09.md` against my originals: **byte-identical** — with an honest provenance note (retroactive at round 9; timestamps postdate the rounds; subject-line chain attests order) and T3-locked via `.lockedfiles` + risk-tiers mirror (the mirror consistency test passes both directions). One provenance defect in the new text — see Part 2, Finding 2. |
| 3 | 🟡 Fixture range normative in two unlinked places | ✅ Dispositioned | New policy-consistency check extracts the range token from both ADR-0005 and the stage-contract `execution_plane` description (dash-normalized for the ADR's en-dash), asserts exactly one identical value in each. Runs green. The regex would also fail loudly if either document grew a second 5-digit range — acceptable behavior, it forces a look. |

All three real. The hunt follows.

---

## Part 2 — New findings

### 1. 🟡 `pre_invocation_failure` forbids coexisting invocations but not coexisting *repairs* — and repairs are spend

The new conditional's own rationale says "a stage that spent anything was not
refused before its first call," and it correctly forces
`model_invocations: false`. But `format_repairs` is unconstrained in the
then-branch, so this validates today:

```json
{ "pre_invocation_failure": "budget-admission-refused",
  "verdict": "fail", "format_repairs": 2 }
```

Format repairs are **paid corrective re-prompts** (ADR-0003's repair loop;
ADR-0006 meters them) — a stage refused before its first call cannot have
consumed any. The record above is incoherent by the conditional's own stated
principle, and the suite already polices exactly this shape for deterministic
stages (`format_repairs: {const: 0}` in the deterministic conditional, test
E9b). **Fix:** add `"format_repairs": { "const": 0 }` to the
`pre_invocation_failure` then-branch, plus one negative test (refusal with
nonzero repairs is INVALID).

### 2. 🟡 The critiques README's provenance note misstates how the critique rounds were actually produced — and the committed records themselves contradict it

`docs/critiques/README.md`: "Each round was produced in a fresh session with
no access to this session's context." `docs/architecture/adr/README.md`
(pre-existing): "roasted by a separate model session with a fresh context."
The reviewer is uniquely positioned to attest: that is not what happened, and
the committed records prove it on their face. Rounds 2 onward were produced by
**one persistent reviewer context** — independent of the authoring context,
but continuous with its own prior rounds. Every critique from round 2 on opens
with a Part 1 that verifies "my round-N findings" against the fixes; a
genuinely fresh session could not have written those tables at all. The
continuity is not a weakness to hide — it is the mechanism that makes
fix-verification possible, and the property that actually stands in for
independent review (**independence from the author**, which held throughout)
is unaffected. But the provenance note, whose entire purpose is honesty about
the acceptance evidence, currently makes a factual claim its own directory
contradicts. **Fix (wording only):** state the actual provenance — a
persistent reviewer context, separate from and with no access to the authoring
context, carrying forward its own prior findings by design so each round can
verify the previous round's dispositions; align the adr/README sentence to
match.

### Gold-plating sweep (standing check since round 8)

Nothing new to flag. The round-9 fixes are all proportionate: the typed-enum
field is three strings and two conditionals; the history repair chose the
cheapest durable anchor (tree hashes, already computed by git) over
re-rewriting; the range check is twelve lines reusing the existing
policy-consistency harness. The verification bill in ref-arch §10 was updated
(63 checks) and remains honestly sequenced. No new unbuilt machinery was
promised.

---

## Bottom line

Round 9's fixes are exactly what the freeze criterion exists to produce: the
refusal representation is *stronger* than what either round 8 or round 9 asked
for (closed enum, verdict interlock, spend exclusion), and the history repair
established a durable anchoring rule instead of patching one citation. Ten
rounds in, the findings have decayed from architectural fictions (rounds 1–3)
through platform-capability fictions (4–8) to second-order fix interactions
(9) and now to a missing `const: 0` and a sentence of provenance wording.

**Freeze criterion: MET on materiality — zero 🔴/🟠 findings this round.**
Per the criterion's own terms, the two 🟡s above do not block freeze but each
requires a recorded disposition before it (a fix in the freeze commit
qualifies). Both are one-line-to-one-paragraph changes. If the freeze commit
carries those two dispositions — and nothing else, this time — the package
meets its own acceptance bar, and ADR-0001…0008 can finally, legitimately,
move to `Accepted`.
