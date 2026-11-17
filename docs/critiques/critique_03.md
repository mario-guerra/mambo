Read 
Completed with input: {
  "path": "/Users/mariog/Work/software-factory/.tmp/critique_02.md"
}

Ran terminal command: git --no-pager log --oneline -5 && git --no-pager show --stat HEAD | head -60

Ran terminal command: git --no-pager show --stat HEAD | tail -20; ls contracts/tests .github/workflows; cat .lockedfiles

Ran terminal command: cd /Users/mariog/Work/software-factory/contracts/tests && cat package.json && node --test 2>&1 | tail -15

Ran terminal command: cat .github/workflows/contracts.yml

Ran terminal command: git --no-pager status --short; cat .gitignore; git ls-files contracts/tests

Read 
Completed with input: {
  "path": "/Users/mariog/Work/software-factory/contracts/tests/schema-invariants.test.mjs"
}

Read , lines 1 to 100
Completed with input: {
  "path": "/Users/mariog/Work/software-factory/contracts/tests/schema-invariants.test.mjs",
  "view_range": [
    1,
    100
  ]
}

Read , lines 100 to 194
Completed with input: {
  "path": "/Users/mariog/Work/software-factory/contracts/tests/schema-invariants.test.mjs",
  "view_range": [
    100,
    194
  ]
}

The committed suite is real and passes (42/42). Now verifying each round-2 fix in the prose and schemas: 

Ran terminal command: git --no-pager diff ea61303..HEAD -- docs/architecture/adr/ADR-0005-execution-planes.md docs/architecture/adr/ADR-0007-observability.md | head -130

Ran terminal command: git --no-pager diff ea61303..HEAD -- docs/architecture/adr/ADR-0001-durable-orchestration-restate.md docs/architecture/adr/ADR-0003-agent-runtime-subprocess-skills.md docs/architecture/adr/ADR-0006-model-gateway.md docs/architecture/adr/README.md | head -160

Read tool output
Completed with input: {
  "path": "/var/folders/_z/5vgh1kv95rb4y6kyj5bvjm700000gn/T/1794852557826-copilot-tool-output-62168-ed86c52c-26ba-4125-883f-63d74b9d3694.txt",
  "view_range": [
    1,
    180
  ]
}

Read tool output
Completed with input: {
  "path": "/var/folders/_z/5vgh1kv95rb4y6kyj5bvjm700000gn/T/1794852557826-copilot-tool-output-62168-ed86c52c-26ba-4125-883f-63d74b9d3694.txt",
  "view_range": [
    96,
    134
  ]
}

Ran terminal command: cat docs/architecture/adr/README.md; git --no-pager diff ea61303..HEAD -- docs/policies/risk-tiers.md docs/enterprise-gap-ledger.md | head -40

Ran terminal command: git --no-pager diff ea61303..HEAD -- contracts/schemas/ | head -250

Read tool output
Completed with input: {
  "path": "/var/folders/_z/5vgh1kv95rb4y6kyj5bvjm700000gn/T/1794852578728-copilot-tool-output-62168-d06b07da-cf90-4b3a-9c7b-97fca178d150.txt",
  "view_range": [
    1,
    250
  ]
}

Read tool output
Completed with input: {
  "path": "/var/folders/_z/5vgh1kv95rb4y6kyj5bvjm700000gn/T/1794852578728-copilot-tool-output-62168-d06b07da-cf90-4b3a-9c7b-97fca178d150.txt",
  "view_range": [
    151,
    193
  ]
}

Ran terminal command: git --no-pager diff ea61303..HEAD -- contracts/README.md docs/architecture/reference-architecture.md | head -120

One more mechanics check before writing — two of my candidate findings depend on verifiable platform behavior: 

Ran terminal command: cat /etc/pf.conf 2>/dev/null; echo ---; grep -rn "seq\|skip" /Users/mariog/Work/software-factory/docs/architecture/adr/ADR-0007-observability.md | head -8

Ran terminal command: grep -n -A4 -B2 "packet filter\|pf anchor\|PF \|pfctl" docs/architecture/adr/ADR-0005-execution-planes.md | head -40; echo ===; sed -n '28,46p' docs/architecture/adr/ADR-0007-observability.md

Ran terminal command: grep -n "canonical\|serializ\|JCS\|8785" docs/architecture/adr/ADR-0007-observability.md contracts/schemas/evidence-envelope.v0.schema.json docs/architecture/reference-architecture.md; echo ===; grep -n -B2 -A6 "worker-API token\|worker API token\|own assigned stage" docs/architecture/adr/ADR-0005-execution-planes.md docs/enterprise-gap-ledger.md

Ran terminal command: grep -n -A3 '"budgets"' contracts/schemas/request-envelope.v0.schema.json | head -20; grep -n '"minimum"\|"exclusiveMinimum"' contracts/schemas/request-envelope.v0.schema.json; echo ===; grep -n "lockedfiles\|divergence" docs/policies/risk-tiers.md; echo ===; git --no-pager log origin 2>/dev/null | head -2; git remote -v

All checks done. Here's Round 3.

---

# Round 3 Critique — SOLO Factory Phase 0 (commit `2452ca0`)

## Part 1 — Verification of Round 2 findings

I re-read every touched file and **ran the committed test suite myself: 42/42 pass** (`cd contracts/tests && node --test`).

| # | Round 2 finding | Status | Evidence |
|---|---|---|---|
| 1 | Tests claimed but not committed | ✅ Fixed | `schema-invariants.test.mjs` — 42 real positive/negative cases incl. cross-schema enum sync; `contracts.yml` CI; present-tense claims in `contracts/README.md` corrected to labeled Phase 1 deliverables |
| 1b | `.lockedfiles` didn't cover ADRs | ✅ Fixed | `.lockedfiles` now globs ADRs, ref-arch, tests, workflows; `risk-tiers.md` T3 table matches; divergence declared a T3 defect |
| 2 | Plane-B localhost lateral movement | ✅ Fixed | `ADR-0005` adds authenticated services, compose-internal writer creds, PF deny rule; residual same-UID risk honestly recorded as gap #19 |
| 3 | Phantom `max_context_tokens` in admission formula | ✅ Fixed | `ADR-0006` routing table now carries `context_window_tokens`, `max_output_tokens`, rates; formula computable and prices output |
| 4 | `accepted` without `acceptance_basis` validated | ✅ Fixed | Conditional in `evidence-envelope.v0.schema.json`; tests E8/E8b/E8c prove it |
| 5 | Seven residual schema leaks | ✅ Fixed | `route_on_hold` `$ref`'d, `compensations[]` homed, evaluator `kind` const, `cost_usd` exclusiveMinimum, repo pattern, verdict/kind alignment conditionals, `budget_utilization` capped — all test-covered |
| 6 | Per-request chain blind to whole-request deletion | ✅ Fixed (new defects — see §1) | `ADR-0007`: global `seq` + factory-wide chain |
| 7 | "Accepted" ADRs rewritten in place | ✅ Fixed | `adr/README.md`: Draft→Accepted-at-freeze lifecycle, prior labels declared mislabeled |
| 8 | Vendor-flaky session re-prompt; Search API reads | ✅ Fixed | `ADR-0003` format repair defined by inputs; `ADR-0001` reconciliation pinned to GET/list |

All 8 genuinely addressed. Now the bad news: three of this round's top findings live in **text the fixes added**.

## Part 2 — Round 3 findings

### 🔴 1. The tamper-evidence chain, as specified, cannot tell an attacker from a Tuesday

`ADR-0007` (lines 33–38): *"store-assigned, strictly monotonic global `seq` (Postgres sequence)… deleting a record or an entire request leaves a `seq` gap."* Three independent defects:

- **The gap claim is factually wrong for the named mechanism.** Postgres `nextval` is non-transactional and never rolled back. Every aborted insert, crash, or sequence-cache flush burns numbers. Gaps are *routine operational noise* with a vanilla Postgres sequence — so "a gap is evidence of deletion" either floods you with false alarms or trains you to ignore gaps, which is worse than no detector. You need a gapless counter (serialized via a chain-head row + lock), and that's a different design with different costs.
- **Concurrent writers break the chain honestly.** `prev_record_hash` requires reading the current head at insert time. Two concurrent stage completions both read head `seq=17`, both chain to it, one commits as 18, the other as 19 with a *wrong* prev-link. Your own `verify-chain` tool will report tampering caused by normal parallelism. The fix (serialize all evidence writes through one lock) is unstated, and its contention cost — every evidence write in the entire factory serialized — is unacknowledged in an ADR that elsewhere cares about p95 latencies.
- **No canonicalization spec.** Zero occurrences of canonical serialization rules (key order, whitespace, unicode) in ADR-0007 or the schema. `verify-chain` recomputes hashes of… what bytes, exactly? Without RFC 8785/JCS or "hash the stored bytea verbatim," the Phase 1 tool is unimplementable interoperably.

The round-2 fix traded a deletion blind spot for a mechanism that will cry wolf on day one. This needs a redesign, not a patch sentence.

### 🔴 2. Gap #19's blast-radius claim contradicts the token design two lines above it

`ADR-0005` (lines 63–70): the worker holds **one** per-worker API token ("fetch assigned stage, upload stage results"), readable by the same-UID agent. Then: *"blast radius is bounded to submitting results for the agent's **own** assigned stage."* No. A per-worker token works for **every future stage dispatched to that worker** — including evaluator stages for *other requests*. A malicious agent that reads the token once can forge evaluator verdicts, test summaries, and artifacts for every subsequent plane-B assignment until worker restart. "Agent output is untrusted input, parsed and validated" doesn't save you: validation checks *shape*, not *truth* — a well-formed forged "pass" verdict is the attack. The honest statement is "plane-wide result forgery until rotation." And the mitigation is already named in your own gap ledger as the enterprise fix: **per-stage one-shot tokens**. Minting a UUID per dispatch is cheap enough for v1 — do it now instead of documenting why you didn't.

### 🟠 3. The pin-everything project runs its only live verifier on unpinned dependencies

`.gitignore` explicitly ignores `package-lock.json`. `contracts.yml` runs `npm install` against caret ranges (`ajv ^8.17.1`). ADR-0002 pins the Rust toolchain, ADR-0005 pins container images, ADR-0001 demands content-addressed refs — and the one piece of executable verification you own floats its dependency tree on every CI run. An ajv minor release that changes conditional-applicator behavior silently changes what your T3-locked contracts *mean*. Worse: `contracts/tests/*` is in `.lockedfiles` as T3, yet its effective behavior depends on uncontrolled inputs. Commit the lockfile, use `npm ci`. Also: **`git remote -v` is empty** — CI has never run and *cannot* run. "Run by CI on every contracts change" is still a claim about the future, the exact sin rule 7 was rewritten to prevent.

### 🟠 4. The admission check makes budget ceilings theater — and the ADR waves at it

`ADR-0006`'s worst-case formula is now computable. Compute it: 20 turns × (400k-token context × ~$3/M input + 32k × ~$15/M output) ≈ **$33 per stage**. Typical actual spend for such a stage is $1–3. So every stage budget must be set ~10–20× expected cost to pass admission, at which point `cost_usd` no longer encodes intent — it encodes "whatever the formula demands," and the *real* control silently becomes reactive metering, which is exactly the posture ADR-0006 claims to improve on. "Deliberately pessimistic; will refuse some affordable runs" names the problem and then walks away from it. Either admit expected-case admission with in-flight cutoff as the actual mechanism, or define how operators are supposed to set budgets that are simultaneously honest ceilings and admissible.

### 🟡 5. `seq` and `prev_record_hash` are optional in the only schema that exists

The "pre-insert rendering" excuse means a stored record missing both chain fields **validates**. There's no stored-record profile, and no negative test requires them — E1 happens to include them but nothing fails without them. The tamper-evidence fields of the evidence store are schema-optional, enforcement deferred to a Phase 1 conformance test that doesn't exist. Define two profiles or make them required with a documented pre-insert carve-out.

### 🟡 6. The budget-overshoot exception conditional is satisfied by any string, anywhere

`budget_utilization > 1.0` requires "a recorded policy exception" — but `policy.exceptions` is an array of free strings, and the conditional only checks non-emptiness. An envelope carrying an unrelated exception (`"waived-lint-stage"`) licenses a 2× budget overshoot. Also: omit `budget_utilization` entirely and the conditional never fires — the field itself is optional. Exceptions need types/IDs and the conditional needs to bind the overshoot to a *budget* exception.

### 🟡 7. "Divergence is itself a T3 defect" — checked by nothing

`risk-tiers.md` lines 30–31 declare `.lockedfiles` ↔ T3-table agreement a defect condition. That's a trivially machine-checkable invariant (parse the table, diff the globs) living as prose — the original sin of this package, recurring in the file that was fixed to atone for it. Ten lines in the existing test suite.

### 🟡 8. The $0 fix stopped one line too early

`request-envelope.v0.schema.json` line 112 proudly documents why `cost_usd` is strictly positive. Lines 113–115: `tokens`, `tool_calls`, `llm_calls` all `minimum: 0` — with **no defined zero semantics**. Is `tokens: 0` a zero ceiling (admitted only to fail, the exact pathology just fixed) or "unlimited"? Stage contracts require `tokens ≥ 1`; the request envelope permits 0. Same defect class, same object, adjacent lines.

### 🟡 9. `verdict_kind` is honor-system duplication

Evidence `verdict_kind` is "copied from the stage contract" — cross-document consistency that JSON Schema cannot check and no named conformance test covers. A runner emitting `deterministic` evidence for a `probabilistic` contract validates fine everywhere. Acceptable for v0, but it belongs in the gap ledger or the Phase 1 conformance-test list by name; right now it's invisible.

### 🟡 10. You froze the package in the same commit as the fixes

The new lifecycle says Accepted means "revision forced by material findings is behind us." But `2452ca0` applied the round-2 fixes **and** stamped the freeze in one commit — the frozen text's final revision was never critiqued before acceptance. This round empirically proves why that's wrong: findings 1, 2, and 4 above live in prose *added by the freeze commit*. The freeze criterion should be "a critique round with zero material findings," not "we addressed the previous round." As it stands, ADR-0005 and ADR-0007 are Accepted documents that now need amendment under the very supersede discipline they just adopted.

---

**Bottom line.** The round-2 fixes were real — the schemas now enforce what they describe, the tests exist and pass, the lifecycle is honest. But two of the fixes shipped broken cryptographic/security reasoning (a hash chain that false-alarms under normal concurrency and a blast-radius claim contradicted by its own token design), the verification toolchain is the one unpinned thing in a pin-everything project, and the freeze was stamped on text nobody had reviewed. Fix §1 and §2 before anything else — they're the trust anchors everything else cites. §3 and §7 are an afternoon. §4 needs a decision, not a disclaimer. 

**Task completed:**

Round 3 critique delivered. Verified all 8 round-2 findings genuinely fixed (ran the committed 42-test ajv suite myself: 42/42 pass; reviewed every touched file). Then delivered 10 new findings, headline items: (🔴) the global hash chain as specified is broken — Postgres sequence gaps occur on normal aborted transactions so "gap = deletion evidence" is false, concurrent writers race on prev_record_hash producing false tamper alarms, and no canonical serialization is specified; (🔴) gap #19's "own assigned stage" blast-radius claim contradicts the per-worker token design — it's plane-wide verdict forgery until rotation; (🟠) package-lock.json is gitignored and CI uses npm install — the trust-anchor test suite runs on unpinned deps, and with no git remote CI has never actually run; (🟠) worst-case admission math (~$33/stage vs $1–3 actual) makes budget ceilings theater; plus six 🟡 items (optional seq/prev_record_hash, gameable budget-exception conditional, unchecked .lockedfiles↔table divergence, undefined zero-budget semantics, honor-system verdict_kind, freeze stamped in the same commit as uncritiqued fixes).