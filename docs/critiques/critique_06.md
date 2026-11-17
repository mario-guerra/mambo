Ran terminal command: git --no-pager log --oneline -2 && git --no-pager show HEAD --stat | head -60

Ran terminal command: git --no-pager show HEAD --stat | sed -n '60,90p'; git --no-pager show HEAD | sed -n '60,80p'

Ran terminal command: cd /Users/mariog/Work/software-factory/contracts/tests && npm test 2>&1 | tail -3; cd /Users/mariog/Work/software-factory && ls infra/plane-b/ 2>/dev/null; cat .lockedfiles

Ran terminal command: sed -n '26,200p' docs/architecture/adr/ADR-0005-execution-planes.md

Read , lines 40 to 135
Completed with input: {
  "path": "/Users/mariog/Work/software-factory/docs/architecture/adr/ADR-0005-execution-planes.md",
  "view_range": [
    40,
    135
  ]
}

Read , lines 135 to 232
Completed with input: {
  "path": "/Users/mariog/Work/software-factory/docs/architecture/adr/ADR-0005-execution-planes.md",
  "view_range": [
    135,
    232
  ]
}

Ran terminal command: git --no-pager show HEAD -- docs/architecture/adr/ADR-0006-model-gateway.md docs/architecture/adr/ADR-0003-agent-runtime-subprocess-skills.md | grep -E "^[+-]" | grep -v "^[+-][+-]"

All six round-5 fixes read as thorough. Final adversarial checks on the new text — PF rule scope and the collection/cron ordering: 

Ran terminal command: grep -n -A3 "Deferred" docs/architecture/adr/ADR-0005-execution-planes.md | head -6; grep -c "" docs/architecture/adr/ADR-0005-execution-planes.md; echo ===; git --no-pager show HEAD -- docs/architecture/reference-architecture.md docs/enterprise-gap-ledger.md | grep -E "^[+]" | grep -v "^[+][+]" | head -12

# Round 6 Critique — SOLO Factory Phase 0 (commit `93d73e9`)

## Part 1 — Verification of Round 5 findings

Re-read every touched file; re-ran the suite: **55/55 pass** (including the updated mirror with the new `infra/plane-b/*` globs).

| # | Round 5 finding | Status | Evidence |
|---|---|---|---|
| 1 🔴 | Plane-B agents had no route to a model | ✅ Fixed — and then some | `ADR-0005`: gateway published on loopback TLS; per-stage model credential scoped to `{request_id, stage_id, route, budget, expiry}` delivered in the clean env; PF carve-out; dispatch carries two independent capabilities; subscription-auth/direct-provider adapters **forbidden on plane B** with the reasoning stated in both ADRs. Bonus points: the fix notes it almost recreated the same bug for plane A and added the compose-internal bind |
| 2 🟠 | Artifact collection = confused deputy | ✅ Fixed | Hostile-workspace discipline: bounded manifest, `openat`+`O_NOFOLLOW` under pinned root, canonical-path confinement, `fstat` regular/`solo-worker`-owned/link-count-1, size+count caps, bounded-read copy to staging, escaped labels, collection timed after the kill sweep |
| 3 🟠 | Janitor races forks, declares not verifies | ✅ Fixed | `maxproc` bound; SIGSTOP-until-quiescent-then-SIGKILL (correct — stopped processes can't fork); content-hashed template; **postcondition verification before dispatch**, mismatch = security event, "warning-and-continue is forbidden" |
| 4 🟡 | No named conformance checks | ✅ Fixed | 5-point enablement gate (PF reachability both directions, cross-UID credential reads, sudoers scope, fork-loop fixture, 7 hostile-artifact fixtures); runs at startup/post-deploy/daily; failure pauses the plane |
| 5 🟡 | Clamp truncation feeds repair loop | ✅ Fixed | `budget_clamp_truncation` carved out in both `ADR-0003` and `ADR-0006` — "a repair against a smaller remainder is known-futile spend, not recovery" |
| 6 🟡 | "T3 paths" that weren't paths | ✅ Fixed | Canonical sources declared at `infra/plane-b/`, globs in `.lockedfiles` + mirror (suite verifies); deployment from reviewed sources with hash recording; startup/daily drift check **fails closed**; honestly labeled Phase 1 prerequisites — plane B cannot enable until they exist and pass |

All six addressed, mostly excellently. The findings are getting harder to produce — which is the point. Here's what's left.

## Part 2 — Round 6 findings

### 🟠 1. The Alternatives table is now stale evidence: the "disproportionate" Tart VM is cheaper than the mitigation stack built to avoid it

`ADR-0005` line 230 still reads: *"macOS VMs (Tart/UTM)… Deferred… disproportionate setup cost for v1."* That verdict was written **before** five critique rounds grew the v1 alternative into: a two-UID model, an enumerated sudoers whitelist, a six-step janitor with SIGSTOP-sweep convergence loops and content-hashed home templates and postcondition verification, a PF anchor, a two-capability dispatch protocol, a hostile-artifact collection discipline with seven named rejection classes, a five-point enablement gate running daily, and a repo-to-host deployment system with fail-closed drift detection — all of it *explicitly conditional* ("defeated at once by any local privilege escalation") and all of it discardable the day the VM arrives. Compare the deferred option: `tart clone` a fresh image per stage. The janitor, the UID split, the PF anchor, the template hashing, the fork-loop fixture — **all of it evaporates**; collection hardening simplifies; and gap #17 (egress) — the plane's largest open hole, which the user-space stack does *nothing* for — gets its control point for free. The decision may still come out the same (VM toolchain images, simulator-in-VM quirks, Apple Silicon licensing limits on concurrent VMs are real costs) — but the recorded justification is no longer true as written, and this package's own rules say decisions rest on current evidence. Re-run the comparison with the actual accumulated scope and either flip the verdict or record *why* the stack still wins. An ADR whose Alternatives table predates its own Decision section is quietly lying about why it chose what it chose.

### 🟠 2. "No surviving process can mutate files mid-collection" — true, but cron spawns *new* ones

Collection runs "after the janitor's stop-and-kill sweep (steps 1–2)… so no **surviving** `solo-worker` process can mutate files mid-collection." Check the step numbers: the crontab is cleared in **step 3**. And `launchctl bootout` (step 2) unloads the *launchd user domain* — it does nothing to **cron**, whose jobs are spawned by the system cron daemon on schedule, as `solo-worker`, regardless of the user domain's state. So in the window between the kill sweep and the crontab clear — exactly where collection now sits — a cron entry planted mid-stage fires and hands the attacker a *freshly spawned* process during collection: the precise concurrent-mutation race the fix claims closed, resurrected through the one persistence mechanism whose cleanup is sequenced *after* the collection it threatens. The fix is a reorder: clear the crontab (and check for `at` jobs, even though `atrun` is off by default on macOS) **before** collection, or run collection after full janitor completion against a staged copy. Also note the postcondition check (step 6) verifies an *empty* crontab — so the planted entry both fires and is then destroyed, leaving the security event undetected. One sentence of ordering; real window.

### 🟠 3. The PF rule is allow-one-deny-two-pass-everything-else

Every statement of the rule — ADR-0005 mechanism 3, gap #17 — is "allow `solo-worker` → gateway port; deny `solo-worker` → Intake/Worker API ports." That's a **default-allow** posture for every other host-local destination: the operator's *other* projects' dev Postgres on 5433, local admin dashboards, Docker Desktop's published ports for unrelated containers, anything listening on loopback that isn't in the factory's port matrix — and local dev services are famously unauthenticated precisely because "it's only loopback." Mechanism 1's "no unauthenticated surfaces" governs factory services only; the factory shares a host with the operator's whole development life. The agent's internet egress is a recorded gap (#17), but *host-local* services are a richer target than the internet and cost one PF line to close: default-deny `solo-worker` to loopback (and the host's own interface addresses), allowlist = the gateway port. The rule as written protects the factory from the agent; it should protect the *host* from the agent.

### 🟡 4. The conformance harness tests `solo-worker` behavior — from what principal, via what entry?

The enablement gate must run probes **as `solo-worker`** ("gateway succeeds, Intake/Worker API fail as `solo-worker`"; "every attempted `sudo` command as `solo-worker` fails"). Running anything as `solo-worker` requires… a sudoers entry — so the harness adds an entry to the very whitelist whose scope check (3) asserts covers "exactly the enumerated janitor commands." As specified, the gate either fails its own sudoers-scope assertion or runs probes it has no path to run. Trivially fixable — include the harness invocation in the enumerated whitelist and in check (3)'s expected set, and state that the harness lives under the T3-locked `infra/plane-b/` — but right now the spec is self-inconsistent, and this package has a rule about machine-checkable claims that contradict themselves.

### 🟡 5. "Low, fixed `maxproc`" meets `xcodebuild`

The janitor's convergence argument leans on a "low" `maxproc` for `solo-worker` — but this account's entire job is **Xcode builds and simulators**, workloads that routinely fan out to hundreds of processes (one `swift-frontend`/`clang` per file × cores, SourceKit, simulator daemons). Set `maxproc` genuinely low and builds fail mysteriously at scale; set it realistically (512+) and "low" is false advertising. Happily, the stop-before-kill convergence doesn't *need* it low — stopped processes can't fork, so the sweep terminates for any finite bound. Drop the word "low," pick a number sized for Xcode, and let the correctness rest on the mechanism that actually provides it.

### 🟡 6. The gateway's matrix row conflates enforcement layers and omits one credential

The row says `solo-worker` may connect "**only for its active stage**" — but PF matches on *user*; nothing at the network layer knows what a stage is. The stage scoping comes from the credential, and between stages the port remains reachable by the UID (with nothing valid to present). Fine — but the matrix is "the specification," so it should say which layer enforces which clause instead of blending them into one cell. Same row, credential column: "control-plane services" may connect, yet the only credential listed is the per-stage model credential — what does the orchestrator present when *it* calls a model (e.g., for routing probes or the happy gate)? Unstated. Small, but the matrix's whole value is that absences are design changes.

---

**Bottom line.** Round 5's fixes were the strongest yet — the two-capability dispatch is clean, the collection discipline is textbook, and the fail-closed Phase-1 labeling finally makes "not built yet" a feature of the spec instead of a lie in it. What's left: one honest architecture question the package is now obligated to re-ask (§1 — the Alternatives table is citing 2026-11-15 evidence to justify a design that tripled in cost since), one real race window (§2 — a one-line reorder), and one posture error (§3 — default-deny is one PF line). §4–§6 are sentences. No 🔴 this round — first time in six rounds — and under the freeze criterion the package adopted in round 4, the two 🟠s and the undispositioned 🟡s say: close, but not yet.

**Task completed:**

Round 6 critique delivered. Verified all 6 round-5 findings genuinely fixed (plane-B model path via loopback-TLS gateway with per-stage scoped credentials and two-capability dispatch, hostile-workspace artifact collection, SIGSTOP-then-SIGKILL janitor with verified postconditions, 5-point recurring conformance gate, budget_clamp_truncation carve-out, T3-locked infra/plane-b sources with fail-closed drift detection; suite re-run 55/55). New findings — no 🔴 for the first time in six rounds: (🟠) the Alternatives table is stale evidence — the "disproportionate" Tart VM option is now plausibly cheaper than the five-rounds-deep user-space mitigation stack built to avoid it, and the comparison must be re-run on current evidence; (🟠) cron (a system daemon unaffected by launchctl bootout) can spawn new solo-worker processes during artifact collection because crontab clearing is sequenced after collection — the concurrent-mutation race resurrected, fixed by a reorder; (🟠) the PF rule is allow-one-deny-two-pass-everything-else — default-allow to the operator's other loopback services; should be default-deny with a gateway allowlist; plus three 🟡s (conformance harness needs a sudoers entry its own scope check forbids, "low maxproc" contradicts Xcode's process fan-out, gateway matrix row conflates PF-layer and credential-layer enforcement and omits the control-plane caller's credential). Per the package's own freeze criterion: two 🟠s block — not this round.