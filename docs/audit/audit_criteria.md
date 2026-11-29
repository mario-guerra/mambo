This list is a comprehensive production-readiness checklist for autonomous engineering pipelines. While it was framed as a critique of weekend prototypes, it maps cleanly to enterprise engineering domains.

To make this actionable for auditing an existing build, the ~115 requirements organize cleanly into **9 operational categories**—moving from how work enters the system, through execution and security, to how the factory itself is maintained and governed.

### 1. Intake, Triage & Specification (Input Quality)

*Garbage in, garbage out. These controls ensure agents never guess requirements or trigger accidentally.*

* **Ticket & Spec Readiness:**
* Self-contained tickets with explicit I/O contracts and edge cases.
* Testable acceptance criteria on every ticket, remaining attached through code review.
* A written spec approved by a human before code is written.
* A build plan detailing architecture, data changes, and contracts upfront.
* A sanity check confirming the spec, plan, and task list agree.
* Large tickets broken down into single-run chunks.


* **Routing & Trigger Hygiene:**
* A triage gate bouncing vague tickets back to humans before the agent guesses.
* A mechanism to route open questions to humans instead of letting the model improvise.
* An allowlist of permitted ticket types and a strict blocklist of off-limits tasks.
* Idempotent triggers (dragging a ticket to "Ready" and back won't fire duplicate runs).
* Webhook signature verification to block unauthorized external triggers.
* A fallback poller to catch tickets when webhooks silently drop.



### 2. Context & Environment Readiness (Agent Grounding)

*How the codebase and local environment are prepared so the agent has what it needs without context bloat.*

* **Repository Hygiene:**
* A repo that builds cleanly from a fresh checkout with zero local laptop state.
* Deterministic setup steps an agent can run without asking for help on Slack.


* **Context Management:**
* Documented Architecture Decision Records (ADRs) so the agent stops relitigating past choices.
* Written domain rules accessible to the agent.
* A queryable code map (AST/dependency graph) so the agent knows what calls the code it modifies.
* Context slicing: passing only the relevant slice of the repo rather than stuffing the whole codebase into prompts.



### 3. Execution Sandboxes & Blast-Radius Controls

*Isolating the runtime environment so a rogue or looping agent cannot damage infrastructure, data, or budgets.*

* **Sandbox Isolation:**
* Ephemeral, fresh sandboxes per task, destroyed immediately upon completion.
* Preloaded dependencies to avoid burning 10 minutes on `npm install` per run.
* Database isolation so parallel sandboxes do not collide on a shared test DB.
* Seeded synthetic test data in sandboxes (zero production data copied over).
* Outbound network allowlists to prevent downloading arbitrary packages.


* **Permissions & Circuit Breakers:**
* Zero long-lived credentials inside the sandbox.
* Write access locked strictly to a single working branch (no pushes to `main`).
* Zero merge permissions anywhere in the factory.
* Retry caps (bouncing stuck tickets back to the board instead of looping overnight).
* Caps on CI runs per ticket.
* Hard execution timeouts per run.
* Hard spend caps per run and per day.
* An immediate global kill switch for all active runs, plus the ability to kill a run directly from the ticket.
* A dry-run mode that executes the workflow without posting external side effects.



### 4. LLM Gateway, Routing & FinOps

*Centralizing model access for reliability, vendor independence, and cost predictability.*

* **Gateway Architecture:**
* A single centralized gateway for all model calls (direct vendor SDK calls are treated as bugs).
* Provider API keys isolated strictly inside the gateway.
* Scoped internal keys per team, service, and agent with isolated budgets.
* Rate limiting so one noisy repo cannot starve others.


* **Model Lifecycle & Resilience:**
* Model names stored in configuration, not hardcoded (swapping models requires no code deploy).
* Automated fallback providers for primary vendor outages.
* A migration playbook for vendor model deprecations.


* **Cost Management:**
* Same-day spend alerts before the monthly invoice arrives.
* Unit economics tracking: cost tracked per *merged PR*, not just raw token counts.



### 5. Security, Compliance & Supply Chain

*Preventing data leaks, prompt injections, and compromised dependencies.*

* **Data Privacy & Secrets:**
* PII/PHI scrubbing on tickets and comments before the agent reads them.
* Signed BAAs with model providers before touching regulated/patient data.
* Data residency enforcement (code/data staying in your cloud if required by contracts).
* Secret scrubbing across prompts, traces, and PR comments.
* Code-level blocks preventing the agent from reading `.env` or secret files.
* Automated secret scanning on every generated diff.


* **Attack Surface & Access:**
* Prompt injection defenses on tickets, comments, and READMEs.
* Package verification checks to catch hallucinated packages and typosquats.
* Dependency vulnerability scanning on every PR.
* Protected file rules requiring human sign-off (CI configs, auth, DB migrations, factory settings).
* Least-privilege tokens for trackers, git hosts, and CI.
* Strict tenant isolation so client contexts never cross-pollinate.
* An incident response plan for leaked tracker/factory tokens.
* Complete audit trails (what was read, changed, and approved) to answer customer security questionnaires.



### 6. Verification, Quality Gates & Code Review

*Ensuring deterministic code checks—not LLM vibes—act as the final arbiter of quality.*

* **Deterministic Verification:**
* Linting, type-checking, and unit tests running as plain code before any LLM reviewer touches the diff.
* CI acting as the absolute source of truth (never trusting the agent's claim that "tests pass").
* Deterministic architectural/style rules written as unit-testable code rather than prompt instructions.
* Guards preventing the agent from deleting failing tests to make a build pass.
* Tests generated from the *acceptance criteria* (or written by QA), rather than the agent grading its own implementation.


* **AI & Human Review Workflow:**
* AI reviewers forced to quote exact line numbers, or the comment is dropped.
* A hard cap of ~5 comments per AI review, prioritized by security first and style last.
* Review memory so previously dismissed findings do not resurface on subsequent PRs.
* PR size limits (small enough for a human to review before lunch).
* Draft PRs opened by default.
* Tiered repo autonomy: earned via metrics, where a single revert drops the repo down a tier.
* Repo-level quality metrics: first-pass CI rate, merged-unchanged rate, and revert rate.



### 7. Evals & Observability

*Treating prompts like production software and maintaining full lineage across runs.*

* **Evaluation Pipeline:**
* Prompts version-controlled in git and peer-reviewed like production code.
* A curated "golden set" of historical tickets with known outcomes, written by internal engineers.
* Adversarial evals testing ugly edge cases (PHI in logs, committed `.env` files, delete-only diffs, prompt injections).
* Deployment gates that block prompt/model changes if a single eval case fails.
* A playbook for silent vendor model updates that degrade eval scores.


* **Tracing & State:**
* Full self-hosted traces of every model call (prompt, output, tokens, latency, cost) so source code never leaves your control.
* A prompt version stamped on every run for root-cause analysis.
* An unbroken lineage chain linking: `Session -> Branch -> Commit -> PR -> Ticket -> Epic`.
* Sanitized logs (zero secrets, tokens, or PII/PHI).
* Durable run state stored in a real database (not ephemeral agent memory) with checkpointing to resume crashed runs without double-billing.
* Queue backlog alerts firing before product managers ask why delivery stalled.
* Cycle time metrics derived directly from trace chains, rolled up by team/feature (no individual developer leaderboards).



### 8. Platform Architecture & Developer Experience (DX)

*Integrating cleanly into existing engineering workflows without vendor lock-in.*

* **Integration & UX:**
* Config-driven adapters for issue trackers, git hosts, and CI systems.
* Migration plans for upstream tracker API changes.
* Review comments posted directly in your existing PR tool (no separate dashboard).
* Existing CI/CD pipelines handling deployments to preserve release rules.


* **Local Tooling Governance:**
* Clear policies governing engineers' local AI tools (Cursor, Claude Code, Codex).
* Seat telemetry tracking usage without logging proprietary prompts or code.
* MDM (device management) enforced on every laptop with agent access to repos.


* **Ownership & Portability:**
* The factory running on infrastructure you own.
* A clear answer to *"Does our codebase still build and deploy cleanly if we stop paying the AI vendor tomorrow?"*



### 9. Factory Operations, Reliability & Human Governance

*Treating the factory itself as a tier-1 internal product backed by clear human accountability.*

* **Factory SDLC & SRE:**
* Factory infrastructure managed as Infrastructure-as-Code (IaC).
* Isolated `dev`, `staging`, and `prod` environments for the factory itself.
* Unit tests for factory orchestration logic (running without LLMs or databases) plus contract tests for every adapter.
* A deployment pipeline for the factory with the same rigor as your core product.
* Instant prompt rollbacks matching code rollback speed.
* An active on-call rotation for the factory, backed by runbooks (e.g., *"What to do when the factory opens 40 broken PRs overnight"*).
* Blameless postmortems that fix systemic factory flaws, not just the bad PR.
* Internal documentation and a changelog so engineers know when and why factory behavior changed.


* **Human Accountability & Sustainability:**
* Mandatory human sign-off on every single merge, every time.
* A reviewer rotation to prevent senior engineer burnout, tracked via weekly review-hour tallies.
* Clear ownership of the budget and cloud bill.
* All keys, repos, and vendor accounts registered under company ownership (not a prototype creator's personal account) with a bus factor > 1.
* **Explicit Human Roles:** Retaining domain experts to write specs (PM), approve plans and review PRs (Senior Eng), define off-limits boundaries (Tech Lead), guard system cohesion (Architect), author grading tests (QA), operate infrastructure (Platform/AI Eng), manage audits/budgets (Security/EM), and handle 3 a.m. incidents (On-call).



---

### How to Use This for Your Audit

If you are auditing an active project, avoid trying to implement all 9 categories at once. Score your current build against these three maturity tiers to prioritize gaps:

1. **Tier 1: Safe to Turn On (Preventing Catastrophe)** — Focus on **Categories 3, 5, and 6**. Before allowing a single automated PR on a real repo, verify sandbox isolation, branch/merge locks, spend caps, secret scanning, and deterministic CI checks.
2. **Tier 2: Reliable & Repeatable (Preventing Noise)** — Focus on **Categories 1, 2, and 7**. Once it is safe, reduce wasted runs and reviewer fatigue by tightening ticket triage gates, context slicing, PR size limits, and golden-set evals.
3. **Tier 3: Production Scale (Preventing Burnout & Lock-in)** — Focus on **Categories 4, 8, and 9**. As adoption grows across teams, centralize the LLM gateway, establish reviewer rotations, and formalize the factory's own CI/CD and on-call runbooks.