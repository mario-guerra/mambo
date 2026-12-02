# The Crucible — Discarding Silver & Rubies to Find Gold & Diamonds

**Purpose:** Document the wide exploration of brand identities, names, and GTM motions—and show the exact first-principles criteria that killed the "silver" (safe, mediocre) and "rubies" (flashy, misguided) to leave only the "gold and diamonds."

---

## 1. The Five First-Principles Filtration Gates

Every naming, branding, and GTM candidate was tested against five binary gates derived from the codebase and `ADR-0010`:

1. **Gate 1 — Category Truth (Harness Consumer, Not Harness Competitor):** Does it make clear that we *consume* coding agents (Claude Code, Codex, headless CLI agents) inside a governed control plane, rather than competing as yet another coding assistant?
2. **Gate 2 — AEO & Ecosystem Uniqueness:** In Rust, DevOps, and AI search (Perplexity, ChatGPT, Gemini), is the entity unambiguous? Does it avoid colliding with major existing Rust crates or overloaded computing terms?
3. **Gate 3 — Cleanroom Gravitas:** Would a Staff Platform Engineer or CISO feel comfortable putting this name on an architecture diagram presented to an audit committee?
4. **Gate 4 — CLI Reflex (`<3–5 chars>`):** Does the binary name feel crisp, mechanical, and authoritative when typed (`<bin> verify-chain`, `<bin> evidence <id> --verify`, `<bin> kill --all`)?
5. **Gate 5 — Metaphor Load-Bearing Capacity:** Does the brand metaphor map 1:1 to real architectural mechanisms (hash-chained evidence, risk tiers `T0`–`T3`, `.lockedfiles`, daily spend ceiling, evaluator independence)?

---

## 2. Naming & Brand Identity Crucible (18 Candidates Evaluated)

### ❌ Discarded "Rubies" (Flashy, Clever, or Seductive — Fatal Flaws Under Scrutiny)

| Candidate Name & Concept | Why It Looked Tempting ("Ruby") | Why It Was Killed (The Fatal Defect) |
|---|---|---|
| **1. SALSA (with Spicy / Taco / Kitchen Branding)** | Playful contrast to dry enterprise tools; matches the current acronym (*Software Assembly Line with Supervised Autonomy*); memorable. | **Tonal suicide.** Your strongest differentiator is forensic, fail-closed engineering discipline (`factory_writer` insert-only grants, SHA-256 hash chains, T3 freezes). Cartoon peppers or "spicy code" puns trivialize a zero-trust control plane and alienate platform/security buyers immediately. |
| **2. SALSA (bare unmodified entity in Rust)** | Zero rename cost (`SALSA-2-00` already landed). | **Direct Rust collision (Verified).** `salsa-rs/salsa` (6k+ stars, foundational crate powering `rust-analyzer` and Ruff/ty) owns the token `"salsa"` in the Rust entity graph. Answer engines asked about *"Rust SALSA"* return incremental computation. If `SALSA` is kept, it *must* be disambiguated (`SALSA Fab` / `software-salsa`). |
| **3. FAB (`software-fab` / `fab` CLI)** | Direct semiconductor fabrication metaphor (`ADR-0005`, `README.md`); crisp 3-letter CLI (`fab verify-chain`). | **Already abandoned in `SALSA-2-00`, and collides with Python `Fabric` (`fab` CLI) + Facebook Ads/Build tools.** Too generic in search without a modifier. |
| **4. OVERSEER / PANOPTICON / WARDEN** | Signals strict supervision, prison-grade containment, and kill-switch authority. | **Dystopian optics.** Developers hate surveillance branding. Framing an engineering productivity platform as a prison guard triggers immediate cultural rejection from the Staff Engineers you need as bottom-up champions. |
| **5. AUTONOMY / AUTOFORGE / DEVZERO** | Sounds futuristic; rides the "autonomous software engineer" VC hype wave. | **Lies about the thesis (and collides with DevZero).** Your thesis is *supervised* autonomy where autonomy is a policy outcome (`risk-tiers.v0`), not magic full-auto vibe coding. Hype names lump you in with Devin clones. |
| **6. PROMETHEUS / VULCAN / DAEDALUS** | Classic mythological forge imagery; sounds epic. | **Zero AEO signal + fatal collisions** (Prometheus is the monitoring standard you literally bundle in `infra/compose/`). Mythological names tell an answer engine nothing about what the software does. |
| **7. GAVEL / VERDICT / TRIBUNAL** | Highlights the adversarial critique, happy-gate, and human-verdict escalation workflow. | **Over-indexes on legalism.** Makes the tool sound like a static linter or legal compliance checklist rather than a durable build pipeline that ships real branches and draft PRs. |

### ❌ Discarded "Silver" (Solid, Functional, Descriptive — Too Generic or Derivative)

| Candidate Name & Concept | Why It Worked ("Silver") | Why It Was Discarded |
|---|---|---|
| **8. AGENTCI / AGENTIC-CI** | Immediately communicates the "CI for coding agents" analogy from `positioning-notes.md`. | **Derivative and small.** Ties your ceiling to legacy CI pipelines; sounds like a GitHub Action wrapper rather than a durable orchestration and evidence system of record. |
| **9. GUARDRAIL / RAILYARD** | Clear safety positioning; easy to understand. | **Category confusion.** "Guardrails" is an established sub-category owned by LLM output-filtering libraries (Guardrails AI, NeMo Guardrails). SALSA explicitly rejects scanner-based prompt filtering (`SALSA-3-07`) in favor of structural isolation and adversarial stage gates. |
| **10. HARNESS-OS / SUPERHARNESS** | Directly addresses the "Why not Claude Code?" question. | **Violates Gate 1.** Calling yourself a "super-harness" concedes the frame that you are a harness with extra steps. You are the factory that *consumes* harnesses. |
| **11. RATCHET (`ratchet` CLI)** | Names the coolest policy mechanism in `docs/policies/risk-tiers.md` (the autonomy ratchet). | **Too narrow.** The ratchet isn't active until `n > 1` and ≥30 trailing outcomes (`risk-tiers.md` n=1 honesty bound). Naming the whole factory after a Phase 4+ feature violates the rule against leading with unexercised roadmap claims. |
| **12. ENVELOPE (`env` / `evl` CLI)** | Names the core architectural primitive (`request-envelope`, `evidence-envelope`). | **CLI collision (`env` is POSIX standard) and dry plumbing tone.** Envelopes are the medium, not the machine. |
| **13. RESTATE-FAB / RUSTFAB** | Accurate implementation description. | **Exposes internal implementation details as brand identity.** As `enterprise-gap-ledger.md` #1 notes, Restate is replaceable by Temporal at enterprise scale. Never name the product after an underlying library. |
| **14. SOLO-2 / SOLO-ENGINE** | Preserves direct continuity with `SOLO Protocol`. | **Explicitly rejected by `reference-architecture.md` Amendment A2:** *"SOLO (single-operator loop orchestration) described the protocol's single-operator origins; the factory model it grew into no longer fits that name."* |
| **15. FOUNDRY / ANVIL** | Classic industrial software factory names. | **Saturated namespace.** Palantir Foundry, Foundry ( paradigm for Ethereum/Rust `forge`), and Anvil are heavily occupied by massive developer tools. |

---

### 💎 The Survivors: "Gold & Diamonds" (Incorporated into the Top 3 Plans)

| Survivor | CLI / Namespace | Where Used | Why It Is Gold / Diamond |
|---|---|---|---|
| **Option A1: LOTLINE** *(or **KILN**)*<br>*(If open to one final 30-min mechanical rename)* | CLI: `lot` (`lot verify-chain`, `lot evidence`, `lot kill --all`)<br>Domain: `lotline.dev` | **Plan #1 (Variant A)** | **Diamond for Cleanroom & AEO.** In semiconductor manufacturing, a **lot** is the unit of wafer traceability through every fabrication step—matching your README's opening paragraph (*"built on lot traceability (hash-chained evidence per request)"*). Zero Rust crate collision, 3-keystroke CLI (`lot`), unmistakable industrial gravitas. |
| **Option A2: SALSA Fab (`software-salsa`)**<br>*(Zero-code-churn entity disambiguation)* | CLI: `salsa`<br>Entity: **SALSA Fab** (*Software Assembly Line with Supervised Autonomy*) | **Plan #1 (Variant B) & Plan #2** | **Gold for Continuity + Lineage.** Keeps 100% of `SALSA-2-00` code/env/telemetry intact, pairs with the **SOLO Protocol** (*SOLO → SALSA*), and eliminates the `salsa-rs` AEO collision by always pairing the acronym with **"Fab"** or **"Software Assembly Line"** in titles and entity definitions, backed by strict semiconductor-cleanroom visual restraint. |
| **Option B: ATTESTA / SALSA Assurance** | CLI: `salsa` (or `attest`)<br>Entity: **SALSA Assurance Control Plane** | **Plan #3** | **Gold for Regulated Enterprise.** Foregrounds cryptographic attestation, three-way digest binding (`SALSA-2-08`), and tamper-evident audit chains for CISO/Compliance buyers. |

---

## 3. GTM Motion Crucible (9 Motions Evaluated, 6 Killed)

| GTM Motion | Verdict | Why Killed or Promoted |
|---|---|---|
| **1. Hosted Multi-Tenant SaaS Waitlist ("Sign up for SALSA Cloud")** | ❌ **KILLED** | **Directly violates `ADR-0010` Decision 1:** *"Hosted multi-tenant SALSA is explicitly out of scope: the trust model — evidence chain, spend ceilings, locked files, fail-closed gates — is meaningful only when the operator owns the stores and credentials."* |
| **2. "Look How Fast It Writes Code" Benchmark Demo** | ❌ **KILLED** | **Plays on the harness's home turf.** A raw coding agent with zero gates will always produce a diff faster and cheaper than a multi-stage adversarial pipeline with independent critique and sandboxed `cargo test`. Competing on raw speed hides your entire value proposition. |
| **3. Conversational Chat Bot Front-Door ("Chat with your Factory")** | ❌ **KILLED** | **Explicitly cut in Phase 3 (`SCOPE.md` W5).** Chat hides contracts. Your thesis is structured, linted ticket contracts (`salsa ticket lint`, `SALSA-3-10`) and exception-based supervision. |
| **4. Prompt-Scanner / AI Firewall Security Pitch** | ❌ **KILLED** | **Violates `SALSA-3-07` (`injection-defense-model.md`).** Heuristic prompt scanners produce false confidence. Your security story is structural: independent reviewer models, deterministic tree/diff guards (`SALSA-3-05`), gitleaks/cargo-deny at publish admission (`SALSA-3-02`), and human merge gates. |
| **5. Full Auto-Merge "Zero-Human Software Company" Pitch** | ❌ **KILLED** | **Dishonest against `risk-tiers.md` and `SCOPE.md`.** Auto-merge is explicitly off in Phases 1–3, and the `n=1` honesty bound disables T2+ auto-proceed while a single operator grades their own homework. Radical honesty is your moat; never fake full autonomy. |
| **6. Generic Open-Source DevTool Launch ("Star us on GitHub!")** | ❌ **KILLED** | **Attracts tourists, not operators.** Without a crisp problem wedge ("Why not just use Claude Code?") and the 5-minute zero-GitHub local golden path (`ADR-0010`), a generic Show HN post gets drowned in AI noise. |
| **7. "Proof-by-Incident" Cleanroom Control Plane (Local Golden Path → Platform Governance)** | 💎 **PROMOTED → PLAN #1** | Combines frictionless bottom-up evaluation (`clone → 1 key → compose up → local branch`) with undeniable forensic proof (`positioning-notes.md` incident ledger) and clear enterprise platform answers. |
| **8. "SOLO → SALSA" Practitioner Methodology Movement** | 🥇 **PROMOTED → PLAN #2** | Leverages Mario Guerra's existing `SOLO Protocol` authority to convert senior engineers from manual slash-command orchestration to automated, exception-supervised assembly lines. |
| **9. "Five Enterprise Blockers" CISO / FinOps Governance Gate** | 🥈 **PROMOTED → PLAN #3** | Targets the exact reasons enterprise platform teams block agent adoption (*Who approved this? What did it cost? What did it touch? How do I audit it? How do I turn it off?*). |

