Ran terminal command: git --no-pager log --oneline -5 2>/dev/null; git --no-pager status --short 2>/dev/null | head -30; ls docs/architecture/adr contracts/schemas

Ran terminal command: git --no-pager show --stat ea61303 | head -40

Ran terminal command: git --no-pager show --stat ea61303 | tail -30; echo ---; cat .lockedfiles 2>/dev/null; echo ---; ls tests contracts 2>/dev/null
Tool execution failed with exit code 1

The commit claims "verified with 24 ajv tests" but I see no tests directory. Let me dig in. 

Ran terminal command: find . -name "*.test.*" -o -name "*ajv*" -o -name "*.mjs" -not -path "./.git/*" | grep -v research; echo ---; git --no-pager show ea61303 --stat | grep -c test; git --no-pager diff 49228e2..ea61303 -- contracts/schemas/stage-contract.v0.schema.json | head -200

Ran terminal command: wc -l contracts/schemas/*.json docs/architecture/adr/*.md docs/architecture/reference-architecture.md docs/policies/risk-tiers.md docs/enterprise-gap-ledger.md contracts/README.md docs/architecture/adr/README.md

Read 
Completed with input: {
  "path": "/Users/mariog/Work/software-factory/contracts/schemas/stage-contract.v0.schema.json"
}

The schema now has real conditionals. The commit claims "verified with 24 ajv tests" — but no test file exists in the repo. I'll verify the conditionals myself with ajv, and read everything else: 

Ran terminal command: cd /tmp && rm -rf roast-verify && mkdir roast-verify && cd roast-verify && npm init -y >/dev/null 2>&1 && npm install ajv ajv-formats >/dev/null 2>&1 && echo installed

 

Read 
Completed with input: {
  "path": "/Users/mariog/Work/software-factory/contracts/schemas/request-envelope.v0.schema.json"
}

Read , lines 1 to 120
Completed with input: {
  "path": "/Users/mariog/Work/software-factory/contracts/schemas/evidence-envelope.v0.schema.json",
  "view_range": [
    1,
    120
  ]
}

Read , lines 120 to 219
Completed with input: {
  "path": "/Users/mariog/Work/software-factory/contracts/schemas/evidence-envelope.v0.schema.json",
  "view_range": [
    120,
    219
  ]
}

Now let me verify the schema conditionals actually behave as claimed — the commit says "verified with 24 ajv tests" but **no test file was committed**, so I'm reproducing the verification myself: 

Create 

Ran terminal command: cd /tmp/roast-verify && node verify.mjs

Schema conditionals verified working (36/36 ajv assertions, including enforcement and residual gaps). Now the revised prose: 

Ran terminal command: cat docs/architecture/adr/README.md docs/architecture/adr/ADR-0001-durable-orchestration-restate.md

 

Ran terminal command: cat docs/architecture/adr/ADR-0003-agent-runtime-subprocess-skills.md docs/architecture/adr/ADR-0005-execution-planes.md docs/architecture/adr/ADR-0006-model-gateway.md

Read tool output
Completed with input: {
  "path": "/var/folders/_z/5vgh1kv95rb4y6kyj5bvjm700000gn/T/1794850918978-copilot-tool-output-62168-851ae450-b01b-420d-867f-adcd8decd01e.txt",
  "view_range": [
    1,
    170
  ]
}

Read tool output
Completed with input: {
  "path": "/var/folders/_z/5vgh1kv95rb4y6kyj5bvjm700000gn/T/1794850918978-copilot-tool-output-62168-851ae450-b01b-420d-867f-adcd8decd01e.txt",
  "view_range": [
    125,
    205
  ]
}

Ran terminal command: cat docs/architecture/adr/ADR-0002-control-plane-language-rust.md docs/architecture/adr/ADR-0004-identity-github-app.md

Ran terminal command: cat docs/architecture/adr/ADR-0007-observability.md docs/policies/risk-tiers.md | head -200

Read tool output
Completed with input: {
  "path": "/var/folders/_z/5vgh1kv95rb4y6kyj5bvjm700000gn/T/1794850939375-copilot-tool-output-62168-6d2eb5c3-def4-40f5-94bd-3e91eaffd984.txt",
  "view_range": [
    1,
    200
  ]
}

Read tool output
Completed with input: {
  "path": "/var/folders/_z/5vgh1kv95rb4y6kyj5bvjm700000gn/T/1794850939375-copilot-tool-output-62168-6d2eb5c3-def4-40f5-94bd-3e91eaffd984.txt",
  "view_range": [
    138,
    174
  ]
}

Ran terminal command: sed -n '100,174p' docs/policies/risk-tiers.md

Ran terminal command: cat docs/architecture/reference-architecture.md | sed -n '1,100p'

Ran terminal command: sed -n '100,171p' docs/architecture/reference-architecture.md; echo ===GAP===; cat docs/enterprise-gap-ledger.md | tail -6; echo ===CONTRACTS===; cat contracts/README.md; echo ===ADR8-DIFF===; git --no-pager diff 49228e2..ea61303 -- docs/architecture/adr/ADR-0008-token-efficiency.md | head -40

Read tool output
Completed with input: {
  "path": "/var/folders/_z/5vgh1kv95rb4y6kyj5bvjm700000gn/T/1794850961196-copilot-tool-output-62168-33a171a3-d336-48d0-ac91-3be9298214c4.txt",
  "view_range": [
    1,
    180
  ]
}

Read tool output
Completed with input: {
  "path": "/var/folders/_z/5vgh1kv95rb4y6kyj5bvjm700000gn/T/1794850961196-copilot-tool-output-62168-33a171a3-d336-48d0-ac91-3be9298214c4.txt",
  "view_range": [
    122,
    154
  ]
}

Ran terminal command: git --no-pager diff 49228e2..ea61303 -- docs/enterprise-gap-ledger.md | head -30; grep -n "ajv\|24" docs/architecture/adr/README.md contracts/README.md 2>/dev/null
Tool execution failed with exit code 1

Ran terminal command: ls -a; ls .github 2>&1; grep -rn "compensation" contracts/schemas/ | head -5; grep -n "max_context_tokens\|tokens" docs/architecture/adr/ADR-0006-model-gateway.md | head; grep -n "adr" .lockedfiles docs/policies/risk-tiers.md | head

Ran terminal command: rm -rf /tmp/roast-verify

## Part 1 — Verification of the 10 prior findings

I didn't take the commit message's word for it. I re-read every revised file and **rebuilt the ajv harness myself: 36/36 instance tests behaved exactly as the revised schemas claim** (probabilistic-stage requirements, deterministic-stage prohibitions, evaluator-independence rejection, go-hold routing requirements, UUIDv7 patterns, TTL bounds, draft-PR→github-credentials, irreversible→no-auto-merge, accounting-class conditionals, structured check results, mirrored stage enums — all enforce correctly).

| # | Finding | Status |
|---|---|---|
| 1 | Doc self-inconsistency, dangling refs | ✅ Fixed — exec summary cites 0001..0008; ADR-0002 ref corrected; `README.md` explains batch dates |
| 2 | Schemas describe, don't enforce | ✅ Fixed and **independently verified** — conditionals genuinely reject violating instances |
| 3 | GitHub idempotency-key fiction | ✅ Fixed — markers + check-then-act + Restate virtual-object single-writer + worst-case-window fault injection (`ADR-0001`) |
| 4 | Budgets preventive only for pennies | ✅ Mostly fixed — admission check + supervision caps + honest `accounting` classes; **one new defect, see roast §3** |
| 5 | Self-licking ratchet | ✅ Fixed — objective `acceptance_basis`, T2+ promotions disabled at n=1, dual-threshold gaming removed; **one enforcement hole, see roast §4** |
| 6 | Plane B Keychain exposure | ✅ Fixed — dedicated OS user + separate Keychain, unsigned sim-only builds, proxy-based plane-A egress, plane-B egress as gap #17; **new lateral-movement hole, see roast §2** |
| 7 | "Append-only" by adjective | ✅ Fixed — insert-only grants + per-request hash chain + anchoring path; **chain has a deletion blind spot, see roast §5** |
| 8 | Format failures unrecoverable | ✅ Fixed — four-class taxonomy, `max_format_repairs`, counted in evidence |
| 9 | Anti-patterns (port, scheduler, `.lockedfiles`) | ✅ Fixed — port demoted to convention with honest migration cost; "an `if` statement, not a scheduler"; `.lockedfiles` exists; **but see roast §1b** |
| 10 | Unauditable numbers | ✅ Fixed — operator-guess / design-budget / source-repo labels applied throughout |

Genuine, substantive revision. Now for what's still wrong.

## Part 2 — The roast, round two

### 1. The verification evidence was destroyed, in the evidence-is-everything project 🔴

The commit says *"Verified with 24 ajv positive/negative instance tests."* **Those tests exist nowhere.** No test file, no `package.json`, no `.github/`, no CI. The single most important claim in the revision — "the schemas now enforce" — is backed by a commit-message anecdote. I had to rebuild the harness from scratch to confirm it. Your whole corpus screams *evidence over assertion*, and the schema-enforcement proof got the exact treatment the corpus forbids: ran once, trusted, discarded. And it compounds: `contracts/README.md` rule 1 says "CI fails if…" (present tense, no CI), rule 6 promises an enum-sync conformance test (doesn't exist), ADR-0007 promises a `verify-chain` command and a span/attribution conformance test (don't exist). Phase 0 has now accumulated **at least six named conformance tests with zero implementations and one falsely-implied execution**. Commit the ajv suite under `contracts/tests/` — it's ~100 lines and it already existed for one glorious uncommitted moment.

**1b.** `.lockedfiles` protects `.gitignore` but **not `docs/architecture/adr/*` or the reference architecture** — while `adr/README.md` explicitly claims "ADR files are risk-tier T3 (see `docs/policies/risk-tiers.md` and `.lockedfiles`)." Neither referenced document backs the claim: the T3 class list in `risk-tiers.md` doesn't name ADRs, and the lockfile doesn't glob them. The *design of record* is the least-protected document in the repo. You fixed the missing file and forgot to make it true.

### 2. Plane B's new wall has no floor: localhost lateral movement 🔴

The dedicated `solo-worker` user with its own Keychain fixes the credential-theft vector — and leaves the next-cheapest one wide open. The control plane (Postgres evidence store, Restate server + admin API, the forward proxy's admin surface) runs in docker-compose **on the same host**, and plane B has, by your own gap #17, **no egress enforcement whatsoever**. A prompt-injected agent on plane B can reach `localhost:5432` and `localhost:9070` directly. What authenticates those? Nothing in any ADR says. Worse: the agent subprocess and the worker process run **as the same OS user**, so whatever DB/API credentials the worker holds (env, config file, anything `solo-worker`-readable) are readable by the agent. The insert-only grant story (ADR-0007) assumes the *service's* role is the attacker's ceiling — but if the agent can lift the writer credentials, it can forge evidence rows *with valid hash chains*, which is strictly worse than deleting them. The tamper-evidence mechanism and the weakest execution plane currently share a blast radius, and no document connects them. Minimum fix: bind compose ports to a network namespace plane B can't route to, or put Postgres/Restate auth + per-service credentials in ADR-0005's decision, and add "agent reaches control-plane services" to the §7 threat model, which currently only imagines exfiltration *outward*.

### 3. The admission check computes with a number that doesn't exist 🟠

ADR-0006's pre-flight check: `max_agent_turns × max_context_tokens × provider rate`. **`max_context_tokens` appears nowhere** — not in `stage-contract.v0` (budgets: `wall_time_seconds`, `cost_usd`, `tokens`, `max_agent_turns`), not in the request envelope, not in any routing-table spec. Is it `budgets.tokens`? That field's semantics (total? per-call? context ceiling?) are defined nowhere. The flagship fix for preventive cost control is, as specced, **uncomputable from the contracts** — the exact "prose references a field that doesn't exist" defect class the schema pass just spent a whole commit eradicating. Also: the formula prices input only; output tokens at codegen ratios are not a rounding error.

### 4. One invariant got left behind in the enforcement migration 🟠

Verified by my test E8: `outcome.status: "accepted"` with **no `acceptance_basis`** passes evidence-envelope validation. The ratchet policy says acceptance *only* counts with objective components recorded — and after a revision whose entire theme was "conditionals, not prose," the single most game-able invariant (the one feeding autonomy promotion) is still prose. It's a three-line `if/then`: `status == accepted → required: acceptance_basis`. Same pass, same file, missed. Related lifecycle hole: `no-revert-window` can only be known **14 days after** the envelope is written, but the store is insert-only and no document says how outcome finalization works (appended outcome record? chain extension? re-issued envelope?). The ratchet consumes a field whose write-path is unspecified.

### 5. Residual schema and contract leaks (verified against the live schemas) 🟡

- **`route_on_hold` is still a free string** (test S14: `"not-a-real-stage"` validates). You built `$defs/stageName` and mirrored it across two schemas — then didn't `$ref` it in the one field whose value *is a stage name*. One line.
- **F7's "compensation record" has no schema home.** `grep compensation contracts/` returns nothing. The evidence envelope can't represent the artifact F7 mandates; `release.rollback_status` is not a compensation record. F7 is untestable as written.
- **Evaluator stages are implicitly forced probabilistic** (test S15: deterministic happy-gate is unsatisfiable — evaluator branch requires `model_route`, deterministic branch forbids it). Probably intended; documented nowhere. An unstated invariant created by the interaction of two conditionals is a trap for the Phase 1 implementer.
- `budgets.cost_usd` is `exclusiveMinimum: 0` in the stage contract but `minimum: 0` in the request envelope (test R8: a $0 request validates, then the admission check refuses every stage — a request that can only fail, admitted by design). `targets[].repo` still matches `"not a repo at all"` (test R9). A deterministic stage in *evidence* can carry `model_invocations` (E9), and a pass-fail stage can report verdict `"go"` (E10) — the evidence schema polices far less than the contract schema, and evidence is the one you'll be defending in an audit.

### 6. The hash chain can't see the crime it most needs to see 🟡

Per-request chains mean tampering *within* a request breaks a chain — but **deleting an entire request leaves zero cryptographic residue**: no global chain links request N to request N+1, and anchoring is "optional/documented upgrade path." Combined with §2 (forgeable writer credentials from plane B), the stated threat model — "accidental mutation and honest-mistake coverup" — is defeated for mutation but not for *omission*. The ratchet counts outcomes; selective request deletion is precisely an acceptance-rate laundering primitive. A single global sequence number + chained head would close it for pennies.

### 7. The revision violates the ADR lifecycle rule the revision introduced 🟡

`adr/README.md`: *"ADRs are never edited to say something different after acceptance; material changes produce a superseding ADR or a dated Amendment section."* Commit `ea61303` then **materially rewrote all eight already-committed-as-Accepted ADRs in place** — ADR-0001 flipped from "idempotency keys on GitHub mutations" to "idempotency keys are fiction; reconciliation instead," which is as material as edits get — with no Amendment sections, no superseding ADRs, same acceptance date, status untouched. Either acceptance happens *after* independent critique (then the first two commits mislabeled them), or the lifecycle rule was dead on arrival. The convention document and the git history currently testify against each other.

### 8. Smaller jabs 🟡

- ADR-0003 promises format repair "re-prompts the *same* agent session." Headless CLI agents are processes that **exit**; session resumption (`--resume`, `-c`) is vendor-specific, flaky, and for some agents means a fresh context with appended history — i.e., not the same session. The mechanism named in the fix is an unverified framework-mechanics claim (your own `critique.md` checklist category).
- Check-then-act reconciliation is only sound if the "check" reads are read-after-write consistent. GitHub's list endpoints generally are; its Search API is **explicitly not**. No document pins which read path the marker queries use — that's the difference between the fault-injection test passing deterministically and passing on Tuesdays.
- `budget_utilization` has `minimum: 0` and no maximum — an envelope can report 300% utilization of an enforced-ceiling budget without a validation murmur. Either the ceiling is enforced (cap at ~1 + recovery margin) or it isn't.

---

**Bottom line:** the revision was real work — the schemas genuinely enforce now (I proved it), the GitHub story is now true, the ratchet is honest at n=1. Round two's theme is narrower but sharper: **the fixes introduced claims the collateral doesn't back** — a verification suite that wasn't committed (§1), a protection claim the lockfile doesn't implement (§1b), a formula over a phantom field (§3), a lifecycle rule broken by its own birth commit (§7) — plus one actual new security hole (§2, plane-B localhost reach into the evidence store's write path). Fix §1, §2, and §3 before Phase 1; §4 and the §5 one-liners are an afternoon. 

**Task completed:**

Verified all 10 prior findings were addressed (independently re-tested the schemas with a rebuilt ajv harness — 36/36 invariant checks behaved as claimed), then delivered a second-round roast with 8 new verified findings: uncommitted verification suite, .lockedfiles/ADR-T3 claim mismatch, plane-B localhost lateral-movement hole, phantom `max_context_tokens` field in the admission-check formula, unenforced `acceptance_basis` invariant, residual schema leaks (free-string `route_on_hold`, missing compensation-record schema, cross-schema inconsistencies), per-request hash chain blind to whole-request deletion, and the revision commit violating its own newly introduced ADR lifecycle rule.