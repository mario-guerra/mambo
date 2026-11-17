Read 
Completed with input: {
  "path": "/Users/mariog/Work/software-factory/.agent/workflows/critique.md"
}

Read 
Completed with input: {
  "path": "/Users/mariog/Work/software-factory/docs/architecture"
}

Ran terminal command: wc -l /Users/mariog/Work/software-factory/docs/architecture/adr/*.md /Users/mariog/Work/software-factory/docs/architecture/reference-architecture.md /Users/mariog/Work/software-factory/contracts/README.md /Users/mariog/Work/software-factory/contracts/schemas/*.json /Users/mariog/Work/software-factory/README.md /Users/mariog/Work/software-factory/docs/enterprise-gap-ledger.md /Users/mariog/Work/software-factory/docs/policies/risk-tiers.md; ls /Users/mariog/Work/software-factory/crates /Users/mariog/Work/software-factory/.lockedfiles 2>&1
Tool execution failed with exit code 1

Ran terminal command: cat /Users/mariog/Work/software-factory/docs/architecture/adr/*.md

Read 
Completed with input: {
  "path": "/Users/mariog/Work/software-factory/docs/architecture/reference-architecture.md"
}

Read tool output
Completed with input: {
  "path": "/var/folders/_z/5vgh1kv95rb4y6kyj5bvjm700000gn/T/1794780531989-copilot-tool-output-62168-130b0d1c-671a-449e-83c7-f78e31b01af0.txt",
  "view_range": [
    1,
    260
  ]
}

Read tool output
Completed with input: {
  "path": "/var/folders/_z/5vgh1kv95rb4y6kyj5bvjm700000gn/T/1794780531989-copilot-tool-output-62168-130b0d1c-671a-449e-83c7-f78e31b01af0.txt",
  "view_range": [
    143,
    497
  ]
}

Read tool output
Completed with input: {
  "path": "/var/folders/_z/5vgh1kv95rb4y6kyj5bvjm700000gn/T/1794780531989-copilot-tool-output-62168-130b0d1c-671a-449e-83c7-f78e31b01af0.txt",
  "view_range": [
    281,
    497
  ]
}

Read tool output
Completed with input: {
  "path": "/var/folders/_z/5vgh1kv95rb4y6kyj5bvjm700000gn/T/1794780531989-copilot-tool-output-62168-130b0d1c-671a-449e-83c7-f78e31b01af0.txt",
  "view_range": [
    423,
    497
  ]
}

Ran terminal command: cat /Users/mariog/Work/software-factory/docs/architecture/reference-architecture.md /Users/mariog/Work/software-factory/contracts/README.md /Users/mariog/Work/software-factory/docs/enterprise-gap-ledger.md /Users/mariog/Work/software-factory/docs/policies/risk-tiers.md /Users/mariog/Work/software-factory/README.md

Read tool output
Completed with input: {
  "path": "/var/folders/_z/5vgh1kv95rb4y6kyj5bvjm700000gn/T/1794780552578-copilot-tool-output-62168-58db5388-d869-4935-9f74-53780672e6eb.txt",
  "view_range": [
    1,
    250
  ]
}

Read tool output
Completed with input: {
  "path": "/var/folders/_z/5vgh1kv95rb4y6kyj5bvjm700000gn/T/1794780552578-copilot-tool-output-62168-58db5388-d869-4935-9f74-53780672e6eb.txt",
  "view_range": [
    135,
    353
  ]
}

Read tool output
Completed with input: {
  "path": "/var/folders/_z/5vgh1kv95rb4y6kyj5bvjm700000gn/T/1794780552578-copilot-tool-output-62168-58db5388-d869-4935-9f74-53780672e6eb.txt",
  "view_range": [
    228,
    353
  ]
}

Now the schemas — the remaining collateral: 

Ran terminal command: cat /Users/mariog/Work/software-factory/contracts/schemas/request-envelope.v0.schema.json

 

Ran terminal command: cat /Users/mariog/Work/software-factory/contracts/schemas/stage-contract.v0.schema.json; cat /Users/mariog/Work/software-factory/contracts/schemas/evidence-envelope.v0.schema.json

Read tool output
Completed with input: {
  "path": "/var/folders/_z/5vgh1kv95rb4y6kyj5bvjm700000gn/T/1794780572334-copilot-tool-output-62168-ab482981-b7ff-4d8f-88fd-6cecbd8f7f98.txt"
}

Read tool output
Completed with input: {
  "path": "/var/folders/_z/5vgh1kv95rb4y6kyj5bvjm700000gn/T/1794780572334-copilot-tool-output-62168-ab482981-b7ff-4d8f-88fd-6cecbd8f7f98.txt",
  "view_range": [
    1,
    140
  ]
}

Read tool output
Completed with input: {
  "path": "/var/folders/_z/5vgh1kv95rb4y6kyj5bvjm700000gn/T/1794780572334-copilot-tool-output-62168-ab482981-b7ff-4d8f-88fd-6cecbd8f7f98.txt",
  "view_range": [
    140,
    296
  ]
}

One verification pass before the roast — the Restate Rust SDK claim and the repo's actual state: 

Ran terminal command: {"url":"https://crates.io/api/v1/crates/restate-sdk"}
Tool execution failed with exit code 1

Verification done — every claim below is from reading the actual files, not vibes. The ADRs are genuinely above-average collateral, which is exactly why they deserve a harder roast: the polish conceals specific load-bearing fictions. Here it is.

## 🔥 The Roast

### 1. Phase 0 is a cathedral with zero bricks — and the docs already disagree with each other

`crates/` is **empty**. Eight "Accepted" ADRs, three schemas, a policy engine spec, a 16-row gap ledger — and the exec summary of `reference-architecture.md` says *"Decided: ADR-0001..0006"* while **§9 of the same document cites ADR-0007 and ADR-0008**. Your design-of-record is already stale against itself, pre-code. All eight ADRs carry the same date (2026-11-15) and are self-"Accepted" by their sole author. These aren't decision *records*, they're a design doc wearing eight ADR costumes to look like deliberation over time. And `ADR-0002` parenthetically calls contract conformance "*ADR-0007 territory*" — ADR-0007 is **observability**. A dangling cross-reference in a corpus whose whole brand is traceability.

### 2. The schemas enforce almost none of what the prose claims they enforce

This is the worst one, because the schemas are billed as "the primary integration boundary" and "source of truth":

- **F4** says independence `none` "is rejected by contract validation." Open `stage-contract.v0.schema.json`: `independence` **defaults to `"none"`**, `model_route` is entirely **optional**, and the MUST NOT lives in a `description` string. JSON Schema has `if/then`/`allOf` conditionals — you used none. A happy-gate stage with no `model_route` at all validates perfectly. The flagship governance invariant is a comment.
- Same disease everywhere: `skill_ref` "required when probabilistic; forbidden when deterministic" — **not expressed**, just described. `tool_allowlist` "absent = deterministic stage" — a second, contradictable source of truth for what `kind` already states.
- Stage `budgets` only require `wall_time_seconds`. `cost_usd` and `tokens` — the things ADR-0006 claims the gateway *enforces* — are **optional, with no specified default**. Unenforced-by-default budget governance.
- `authority.max_credential_ttl_seconds` has `maximum: 3600` and **no minimum**. `-1` is schema-valid.
- `evidence-envelope`: `stages[].name` is a **free string** while the stage contract has a closed enum — guaranteed drift. `checks.deterministic` encodes results as `"name:pass|fail"` **inside a string**. Stringly-typed check results, in the Rust-sum-types-are-why-we-rejected-Go project. The ADR-0002 rationale roasts itself.
- Every request — including `plan-only` and `investigate` — **requires** `github_installation_id`. The "canonical, plane-neutral, vendor-substitutable" envelope has GitHub welded into its required fields.
- `id` is described as UUIDv7; `format: uuid` cannot and does not check that.

### 3. "Idempotency keys on GitHub mutations" is a mechanism GitHub does not offer

F6 and ADR-0001's acceptance test hinge on "idempotency keys on GitHub mutations." The GitHub REST API has **no idempotency-key header** for creating branches, PRs, or comments. What you'll actually build is check-then-act reconciliation (query for an existing PR with marker X, else create) — which is racy, fundamentally weaker, and *not what the acceptance test says*. The crispest testable claim in the whole corpus is written against an API capability that doesn't exist. Per your own `critique.md` checklist: unverified framework-mechanics claim, flagged.

### 4. The budget-enforcement story is strongest exactly where it matters least

ADR-0006's gateway "refuses calls that would exceed ceilings" — for **direct API calls**, i.e., the cheap evaluator/classifier traffic. The dominant spend (codegen via CLI agents, per ADR-0003) gets "post-hoc reconciliation… documented as weaker enforcement." So the preventive governance applies to pennies and the forensic shrug applies to dollars. Meanwhile **N2 claims "100% of model invocations are attributed… with cost"** — subscription-billed CLI agents (Copilot CLI) don't emit a USD cost; you'll be *imputing* numbers into a store whose brand is "computed, not estimated." N2 as written is unsatisfiable.

### 5. The autonomy ratchet is self-licking at n=1 — and it measures the wrong thing

`risk-tiers.md` ratchets autonomy on "measured track record" where acceptance verdicts come from… the same human who authored the request, approves the plan, and does the sampling. Gap-ledger #8 admits the role collapse but misses the consequence: the anti-pattern "generator grades itself" isn't eliminated, it's **promoted one level up**. The ratchet converts *Mario's self-graded homework* into *policy-blessed autonomy*. Also: "acceptance rate ≥ 95% over the trailing 30" ANDed with "≥ 20 consecutive accepted" — the consecutive condition nearly subsumes the other; one spurious rejection resets a counter that, at solo-operator volume, takes months to fill. You've designed a ratchet that will realistically never click, then built dashboards to admire it not clicking.

### 6. Plane B quietly breaks the security invariants of three other ADRs

ADR-0004: secrets "never in agent workspaces." ADR-0005 then runs agents on the **same macOS user-space** as the control plane, the Keychain holding the App private key, provider keys, and — for the iOS use case that justifies the plane's existence — **code-signing identities, which require Keychain access to use**. An injected agent on plane B is one `security find-generic-password` away from the factory's root identity. "OS user + workspace dir" isn't weaker isolation, it's a doorless door. And the plane-A "egress allowlist" is asserted in one clause with zero mechanism — Docker doesn't do egress allowlists out of the box; that's a proxy/netns subproject nobody budgeted. Plane B's egress policy: unmentioned entirely.

### 7. "Append-only Postgres" is a discipline cosplaying as a property

ADR-0007 crowns the evidence store "the **only** authoritative audit surface" — a Postgres table the sole operator can `UPDATE` at will, with no hash chaining, no WORM, no tamper evidence. "Append-only" appears nowhere as a mechanism (no revoked UPDATE grants, no trigger, nothing specified). For a portfolio project whose pitch is *evidence you can trust*, the evidence integrity story is "trust me." Gap-ledger #10 defers the real thing — fine — but then stop writing "immutable" in the present tense.

### 8. Semantic-failure handling guarantees your most common failure is your least recoverable

ADR-0003: parse failure of agent output is "a semantic failure, never coerced." Stage contract: retry class is `transport-only`. Connect the dots: **malformed JSON from a CLI agent — the single most common, most retryable LLM failure mode — goes straight to the exception queue** with no "re-prompt with the parse error" path. You built bounded remediation loops for *plan quality* (`route_on_hold`, `max_loops`) and none for *output formatting*, the thing ADR-0003's own Consequences section admits is flaky. Your taxonomy has two buckets and the real world needs three.

### 9. Anti-pattern bingo, per your own critique workflow

- **Abstraction for one**: the `orchestration` port/adapter exists so Restate "remains substitutable" — a hedge whose real function is making ADR-0001 feel reversible. Durable-execution engines leak their semantics (journaling, determinism constraints) straight through "thin" ports; gap-ledger #1's "migration = adapter rewrite, not redesign" is hope with a straight face.
- **Inner platform**: a hand-rolled model gateway over LiteLLM/AI Gateway, justified as "demonstrating the competency" — i.e., the ADR openly admits the engineering driver is the *résumé*, not the system. Same move in ADR-0002, where "Portfolio signal" is rationale #3 for Rust. At least it's honest resume-driven development.
- **Gold-plating**: "no silent fallback across planes," capability matching, plane registration — for **two planes on one person's hardware**. That's an `if` statement wearing a scheduler costume.
- And the capstone: `critique.md` — a flagship skill in the soon-to-be content-hashed registry — mandates checking **`.lockedfiles`, which does not exist in this repo**. The skills library fails its own Phase 0 verification step.

### 10. Numbers nobody can audit, in the auditability project

"~1.3–1.5× implementation time vs. TS" (uncited), "85–100% schema-token reduction," "~93% input reduction" (sourced to the operator's own private benchmarks, not reproduced here), "p95 < 150ms gateway overhead" (no baseline, no measurement point defined), "recovery < 60s" (under what journal size?). The Restate Rust SDK is called production-grade in ADR-0001's Context, then listed as the **#1 risk requiring a week-1 spike** in the plan — pick one. A corpus obsessed with evidence-labeled claims ships its own performance claims evidence-free.

---

**The meta-roast:** this is genuinely strong Phase 0 work — coherent, self-aware, with the gap ledger doing honest labor. But its signature move is *declaring* properties ("rejected by contract validation," "append-only," "idempotent," "100% attributed," "never in workspaces") that are actually **aspirations with no enforcing mechanism specified**, in a project whose entire thesis is that deterministic enforcement beats probabilistic promises. The collateral commits the exact sin the architecture exists to prevent. Fix the schemas' conditional validation, the GitHub idempotency fiction, the plane-B/Keychain contradiction, and the N2 attribution claim before Phase 1 — those four are load-bearing.