# MAMBO — Locked Brand Identity & Design System (v1.0)

**Status:** **LOCKED** (Operator approved 2026-12-01)  
**Brand Name:** **MAMBO**  
**Expansion:** *Mostly Autonomous, Managed Build Orchestration*  
**Primary Domain (Canonical):** `https://mambo.build`  
**Redirect Domain (301 → `mambo.build`):** `https://mostlyautonomous.dev`  
**CLI Binary:** `mambo` (`mambo ticket lint`, `mambo plan`, `mambo implement`, `mambo verify-chain`, `mambo evidence <id> --verify`, `mambo publish --target local --dry-run`, `mambo kill --all`)  
**Lineage:** Industrializes the [SOLO Protocol](https://marioguerra.xyz/solo-protocol/)  
**Visual Direction:** **Brand #13 — Blue Note Cleanroom (Off-Kilter Edition)** — **Photolith Amber (`#F59E0B`)** locked as primary logo `M` color, zero turntable/vinyl motifs, zero people/cartoon dancers, zero purple AI glow.

---

## 1. Visual Assets (Source of Truth)

| Asset | Purpose | Path |
|---|---|---|
| **Master Brand Sheet** | Complete visual lockup, palette, Sleeve Cream evidence card, and sticker suite | [mambo-brand-13-blue-note-offkilter.png](file:///Users/mariog/Work/worktree/branding/docs/_branding/assets/mambo-brand-13-blue-note-offkilter.png) · [SVG](file:///Users/mariog/Work/worktree/branding/docs/_branding/assets/mambo-brand-13-blue-note-offkilter.svg) |
| **Primary Color Logo** | Folded origami ribbon `M` in Photolith Amber (dark surfaces, favicons, stickers) | [mambo-logo-mark.svg](file:///Users/mariog/Work/worktree/branding/docs/_branding/assets/mambo-logo-mark.svg) · [PNG](file:///Users/mariog/Work/worktree/branding/docs/_branding/assets/mambo-logo-mark.png) |
| **Monochrome Dark Logo** | Solid Studio Obsidian `M` (Sleeve Cream cards, light docs, print) | [mambo-logo-mark-mono.svg](file:///Users/mariog/Work/worktree/branding/docs/_branding/assets/mambo-logo-mark-mono.svg) |

---

## 2. Locked Color Tokens (CSS Custom Properties)

```css
:root {
  /* Core Surfaces */
  --mambo-obsidian: #0C0E11;      /* Primary dark canvas */
  --mambo-slate: #161A20;         /* Elevated cards, terminal surfaces */
  --mambo-steel: #262C36;         /* 1px structural Swiss grid borders */
  --mambo-cream: #F4F1EA;         /* Light editorial cards, essays, W4 one-pager */

  /* Brand & Semantic Accents */
  --mambo-amber: #F59E0B;         /* Primary Photolith Amber brand accent */
  --mambo-amber-hi: #FFC224;      /* Origami highlight facet */
  --mambo-amber-lo: #B45309;      /* Origami shadow crease */
  --mambo-emerald: #10B981;       /* verify-chain: clean, GO verdicts, PASS */
  --mambo-vermilion: #E11D48;     /* HOLD, fail-closed refusals, kill --all */

  /* Typography */
  --mambo-ink-light: #F4F1EA;     /* Primary text on obsidian */
  --mambo-ink-dark: #0C0E11;      /* Primary text on Sleeve Cream */
  --mambo-muted: #8B949E;         /* SHA-256 prefixes, metadata, timestamps */
}
```

---

## 3. Typography & Off-Kilter Layout Grammar

- **Display / Wordmark:** Tight-tracked heavy geometric/condensed uppercase (`Space Grotesk` / `Syne` / `Helvetica Neue 900`, tracking `-0.04em`). Hero lockup sits on a subtle **`-2.5°` off-kilter tilt** paired with a cut-paper Photolith Amber subtitle strip.
- **Body / UI:** `Inter` / `IBM Plex Sans`.
- **Evidence, Digests, CLI & Costs:** `JetBrains Mono` / `Berkeley Mono` / `Menlo` with `font-variant-numeric: tabular-nums`.
- **The 90/10 Off-Kilter Rule:** Keep core data tables, terminal transcripts, and documentation grids dead-straight for maximum legibility; break the grid intentionally on **hero lockups, cut-paper subtitle/CTA strips, diagonal Sleeve Cream section dividers, and tilted status pills/stamps** (`-1.5°` to `-2.5°`).

---

## 4. Locked Voice & Messaging Pillars

- **Elevator Pitch:** *"A coding agent is a power tool. MAMBO is the factory that operates power tools."*
- **Category Analogy:** *"Asking 'why not just use Claude Code?' is like asking 'why would I need CI when I have a compiler?'"*
- **The *Hitchhiker's Guide* Verbal Layer (Copy Only — Never Sci-Fi Visuals):**
  - *Hero Epigraph:* *"The entry for MAMBO was recently expanded from `Autonomous` to **`Mostly Autonomous`**—because it merges itself whenever the evidence bar clears, halts and wakes a human when blast radius or doubt spikes, and `mambo kill --all` is always one command away."*
  - *Core Autonomy Thesis (`enterprise-gap-ledger.md` #33):* A human-per-diff merge bottleneck turns a factory back into a harness. In MAMBO, the operator authors the merge evidence bar (scaling with blast radius × reversibility); MAMBO merges autonomously when every required proof lands on the hash chain, and escalates fail-closed when not.
  - *Ticket Lint Hook:* *"Coding harnesses are Deep Thought: give them a vague prompt and they'll burn \$40 generating a confident, unverified `42`. MAMBO lints the question at \$0.00 before a single token leaves the gateway."*
  - *Emergency Stop / Runbook Micro-Copy:* **`DON'T PANIC · FAIL-CLOSED`** (`$ mambo kill --all`).
- **Flagship Proof-by-Incident Line:** *"Ask your agent harness for its incident ledger."*
  - Run `01a22a1c`: 4× independent critique holds at **\$0.68** spent (fail-closed).
  - Run `01a22a08`: Missing ticket context failed closed at **\$0.00** before invoking a model.
  - Run `01a21e49` (`seq 115`): Factory built, reviewed, tested, and opened Draft PR #1 for its own CLI verb at **\$0.92**.
  - Event `E3-08`: Durable Postgres admission ledger exposed two-day container deployment skew via SQL before any outage.
  - Live grant probe: `UPDATE` / `DELETE` on `evidence_records` denied at the PostgreSQL role level.

