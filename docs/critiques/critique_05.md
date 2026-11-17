Ran terminal command: git --no-pager log --oneline -3 && git --no-pager show HEAD --stat | head -50

Ran terminal command: git --no-pager show HEAD | sed -n '50,110p'

Ran terminal command: sed -n '26,135p' docs/architecture/adr/ADR-0005-execution-planes.md

Thorough rewrite. Now the adversarial pass — first, a contradiction I suspect in the new port matrix: how do plane-B agents reach the model gateway? 

Ran terminal command: grep -n -i "in-process\|gateway.*listen\|base-url\|base URL\|plane B\|plane-B" docs/architecture/adr/ADR-0006-model-gateway.md | head -20; echo ===; grep -n -i "evaluator\|probabilistic\|model call\|gateway" docs/architecture/adr/ADR-0005-execution-planes.md | head -20

 

Ran terminal command: cd /Users/mariog/Work/software-factory/contracts/tests && npm test 2>&1 | tail -4

Ran terminal command: sed -n '100,130p' docs/architecture/adr/ADR-0006-model-gateway.md; echo ===; sed -n '135,170p' docs/architecture/adr/ADR-0005-execution-planes.md

Ran terminal command: sed -n '53,100p' docs/architecture/adr/ADR-0006-model-gateway.md

Ran terminal command: grep -n -i "conformance\|verify\|test" docs/architecture/adr/ADR-0005-execution-planes.md | head; echo ===; git --no-pager show HEAD -- docs/enterprise-gap-ledger.md docs/policies/risk-tiers.md docs/architecture/adr/README.md | grep -E "^[+-]" | grep -v "^[+-][+-]" | head -40

Ran terminal command: grep -n -i "sudoers\|janitor" docs/policies/risk-tiers.md docs/architecture/adr/ADR-0005-execution-planes.md docs/enterprise-gap-ledger.md .lockedfiles | head; echo ===; grep -rn -i "template\|auth\|subscription" docs/architecture/adr/ADR-0005-execution-planes.md | grep -v "^.*signing" | head -8

# Round 5 Critique — SOLO Factory Phase 0 (commit `a2cb617`)

## Part 1 — Verification of Round 4 findings

Re-read every touched file; re-ran the suite: **55/55 pass**.

| # | Round 4 finding | Status | Evidence |
|---|---|---|---|
| 1 🔴 | Same-UID persistence defeats one-shot tokens | ✅ Fixed properly | `ADR-0005`: `solo-factory`/`solo-worker` UID split (correctly identified as the shared root cause of findings 1+2); inter-stage janitor (kill sweep, `launchctl bootout`, cron clear, home-from-template, workspace destroy); `env -i` + direct exec; the token now **never reaches the agent at all** — worker uploads artifacts itself. Residual rewritten adversarially; gap #19 matches |
| 2 🟠 | PF rule blocks worker or nothing; no port matrix | ✅ Fixed | Full port matrix (service/bind/published/who/credential) with the "absent = design change" completeness clause; dispatch channel specified (worker long-polls over loopback TLS); the ADR even explains *why* the old rule was vacuous |
| 3 🟠 | Per-turn worst-case = admit-to-fail reborn | ✅ Fixed well | `ADR-0006`: exact input pricing + `max_tokens` clamp (overdraw impossible by construction), `min_useful_output_tokens` floor, admission gains `cost_usd ≥ expected_case_usd` coherence; the uncited "few percent" deleted and replaced with the stranding formula |
| 4 🟡 | verify-chain has no cadence | ✅ Fixed | Ratchet precondition ("autonomy never loosens on an unverified chain"), daily timer, pre-export; failure freezes the ratchet and pages |
| 5 🟡 | Token reuse detector unclaimed | ✅ Fixed | ADR-0005 mechanism 5 + explicit carve-out from `ADR-0003`'s transport class — "a retry loop around a security signal is how an implementer converts a compromise detector into log noise" is exactly right |
| 6 🟡 | Machine checks the mirror, not the policy | ✅ Fixed | `.lockedfiles` declared normative; prose row = summary with no authority |
| 7 🟡 | No recalibration trigger | ✅ Fixed | Trailing-20 median at 20 stages; mandatory on >1.5× trailing-10 divergence; audit-visible version bump |
| 8 🟡 | "Material" undefined | ✅ Fixed | Mechanical: 🔴/🟠 blocks freeze; 🟡/⚪ each need a recorded disposition; undispositioned blocks |

All eight addressed, several excellently. But the UID split built a brand-new trust boundary, and new boundaries ship new holes. Three of them are below — and the first one is a contradiction the port matrix's own completeness clause makes undeniable.

## Part 2 — Round 5 findings

### 🔴 1. By its own port matrix, a plane-B agent cannot call a model — the plane's security spec forbids its workload

Walk the chain of your own claims. `ADR-0006`: CLI agents route through the gateway via base-URL override; gateway-metered is the enforcement class everything else is a degradation from; CLI-agent codegen is "the *dominant* spend." `ADR-0005`: the port matrix "is the specification… a surface absent from this table is a design change, not an oversight" — and it publishes exactly two loopback ports, **both of which PF denies to `solo-worker`**. The agent's Keychain holds "no factory secrets," it's spawned with `env -i`, and its home is recreated from a read-only template every stage. So: no gateway endpoint it may reach, no provider key it could hold, no environment it could inherit one from. **A plane-B agent has no path to any model, period.** Yet ADR-0005's own threat narrative dispatches "evaluator stages of other requests" — probabilistic, LLM-driven stages — to this worker. One of these is true: (a) plane-B stages are purely deterministic Xcode/simulator runs and no LLM agent ever runs there — then say so, and half the plane-B agent-compromise machinery is defending a workload that doesn't exist; or (b) agents there do call models — through a surface missing from the table that declares itself complete, with credentials that every other sentence says aren't present. And the subscription-auth variant is worse: a Copilot/Claude CLI keeps its OAuth state in the home directory **the janitor wipes between every stage** — so either the agent re-authenticates interactively every stage (impossible unattended) or the auth lives in the read-only template, which is a factory-relevant credential sitting in the agent sandbox, exfiltratable over plane B's *unenforced* egress (gap #17), bypassing the gateway and every budget mechanism in ADR-0006. The model-access story for plane B doesn't have a hole — it *is* the hole. Decide: publish a gateway port to `solo-worker` (matrix row + PF carve-out + per-stage gateway credential injected by the worker), or declare plane B agent-free and prune the narrative.

### 🟠 2. Artifact collection is a confused deputy with zero hardening — and the exfil channel renders into PRs

The round-4 fix made the worker upload artifacts itself. Good — now look at what that means: `solo-factory`, the privileged user whose home holds the 0600 worker-identity credential, **reads files out of a directory wholly controlled by a potentially compromised `solo-worker`** and uploads them into the evidence/artifact store — which is rendered into PR comments. The workspace is attacker-controlled filesystem: a symlink named `build.log` pointing at `/Users/solo-factory/<credential>`, a hardlink, a FIFO that blocks the collecting worker forever (janitor never runs, plane wedged), a 500 GB sparse file, a path-traversing name in whatever manifest names the artifacts. ADR-0005 discusses the agent "tampering with its own workspace outputs" as the conceded trust boundary — but symlink-following makes the worker read *files that were never outputs*, under its own privileges, and publish them. Nothing in the ADR specifies the collection discipline. It needs one paragraph: open with `O_NOFOLLOW`, require regular files owned by `solo-worker`, resolve and confine canonical paths to the workspace root, cap size and count, copy-then-upload — or drop privileges and collect *as* `solo-worker` so a symlink gains the reader nothing. Right now the fix for credential theft built a credential-disclosure gadget.

### 🟠 3. The janitor declares its postcondition instead of verifying it — and step 1 races fork loops

"Terminates every process owned by `solo-worker`" is a PID-enumeration sweep, and PID sweeps lose races to a process that forks faster than you can enumerate — a four-line fork loop survives the kill step, and anything that survives inherits the next stage. The standard discipline is **SIGSTOP everything first, then SIGKILL** (stopped processes can't fork), plus a `maxproc` ulimit on `solo-worker` to bound the race. Worse, philosophically: this package's entire ethos is *verified, not declared* — the chain gets `verify-chain`, schemas get a 55-test suite — but the janitor, the single mechanism the cross-stage isolation claim is "conditional" on, **never checks that it worked**. Add the postcondition assert: after reset, zero processes owned by `solo-worker`, home tree matches the template (hash it), crontab empty — any deviation is a security event per the mechanism-5 pattern (hold, pause plane, page), not a warning. A janitor that doesn't verify its own cleanup is a declared control in a package that just finished purging those.

### 🟡 4. The plane-B controls have no named conformance checks — "conditional on configuration being correct" with no test for "correct"

Gap #19 honestly states isolation holds *if* the UID split, sudoers, janitor, and PF "work as specified." The package names conformance tests for Postgres grants, chain integrity, and `verdict_kind` — and **none** for any plane-B control, even as Phase 1 deliverables. Each is a one-liner: `sudo -u solo-worker nc 127.0.0.1 <port>` must fail (PF); `sudo -u solo-worker cat` the worker credential must fail (modes); post-janitor assertions from §3; `solo-worker` invoking any sudoers entry must fail. Name them in ADR-0005's consequences like ADR-0007 names its tooling, or the conditional in gap #19 is untestable by construction.

### 🟡 5. The output clamp and ADR-0003's repair loop collide at the budget boundary

The gateway clamps `max_tokens` to affordable output. A clamp-truncated completion (`finish_reason: length`) is the textbook *format failure*, and `ADR-0003` routes format failures to a paid repair invocation — against an even smaller remaining budget, producing a tighter clamp, producing another truncation. The spiral is bounded (repair attempts cap + the `min_useful_output_tokens` floor eventually refuses) but it's *known-futile spend*: the gateway knows the truncation was its own clamp, not the model. One sentence closes it: clamp-induced truncation is classified as a budget event routing to checkpoint + escalate, never to format repair. Two correct mechanisms, one unspecified intersection.

### 🟡 6. "Janitor and sudoers whitelist as security-critical configuration (T3 paths)" — they aren't paths

`ADR-0005` consequences call them "T3 paths," but the sudoers file and janitor live on the **host**, not in the repo — `.lockedfiles` globs repo paths, and the entire T3 mechanism (locked paths → plan approval → PR review) has no handle on a file in `/etc/sudoers.d/`. As written, the plane's most security-critical configuration is governed by a mechanism that cannot see it. Fix: canonical copies in the repo under a locked path (e.g., `infra/plane-b/sudoers.d/solo-factory`, `infra/plane-b/janitor.sh`), deployed from the repo, with drift between host and repo detected by the same verify-don't-declare pattern as everything else — then the T3 claim is true.

---

**Bottom line.** Round 4's fixes were the real thing — the UID split is the correct architecture, the clamp design is genuinely elegant, and the token-reuse carve-out shows the package learning its own lessons. But the new boundary shipped three classic new-boundary bugs: the port matrix proves plane B can't run the workload the threat model defends (§1 — this is a *decide-the-design* item, not a wording fix), the privileged artifact collector will follow a symlink straight into its own credential file (§2), and the janitor is a declared control in a verified-controls package (§3). §4–§6 are a paragraph each. The trajectory is excellent: each round's findings are now in narrower, newer text. But by the freeze criterion this package just adopted — one 🔴 and two 🟠 say: not this round. 

**Task completed:**

Round 5 critique delivered. Verified all 8 round-4 findings genuinely fixed (UID split with inter-stage janitor, port matrix + specified dispatch channel, exact input-priced per-call clamp with coherence check, verify-chain cadence as ratchet precondition, token-reuse security events, normative .lockedfiles, recalibration triggers, mechanical "material" definition; suite re-run 55/55). New findings: (🔴) by its own "complete" port matrix a plane-B agent cannot reach any model — no gateway surface, no credential story, and the janitor wipes any agent auth state every stage, so either plane B is agent-free (contradicting its own threat narrative) or an unlisted surface exists; (🟠) artifact collection is an unhardened confused deputy — privileged solo-factory reads attacker-controlled workspace files (symlink → credential exfil rendered into PRs, FIFO wedging, no size caps); (🟠) the janitor's PID kill sweep races fork loops and never verifies its postcondition — a declared control in a verified-controls package; plus three 🟡 items (no named conformance checks for any plane-B control, clamp-induced truncation feeding ADR-0003's paid repair loop, and janitor/sudoers called "T3 paths" while living outside the repo where .lockedfiles can't govern them).