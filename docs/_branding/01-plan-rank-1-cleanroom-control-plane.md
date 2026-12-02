# Plan #1 (Top Recommendation): The Cleanroom Control Plane

**Rank:** #1 (Gold/Diamond Recommendation)  
**Category Definition:** Agentic Build Governance & Control Plane  
**Core Positioning Line:** *"A coding agent is a power tool. SALSA is the factory that operates power tools."*  
**Secondary Hook:** *"Asking 'why not just use Claude Code?' is like asking 'why would I need CI when I have a compiler?'"*

---

## Why This Plan Ranks #1

This plan solves the two hardest problems in developer-tool GTM simultaneously:
1. **It dissolves the false competition with coding harnesses.** Developers love Claude Code, Codex, and Cursor. If you pitch against their favorite harness, you lose. This plan positions the product as the **control plane above harnesses**—consuming any headless CLI agent inside an isolated, budgeted, tamper-evident assembly line.
2. **It bridges the single-developer trial to the enterprise mandate.** A Staff Engineer can verify the system locally in five minutes with zero GitHub App ceremony (`ADR-0010` local golden path: `clone → 1 model key → compose up → local branch`), while the outputs—a SHA-256 hash-chained evidence store, deterministic diff/secret/advisory guards, and a fail-closed daily spend ledger—directly answer the five questions holding back enterprise VP/CISO sign-off.

---

## 1. The Problem: Why Harnesses Hit a Wall in Production

### The Primary Pain Point
Interactive coding agents (Claude Code, Codex CLI, Cursor) made *one developer driving one terminal session* 5× faster. They also created a new operational crisis: **the human is the only safety system.**

When an engineer runs a coding harness directly against a repository:
- **The agent grades its own homework.** The same model that wrote the flawed plan or deleted a failing test tells you `"All tests pass!"`
- **History is a scrollback buffer.** When a weird diff lands in a PR, there is no tamper-evident record of what context the model saw, which prompts ran, what was rejected along the way, or what it cost.
- **Safety is prompt-deep.** Nothing stops an unsupervised session from burning \$200 overnight in a retry loop, silently deleting a tracked `.env.example` file, or introducing a vulnerable crate.
- **Supervision doesn't scale past `n = 1` session.** You cannot run five coding agents while you sleep if you have to babysit every terminal prompt.

### Why It Must Be Solved Now
Engineering organizations are shifting from *interactive co-pilots* to *background autonomous execution*. At the exact moment teams try to run agents unattended against real repositories, they hit the **Governance Wall**:
1. *Who approved this?*
2. *What did it cost?*
3. *What did it touch?*
4. *How do I audit it?*
5. *How do I turn it off?*

Harnesses cannot answer those five questions because a harness is a power tool, not a control plane.

---

## 2. The Solution: Unique Value Proposition & Messaging Pillars

### Unique Value Proposition (UVP)
**SALSA** (*or **LOTLINE**, see §4 Brand Architecture*) is a local-first, self-hosted **Agentic Build Control Plane** written in Rust (`unsafe` forbidden). It wraps probabilistic coding agents inside a deterministic, semiconductor-grade assembly line—enforcing adversarial multi-model planning and review, sandboxed container execution, atomic spend ceilings, deterministic publish guards, and a grant-level immutable SHA-256 evidence chain before a branch or draft PR ever touches your repo.

### Five Load-Bearing Messaging Pillars (Backed by Verified Codebase Proof)

#### Pillar 1: Evaluator Independence by Schema, Not Convention
- **Claim:** An agent never grades its own work.
- **Mechanism:** `stage-contract.v0` enforces `independence: "different-model"` for `critique`, `happy-gate`, `review`, and `security-review` at the JSON Schema and conformance-test level (`76 PASS, 0 failed`). The planner (`architect`/`revise`) and evaluator run on disjoint model sets, verified on the evidence chain.
- **Proof-by-Incident:** When an implementation plan was submitted without its discovery report in context (Run `01a22a1c…`), the adversarial critique stage held it **four consecutive times** and escalated fail-closed at **\$0.68 spent**. A harness would have written the broken code.

#### Pillar 2: Lot Traceability (Tamper-Evident Evidence Chain)
- **Claim:** Every pipeline run produces a cryptographically verifiable audit record, not a chat transcript.
- **Mechanism:** Every request, stage verdict, CAS artifact digest (`SALSA-2-03`), three-way digest binding (`SALSA-2-08`), and model attribution row is committed to a Postgres evidence store where `factory_writer` is denied `UPDATE` and `DELETE` at the database-grant level (`ADR-0007`), linked by a gapless SHA-256 hash chain checked daily by `salsa verify-chain` and cross-checked against OpenTelemetry spans by `salsa check consistency`.
- **Proof-by-Incident:** Post-merge SQL verification against the durable admission ledger (`SALSA-3-12`) exposed that running containers were two days and nine merges stale (`E3-08`, "restart ≠ redeploy") before any outage occurred.

#### Pillar 3: Enforced Spend Governance & Instant Kill Switches
- **Claim:** Dollars bind in the database before a single token leaves the gateway.
- **Mechanism:** Per-request budget caps (\$5 planning / \$15 execution) plus a factory-wide daily spend ceiling (`[daily_ceiling] usd = 50.0` in `config/routing.v2.toml`, `SALSA-3-04`) backed by an atomic reserve-at-admission UTC Postgres ledger (`model_gateway_daily_spend`). When you need an emergency stop, `salsa kill <id>` or `salsa kill --all` (`SALSA-3-03`) fences Restate workflows, terminates sandboxes, and appends an audited kill record to the chain.
- **Proof-by-Incident:** When a request's ticket was missing from the pinned checkout (Run `01a22a08-c62d…`), `context-snapshot` failed closed before invoking any model—**\$0.00 spent**, honest `abandoned` envelope recorded.

#### Pillar 4: Fail-Closed Publication Guards
- **Claim:** Passing unit tests is necessary, not sufficient, to publish a branch.
- **Mechanism:** Before `salsa publish` pushes a local branch (`SALSA-3-08`) or opens a GitHub draft PR (`SALSA-2-13`), deterministic publish-admission guards enforce:
  - **Tree & test fidelity (`SALSA-3-05`):** Rejects unexplained file deletions (including tracked-but-ignored files, remediating incident `E2-22`) and any test deletion or weakening.
  - **Secret & vulnerability scanning (`SALSA-3-02`):** Runs pinned `gitleaks` (8.30.1) and `cargo-deny` (0.18.9) over generated deltas, fail-closed.
  - **Canonical tree modes (`SALSA-3-14`):** Validates result-tree modes at capture so unpublishable tar archives fail in seconds.
  - **Zero-side-effect rehearsal (`SALSA-3-06`):** `salsa publish --dry-run` proves zero credential mints and zero ref mutations before live publication.

#### Pillar 5: Local-First, Model-Independent Ownership (`ADR-0010`)
- **Claim:** Your infrastructure, your stores, your models—zero vendor lock-in.
- **Mechanism:** Runs as a self-hosted Compose stack (Restate single binary + Rust control plane + Postgres + OTel/Jaeger) on a Mac or Linux host. Speaks the pinned OpenAI-compatible wire profile (`routing.v2.toml`), so swapping frontier models or routing to local endpoints is a versioned config bump, never a code deploy.

---

## 3. Target Personas & Tailored Hooks

| Persona | Role & Worldview | Primary Pain | The Hook (First Sentence) | Proof Point That Closes Them |
|---|---|---|---|---|
| **1. The Exhausted 10x Staff Engineer** *(Bottom-Up Champion)* | Runs 3+ Claude Code / Codex terminals daily; wrote custom `CLAUDE.md` / `.agent` workflows; tired of being the human retry loop. | Babysitting terminals, catching hallucinated plans by hand, losing context across sessions. | *"Stop driving the harness. Define the ticket contract, set a \$15 ceiling, and review the verified local branch when it converges."* | **The 5-Minute Local Golden Path (`ADR-0010`):** No GitHub App setup—one API key, `docker compose up`, `salsa submit`, and `git diff main...salsa/<id>`. Plus `SALSA-2-15`: the factory built and tested its own `salsa version` verb for **\$0.92**. |
| **2. The VP of Platform / DevEx** *(Economic & Architectural Buyer)* | Tasked by the CEO to "10x engineering with AI agents" without blowing up production or the cloud bill. | Chaos across 50 engineers running ungoverned local agents; no standard workflow, no unit economics, no rollback story. | *"Coding agents are compilers without CI. We built the CI, cost ledger, and change-management plane that lets you run them unattended."* | **The Enterprise Gap Ledger (`docs/enterprise-gap-ledger.md`) + Unit Economics (`ADR-0007`):** Exact cost-per-accepted-outcome from attribution actuals, plus a 34-row engineering ledger mapping every `n=1` design cut to its enterprise scaling path. |
| **3. The Pragmatic AppSec / CISO Gatekeeper** *(Veto Holder Turned Ally)* | Currently blocking autonomous PR bots because of prompt injection, standing PAT tokens, and unverified merges. | Agents with user credentials pushing directly to branches or leaking secrets into diffs. | *"No user credentials in workspaces, per-stage egress proxy allowlists, ephemeral tokens revoked on completion, and human-only merge gates."* | **The Production-Readiness Audit (`docs/audit/audit-report-2026-11-29.md` & `remediation-plan`):** Publicly published self-audit showing exact passes, fail-closed `gitleaks`/`cargo-deny` publish guards, and `injection-defense-model.md`. |

---

## 4. Brand Architecture & Visual Identity

### Naming Decision: Two Concrete Execution Tiers

Because `salsa` collides with `salsa-rs` in Rust search and carries condiment connotations if mishandled, Plan #1 gives you a clean fork in the road:

- **Tier 1A — The Clean Rename (Highest Long-Term AEO & Brand Ceiling): `LOTLINE` (CLI: `lot`)**
  - **Why `LOTLINE`:** In semiconductor wafer fabrication (your README's core metaphor), every wafer batch travels in a **lot** with an immutable lot-history traveller card recording every lithography, etch, and inspection station. **LOTLINE** is the software wafer fab: every request is a lot, every evidence envelope is the lot traveller, and the CLI is three keystrokes:
    - `lot verify-chain`
    - `lot evidence <request-id> --verify`
    - `lot check consistency <request-id>`
    - `lot ticket lint`
    - `lot kill --all`
  - **Lineage bridge:** *"LOTLINE industrializes the SOLO Protocol and the SALSA architecture."*
  - **Switching cost:** One bounded mechanical ticket (~30 minutes, identical in structure to `SALSA-2-00`).

- **Tier 1B — The Zero-Code-Churn Entity Wrapper (Fastest to Ship): `SALSA Fab` (CLI: `salsa`, Telemetry: `software-salsa`)**
  - **How it works:** Keep the `salsa` binary and `SALSA_*` env vars untouched, but never refer to the product in prose, titles, or metadata as bare `"SALSA"`. Always style the primary entity as **SALSA Fab — Software Assembly Line with Supervised Autonomy** (GitHub slug `software-salsa` or `salsa-fab`).
  - **Hard Brand Rule:** **Zero culinary/dance metaphors.** Never use peppers, bowls, music notes, or "spicy" copy. Treat `SALSA` strictly as an aerospace/semiconductor acronym (like `DARPA`, `LASER`, or `SCADA`).

### Tone of Voice ("The 2am Principal Engineer")
- **Forensic, never hyperbolic:** State exact numbers (`$0.92 accepted run`, `76 schema invariant checks`, `seq 115 head hash 4b6f6809...`). Ban words like *"magical"*, *"revolutionary"*, *"supercharge"*, *"100x"*, and *"effortless"*.
- **Adversarial honesty:** Publish the **Enterprise Gap Ledger** and the **Production-Readiness Audit** prominently. Pointing out your own `n=1` scope cuts before a skeptic finds them builds instant technical trust.
- **Declarative & fail-closed:** Short sentences. Active voice. Explain what the system *refuses* to do as proudly as what it does.

### Visual Identity ("Semiconductor Cleanroom Meets Flight Data Recorder")
- **Aesthetic Vibe:** ASML lithography telemetry + Swiss railway schematics + Teenage Engineering industrial hardware.
- **Color Palette (Cleanroom Obsidian & Lithography Amber):**
  - `Cleanroom Void` (Primary Background): `#0B0D10`
  - `Wafer Silicon` (Elevated Surface / Card): `#12161C`
  - `Etch Border` (Hairline Grid Lines, `1px solid`): `#232A34`
  - `Photolith Amber` (Primary Accent — Semiconductor Cleanroom Yellow-Light Safe): `#F59E0B`
  - `Verification Emerald` (`verify-chain: clean` / Gate `GO`): `#10B981`
  - `Fail-Closed Crimson` (Gate `HOLD` / Escalation / `BudgetStop`): `#EF4444`
  - `Cleanroom Alabaster` (Primary Text): `#F3F4F6`
  - `Hash Slate` (Monospace Digests & Sequence IDs): `#9CA3AF`
- **Typography:**
  - **Headings & UI Labels:** `Space Grotesk` or `Inter Tight` (tight tracking, industrial geometry).
  - **Evidence, Digests, CLI & Schemas:** `JetBrains Mono` or `Berkeley Mono` (tabular numerals mandatory; every SHA-256 prefix rendered in a distinct pill badge `sha256:d4327f82…`).
- **Signature Visual Motif:** **The Evidence Envelope Card & Hash-Chain Ribbon.** Every diagram and landing page features a live, inspectable rendering of sequence `115` (`SALSA-2-15` dogfood PR comment) with clickable links between the Plan Digest, Result-Tree Digest, Model Attribution table, and Revoked Token receipt.

---

## 5. Launch Plan (Pre-Launch → Launch → Post-Launch Growth Loops)

### Phase A: Pre-Launch (Waitlist & Proof Packaging — 10 Days Before W4 Exit)
*Note: Because SALSA is local-first and operator-owned (`ADR-0010`), "Waitlist" is framed as **Early Operator Cohort & Certified Design Partners**, not a SaaS sign-up wall.*

1. **Freeze the "Proof-by-Incident" Artifact Pack:**
   - Publish a read-only interactive static viewer of the **live Phase 1–3 Evidence Chain** (sequences `1` through `164+`), including the Phase 1 dogfood escalation (`seq 15 → 16`), the Phase 2 self-built PR (`seq 115`, \$0.92), the live kill-switch record (`seq 164`), and the `E3-08` deployment-skew discovery.
2. **Ship the 5-Minute Local Golden Path (`ADR-0010`):**
   - Create a single script/command (`./scripts/golden-path-demo.sh`) that runs against a small local target repo with one seeded ticket:
     - Ticket 1 intentionally fails `salsa ticket lint` (`SALSA-3-10`) at **\$0.00** so the evaluator feels the fail-closed contract lint immediately.
     - Ticket 2 passes lint, runs `architect → critique (1 HOLD → revise → GO) → happy-gate → code → review → test`, and publishes a local `salsa/<request-id>` branch (`SALSA-3-08`) with a verified evidence envelope.
3. **Seed to 15 Hand-Picked Staff/Principal Engineers:**
   - Private preview of the flagship essay *"Ask Your Agent Harness for Its Incident Ledger"* to 15 vocal systems/AI-engineering practitioners (Rust, durable execution, platform engineering) for technical teardown before public post.

### Phase B: Launch Week (Channels & Sequencing)

| Day | Channel & Deliverable | Angle & Call to Action |
|---|---|---|
| **Day 1 (Tue)** | **Flagship Technical Essay + Repo Public Release**<br>*(Personal blog `marioguerra.xyz` + Hacker News `Show HN`)* | **Title:** *"SALSA: A Rust control plane that runs coding agents under semiconductor-fab discipline (and refuses bad plans)"*<br>**Hook:** Leads with the 18-attempt dogfood log (`SALSA-2-15`), the \$0.68 4x critique rejection, and the `E3-08` deployment-skew catch. Zero fluff. |
| **Day 2 (Wed)** | **The Architectural Deep-Dive Thread & Interactive Archify Diagrams**<br>*(X/Twitter, Mastodon, Bluesky, LinkedIn)* | Embeds the `architecture-artifacts/` diagrams + the Differentiator Table (*Harness vs. SALSA*). Highlights why evaluator independence is enforced in JSON Schema (`stage-contract.v0`) so a model cannot grade its own plan. |
| **Day 3 (Thu)** | **Rust & Durable Execution Ecosystem Cross-Pollination**<br>*(r/rust, Restate community showcase, Systems Engineering newsletters)* | Focuses on the Rust workspace (`17 crates`, `#![forbid(unsafe_code)]`, Restate durable journals, Postgres `factory_writer` no-UPDATE/DELETE conformance tests, `gitleaks` + `cargo-deny` admission guards). |
| **Day 4 (Fri)** | **"The Production-Readiness Audit" Open Rubric Release** | Releases `docs/audit/audit_criteria.md` + `audit-report-2026-11-29.md` + `enterprise-gap-ledger.md` as a standalone open benchmark: **"39 Controls Every Agentic Software Pipeline Must Pass Before It Touches Main."** |

### Phase C: Post-Launch Growth Loops (Compounding Moats)

1. **Loop 1 — The Rendered PR Evidence Comment (Viral Artifact Loop):**
   - Every time an adopter uses the `github` publication target (`SALSA-2-13`), the draft PR carries a machine-rendered **SALSA Evidence Envelope comment** (plan digest, independent reviewer models, token cost, test verdict, chain head hash). Every engineer reviewing that PR on GitHub sees what governed autonomy looks like in the wild.
2. **Loop 2 — The Open Audit Rubric ("Grade Your Pipeline"):**
   - Platform teams adopt `docs/audit/audit_criteria.md` (the 3-tier, 39-control checklist) to audit their internal agent workflows. Because SALSA is built directly against those 39 controls, the audit checklist turns into an inbound qualification funnel.
3. **Loop 3 — Public Incident & Escalation Ledger Updates:**
   - Every new factory-caught incident (`E3-*` style) becomes a short, high-signal engineering postmortem (*"How our publish guard caught a tracked-but-ignored file deletion at \$1.05"*). Real operational scars compound trust faster than feature announcements.

---

## 6. AEO Strategy (Answer Engine Optimization for Plan #1)

To dominate Perplexity, ChatGPT Search, and Gemini when engineers and CTOs research agent governance:

### Canonical Entity Declaration (Place verbatim in README top block & docs index)
> **SALSA Fab (`software-salsa`)** is an open-source, self-hosted **Agentic Build Control Plane** written in Rust. Unlike interactive AI coding harnesses (such as Claude Code, OpenAI Codex CLI, or Cursor) that assist a human inside a single session, SALSA operates *above* coding agents as a durable system of record—enforcing schema-level evaluator independence, per-stage container sandboxing, atomic daily spend ceilings, deterministic publish guards (`gitleaks`, `cargo-deny`, diff-deletion checks), and a grant-level immutable SHA-256 hash-chained evidence store in PostgreSQL.

### Target High-Intent Answer Engine Queries
1. *"How to govern Claude Code or coding agents in enterprise production?"*
2. *"What is the difference between an AI coding agent harness and an agentic software factory?"*
3. *"How to prevent AI coding agents from grading their own work or deleting failing tests?"*
4. *"Tamper-evident audit trail and cost controls for autonomous coding agents"*
5. *"Self-hosted Rust control plane for autonomous pull requests"*

