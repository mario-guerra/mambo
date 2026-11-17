Ran terminal command: git --no-pager log --oneline -5 && git --no-pager show --stat HEAD | head -40

Ran terminal command: git --no-pager show HEAD | sed -n '40,120p'

Ran terminal command: cd /Users/mariog/Work/software-factory/contracts/tests && npm ci --silent 2>&1 | tail -2 && npm test 2>&1 | tail -8

Ran terminal command: git --no-pager show HEAD -- docs/architecture/adr/ADR-0007-observability.md | head -140

Ran terminal command: sed -n '20,90p' docs/architecture/adr/ADR-0007-observability.md

The chain redesign reads as genuinely sound. Now the other fixes: 

Ran terminal command: sed -n '50,80p' docs/architecture/adr/ADR-0005-execution-planes.md

 

Ran terminal command: git --no-pager show HEAD -- docs/architecture/adr/ADR-0006-model-gateway.md | sed -n '1,100p'

Ran terminal command: git --no-pager show HEAD -- docs/architecture/adr/ADR-0006-model-gateway.md | sed -n '100,160p'

Ran terminal command: cat contracts/tests/policy-consistency.test.mjs

Ran terminal command: git --no-pager show HEAD -- contracts/schemas/evidence-envelope.v0.schema.json contracts/schemas/request-envelope.v0.schema.json | grep -E "^[+-]" | grep -v "^[+-][+-]" | head -80

Ran terminal command: git --no-pager show HEAD -- docs/architecture/adr/README.md docs/enterprise-gap-ledger.md | grep -E "^[+-]" | grep -v "^[+-][+-]" | head -70

Ran terminal command: python3 -c "
import json
s=json.load(open('contracts/schemas/evidence-envelope.v0.schema.json'))
print('top required:', s['required'])
print('economics req:', s['properties']['economics'].get('required'))
print('policy req:', s['properties']['policy'].get('required'))
"

Ran terminal command: grep -n "test(" contracts/tests/schema-invariants.test.mjs | sed -n '1,60p' | cut -c1-100; cat contracts/tests/package.json

Ran terminal command: git ls-files contracts/tests; echo ===; sed -n '1,60p' docs/policies/risk-tiers.md

Ran terminal command: sed -n '30,52p' docs/architecture/adr/ADR-0005-execution-planes.md; echo ===; grep -n "dispatch\|long-poll\|poll\|worker.*fetch\|fetch.*stage" docs/architecture/adr/ADR-0005-execution-planes.md docs/architecture/reference-architecture.md | head

Ran terminal command: grep -n -i "workspace\|fresh\|clean\|wipe\|reset\|persist" docs/architecture/adr/ADR-0005-execution-planes.md | head; echo ===; grep -n -i "ephemeral\|container.*plane A\|plane A.*container" docs/architecture/adr/ADR-0005-execution-planes.md | head -5

Ran terminal command: grep -n -B3 -A8 "expected_case_usd\|operator-seeded\|safety_factor" docs/architecture/adr/ADR-0006-model-gateway.md | head -40

Ran terminal command: grep -n -B2 -A12 "routing table\|context_window_tokens" docs/architecture/adr/ADR-0006-model-gateway.md | sed -n '1,50p'

Ran terminal command: cd /Users/mariog/Work/software-factory/contracts/tests && node schema-invariants.test.mjs 2>&1 | grep -E "E1b|E11d|E11e|E11f|R10" 

# Round 4 Critique — SOLO Factory Phase 0 (commit `40fe13d`)

## Part 1 — Verification of Round 3 findings

Re-read every touched file, ran the full suite myself: **55/55 pass** (51 schema invariants + 4 policy consistency, via `npm ci && npm test` against the now-committed lockfile).

| # | Round 3 finding | Status | Evidence |
|---|---|---|---|
| 1 | Hash chain broken (seq gaps routine, writer races, no canonicalization) | ✅ Redesigned, not patched | `ADR-0007`: `chain_head` row + `SELECT FOR UPDATE` in the insert transaction — gapless by construction; serialization cost stated, scaling path = gap #20; hash defined byte-exactly over verbatim stored `bytea` (no canonicalization needed, correctly); grants refined, head-rollback forgery fails on `UNIQUE(seq)` + no `DELETE`. This is actually sound now. |
| 2 | Per-worker token = plane-wide forgery | ✅ Fixed (but see 🔴 §1 below) | `ADR-0005`: per-stage one-shot tokens bound to `{request_id, stage_id}`, dead on first submission; the false claim is gone and the rejection rationale is recorded |
| 3 | Unpinned verifier deps; CI never run | ✅ Fixed | `package-lock.json` un-gitignored and committed; exact pins (`ajv 8.20.0`); CI uses `npm ci`; `contracts/README.md` now states plainly the repo is local-only and local runs are the gate |
| 4 | Worst-case admission = budget theater | ✅ Decision made (but see 🟠 §3) | `ADR-0006`: expected-case admission × 2.0, per-turn preventive cutoff as the hard guarantee |
| 5 | `seq`/`prev_record_hash` schema-optional | ✅ Fixed | Removed from the payload entirely; `NOT NULL` store columns; test E1b forbids chain metadata in-payload |
| 6 | Any-string exception licenses overshoot | ✅ Fixed | Typed exceptions (`kind` enum); `contains kind=budget-overshoot`; `budget_utilization` now required in a top-level-required `economics` (I checked the one-level-up dodge — closed); tests E11d/e/f |
| 7 | Lockfiles↔policy divergence unchecked | ✅ Fixed | `policy-consistency.test.mjs` diffs both directions + order; runs in `npm test` |
| 8 | Zero-budget semantics undefined | ✅ Fixed | `minimum: 1`, absent = no ceiling, documented in-schema; tests R10–R10e |
| 9 | `verdict_kind` honor system invisible | ✅ Fixed | Named contract↔evidence join test in ADR-0007's Phase 1 tooling list; schema-uncheckability flagged in the field description |
| 10 | Freeze stamped on uncritiqued text | ✅ Fixed | `adr/README.md`: freeze rescinded on the record, all ADRs back to Draft, criterion = "zero material findings" round |

All ten genuinely addressed, and the chain redesign in particular is the first fix in this series I'd call *better than merely correct*. Now, same as last round: the strongest new findings live in text the fixes added.

## Part 2 — Round 4 findings

### 🔴 1. One-shot tokens fixed credential theft at rest. Same-UID *persistence* reopens everything the fix closed.

The rejection rationale in `ADR-0005` and gap #19's residual ("forge the result of its *own in-flight stage* only"; "evaluator stages whose tokens the agent never sees") implicitly assume the compromise **dies when the stage ends**. It doesn't. The agent runs as `solo-worker` and can write anywhere `solo-worker` can: shell rc files, per-user LaunchAgents, the "dedicated workspace directory", PATH-shadowing binaries. Plane A gets ephemeral containers with "workspace destroyed"; **plane B has no stated inter-stage hygiene at all** — nothing in the ADR resets the worker's user context between stages. A compromised agent plants a persistent same-UID process, and from then on: every future dispatch token arrives into territory it controls, every future stage's checkout sits in a workspace it can tamper with *before the agent even runs*, including evaluator stages of other requests. "The agent never sees evaluator tokens" is false the moment anything persists — and persistence in your own UID is a one-line `echo >> ~/.zshenv`. One-shot tokens narrowed theft-at-rest; the honest residual is **"one compromised agent owns the plane-B user until re-image."** Minimum v1 answer: per-stage workspace destruction on plane B, worker binaries/config owned by the operator and read-only to `solo-worker`, no dotfile execution in stage subprocess environments (`env -i`, clean shell), and the residual statement rewritten — again — to say what's actually true. The Tart VM path (gap #4) remains the real fix; until then gap #19 is understated for the second consecutive round.

### 🟠 2. The PF rule either blocks the worker or blocks nothing

Mechanism 3 "denies the `solo-worker` user outbound connections to the published control-plane ports." But PF matches on **user**, and the worker and the agent are the **same user** — the filter cannot distinguish them, ever. So walk the port matrix (which, notably, doesn't exist anywhere in the package): any published port the worker legitimately needs — and it must reach *something* to receive dispatches and "upload results/artifacts" — is necessarily open to the agent too. Any port neither needs is, per mechanism 1, "not published to the host at all," so there's nothing for PF to deny. As specified, mechanism 3 cannot name a single port it usefully blocks: it's either a rule over the empty set, or it firewalls your own worker. Relatedly: "each dispatch from the control plane carries a single-use token" — over **what channel**? Push to a worker-owned socket? Poll? A file drop? It's the single most security-relevant data flow on the host (it's what finding §1's persistent process reads) and it's unspecified. One table — service, bind address, published?, who may connect, credential — would dissolve this ambiguity and would have caught it before I did.

### 🟠 3. "A few percent of a stage budget" is an uncited number, and it's wrong — the per-turn cutoff resurrects admit-to-fail

`ADR-0006` line 56: the cutoff reserves a full worst-case turn — `context_window_tokens × input_rate + max_output × output_rate`. Run it with the routing table's own fields: a 200k-context strong-tier model at $3/$15 per Mtok with 32k max output is **$1.08 per worst-case turn**; 400k context is **$1.68**. The same commit establishes that `cost_usd` now encodes *honest intent* (~expected spend, $1–3 for typical stages). So the cutoff refuses when spent exceeds `ceiling − $1.08…1.68` — **36–56% of an honest budget is stranded**, not "a few percent." Worse: a premium model ($15/$75, 200k context) is **$5.40 per worst-case turn — more than the entire honest budget** — so the per-turn gate refuses *turn one* of a stage that expected-case admission just admitted. That is precisely the "admitted only to fail" pathology this package coined a name for in its own schema descriptions, rebuilt one mechanism downstream. Two defects, two cheap fixes: (a) launch admission checks `expected × 2 ≤ remaining request budget` but **never checks the stage's own `cost_usd` ≥ one worst-case turn** — add it; (b) the pessimism is self-inflicted: the gateway is an **in-line proxy** — it holds the actual request and knows the *real* input token count before forwarding. Check `actual_input × input_rate + max_output × output_rate`. The loose bound is being used where the exact bound is free. And "a few percent" joins the uncited-numbers graveyard from round 1 (1.3–1.5×, ~93%…) — the one defect class this package keeps regrowing.

### 🟡 4. The chain has no reader — `verify-chain` has no cadence

ADR-0007 defines the chain beautifully and then never says **when verification runs**. Tamper evidence that nothing reads on a schedule is a decoration: a break introduced in week 2 is discovered whenever someone happens to run the tool, which is the same posture as no chain with extra steps. One sentence fixes it: name the cadence now (e.g., `verify-chain` runs before every ratchet evaluation and on a timer), even though the tool itself is Phase 1. The ratchet is the natural anchor — autonomy must not loosen on evidence whose chain hasn't been verified since the last promotion.

### 🟡 5. The token-already-spent collision is a free compromise detector the design doesn't claim

One-shot semantics create a new observable: if the agent spends the stage token first (forged early submission), the worker's genuine submission fails with *token already used*. That failure is near-certain evidence of exactly the compromise in gap #19 — but nothing says so, which means a v1 implementer will log it as a retryable error and move on. Specify it: token-reuse rejection at the control plane and token-already-spent failure at the worker are **security events** that hold the request and page the operator, not transport errors.

### 🟡 6. The machine checks the mirror, not the policy

`policy-consistency.test.mjs` enforces `.lockedfiles` ↔ the fenced mirror block — a block that was *added in order to be checked*. The actual normative prose in the T3 table row ("Auth/identity, secrets handling, … `contracts/` schemas + their invariant tests, ADRs…") remains free to drift from both. Acceptable if the mirror is declared the normative list and the table row a summary — but say that in `risk-tiers.md`, or the checked artifact and the authoritative artifact are different things again.

### 🟡 7. `expected_case_usd` recalibration has no trigger

"Operator-seeded in v1; recalibrated from measured stage-economics history as it accumulates" — recalibrated *when*, by *what criterion*? Without a trigger (e.g., "when trailing-30 median actual exceeds the estimate, recalibration is mandatory before the next routing-policy version ships"), the seed persists forever and admission quietly decays into vibes × 2.0. The evidence store already records actuals; one sentence turns dead data into a closed loop.

### 🟡 8. "Zero material findings" — material according to whom?

The new freeze criterion in `adr/README.md` is right in spirit and undefined in practice: *material* is judged by the operator who commissions the critique — the same self-grading loop flagged for the ratchet in round 1. Define it mechanically (e.g., "any finding the critique ranks 🔴 or 🟠; 🟡 findings require a recorded disposition but don't block freeze") so the criterion survives contact with motivated reasoning on freeze day.

---

**Bottom line.** This was the strongest fix round yet — the chain redesign is genuinely correct, the schema dodges are closed with tests that prove it, and rescinding your own freeze on the record is the kind of thing almost nobody does. But the package still has one critical untruth (gap #19's residual ignores same-UID persistence, making this the *second straight round* its blast radius was understated — that section needs an adversarial rewrite, not another adjective), one mechanism that can't block anything (the PF rule), and one freshly rebuilt admit-to-fail (the per-turn cutoff, with its "few percent" claim from the banned uncited-numbers family). Fix §1 with real inter-stage hygiene, replace §2 with a port matrix, and take the free exact bound in §3. §4–§8 are sentences, not projects. By your own new freeze criterion: not this round. 

**Task completed:**

Round 4 critique delivered. Verified all 10 round-3 findings genuinely fixed (ran the committed suite: 55/55 pass with pinned deps via npm ci; the chain_head redesign, one-shot tokens, typed exceptions, mirror-block consistency test, and rescinded freeze are all real). New findings: (🔴) same-UID persistence defeats the one-shot token fix — plane B has no inter-stage hygiene, so a compromised agent persists in the solo-worker user context and intercepts all future dispatch tokens/workspaces, making gap #19's residual understated for the second straight round; (🟠) the PF rule either blocks the worker or blocks nothing — PF matches on user and the worker/agent share one, and no port matrix exists; (🟠) the per-turn cutoff's "a few percent" claim is uncited and false — worst-case full-context reserves strand 36–56% of honest budgets and refuse turn 1 outright for premium models (admit-to-fail reborn), while the gateway could use the actual input token count it already holds; plus five 🟡 items (no verify-chain cadence, token-reuse as an unclaimed compromise detector, mirror-vs-table normativity, no recalibration trigger for expected_case_usd, "material findings" undefined in the freeze criterion).