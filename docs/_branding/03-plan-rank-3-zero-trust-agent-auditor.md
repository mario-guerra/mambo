# Plan #3: The Zero-Trust Agentic Ledger

**Rank:** #3 (High-ACV Regulated Enterprise & Security/FinOps Wedge)  
**Category Definition:** AI Code Provenance, FinOps & Cryptographic Assurance Plane  
**Core Positioning Line:** *"Ask your coding agent harness for its incident ledger. You can't—because a chat transcript is not an audit trail."*  
**Secondary Hook:** *"An enterprise's blocker to agentic development was never 'can the model write code.' It is: Who approved this? What did it cost? What did it touch? How do I audit it? How do I turn it off?"* (`docs/positioning-notes.md`)

---

## Why This Plan Ranks #3

This plan goes straight at the **highest-budget pain in enterprise software today**: CISO, Compliance, and FinOps teams blocking autonomous coding agents in regulated industries (Fintech, Defense, Healthcare, Critical Infrastructure).
- **Why it is Gold:** Your architecture already has controls that 99% of VC-backed agent startups lack—grant-level immutable Postgres evidence (`factory_writer` denied `UPDATE`/`DELETE`), three-way digest binding (`SALSA-2-08`), atomic daily spend reservation ledgers (`SALSA-3-04`), active installation-token revocation (`ADR-0004`), and deterministic secret/advisory publish guards (`SALSA-3-02`).
- **Why it ranks #3 (and not #1) today:** Pure compliance and security buyers will immediately inspect your [Production-Readiness Audit](file:///Users/mariog/Work/worktree/branding/docs/audit/audit-report-2026-11-29.md) and [Enterprise Gap Ledger](file:///Users/mariog/Work/worktree/branding/docs/enterprise-gap-ledger.md) and demand the deferred Tier-3 controls—specifically **OIDC/IdP cryptographic identity** (`ledger #25`, replacing asserted CLI strings), **PII/PHI intake scrubbing** (`ledger #26`), **per-team scoped budgets** (`ledger #29`), and **hypervisor VM isolation for Plane B** (`ledger #4, #19`). Plan #1 builds momentum with Staff Engineers *while* W4 and Phase 4 close those remaining enterprise rows; Plan #3 becomes your primary enterprise expansion playbook the day W4 and OIDC land.

---

## 1. The Problem: The Unauditable AI Supply Chain

### The Primary Pain Point
In regulated enterprises, every line of human-written code passes through a hardened software supply chain: authenticated developer identity, branch protection, separation of duties (author ≠ reviewer), deterministic SAST/SCA scans, and immutable change-management logs (SOC 2, ISO 27001, PCI-DSS, FedRAMP).

**AI coding harnesses bypass the entire chain inside the developer's laptop:**
- **Shadow AI Codegen:** A developer pastes proprietary context into a harness, accepts a 1,500-line generated diff, and opens a PR under their own human identity. The audit log shows no record that a probabilistic model wrote the code.
- **No Separation of Duties Inside the Agent Loop:** Even when teams run automated PR bots, the same vendor model plans, writes, and "reviews" the change—violating the fundamental audit principle that an actor cannot certify its own work.
- **Unbounded Financial & Operational Blast Radius:** Finance discovers runaway agent spend when the monthly invoice arrives. Security has no single kill switch to halt in-flight agent runs across the engineering org.

### Why It Must Be Solved Now
Auditors, CISOs, and EU AI Act / SOC 2 assessors are beginning to ask a single lethal question: **"Show me the provenance, reviewer independence, and cost attribution of every AI-authored commit in production."** Organizations without a cryptographic evidence envelope for agentic changes face a binary choice: ban autonomous agents, or deploy a zero-trust assurance plane around them.

---

## 2. The Solution: Unique Value Proposition & Messaging Pillars

### Unique Value Proposition (UVP)
**ATTESTA** (*or **SALSA Assurance***, see §4) is a self-hosted **Zero-Trust Agentic Assurance Plane** that sits between work intake and your Git repositories. It enforces cryptographic provenance (three-way SHA-256 digest binding across approved plan, executed result tree, and published commit), schema-enforced separation of duties across distinct model providers, zero-standing-credential sandboxes, atomic pre-execution spend reservations, and an append-only hash-chained Postgres audit ledger.

### The Five Enterprise Pillar Questions (Direct Mapping from `positioning-notes.md`)

| The Enterprise Blocker Question | Why Agent Harnesses Fail | Our Verified Architectural Answer |
|---|---|---|
| **1. "Who approved this?"** | Asserted in chat; the model grades its own output; or the bot holds standing merge permissions. | **Digest-Bound Human & Policy Verdicts (`SALSA-2-05`, `SALSA-2-08`, `SALSA-2-06`):** Approvals are state-machine records bound to the exact `sha256` digest of the plan artifact. Evaluators (`critique`, `happy-gate`, `review`) are schema-forced onto disjoint models (`stage-contract.v0`). The GitHub App holds zero merge bypass (`ADR-0004`). |
| **2. "What did it cost?"** | Post-hoc API dashboard or surprise end-of-month invoice. | **Atomic Pre-Admission Spend Reservation (`SALSA-3-04`, `ADR-0006`):** Every model call routes through the metered gateway with exact input accounting, output clamping, per-request caps (\$5/\$15), and a durable UTC-day Postgres ceiling (`model_gateway_daily_spend`) tested at 64-way concurrency. |
| **3. "What did it touch?"** | Unconstrained local filesystem access and ambient developer SSH/PAT credentials. | **Ephemeral Pinned Containers & Scoped Token Revocation (`SALSA-2-09`, `ADR-0004`, `ADR-0005`):** Each stage runs in an ephemeral Linux container pinned by image manifest digest behind a per-stage Squid domain allowlist. GitHub installation tokens are minted for a single repo and actively revoked at stage end; failed revocation is a typed security event on the evidence chain. |
| **4. "How do I audit it?"** | Mutable log files or ephemeral terminal transcripts. | **Grant-Immutable SHA-256 Hash Chain + Three-Way Consistency (`ADR-0007`, `SALSA-2-01`):** `factory_writer` physically cannot `UPDATE` or `DELETE` rows in `evidence_records` (verified by live probe and conformance suite). `salsa verify-chain` validates the gapless SHA-256 chain; `salsa check consistency` joins evidence ↔ OTel spans ↔ attribution ↔ CAS result trees. |
| **5. "How do I turn it off?"** | Hunt down developer laptops or revoke a shared org API key. | **Audited Kill Switch & Durable Admission Ledger (`SALSA-3-03`, `SALSA-3-12`):** `salsa kill <request-id>` or `salsa kill --all` immediately fences Restate workflows, destroys active sandboxes, and writes a signed kill evidence record to the chain. |

---

## 3. Target Personas & Tailored Hooks

| Persona | Role & Worldview | Primary Pain | The Hook (First Sentence) | Proof Point That Closes Them |
|---|---|---|---|---|
| **1. The CISO / Head of AppSec** *(Primary Gatekeeper)* | Responsible for supply-chain integrity (SLSA/SOC 2) and preventing secret leakage or unauthorized prod changes. | Cannot allow coding agents on production repos without tamper-evident provenance and least-privilege isolation. | *"Treat every AI coding run like an untrusted third-party contractor: ephemeral container, allowlisted egress, revoked tokens, deterministic gitleaks/cargo-deny gates, and a hash-chained audit record."* | **Live `psql` Permission Denial + Revocation Receipt (`SF-1-19` & `SALSA-2-15`):** `UPDATE evidence_records` fails at the Postgres grant level; `SALSA-2-15` exit report shows exact credential mint ID `01a21ed6…` and its UTC revocation timestamp. |
| **2. The VP of Infrastructure / AI FinOps Lead** *(Budget Owner)* | Watching LLM spend spike unpredictably as autonomous agent loops multiply across teams. | Runaway retry loops; inability to attribute model spend to accepted vs. abandoned engineering outcomes. | *"Never pay for an ungrounded prompt. We lint tickets at \$0.00, fail closed on missing context at \$0.00, and enforce a hard daily dollar ceiling in Postgres before any token is spent."* | **The `SALSA-3-04` Concurrency Proof & Attribution Table:** 64 concurrent tasks racing against the daily ceiling in Postgres—zero overspend, typed `BudgetStop::DailyCeilingReached` recorded on-chain. |
| **3. The Staff Security / Compliance Architect** *(Technical Evaluator)* | Designs SDLC controls and change-management automation (OPA, Sigstore, SLSA, GitHub Rulesets). | Skeptical of "AI safety" marketing; wants deterministic schemas, threat models, and honest residual-risk disclosure. | *"We don't claim magic prompt scanners. Read our 34-row Enterprise Gap Ledger and our structural injection defense model."* | **`docs/reports/phase-3/injection-defense-model.md` + `contracts/tests/` (76 AJV schema invariant tests):** Shows machine-enforced invariants, not prompt wishes. |

---

## 4. Brand Architecture & Visual Identity

### Naming Recommendation for Plan #3: `ATTESTA` / `CHAINLOCK` (or `SALSA Assurance`)
If you target regulated enterprise security and FinOps as your primary wedge, the name must radiate **cryptographic finality and audit precision**:
- **Primary Rename Option: `ATTESTA` (or `CHAINLOCK` / `SIGNET`)**
  - Echoes software supply-chain attestation (SLSA, in-toto, Sigstore) while going deeper: attesting not just the binary build, but the *entire probabilistic reasoning and verification chain* that authored the source diff.
- **Continuity Option: `SALSA Assurance`**
  - Explicitly bridges the acronym to the widely recognized **SLSA** (*Supply-chain Levels for Software Artifacts*, pronounced *"salsa"*) framework!
  - **The SLSA → SALSA Hook:** *"Google's SLSA ('salsa') secures how source code becomes a binary artifact. Our SALSA secures how human intent becomes source code."* (Note: this turns the phonetic overlap with Google's SLSA supply-chain standard into an intentional, high-IQ security narrative—provided you state clearly that SALSA is an independent open-source project complementing SLSA at the pre-commit/PR layer.)

### Visual Identity ("Forensic Cryptographic Ledger")
- **Aesthetic Vibe:** Certificate Transparency logs + Cloudflare Radar + Linear's precision tables + aerospace pre-flight checklists.
- **Color Palette (Vault Slate & Attestation Cyan):**
  - `Ledger Obsidian` (Background): `#090B0E`
  - `Audit Panel` (Surface): `#10141A`
  - `Attestation Cyan` (Primary Accent — Cryptographic Binding): `#06B6D4`
  - `Verified Seal Green` (`verify-chain: clean`): `#10B981`
  - `Quarantine Red` (Policy Refusal / Secret Guard Block): `#F43F5E`
  - `Titanium White` (Primary Text): `#F9FAFB`
- **Typography:**
  - **UI & Technical Prose:** `IBM Plex Sans` (carries deep institutional and systems-engineering heritage).
  - **Hashes, Ledger Tables & Envelopes:** `IBM Plex Mono`.
- **Signature Visual Motif:** **The Three-Way Digest Binding Triangle (`SALSA-2-08`)** — visually connecting `Approved Plan SHA-256` ↔ `Verified Result-Tree SHA-256` ↔ `Published Commit SHA & Evidence Sequence #`.

---

## 5. Launch Plan (Pre-Launch → Launch → Post-Launch Growth Loops)

### Phase A: Pre-Launch (The Benchmark & Compliance Kit)
1. **Publish the "Agentic SDLC Production-Readiness Standard (v1.0)":**
   - Package `docs/audit/audit_criteria.md` (the 3-tier, 39-control audit matrix covering Sandbox Isolation, Egress Control, Spend Caps, Kill Switches, Credential Hygiene, Evaluator Independence, and Tamper-Evident Audit Trails) as a vendor-neutral assessment framework.
2. **Release SALSA's Self-Audit & Remediation Ledger as the Reference Implementation:**
   - Show the exact before-and-after from `audit-report-2026-11-29.md` and `remediation-plan-2026-11-29.md`, proving how W0 closed Tier-1 gaps with verifiable unit tests and evidence sequence IDs.
3. **Design Partner Recruitment (3 Regulated Engineering Teams):**
   - Offer 3 security-conscious engineering teams a guided single-tenant deployment (`ADR-0010`) to co-design the Phase 4 enterprise upgrades (`ledger #25` OIDC/IdP integration, `ledger #26` PII intake scrubber, `ledger #10` external WORM hash-chain anchoring).

### Phase B: Launch Week (Channels & Sequencing)
1. **Flagship Essay:** *"Ask Your Coding Agent Harness for Its Incident Ledger: Why Enterprise AI Needs a Zero-Trust Control Plane."*
2. **Security & Platform Engineering Channels:**
   - Publish deep-dive technical breakdowns on **AppSec / DevSecOps / Cloud Security** forums (tl;dr sec newsletter pitch, CNCF / Supply Chain Security communities, FinOps Foundation discussions, Hacker News).
3. **Live Forensic Demo ("Attacking the Factory"):**
   - Demonstrate four live failure/attack scenarios against the running stack and show the exact terminal + Postgres evidence output:
     1. A diff containing a synthetic credential → blocked fail-closed at publish admission by `gitleaks` (`SALSA-3-02`), zero tokens minted.
     2. A diff that deletes an existing test or tracked-but-ignored file → blocked fail-closed by deterministic tree guards (`SALSA-3-05`).
     3. 64 concurrent requests exceeding the \$50 daily ceiling → blocked atomically by `model_gateway_daily_spend` (`SALSA-3-04`).
     4. A rogue DB writer attempting `UPDATE evidence_records` → denied by PostgreSQL role grants (`SF-1-19`).

### Phase C: Post-Launch Growth Loops
1. **The CISO Mandate Loop ("No Agent Without an Evidence Comment"):**
   - Security teams add a simple GitHub check/policy: any PR labeled or authored by an automated agent must carry a verifiable `evidence-envelope.v2` comment and a passing `salsa verify-chain` digest.
2. **The SLSA + SALSA End-to-End Provenance Story:**
   - Position SALSA's `evidence-envelope` (Intent → Source Diff provenance) alongside SLSA/Sigstore (Source → Binary provenance) in supply-chain security talks and conference CFPs (KubeCon, BlackHat/BSides, QCon, RustConf).

---

## 6. AEO Strategy (Answer Engine Optimization for Plan #3)

### Canonical Entity Declaration
> **SALSA Assurance (`software-salsa`)** is a self-hosted, zero-trust governance and provenance control plane for autonomous coding agents. Built in Rust with PostgreSQL and Restate, it solves the five enterprise blockers to agentic software development—*approval attribution, hard spend ceilings, sandboxed blast radius, tamper-evident auditing, and emergency kill switches*—by recording every stage verdict, model cost, and three-way artifact digest in an insert-only SHA-256 hash-chained evidence store.

### Target High-Intent Answer Engine Queries
1. *"Enterprise security controls and audit checklist for AI coding agents"*
2. *"How to enforce daily spend caps and kill switches on autonomous LLM agents"*
3. *"Cryptographic provenance and tamper-evident audit trail for AI-generated code"*
4. *"How to prevent AI coding agents from leaking secrets or deleting tests in pull requests"*
5. *"SLSA for AI code generation intent to pull request provenance"*

