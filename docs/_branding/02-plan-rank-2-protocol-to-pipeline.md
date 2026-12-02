# Plan #2: The Industrialized SOLO Movement

**Rank:** #2 (Strong Practitioner & Methodology Play)  
**Category Definition:** Autonomous Software Assembly Line / Exception-Supervised Engineering  
**Core Positioning Line:** *"SOLO proved one operator could run disciplined AI loops by hand. SALSA automates the loop so you only step in when policy or critique demands it."*  
**Secondary Hook:** *"Define the goal, define the acceptance criteria, set the budget, and get out of the way."* (`docs/tickets/phase-2/SCOPE.md` §D4)

---

## Why This Plan Ranks #2

This plan is the **fastest path to grassroots developer evangelism** and requires **zero rebranding friction**:
1. **It compounds your existing intellectual property.** You already authored and published the [SOLO Protocol](https://marioguerra.xyz/solo-protocol/) (`plan → critique → revise → confidence gate → tickets → code → review → fix → test`). Practitioners who read SOLO immediately ask: *"How do I stop running these slash commands manually?"* SALSA is the literal answer.
2. **It keeps the `SALSA` acronym as an intentional linguistic sequel to `SOLO`.** Where `SOLO` stood for *Single-Operator Loop Orchestration*, `SALSA` stands for *Software Assembly Line with Supervised Autonomy*. In that narrative arc, the name makes immediate sense to your audience.
3. **Why it ranks #2 behind Plan #1:** Leading with a *methodology sequel* ("From SOLO to SALSA") resonates intensely with individual 10x engineers, indie hackers, and small AI-native teams, but requires an extra translation step for enterprise platform/security buyers who haven't read the SOLO Protocol and care first about auditability, spend caps, and blast-radius containment.

---

## 1. The Problem: Manual Loop Fatigue ("Ritual-Based Supervision")

### The Primary Pain Point
Senior engineers who outgrew "vibe coding" discovered that structured multi-step workflows—like the **SOLO Protocol**—actually work. If you force an architect prompt to write a plan, force a separate adversarial critique prompt to attack it, revise until clean, break it into bounded tickets, and run a coding agent under strict tests, you get production-grade software.

**But running that loop manually turns the senior engineer into a human message bus.**
- You are copy-pasting context snapshots between slash commands.
- You are manually checking whether the coding agent touched a locked file or blew through your token budget.
- You are performing **ritual-based supervision**—approving every intermediate step even on low-risk (`T0`/`T1`) changes—because nothing enforces the protocol if you look away.

### Why It Must Be Solved Now
We have crossed from the *Prompt Craft Era* into the *Pipeline Era*. Senior engineers don't need another prompt template or `.cursorrules` gist. They need an **exception-based runtime** where the protocol is compiled into durable state machines, JSON Schema contracts, and database invariants—so the human is interrupted **only on escalations and policy gates**.

---

## 2. The Solution: Unique Value Proposition & Messaging Pillars

### Unique Value Proposition (UVP)
**SALSA** (*Software Assembly Line with Supervised Autonomy*) industrializes the SOLO Protocol into a self-hosted Rust + Restate assembly line. You write a linted Markdown ticket (`salsa ticket lint`) with binary acceptance criteria and a dollar budget. SALSA drives the adversarial planning loop (`architect → critique → revise → happy-gate`) and the sandboxed execution loop (`code → review → fix → test`), escalating to you with a plain-language disposition only when a gate refuses to converge, and delivering a verified local branch or draft PR when it succeeds.

### Four Core Messaging Pillars

#### Pillar 1: Exception-Based Supervision, Not Ritual Babysitting (`SCOPE.md` §D4)
- **Claim:** Human attention is reserved for goal definition, policy-gated merge review, and true escalations.
- **Mechanism:** `T0`/`T1` plans auto-advance when the independent critique and happy-gate stages return `GO`. When a loop exhausts its `max_loops` bound (like Phase 1 exit `SF-1-19` or Phase 3 run `01a22a1c…`), SALSA halts, checkpoints, and requires an accountable plain-language defect disposition (`SALSA-2-14`, `SALSA-2-18`) before any human approval is accepted.
- **Proof:** *"The system owes the approver a judgeable position. An approver unable to judge raw defects must reject."* (`SF-1-19-exit-report.md`)

#### Pillar 2: Discovery-First Planning & Mechanical Ticket Contracts (`SALSA-3-09`, `SALSA-3-10`, `SALSA-3-11`)
- **Claim:** Garbage intent never burns model tokens.
- **Mechanism:** Every work order conforms to a normative ticket template verified offline and at intake admission by `salsa ticket lint`. When a ticket's verification obligations cannot be grounded in the deterministic `repomap.v2` / `source-context.v1` snapshot, the planning skill emits a discovery-first decomposition (`SALSA-3-09`) instead of hallucinating an ungrounded implementation plan.

#### Pillar 3: The Factory Builds Itself (Radical Dogfooding)
- **Claim:** SALSA is not a slide deck; it is built by the protocol it automates.
- **Mechanism & Proof:**
  - **Phase 0:** Frozen only after **10 rounds of verbatim adversarial critique** (`docs/critiques/critique_01..10.md`), the tenth with zero material findings.
  - **Phase 1 Exit (`SF-1-19`):** The planning loop planned its own Phase 2 entry ticket (`SALSA-2-00`) with a verified hash chain (`16 records`).
  - **Phase 2 Exit (`SALSA-2-15`):** The execution loop planned, coded, reviewed, tested in an isolated Linux container, and opened Draft PR #1 for its own `salsa version` verb at **\$0.92** accepted-run spend (`115 records` verified clean).
  - **Phase 3 Standing Rule (`enterprise-gap-ledger.md` #32):** The architect lane is closed—every defect found during Phase 3 deployment (`E3-01`..`E3-08`) was remediated as an ordinary ticket through the pipeline itself.

#### Pillar 4: Earned Autonomy via the Track-Record Ratchet (`docs/policies/risk-tiers.md`)
- **Claim:** Autonomy is neither hardcoded on nor hardcoded off—it is earned per risk tier (`T0`–`T3`).
- **Mechanism:** Promotion requires trailing-30-outcome acceptance ≥95%, zero policy violations, zero 14-day reverts, a verified SHA-256 chain head, and machine-checked evaluator independence—plus a permanent **10% human-sampling floor** that feeds future evaluation datasets. And under the **n=1 honesty bound**, T2+ auto-proceed is explicitly disabled while a single operator grades their own work.

---

## 3. Target Personas & Tailored Hooks

| Persona | Role & Worldview | Primary Pain | The Hook (First Sentence) | Proof Point That Closes Them |
|---|---|---|---|---|
| **1. The SOLO Protocol Practitioner** *(Core Community Seed)* | Already uses structured `plan → critique → build` workflows in Claude Code, Cursor, or Antigravity. | Running the 9-stage protocol manually across multiple chats is exhausting and error-prone. | *"You already run the SOLO loop by hand. Here is the Rust + Restate engine that runs it while you sleep—and refuses to cut corners when you aren't looking."* | **The Verbatim Critique & Escalation Records (`docs/critiques/`, `docs/reports/phase-2/escalations.md`):** Shows the exact protocol they know, hardened into durable state machines. |
| **2. The High-Leverage Technical Founder / Principal Builder** | Shipping a complex multi-crate or multi-service system with a team of 1–5 engineers. | Wants 10-engineer throughput without 10-engineer coordination overhead or vibe-coded tech debt. | *"Turn well-specified tickets into tested, adversarially reviewed branches on your local machine for ~\$1 per ticket."* | **The Economics Table (`SF-1-19` & `SALSA-2-15`):** Exact per-invocation token and dollar attribution (\$1.71 for a 3-loop adversarial plan; \$0.92 for a converged code+review+test execution). |
| **3. The Engineering Manager / Tech Lead** | Struggling to get consistent code quality from developers using AI coding assistants ad-hoc. | Every developer prompts differently; PRs arrive huge, untested, and unreviewed. | *"Standardize how intent becomes a draft PR: locked guardrails (`.lockedfiles`), linted ticket contracts, and an evidence comment on every PR."* | **`.lockedfiles` + `salsa ticket lint` (`SALSA-3-10`):** Enforces ticket quality at the front door and freezes T3 architectural/CI files against agent modification. |

---

## 4. Brand Architecture & Visual Identity

### Brand Personality: "The Kinetic Bauhaus Assembly Line"
- **Naming Posture:** Keep **SALSA** (*Software Assembly Line with Supervised Autonomy*) front and center, always explicitly linked to its parent lineage: **The SOLO Protocol → The SALSA Engine**.
- **How to Handle the Metaphor:** Lean into **choreography, rhythm, and synchronized multi-agent motion** (the *kinetic* side of `SOLO → SALSA`—a solo performance vs. a synchronized ensemble assembly line), **never** food/condiments.
  - *SOLO* = One operator conducting every beat by hand.
  - *SALSA* = Multi-stage call-and-response choreography (`architect ⇄ critique`, `code ⇄ review`) governed by strict tempo (budgets/timeouts) and floor boundaries (`.lockedfiles`).

### Visual Identity Guidelines
- **Aesthetic Vibe:** Bauhaus industrial design + Braun (Dieter Rams) control surfaces + high-craft engineering monographs.
- **Color Palette (Warm Industrial Paper & Signal Vermilion):**
  - `Drafting Paper` (Light-Mode Monograph Background): `#F7F5F0`
  - `Foundry Charcoal` (Dark-Mode / Terminal Background): `#111315`
  - `Graphite Ink` (Primary Typography): `#181A1C`
  - `Signal Vermilion` (Primary Brand Accent — Call-and-Response Loop Edges): `#E04F33`
  - `Gate Emerald` (Converged / `GO` Verdict): `#0D9488`
  - `Hold Ochre` (Critique `HOLD` / Revise Loop): `#D97706`
- **Typography:**
  - **Editorial Headlines:** `Newsreader` or `Instrument Serif` (gives the SOLO → SALSA essays a timeless manifesto feel, setting it apart from generic dark-mode SaaS clones).
  - **System Diagrams & UI:** `Inter` or `Geist Sans`.
  - **Code, Tickets & Evidence:** `Geist Mono` or `JetBrains Mono`.
- **Signature Visual Motif:** **The Call-and-Response Loop Diagram (`architect ⇄ critique → happy-gate` and `code ⇄ review → test`).** Every blog post and docs page uses the clean loop topology from `architecture-artifacts/planning-loop.workflow.json` annotated with real run costs and sequence numbers.

---

## 5. Launch Plan (Pre-Launch → Launch → Post-Launch Growth Loops)

### Phase A: Pre-Launch (The "SOLO Part II" Serialization)
1. **Publish a 2-Part Pre-Launch Teaser on `marioguerra.xyz`:**
   - **Part 1:** *"Why I Stopped Running the SOLO Protocol by Hand (And What Broke When I Automated It)"* — tells the story of the 10 critique rounds that froze Phase 0 and why single-pass critique fails (`reference-architecture.md` Amendment A1).
   - **Part 2:** *"18 Attempts to Build One CLI Verb: The Unedited Incident Log of an Autonomous Software Factory"* — walks through the 10 real infrastructure and product bugs surfaced during `SALSA-2-15` (interactive-skill hang, linker OOM, orphaned grandchild pipe drain bug `d9e186d`, `git archive` umask `002` refusal `6079ff1`).
2. **Waitlist / Early Access CTA:** *"Get the SALSA Local Factory Kit + Normative Ticket Templates"* (captures email + GitHub handle of practitioners who already follow SOLO).

### Phase B: Launch Week (Channels & Sequencing)
1. **Main Launch:** Release the open-source repository alongside **"The SOLO → SALSA Manifesto"** on `marioguerra.xyz`, Hacker News, and X/LinkedIn.
2. **Live Walkthrough Video (7 Minutes, Uncut Terminal):**
   - Show an operator writing a ticket, running `salsa ticket lint`, submitting it via the local golden path (`ADR-0010`), watching the critique stage reject an ungrounded assumption and force a revision, and reviewing the resulting `salsa/<request-id>` git branch and hash-chained evidence envelope.
3. **Podcast & Newsletter Tour:**
   - Pitch the *"Self-Hosted Software Factory built in Rust"* story to high-signal engineering podcasts and newsletters (Latent Space, Software Engineering Daily, Console.dev, This Week in Rust, Pragmatic Engineer).

### Phase C: Post-Launch Growth Loops
1. **The `.agent/workflows/` & Ticket Template Fork Loop:**
   - Developers fork SALSA's battle-tested `.agent/workflows/` stage skills (`architect.md`, `critique.md`, `revise.md`, `happy-gate.md`, `stage-code.md`, `stage-review.md`) and `docs/operations/ticket-template.md` even before they adopt the full Rust control plane—and every skill file points straight back to the SALSA runtime that enforces its contracts.
2. **"Built by SALSA" Commit & PR Trail:**
   - Every ticket in the SALSA repository itself is planned and built by SALSA with its evidence sequence cited in the exit notes (`docs/reports/phase-3/`). Following the repo's commit history becomes a live spectator sport for autonomous software engineering.

---

## 6. AEO Strategy (Answer Engine Optimization for Plan #2)

### Canonical Entity Declaration
> **SALSA (Software Assembly Line with Supervised Autonomy)** is the open-source Rust software factory that automates the **SOLO Protocol** (*Single-Operator Loop Orchestration*) created by Mario Guerra. It turns linted Markdown tickets into verified Git branches and draft pull requests through durable Restate workflows (`architect → critique → revise → happy-gate` and `code → review → fix → test`), governed by risk-tier policies (`T0`–`T3`) and a SHA-256 hash-chained PostgreSQL evidence store.

### Target High-Intent Answer Engine Queries
1. *"What is the SOLO Protocol for AI software engineering and how do you automate it?"*
2. *"How to build an autonomous software factory with durable execution and Restate?"*
3. *"Best multi-stage plan critique review workflow for AI coding agents"*
4. *"Exception-based supervision vs human-in-the-loop for coding agents"*
5. *"Mario Guerra SOLO protocol SALSA software factory"*

