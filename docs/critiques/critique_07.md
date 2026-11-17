Ran terminal command: git --no-pager log --oneline -2 && git --no-pager show HEAD --stat | head -70

Ran terminal command: git --no-pager show HEAD -- docs/architecture/adr/ADR-0005-execution-planes.md | grep -E "^[+-]" | grep -v "^[+-][+-]" | head -110

Ran terminal command: cd /Users/mariog/Work/software-factory/contracts/tests && npm test 2>&1 | tail -3

Read tool output
Completed with input: {
  "path": "/var/folders/_z/5vgh1kv95rb4y6kyj5bvjm700000gn/T/1794861080186-copilot-tool-output-62168-d45fda62-22c3-4da1-84b1-47797db00ed6.txt",
  "view_range": [
    9,
    120
  ]
}

Ran terminal command: grep -n -i "ttl\|expir\|installation token\|one hour\|3600" docs/architecture/adr/ADR-0004-github-app-identity.md | head; echo ===; grep -n -i "worst.case\|admission\|pre-flight\|budget" docs/architecture/adr/ADR-0008-token-efficiency.md | head

Ran terminal command: grep -rn -i "independent of the planner\|zero-shared-context\|independence" docs/architecture/adr/*.md docs/policies/risk-tiers.md | head; echo ===; grep -rn -i "render\|escap\|markdown\|comment" docs/architecture/adr/ADR-0001-github-as-ui.md docs/architecture/adr/ADR-0007-observability.md | head -12

Ran terminal command: ls docs/architecture/adr/

Ran terminal command: grep -n -i "ttl\|expir\|3600\|one hour\|installation" docs/architecture/adr/ADR-0004-identity-github-app.md | head -12; echo === ; grep -n -i "worst.case\|admission\|clamp\|budget\|gateway" docs/architecture/adr/ADR-0008-token-efficiency.md | head -10; echo ===; grep -rn -i "render\|escap\|markdown\|PR comment" docs/architecture/adr/ADR-0007-observability.md contracts/schemas/evidence-envelope.v0.schema.json | head -8

Ran terminal command: grep -n "max_credential_ttl_seconds" contracts/schemas/request-envelope.v0.schema.json; grep -rn -i "escap\|inject\|truncat\|65536\|mention" docs/architecture/reference-architecture.md docs/architecture/adr/ADR-0007-observability.md | head -6; echo ===; grep -n -i "conformance\|phase 1" docs/architecture/adr/ADR-0007-observability.md | head; grep -rn -i "happy gate\|evaluator" docs/architecture/adr/ADR-0007-observability.md docs/architecture/adr/ADR-0006-model-gateway.md | head -8

# Round 7 Critique — SOLO Factory Phase 0 (commit `fbe5a71`)

## Part 1 — Verification of Round 6 findings

Re-read all touched files; suite re-run: **55/55 pass**.

| # | Round 6 finding | Status | Evidence |
|---|---|---|---|
| 1 🟠 | Alternatives table stale — VM verdict predates the mitigation stack | ✅ Fixed honestly | `ADR-0005`: full re-examination on current evidence; what a VM eliminates vs. keeps itemized; the one load-bearing v1 reason (single-host resource budget) named *and labeled circumstantial*; verdict changed to "Scheduled replacement" with three concrete adoption triggers. The commit even self-caught that the original trigger (c) would have made the stack dead-on-arrival |
| 2 🟠 | Cron spawns new processes mid-collection | ✅ Fixed | Collection now runs after janitor steps 1–3; cron's independence from `launchctl bootout` explained as load-bearing; **non-empty crontab/`at` queue = security event *before* clearing** (closing the self-destroying-evidence hole I flagged); planted-crontab fixture added to the gate |
| 3 🟠 | PF allow-one-deny-two = default-allow | ✅ Fixed | Default-deny to loopback + host interfaces, exactly one allow; "protects the host from the agent, not just the factory"; internet egress honestly still gap #17; deny-by-default probe added |
| 4 🟡 | Conformance harness self-inconsistent | ✅ Fixed | Harness runs as `solo-factory` via one dedicated enumerated probe entry that's *part of* check (3)'s expected set; sources in the T3-locked tree |
| 5 🟡 | "Low maxproc" vs Xcode fan-out | ✅ Fixed | "Low" dropped; sized for hundreds of compiler/simulator processes; convergence correctly attributed to stop-before-kill |
| 6 🟡 | Matrix conflates layers, missing credential | ✅ Fixed | Gateway row states which layer enforces which clause; control-plane callers get the gateway service credential |

All six addressed. The plane-B fortress is now genuinely hard to attack — so this round went hunting in the provinces the last five rounds ignored. It found things.

## Part 2 — Round 7 findings

### 🟠 1. `max_credential_ttl_seconds: 60` is a promise GitHub cannot keep — and the evidence will swear it was kept

`request-envelope.v0.schema.json` line 93: `max_credential_ttl_seconds`, **minimum 60**, maximum 3600, required in every `authority` block. `ADR-0004` says stage adapters request "installation access tokens (≤1 h TTL)." Here's the platform fact: GitHub App installation tokens have a **fixed ~1-hour lifetime — the API accepts no TTL parameter**. There is no way to mint a 60-second or 300-second installation token. So a request envelope declaring `max_credential_ttl_seconds: 300` is unsatisfiable as stated, and — worse — ADR-0004 says the authority block exists "so evidence shows exactly what authority each run held": the evidence would record a 300-second authority bound while the actual credential lived 3600 seconds. **That's the evidence store lying about authority**, in the package where evidence honesty is the entire point. This is the round-1 idempotency-key pattern back from the dead: a schema field encoding a platform capability that doesn't exist. Three honest options: (a) floor the field at 3600 and admit GitHub sets the TTL; (b) specify active revocation (`DELETE /installation/token` after stage completion) as the enforcement mechanism, with the conformance check that proves it ran; (c) build the broker ADR-0004's own Alternatives table deferred. Any of them — but not a field that validates fiction.

### 🟠 2. Evaluator independence — the invariant the entire ratchet stands on — is enforced by nothing

`risk-tiers.md` line 14: the happy gate is "executed by a model **independent of the planner** (different model or zero-shared-context principal — the generator never grades itself as the only evaluator)." This is the load-bearing wall: the ratchet loosens autonomy on measured verdicts, and if evaluator and planner silently converge to the same model and context — one routing-table edit, one config drift — the "independent signal" becomes the generator grading itself, and **autonomy keeps ratcheting up on it**. Now look at what's machine-checked: `ADR-0007` names Phase-1 conformance tests for chain integrity, UPDATE/DELETE denial, contract↔evidence kind match, evidence↔span↔attribution — and *nothing* for independence, anywhere in the package. Yet the evidence envelope already records per-stage `model_invocations` with models and principals: the check is a join — "for every request, the happy-gate stage's model/principal set is disjoint from the planning stage's" — fully machine-checkable from data you already capture, and it belongs in the same named list, plus as a *ratchet precondition* alongside verify-chain (round 4 established that pattern: autonomy never loosens on unverified evidence — independence is exactly as foundational). The one invariant that guards against the self-licking ice cream cone from round 1 is currently a sentence.

### 🟠 3. The evidence envelope renders into the human approval surface with no escaping or truncation spec

The schema's own description: "Rendered as a PR comment for implement requests." That envelope is full of **agent-influenced free text** — failure summaries, `acceptance_basis`, exception `detail` strings, verdict reasons — and a PR comment is GitHub-flavored markdown where injection is not cosmetic: a crafted string can render a fake `✅ security-review: passed` block, hide content in HTML comments, ping arbitrary users via `@`-mentions, or linkify exfil URLs — **in the exact surface where the human makes T2/T3 approval decisions**. ADR-0005's collection discipline escapes artifact *labels* (good — proof the pattern is understood), but nothing anywhere specifies rendering discipline for the envelope body. And the mundane failure: GitHub comments cap at 65,536 characters; a multi-stage envelope will blow through that, and unspecified truncation means the *bottom* of the evidence — typically outcome and approvals — silently vanishes from the review surface. Needed: one paragraph in ADR-0007 (or the ref-arch) — all envelope strings rendered as escaped literals/code spans, never raw markdown; `@` neutralized; deterministic truncation that preserves outcome/policy sections with a link to the full stored envelope; and the renderer named in the conformance list with hostile-string fixtures, same as artifact collection got.

### 🟡 4. Default-deny loopback collides with Xcode's own test patterns — decide now, not in Phase 2

The round-6 PF fix is right, but it has a cost nobody priced: iOS/macOS test suites routinely **bind a local mock server and connect to it** (Swifter/Embassy HTTP stubs, local WebSocket fixtures — a bog-standard pattern). Under default-deny, `solo-worker`'s connect to its own listener on `127.0.0.1` is denied, and a legitimate test suite fails with a timeout that looks nothing like a policy decision. PF can't express "allow if the listener is owned by the same user." Options: allow `solo-worker`→loopback within a named high-port range (documented, probed by the gate), or accept the breakage and declare local-fixture tests unsupported on plane B (and say *that* in the stage-contract docs). Either is defensible; silent discovery by a confused Phase-2 build is not.

### 🟡 5. The deny-by-default probe passes even if PF is unloaded

Conformance check (1): "a representative non-factory loopback port fails" as `solo-worker`. If nothing is **listening** on that port, the connection fails with *connection refused* — and the probe passes with PF entirely absent. The check as specified cannot distinguish "denied by policy" from "nobody home." One sentence fixes it: the harness first binds a listener on the probe port (as `solo-factory`), *then* asserts the `solo-worker` connect fails — proving the deny, not the vacancy. (Ideally also assert the failure mode is a PF drop/timeout, not an RST from the listener.)

---

**Bottom line.** Round 6's fixes were complete, and the VM re-examination is the most intellectually honest artifact in the package — it names its own circumstantial reasoning and sets tripwires against it. But widening the lens found three 🟠s hiding outside the blast zone of the last five rounds: a schema field that **validates authority fiction** (§1 — the idempotency-key sin, second coming), the ratchet's foundational invariant existing only as prose (§2 — this one should scare you most, because every other control assumes it holds), and an unspecified renderer standing between agent-controlled text and the human approval surface (§3). All three are paragraph-scale fixes with nameable conformance checks. §4 is a decision, §5 is a sentence. The freeze criterion says three 🟠s block — but the package is visibly converging: the core is clean; the findings are now at the edges. One more honest round. 

**Task completed:**

Round 7 critique delivered. Verified all 6 round-6 findings genuinely fixed (honest VM re-examination with "Scheduled replacement" verdict and adoption triggers, cron-race reorder with security-event-before-clearing, PF default-deny with single allow, harness principal via enumerated probe entry, maxproc sized for Xcode, layered matrix row; suite 55/55). This round hunted the provinces untouched by six rounds of plane-B fire and found three 🟠s: (1) max_credential_ttl_seconds minimum 60 encodes a promise GitHub can't keep — installation tokens have a fixed ~1h TTL with no shorter-mint API, so the evidence authority block can record TTLs the credential never had (the round-1 idempotency-key fiction pattern recurring); (2) evaluator independence — the invariant the entire autonomy ratchet rests on — is prose-only despite being machine-checkable from the envelope's recorded model_invocations, absent from every named conformance list and from the ratchet preconditions; (3) the evidence envelope renders into the PR approval surface with no escaping/truncation spec — agent-influenced strings can forge approval blocks, ping users, or silently truncate past GitHub's 65,536-char limit. Plus two 🟡s: default-deny loopback breaks Xcode local-mock-server test patterns (decide policy now), and the deny-by-default probe is vacuous without a live listener (connection-refused passes it with PF unloaded). Verdict per the package's own criterion: three 🟠s block freeze, but findings have moved from core to edges — converging.