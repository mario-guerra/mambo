# Round 8 Critique — SOLO Factory Phase 0 (commit `0a6eb9f`)

Scope: (1) verify every round-7 finding was genuinely addressed, (2) roast the
remainder with no mercy, (3) a dedicated gold-plating / over-engineering audit
of the accumulated package — the axis the eight-round fix loop has been
structurally biased against.

Suite re-run myself (`contracts/tests`, `npm test`): **55/55 pass**.

---

## Part 1 — Verification of Round 7 findings

| # | Round-7 finding | Status | Evidence |
|---|---|---|---|
| 1 | 🟠 `max_credential_ttl_seconds` validated fiction (GitHub mints installation tokens at a fixed ~1 h with no shorter-mint API; evidence could record authority the credential never respected) | ✅ Genuinely fixed | Option (b) chosen and done right: `ADR-0004` states the platform fact plainly and redefines the field as a **revocation-enforced authority bound** — the credential service revokes (`DELETE /installation/token`) at stage completion or bound expiry, whichever is first. Enforcement failure is never silent (security event + typed policy exception in the envelope, so evidence cannot claim an unenforced bound); mint/revocation actuals recorded as attribution audit rows; two named Phase-1 conformance checks added to ADR-0007's tooling list (revoked token rejected by platform; every mutating stage has a revocation row or recorded exception). The Alternatives-table "short-TTL minting" self-contradiction was also caught and fixed. Schema description updated in `request-envelope.v0.schema.json`. |
| 2 | 🟠 Evaluator independence — the invariant the entire ratchet rests on — was prose-only | ✅ Fixed | `risk-tiers.md` now defines v1 independence as the machine-checkable form: the `happy-gate` stage's `model_invocations` model set is disjoint from the plan-authoring `architect`/`revise` stages', per request, from recorded evidence — and explicitly rejects the unrecordable "zero-shared-context principal" variant ("unverifiable independence is not independence" — good line). Named evaluator-independence test added to ADR-0007's verification-tooling list; an Independence precondition joins the ratchet beside chain verification, with failing outcomes excluded from every future window. **But the check as specified has a vacuous-pass hole — see Part 2, Finding 1.** |
| 3 | 🟠 Envelope → PR-comment rendering had no escaping/truncation spec (agent-influenced free text could inject into the human approval surface) | ✅ Fixed | ADR-0007 gains a rendering-discipline block mirroring ADR-0005's hostile-collection stance: every envelope string renders as escaped literal/code span, never raw markdown; `@`-mentions neutralized; no HTML pass-through; URLs as plain text; structure comes only from the renderer's template so agent text cannot forge a check-passed block; deterministic lowest-priority-first truncation under GitHub's 65,536-char cap with outcome/policy/approvals never dropping. Renderer hostile-string fixtures added to the named conformance list; the evidence schema's "rendered as a PR comment" description now points at the discipline. One loose thread — see Part 2, Finding 4. |
| 4 | 🟡 Default-deny loopback vs Xcode local-mock-server test fixtures — decide now, not in Phase 2 | ✅ Decided | PF anchor gains a second enumerated allow, priced deliberately in the text: `solo-worker` → `127.0.0.1` within a named fixture port range (v1: 30000–31999). Correctly argues PF cannot express "allow if the listener is owned by the same user". Stage contracts are said to document that fixtures bind inside it; factory service ports are assigned outside it; the conformance gate asserts the disjointness. All "single allow" cross-references updated (ADR-0005, gap #17, ref-arch). Residual — see Part 2, Finding 3. |
| 5 | 🟡 Deny-by-default probe vacuous without a listener (connection-refused passes with PF unloaded) | ✅ Fixed | Check (1) now binds a `solo-factory` listener on the representative port first and asserts the `solo-worker` connect fails **as a filter drop**, with the honest admission in-text that a vacant port's connection-refused would pass the probe with PF entirely unloaded ("the listener is load-bearing"). Also probes fixture-range bind+connect and factory-port/fixture-range disjointness. |

All five fixes are real. On to the hunt.

---

## Part 2 — New findings

### 1. 🟠 The independence check passes vacuously on an evaluator that recorded zero invocations

The ratchet now rests on: *happy-gate's `model_invocations` model set is
disjoint from architect/revise's*. **The empty set is disjoint from
everything.** And the evidence schema permits an empty or absent
`model_invocations` on probabilistic stages:
`contracts/schemas/evidence-envelope.v0.schema.json` requires only
`stage_id, name, kind, verdict_kind, verdict, started_at, ended_at, attempts`
per stage; the only conditional touching `model_invocations` is the
deterministic-stage *prohibition* (the round-3 fix). There is no
`probabilistic ⇒ model_invocations minItems 1` rule, and neither
`risk-tiers.md` nor ADR-0007 says the check fails on an empty evaluator set.

So a happy-gate stage that records a GO verdict with no invocations at all —
exactly what a broken or faked evaluator looks like — sails through the
independence precondition and *loosens autonomy*. The load-bearing check built
in round 7 was left with an unguarded domain.

**Fix (cheap, layered):** add the schema conditional (probabilistic ⇒
`model_invocations` required, `minItems: 1`) with a test, **and** state in
risk-tiers that an empty evaluator model set fails the independence check
(defense in depth if the schema ever changes).

### 2. 🟠 "Branch protection requires review per tier policy" is a per-tier capability GitHub does not have — and it collides head-on with T0 auto-merge

`ADR-0004` line 43: "Branch protection on target repos requires review per
tier policy." Platform fact: branch protection and rulesets are configured
**per branch/ruleset, not per PR content**. GitHub cannot express "require
human review for T2/T3 PRs but not T0 PRs" on the same target branch — tier is
a property of the factory's request, invisible to GitHub.

Meanwhile `risk-tiers.md` (T0 row) promises "auto-merge eligible once
tripwires + revert automation exist." Walk the end state: for the App to ever
merge a T0 PR without review, either (a) required review is off — then GitHub
enforces nothing for T3 either, or (b) the App holds ruleset-bypass authority —
which is **all-or-nothing per actor**, so the App could merge a T3 PR too, and
the real enforcer becomes the factory's own policy engine. Either way,
"Separation of duties, **enforced by GitHub**" silently degrades to "enforced
by the factory against itself" at exactly the moment autonomy first activates —
the moment an enterprise reviewer cares most about.

This is the same genre as the idempotency-key and TTL findings: an enforcement
claim the platform can't back. Nothing in the gap ledger or ref-arch records it
(grep for "bypass"/"auto-merge" outside risk-tiers: zero hits).

**Fix:** state the mechanism honestly now — e.g., required review stays on
unconditionally and T0 "auto-merge" is redefined accordingly; or tier-raise via
a merge-queue/second App with bypass plus a named tripwire (any bypass-merge
whose evidence shows tier ≠ T0 is a security event); and record the trust-model
shift in ADR-0004's Consequences and the gap ledger.

### 3. 🟡 The fixture range is enforced against the factory, documented at the agent, and silent about the operator

Three gaps in one allow: (a) the conformance gate asserts *factory* ports stay
out of 30000–31999, but nothing addresses the operator's other software binding
in-range — any such listener is now reachable by a compromised agent,
re-opening a 2,000-port slice of the round-6 loopback concern. State the
residual and the range-choice rationale in ADR-0005 (one sentence: "operator
treats 30000–31999 as reserved; anything else bound there is reachable by the
agent by design"). (b) "Stage contracts document that fixtures bind inside it" —
grep says the range exists only in four prose docs; no field, note, or test in
`contracts/` carries it, so the one artifact stage authors actually read
doesn't mention it. (c) A fixture binding *outside* the range fails as a PF
timeout — the exact "looks nothing like a policy decision" failure the fix was
written to avoid, now just relocated to ports 32000+. Name the failure mode and
where it's diagnosed.

### 4. 🟡 "Every comment ends with a link to the full stored envelope" — a link to *where*?

The evidence store is compose-internal Postgres whose credentials never leave
the control plane (rounds 2/4 hardening). A GitHub PR comment is rendered in a
browser that cannot reach it. As written, the renderer's truncation safety
valve terminates in a dead link — or worse, someone "fixes" it in Phase 2 by
exposing the store. Decide now, in ADR-0007: a local-only URI scheme the
operator resolves via factory CLI (`solo evidence <request_id>`), a
content-addressed artifact committed to a factory-owned evidence repo, or an
explicit "reference, not hyperlink" statement. One sentence; just don't leave
the approval surface's overflow path pointing at an unreachable database.

### 5. 🟡 The revocation conformance check quantifies over "every mutating stage" — a set no recorded data defines

ADR-0004/ADR-0007: "assert every mutating stage has a matching revocation row
or a recorded exception." No stage-contract field, envelope field, or policy
table marks a stage as "mutating" — the checker can't enumerate its own domain,
so the check's coverage is whatever its author eyeballs. The mechanical anchor
already exists: the mint audit rows. Quantify over those instead — *every
minted installation token has a matching revocation row or recorded
exception* — and the check's domain comes from the same store it audits, with
no honor-system classification. (Same medicine round 3 prescribed for
`verdict_kind`.)

---

## Part 3 — Gold-plating / over-engineering audit

Honest accounting first: this lens was applied **episodically, not
systematically**, across rounds 1–8. Receipts where it *was* applied:

- **Round 1:** budget theater, uncited benchmark numbers, "append-only"
  adjectives-as-controls.
- **Round 4:** worst-case admission theater (stranding 36–56% of real budgets
  to defend a case pricing already bounded).
- **Rounds 5–6:** the one that mattered — pricing the plane-B mitigation stack
  against the Tart VM it was built to avoid showed the stack had become *more*
  expensive than the "disproportionate" alternative, and the verdict flipped to
  "Scheduled replacement." The package's only major de-escalation exists
  because of an over-engineering critique.
- `ADR-0008` was checked and is genuinely the anti-gold-plating exemplar
  (4 techniques adopted / 2 deferred with reserved slots).

And the structural confession: across eight rounds, nearly every finding was
resolved by **adding** mechanism, and the critique kept demanding more
enforcement. The fix loop is a one-way complexity ratchet. The accumulated
whole had not been audited for "should this exist at n=1" — until now.

### GP-1. 🟠 The eight-round critique loop has produced an unpriced, untracked Phase-1 verification bill — and the "tracked in the ref-arch milestones" claim is false

Tally the named, not-yet-built verification machinery the fixes have
accumulated in `ADR-0007` alone: `verify-chain` (+ daily timer),
no-UPDATE/DELETE conformance test, contract↔evidence consistency test,
evidence↔span↔attribution test, span-id matching test, evaluator-independence
test, credential-revocation check (two-part), renderer hostile-string
fixtures. Add `ADR-0005`: the 5-point enablement gate
(startup/post-deploy/daily), the 6-step verified janitor, hostile collection,
PF probes with load-bearing listeners, infra-drift detection. Add `ADR-0004`:
the revocation-enforcing credential service with audit rows. That is **roughly
fifteen bespoke verification/hardening deliverables standing between "Phase 1
starts" and "the factory does anything"** — plausibly more engineering than
the stage runner they guard.

Each one, individually, survived adversarial review — several were demanded by
this critique series itself. But nobody has summed the column, and the
package's own instruments don't see it: `reference-architecture.md` §10 lists
top risks as Restate SDK maturity, CLI-agent parsing, and Rust throughput —
**the verification bill, which dwarfs all three in build hours, is not on the
list**. Worse, ADR-0007 says the tooling is "tracked in the ref-arch
milestones" — §10 contains no such tracking; the milestone gates (P1 exit =
"plans one feature end-to-end") don't mention a single named check. That is a
dangling cross-reference of exactly the species earlier rounds executed things
for.

**Fix:** enumerate the bill in §10, sequence it (which checks gate P1 exit vs.
plane-B registration vs. first auto-merge), name it as a top risk, and let the
sequencing *be* the de-escalation — most of it can trail the features it
guards.

### GP-2. 🟡 "Phase 1 prerequisites" over-schedules the plane-B stack

`ADR-0005` calls `infra/plane-b/*` and its conformance harness "Phase 1
prerequisites" — but plane B exists for Xcode stages, and the P1 exit milestone
(plan a feature; no merges, no builds) doesn't need plane B at all. As written,
the solo operator builds the janitor, PF anchors, UID split, and daily gate
*before* the factory can plan its first feature. The correct binding is already
in the text ("the plane cannot register until…") — the prerequisite is
**plane-B registration**, whenever that occurs, not Phase 1. One label change
defers the largest hardening block to the phase that uses it.

### GP-3. 🟡 Paging-grade operations vocabulary at n=1

Eight "security event / page the operator" sites plus two daily timers, for an
operator who is also the only possible pagee and may be asleep. The real
control in every one of these paths is already the fail-closed action (ratchet
freezes, plane can't register, export blocked); the paging is flavor that
implies alerting infrastructure nobody has committed to build. Say once, in one
place: "v1 'page' = fail closed + local notification; actual alerting is a
gap-ledger item."

### Verdicts the audit does *not* return

To show the lens is discriminating:

- **Hash chain — keep.** Tamper-evident evidence is the corpus's demand and
  the demo's product; it defends the credibility claim, not the laptop.
- **Renderer discipline — keep.** Agent text crossing into the human approval
  surface is a real trust boundary even at n=1.
- **Rust + Restate — keep.** A values choice, recorded with alternatives and a
  named fallback; re-litigating it would be critique theater.

---

## Bottom line

Round 7's fixes are the best batch yet — the TTL redefinition and the
"unverifiable independence is not independence" stance are genuinely strong
engineering writing. But three material findings remain, and the first two are
the package's signature failure mode turned on its newest text: a load-bearing
check whose vacuous case loosens autonomy (Finding 1), and one last
platform-capability fiction — per-tier branch protection — sitting unexamined
since round 1 at the exact point where the ratchet's end state meets GitHub's
actual enforcement model (Finding 2). The third (GP-1) is the aggregate
finding the per-round lens could never produce: a verification apparatus
accreted one justified finding at a time, never summed, mislabeled as tracked,
and partially scheduled ahead of the features it protects.

The package's parts are individually lean for what they claim; the
gold-plating risk is now **aggregate and sequencing**, not per-component. The
🟡s are one-to-three-sentence dispositions each.

**Freeze criterion: not met — three 🟠s block (Findings 1, 2; GP-1).** This is
converging hard: if round 9 opens with these dispatched and the new text
holds, it may be the zero-material round.
