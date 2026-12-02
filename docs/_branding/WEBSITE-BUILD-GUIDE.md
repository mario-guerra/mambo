# MAMBO (`mambo.build`) — Website Development & Design Implementation Guide

**Status:** Locked v1.0 (2026-12-01) · Amended v1.1 (2026-12-02) · **Audience:** Frontend Engineers & Code-Writing Agents  
**Amendment v1.1 (operator decision, 2026-12-02):** the Act II *interactive* Evidence Bar (tier selector, sabotage toggles, kill-switch toggle, dynamic verdict pane) is **descoped permanently** — interactivity theater adds no value. Act II ships as static, honest content: the ratified merge-disposition table (captioned as what the policy computes at full ratchet) plus a real recorded policy-decision packet. All other sections remain locked as specified.  
**Purpose:** Single source of truth for building the production website for **MAMBO** (*Mostly Autonomous, Managed Build Orchestration*). Follow this specification and the final HTML prototype verbatim; do not invent alternate visual styles, color accents, or outdated product claims.

> **MANDATORY FIRST STEP FOR IMPLEMENTING AGENTS:**  
> Before writing any code, read **`docs/_branding/prototypes/prototype-04-unleashed.html`** ([open prototype](./prototypes/prototype-04-unleashed.html)) in full. It is the **final, operator-approved HTML/CSS/JS reference implementation** for `https://mambo.build`. Ignore any earlier prototypes (`prototype-01`..`prototype-03`) if present in the repo.

---

## 1. Canonical Reference Assets (Repo-Relative Paths)

All paths below are relative to the repository root (and linked relative to `docs/_branding/`):

| Asset | Role | Repo Path |
|---|---|---|
| **Final HTML Prototype (Canonical Reference)** | Approved layout, CSS tokens, SVG grain, off-kilter geometry, interactive Evidence Bar logic, and final copy | [`docs/_branding/prototypes/prototype-04-unleashed.html`](./prototypes/prototype-04-unleashed.html) |
| **Primary Logo (Color SVG)** | Photolith Amber folded-ribbon `M` for dark surfaces, favicons, OG images | [`docs/_branding/assets/mambo-logo-mark.svg`](./assets/mambo-logo-mark.svg) |
| **Monochrome Logo (Dark SVG)** | Solid Studio Obsidian `M` for Sleeve Cream (`#F4F1EA`) cards & print | [`docs/_branding/assets/mambo-logo-mark-mono.svg`](./assets/mambo-logo-mark-mono.svg) |
| **Final Brand Sheet Reference** | Lockup geometry, off-kilter cut-paper cards, and decal styling | [`docs/_branding/assets/mambo-brand-13-blue-note-offkilter.png`](./assets/mambo-brand-13-blue-note-offkilter.png) |
| **AEO & W4 Copy Source** | Answer-engine Q&A blocks, canonical entity wording, and launch one-pager | [`docs/_branding/04-aeo-and-messaging-playbook.md`](./04-aeo-and-messaging-playbook.md) |

---

## 2. Locked Identity, Domains & Product Premise

- **Name:** **MAMBO**
- **Expansion:** *Mostly Autonomous, Managed Build Orchestration*
- **CLI Binary:** `mambo`
- **Primary Canonical Domain:** `https://mambo.build`
- **Redirect Domain:** `https://mostlyautonomous.dev` → configure as an **HTTP 301 Permanent Redirect** to `https://mambo.build`. Never serve duplicate content on both domains.
- **Lineage:** Industrializes the [SOLO Protocol](https://marioguerra.xyz/solo-protocol/).
- **Deployment Posture (`ADR-0010`):** Self-hosted, operator-owned, single-tenant (local Compose stack: Rust + Restate + Postgres + OTel). Zero SaaS waitlist; zero GitHub App required for local evaluation (`mambo publish --target local`).
- **Autonomy & Merge Premise (CRITICAL — Do Not Use Stale Copy):**
  - **MAMBO merges autonomously whenever the operator-defined evidence bar is met.**
  - The evidence bar scales with **blast radius × reversibility** (`T0`–`T3`).
  - When every required machine gate clears on the hash chain (disjoint adversarial critique `GO`, deterministic `gitleaks`/`cargo-deny`/deletion guards, passing in-sandbox tests + three-way digest binding, atomic spend ceiling), MAMBO merges with zero human touch (plus a permanent ≥10% post-merge sampling floor).
  - When any gate fails, or when a change touches irreversible/locked territory (`T3` / `.lockedfiles` / migrations / auth), MAMBO halts fail-closed and escalates to a named human approver.
  - **Never write "a human always clicks Merge" or "auto-merge is off forever."**

---

## 3. Color System & Semantic Token Contract

Copy these exact CSS custom properties into the site's root stylesheet:

```css
:root {
  /* Surfaces */
  --mambo-obsidian: #0C0E11;      /* Primary dark canvas */
  --mambo-obsidian-deep: #07080A; /* Recessed terminal & interactive deck */
  --mambo-slate: #151920;         /* Elevated dark cards */
  --mambo-steel: #262C36;         /* 1px structural Swiss grid borders */
  --mambo-cream: #F4F1EA;         /* High-contrast light editorial bands & proof cards */
  --mambo-cream-paper: #FAF8F3;   /* Secondary light editorial card surface */

  /* Brand & Semantic Accents (STRICTLY SEPARATED) */
  --mambo-amber: #F59E0B;         /* Primary Brand: Logo M, ticker, subtitle tape, highlights */
  --mambo-amber-hi: #FFC224;      /* Logo origami highlight facet */
  --mambo-amber-mid: #D97706;     /* Logo origami mid facet */
  --mambo-amber-lo: #B45309;      /* Logo origami shadow crease */
  --mambo-emerald: #10B981;       /* Verified state ONLY: AUTO-MERGE CLEARED, GO, CHAIN CLEAN */
  --mambo-vermilion: #E11D48;     /* Refusal state ONLY: HOLD, ESCALATED, FAIL-CLOSED, KILL --ALL */

  /* Typography */
  --mambo-ink-light: #F4F1EA;     /* Primary text on dark surfaces */
  --mambo-ink-dark: #0C0E11;      /* Primary text on Sleeve Cream */
  --mambo-muted: #8B949E;         /* Metadata, SHA-256 prefixes, timestamps */
}
```

### Semantic Lock Rules
1. **Photolith Amber (`#F59E0B`)** is the **sole primary brand color** (logo mark, top ticker, hero subtitle strip, active non-T3 selectors).
2. **Signal Emerald (`#10B981`)** is reserved strictly for **positive verification states** (`VERIFY-CHAIN: CLEAN`, `AUTONOMOUS MERGE CLEARED`, `PASS`, `GO`). Never use Emerald for decorative marketing chrome.
3. **Vermilion Stop (`#E11D48`)** is reserved strictly for **hard stops, refusals, and structural slashes** (`4× HOLD`, `ESCALATED · FAIL-CLOSED`, `T3 · LOCKED`, `$ mambo kill --all`, `DON'T PANIC`).
4. **Tactile Surface Finish:** Apply the subtle inline SVG noise grain overlay (`feTurbulence`, `opacity: 0.032`, `pointer-events: none`) from `prototype-04-unleashed.html` so dark Obsidian feels like matte anodized carbon and Sleeve Cream feels like archival print stock.

---

## 4. Logo Usage & Vector Assets

- **On dark backgrounds (`#0C0E11`, `#151920`):** Use [`docs/_branding/assets/mambo-logo-mark.svg`](./assets/mambo-logo-mark.svg) (`viewBox="0 0 212 196"`). Preserve all five linear gradients (`amber-bright`, `amber-mid`, `amber-deep`, `amber-wall-l`, `amber-wall-r`) so the folded origami facets stay sharp.
- **On light Sleeve Cream (`#F4F1EA`, `#FFFFFF`):** Use [`docs/_branding/assets/mambo-logo-mark-mono.svg`](./assets/mambo-logo-mark-mono.svg) in solid `#0C0E11`.
- **Minimum size:** `24px` height for nav/favicon; inline SVG preferred over PNG everywhere in the DOM.
- **Favicon & OG Image Generation:**
  - Generate `favicon.svg` directly from `docs/_branding/assets/mambo-logo-mark.svg` centered on a `#0C0E11` rounded square (`rx="32"`).
  - Generate `og-image.png` (`1200 × 630`) matching Quadrant 1 of [`docs/_branding/assets/mambo-brand-13-blue-note-offkilter.png`](./assets/mambo-brand-13-blue-note-offkilter.png): `#0C0E11` canvas, folded-ribbon Amber `M`, `-2.5°` `MAMBO`, angled Amber subtitle strip, and `mambo.build`.

---

## 5. Typography & The "90/10 Off-Kilter" Layout Grammar

### Font Stack
- **Display & Wordmark:** `"Space Grotesk", "Helvetica Neue", Arial, sans-serif` (`font-weight: 700`, tight tracking `-0.03em` to `-0.055em`).
- **Body & UI:** `"Inter", -apple-system, BlinkMacSystemFont, sans-serif` (`400`, `500`, `600`, `700`).
- **Evidence, CLI, Hashes & Spend:** `"JetBrains Mono", "Menlo", monospace` (`500`, `700`, `font-variant-numeric: tabular-nums` mandatory).

### The 90/10 Off-Kilter Rule
The brand's visual signature is **Blue Note Cleanroom — Off-Kilter Edition** (90% razor-straight Swiss engineering grid, 10% deliberate cut-paper off-axis angles):
- **Tilt ONLY accent/hero elements:**
  - Hero `MAMBO` display wordmark: `rotate(-2.6deg)` (`transform-origin: left center`)
  - Subtitle Photolith Amber tape strip: `rotate(-1.5deg)`
  - Primary cut-paper CTAs & decision stamps: `rotate(-1.3deg)` to `rotate(-2.2deg)`
  - Floating Hero Sleeve Cream receipt card: `rotate(1.4deg)`
  - Sleeve Cream band transition: `clip-path: polygon(0 36px, 100% 0, 100% calc(100% - 36px), 0 100%)`
- **NEVER tilt:** Body paragraphs, data tables, terminal code blocks, JSON payloads, or form/toggle rows. Keep all technical reading surfaces dead-straight (`0deg`).

---

## 6. Page Architecture & Required Components

Build the primary landing page (`https://mambo.build/`) following the exact five-act structure in [`docs/_branding/prototypes/prototype-04-unleashed.html`](./prototypes/prototype-04-unleashed.html):

1. **Top Kinetic Signal Ribbon:** Full-bleed `#F59E0B` marquee strip (`MAMBO // MOSTLY AUTONOMOUS · POLICY-GATED AUTONOMOUS MERGE · BREAK ON 2 DISJOINT CRITIQUE · SHA-256 INSERT-ONLY EVIDENCE · DON'T PANIC`). Must pause on hover and stop under `prefers-reduced-motion: reduce`.
2. **Sticky Precision Nav:** Folded-ribbon `M` + `MAMBO` + `mambo.build` monospace badge + jump links (`THE MERGE BAR`, `INCIDENT LEDGER`, `VS HARNESSES`, `5 QUESTIONS`, `5-MIN RUN`) + primary CTA/GitHub link.
3. **Act I — Monumental Blue Note Poster Hero:**
   - Subtle `80px` structural grid, cropped `22vw` ghost watermark (`0115`), top-right diagonal Vermilion slash, and live-styled `VERIFY-CHAIN: CLEAN` status badge.
   - Oversized folded-ribbon `M` + `-2.6°` `MAMBO` + angled Photolith Amber subtitle strip (`MOSTLY AUTONOMOUS · MANAGED BUILD ORCHESTRATION`).
   - Asymmetric lower split: left thesis (*"A coding agent is a power tool. MAMBO is the factory that operates it—and merges itself when the evidence bar clears."*) + dual CTAs (`SEE THE MERGE BAR ↓` / `RUN LOCAL IN 5 MIN`; amended v1.1, the sabotage CTA died with the interactive bar); right floating Sleeve Cream **Guide Entry** receipt card (`LOT 01a21e49 · SEQ 115 · $0.92 · CLEAN`).
4. **Act II — "Autonomous Merge Evidence Bar" (`#evidence-bar`)** *(amended v1.1: static, not interactive)*:
   - Static merge-disposition table across blast-radius tiers (`T0 Docs`, `T1 Tests`, `T2 Prod Code`, `T3 .lockedfiles / Migrations`) and the machine gates (`Disjoint Adversarial Critique`, `Deterministic Publish Guards`, `In-Sandbox Test & Digest Binding`, `Daily Spend Ledger`), captioned as **what the ratified policy computes at full ratchet** with a footnote that auto-merge is earned over recorded outcomes per `docs/policies/risk-tiers.md`.
   - A real recorded policy-decision packet (formatted JSON from the evidence chain), presented as a dated artifact — never a simulated live feed.
5. **Act III — Diagonal Sleeve Cream Incident Magazine Spread (`#incidents`):**
   - Asymmetric 12-column bento spread citing **only verified repository incidents**:
     - **`4× HOLD` (`$0.68`, Run `01a22a1c`):** Disjoint critique refused an ungrounded plan four consecutive times.
     - **`$0.00` (Run `01a22a08` + `mambo ticket lint`):** *"Lint the question before paying \$40 for 42."*
     - **`$0.92` (Run `01a21e49`, `seq 115`):** Self-built CLI verb PR #1 (6.1% of budget, revoked token).
     - **`2 DAYS` (`Event E3-08`):** Durable Postgres admission ledger caught stale container skew via SQL before any outage.
     - **Full-width Dark Proof Strip:** Live `psql` output proving `factory_writer` is denied `DELETE`/`UPDATE` at the database grant level + `mambo verify-chain --json`.
6. **Act IV — Power Tool vs. Control Plane Split (`#versus`):**
   - High-contrast two-column comparison (muted left column `CODING HARNESS // POWER TOOL` vs. Amber-framed right column `MAMBO // GOVERNED CONTROL PLANE`).
7. **Act V — Five Enterprise Questions (`#questions`), 5-Min Local Golden Path (`#golden-path`), & `DON'T PANIC` Footer:**
   - Oversized numbered native `<details>`/`<summary>` Swiss index (`01`–`05`: approval/policy, cost/caps, sandbox/egress, auditability, kill switch).
   - Copy-ready **5-Minute Local Golden Path** terminal block (`clone → 1 API key → docker compose up → mambo ticket lint → mambo submit → mambo publish --target local --dry-run → mambo verify-chain`) with working clipboard copy button.
   - Footer featuring the tilted Vermilion **`DON'T PANIC. $ mambo kill --all · FAIL-CLOSED BY CONSTRUCTION`** block.

*(Optional Phase 2 sub-pages using the same design tokens: `/docs` using a sticky Obsidian nav rail + Sleeve Cream reading canvas, `/audit` exposing the filterable 39-control production-readiness audit & 34-row enterprise gap ledger, and `/incidents` as a live static export of the evidence chain.)*

---

## 7. Copywriting, Voice & AEO Metadata Requirements

### Voice Rules
- **Tone:** Forensic, understated, zero corporate fluff. Let *"Mostly Autonomous"* and 2–3 surgical *Hitchhiker's Guide* nods carry the wit; back every claim with real numbers (`$0.92`, `$0.68`, `$0.00`, `76 AJV tests`, `64-way concurrency`, `seq 115`).
- **Required `<head>` Metadata (Canonical + AEO):**
  - `<link rel="canonical" href="https://mambo.build/">`
  - OpenGraph (`og:title`, `og:description`, `og:url="https://mambo.build/"`, `og:image="https://mambo.build/og-image.png"`) and Twitter card tags.
  - Embed a `<script type="application/ld+json">` `SoftwareApplication` block declaring name `MAMBO — Mostly Autonomous, Managed Build Orchestration`, URL `https://mambo.build`, applicationCategory `DeveloperApplication`, operatingSystem `macOS, Linux`, programmingLanguage `Rust`, and alternateName `mostlyautonomous.dev`.

### Hard Do-Not-Ship List (Reject in PR Review)
- **NO** turntable, vinyl record, dancing people, chili pepper, or sci-fi spaceship graphics.
- **NO** purple/pink AI gradients, glowing neural-network blobs, or sparkle emojis (`✨`).
- **NO** claims of hosted multi-tenant SaaS, prompt-scanner AI firewalls, or *"a human always merges every PR."*
- **NO** presenting deferred enterprise gap-ledger items (`OIDC/SSO #25`, `PII scrubbing #26`, `golden-set eval harness #27`) as already shipped.

---

## 8. Engineering Acceptance Checklist (DoD)

Before shipping `https://mambo.build`:
- [ ] **Visual Parity:** Matches [`docs/_branding/prototypes/prototype-04-unleashed.html`](./prototypes/prototype-04-unleashed.html) tokens, folded-ribbon `M` geometry, and 90/10 off-kilter hierarchy.
- [ ] **Canonical & Redirect:** `https://mambo.build/` serves HTTP 200 with canonical tag; `https://mostlyautonomous.dev` returns `301 Moved Permanently` to `https://mambo.build/`.
- [ ] **Evidence Bar (static, per amendment v1.1):** the merge-disposition table matches `docs/policies/risk-tiers.md`, carries the full-ratchet caption and earned-autonomy footnote, and the policy-decision packet is a real dated artifact from the evidence chain.
- [ ] **Accessibility & Motion:** WCAG AA text contrast across both Obsidian and Sleeve Cream bands; `@media (prefers-reduced-motion: reduce)` disables the marquee ticker and pulse animations; semantic landmarks (`<header>`, `<main>`, `<nav>`, `<footer>`) and native `<details>`/`<summary>`.
- [ ] **Responsive Layout:** Clean single-column collapse below `960px` with zero horizontal overflow (`overflow-x: hidden`) and readable code blocks.
- [ ] **Performance:** Zero heavy client-side JS frameworks required for the marketing page; inline SVGs; crisp fallback fonts if Google Fonts are blocked or offline.

