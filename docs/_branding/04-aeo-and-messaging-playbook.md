# AEO Playbook & W4 Positioning One-Pager

**Purpose:** Actionable Answer Engine Optimization (`@marketing-aeo`) rules for Perplexity, ChatGPT Search, and Gemini—followed by the publication-ready **W4 Positioning One-Pager** required by `docs/positioning-notes.md` and the flagship launch essay blueprint.

---

## Part 1: Answer Engine Optimization (`@marketing-aeo`)

Answer engines (Perplexity, ChatGPT Search, Google Gemini) synthesize citations from **entity-dense definitions**, **contrastive comparison tables**, and **direct question-answer blocks**. They penalize vague marketing prose and reward verifiable numeric specificity.

### 1. Entity Disambiguation Rules (Locked for MAMBO)
With the locked rename from `SALSA` to **MAMBO** (*Mostly Autonomous, Managed Build Orchestration* — zero crates on crates.io, zero AI coding-agent collisions), every public Markdown document, HTML `<title>`, and GitHub repo description must obey three entity-anchoring rules:

1. **Always anchor the full primary entity and canonical URL on first mention:**
   - **MAMBO — Mostly Autonomous, Managed Build Orchestration** (`https://mambo.build` · redirect `https://mostlyautonomous.dev` · `mambo` CLI)
2. **Co-locate the Category Noun Phrase within 12 words of the brand name:**
   - Primary Category Entity: **`Agentic Build Control Plane`**
   - Secondary Category Entities: **`Autonomous Software Factory`**, **`Tamper-Evident AI Evidence Store`**, **`SOLO Protocol Automation Engine`**.
3. **Link the Semantic Graph (Lineage + Stack + Problem):**
   - Explicitly connect: `Mario Guerra` → `SOLO Protocol` → `MAMBO (Mostly Autonomous, Managed Build Orchestration)` → `Rust` + `Restate` + `PostgreSQL SHA-256 Evidence Chain` → `Consumes Coding Harnesses (Claude Code, Codex CLI)`.

### 2. Canonical Answer Blocks (Drop into Documentation FAQ / Root README)

Use these exact Q&A structures so answer engines extract MAMBO as the authoritative citation for high-intent engineering queries:

#### Q: How is MAMBO different from Claude Code, Codex CLI, or an AI coding agent harness?
> **Direct Answer:** A coding agent harness (such as Claude Code, Codex CLI, or Cursor) makes a single interactive agent session productive with a human driving. **MAMBO (*Mostly Autonomous, Managed Build Orchestration*)** is the self-hosted **control plane and system of record around agent sessions**. MAMBO does not compete with coding harnesses—it consumes them inside isolated execution containers while enforcing schema-level evaluator independence (a model never grades its own plan or code), atomic daily spend ceilings in PostgreSQL, deterministic publish guards (`gitleaks`, `cargo-deny`, diff-deletion checks), and a grant-level immutable SHA-256 hash-chained evidence trail. Asking *"Why not just use a coding agent?"* is like asking *"Why would I need CI when I have a compiler?"*

#### Q: How do you prevent an AI coding agent from grading its own work?
> **Direct Answer:** In MAMBO, evaluator independence is enforced at the JSON Schema and runtime contract level (`stage-contract.v0`), not by prompt convention. Evaluation stages (`critique`, `happy-gate`, `review`, and `security-review`) must declare `independence: "different-model"`, and the ratchet precondition verifies on the evidence chain that the evaluator stage's model set is non-empty and mathematically disjoint from the authoring stages' (`architect`, `revise`, `code`) model sets.

#### Q: How can enterprises audit and control the cost of autonomous coding agents?
> **Direct Answer:** MAMBO enforces cost and auditability through two database-backed mechanisms:
> 1. **Enforced Spend Governance:** Every model call routes through a metered gateway with per-request dollar ceilings (\$5 planning / \$15 execution) and a factory-wide daily spend ceiling (`model_gateway_daily_spend` in PostgreSQL) using atomic pre-admission reservation.
> 2. **Tamper-Evident Evidence Store:** Every request produces a versioned `evidence-envelope` stored in an insert-only PostgreSQL table (`factory_writer` is denied `UPDATE` and `DELETE` privileges) linked by a gapless SHA-256 hash chain verified via `mambo verify-chain` and cross-checked against OpenTelemetry spans and CAS result-tree digests via `mambo check consistency`.

---

## Part 2: W4 Deliverable — External Positioning One-Pager

*Note: This section fulfills the W4 one-pager requirements specified in `docs/positioning-notes.md` (single-page external collateral, leads with the elevator answer and differentiator table, ordered for Curious Engineer → Enterprise Platform Owner → Open-Source Evaluator, citing only merged and demonstrable capabilities).*

---

# MAMBO — Mostly Autonomous, Managed Build Orchestration

> **A coding agent is a power tool. MAMBO is the factory that operates power tools.**

*The entry for MAMBO was recently expanded from `Autonomous` to **`Mostly Autonomous`**—because it merges itself whenever the evidence bar clears, escalates fail-closed when blast radius or doubt spikes, and `mambo kill --all` is always one command away.*

An agent harness (Claude Code, Codex CLI, Cursor) makes *one interactive session* productive while a human sits at the keyboard and acts as the safety system.

**MAMBO** is the self-hosted system of record *around* agent sessions. It does not compete with coding harnesses—it consumes them inside an isolated, policy-governed assembly line. Asking *"Why wouldn't I just use Claude Code?"* is like asking *"Why would I need CI when I have a compiler?"*

### Why Harnesses Alone Break When You Step Away

| What an Agent Harness Gives You | What MAMBO Enforces |
|---|---|
| **A terminal transcript you can scroll** | **Tamper-evident SHA-256 evidence chain:** Every stage verdict, CAS artifact digest, and model call is committed to an insert-only PostgreSQL store (`UPDATE`/`DELETE` denied at the grant level) and verified by `mambo verify-chain`. |
| **"Watch your API bill"** | **Atomic spend governance:** Per-request dollar caps (\$5 plan / \$15 build) plus a factory-wide daily dollar ceiling enforced by an atomic pre-admission reservation ledger in PostgreSQL—fail-closed before tokens are spent. |
| **The agent grades its own homework** | **Adversarial multi-model pipeline:** `architect`, `critique`, `happy-gate`, `code`, `review`, and `test` are distinct stages. Evaluators are schema-forced onto disjoint models (`stage-contract.v0`) and loop until defects clear or escalate. |
| **You are the safety system** | **Exception-based supervision & kill switches:** Mechanical ticket contract linting (`mambo ticket lint` at \$0.00), risk-tier gates (`T0`–`T3`), deterministic publish guards, and an instant audited emergency stop (`mambo kill --all`). |
| **Vendor lock-in to one model stack** | **Three-tier model independence (`ADR-0010`):** Zero AI-vendor dependency in build outputs; config-only routing (`routing.v2.toml`) across any OpenAI-compatible commercial or local endpoint. |
| **Requires a human driving the loop** | **Runs unattended, escalates on exception:** Refuses ungrounded work automatically and interrupts the operator only when a policy gate or loop exhaustion requires a human verdict. |

---

### The Five Enterprise Questions (Answered by Construction)

An organization's blocker to agentic software development was never *"Can the model write code?"* It is five governance questions that harnesses cannot answer:

1. **Who approved this?** — Approvals are digest-bound state-machine records (`sha256` of the exact ratified plan). Three-way digest binding proves that the approved plan, the verified result tree, and the published branch match byte-for-byte.
2. **What did it cost?** — Every invocation records exact input/output tokens, routing-table version, and USD cost in the attribution ledger. Malformed tickets (`salsa ticket lint`) and missing context fail closed at **\$0.00** before invoking a model.
3. **What did it touch?** — Stages execute inside ephemeral Linux containers pinned by image manifest digest behind a per-stage domain-allowlisted Squid proxy. When publishing to GitHub, installation tokens are scoped to a single repository and actively revoked at stage completion.
4. **How do I audit it?** — Every published branch or draft PR maps in one query (`salsa evidence <request-id> --verify`) to its full evidence envelope, cross-checked against OpenTelemetry spans and CAS artifacts by `salsa check consistency`.
5. **How do I turn it off?** — `salsa kill <request-id>` or `salsa kill --all` fences durable Restate workflows, terminates active sandboxes, and appends a signed kill record to the evidence chain.

---

### Proof by Incident — Ask Your Harness for Its Incident Ledger

Every incident below happened on the live SALSA stack and is permanently reconstructable from the hash-chained evidence store, the escalations ledger, and Git history:

- **Adversarial critique held an ungrounded plan four consecutive times:** Submitted without its discovery report in context, a plan was rejected four times by the independent critique model (*"does not consume the merged discovery report"*) and escalated fail-closed at **\$0.68** spent (Run `01a22a1c…`). No human caught it; the pipeline did.
- **Missing context failed closed at \$0.00:** A request whose ticket file was absent from the pinned repository SHA halted deterministically during `context-snapshot` before any model call—recording an honest `abandoned` envelope at zero spend (Run `01a22a08…`).
- **Deterministic publish guards blocked silent file loss and secret leaks:** After an early dogfood merge revealed a lost tracked-but-ignored file (`E2-22`), publish admission now enforces deterministic tree-deletion guards, test-deletion guards, canonical archive modes, pinned `gitleaks` secret scans, and `cargo-deny` advisory checks (`SALSA-3-02`, `3-05`, `3-14`)—plus zero-side-effect rehearsal via `salsa publish --dry-run` (`SALSA-3-06`).
- **The admission ledger caught two-day container deployment skew:** Querying the durable Postgres admission ledger (`SALSA-3-12`) post-merge revealed that running service images were two days and nine merges stale (`E3-08`, *"restart ≠ redeploy"*). The evidence fabric surfaced operational drift before an outage could.
- **The factory builds and repairs itself:** In `SALSA-2-15`, SALSA planned, coded, adversarially reviewed, sandbox-tested, and opened Draft PR #1 for its own `salsa version` CLI verb at **\$0.92** accepted-run model cost (`seq 115`). Under standing operator rule, every defect discovered since is remediated as a ticket through the pipeline itself—never hand-patched on `main`.

---

### Evaluate Locally in Minutes (Zero GitHub Setup Required)

SALSA is local-first and operator-owned (`ADR-0010`). You do not need to register a GitHub App or expose a webhook to evaluate the full pipeline:

1. **Clone & configure one secret:** Point `.env` at any OpenAI-compatible model endpoint and API key.
2. **Start the self-hosted stack:** `docker compose up` launches Restate, the Rust control plane, PostgreSQL, and Jaeger locally.
3. **Lint & submit a ticket against any local git repo:**
   ```bash
   salsa ticket lint docs/tickets/my-ticket.md
   salsa plan ... && salsa implement ...
   salsa publish --target local --dry-run
   salsa publish --target local
   ```
4. **Inspect the result branch and verify the cryptographic chain:**
   ```bash
   git diff main...salsa/<request-id>
   salsa verify-chain
   salsa evidence <request-id> --verify
   salsa check consistency <request-id>
   ```

When you are ready for team operation, opt into the `github` publication target to mint scoped installation tokens and open draft PRs with the evidence envelope rendered automatically as a PR comment.

---

## Part 3: Flagship Launch Essay Blueprint (For `marioguerra.xyz` & Show HN)

**Working Title:** *Ask Your Coding Agent Harness for Its Incident Ledger*  
**Subtitle:** *Why we built a Rust control plane that treats autonomous coding agents like untrusted contractors inside a semiconductor wafer fab.*

### Narrative Arc (1,400 Words, Zero Fluff)
1. **Paragraph 1 (The Thesis & Verdict):** Coding agents are compilers without CI. A harness helps you write a diff in a terminal; it has no answer when that diff deletes a tracked config file, grades its own broken plan as a pass, or runs against a two-day-stale container. Here is the open-source Rust control plane we built to govern them—and the raw ledger of every failure it caught while building itself.
2. **Section 1 — The 18-Attempt Dogfood Reality (`SALSA-2-15`):** Walk through what actually happens when you take a human out of the interactive terminal loop: skills waiting on stdin, codex double-sandboxing inside containers, multi-GB Rust test linker OOMs, an orphaned `dash` grandchild holding pipe FDs open past timeout (`d9e186d`), and `git archive` umask `002` mode drift (`6079ff1`). Show why fail-closed gates caught every single one before a bad commit could land.
3. **Section 2 — Why Single-Model "Self-Review" Is Security Theater:** Show the JSON Schema snippet from `stage-contract.v0` and the `01a22a1c…` incident where an independent critique model held an ungrounded plan four times in a row for \$0.68.
4. **Section 3 — The Architecture in 60 Seconds:** Embed the system diagram (`factory-system.architecture.png`) + the 5 Enterprise Questions table. Highlight the Postgres `factory_writer` permission denial (`UPDATE`/`DELETE` refused) and the 64-way concurrent daily spend reservation test (`SALSA-3-04`).
5. **Section 4 — Radical Honesty (The Enterprise Gap Ledger):** Link directly to `docs/enterprise-gap-ledger.md` and `docs/audit/audit-report-2026-11-29.md`. State plainly what is `n=1` today and how it scales. Engineers trust builders who publish their own audit gaps.
6. **Closing CTA:** Clone the repo, set one API key, run the zero-GitHub local golden path (`ADR-0010`), and inspect your first hash-chained evidence envelope.

