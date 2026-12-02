# MAMBO Website Proposal (`mambo.build`)

**Status:** Proposed v1.2 (2026-12-01) · **Prototype:** implemented under `site/` (this branch)
**Authority chain:** [`WEBSITE-BUILD-GUIDE.md`](./WEBSITE-BUILD-GUIDE.md) (locked identity/tokens/copy rules) → [`prototypes/prototype-04-unleashed.html`](./prototypes/prototype-04-unleashed.html) (**style reference**: color tokens, typography, Swiss grid, off-kilter cut-paper geometry, SVG grain, voice) → [`04-aeo-and-messaging-playbook.md`](./04-aeo-and-messaging-playbook.md) (AEO copy) → [`BRAND-LOCK.md`](./BRAND-LOCK.md).
**Operator decisions already locked:** Next.js static export · GitHub Pages hosting · prototype-04 is style reference only (IA is redesigned; interactive Evidence Bar cut).

---

## 1. Site Map / Information Architecture

```
mambo.build/
├── /                          Landing page (IA below)                       [v1 — built]
├── /docs/field-guide/         Field guide, Sleeve Cream editorial render    [v1 — built, snapshot]
├── /docs/                     Docs hub: artifact cards + AEO Q&A blocks     [v1.1]
├── /og-image.png              1200×630 per guide §4                         [v1 — needs generation, §5]
├── /sitemap.xml, /robots.txt                                               [v1 polish]
└── /audit/, /incidents/       Optional Phase-2 pages per guide §6           [v2]
```

### Landing-page IA (original design) and why

Audiences, in priority order: **(a) skeptical engineers**, **(b) enterprise
evaluators**, **(c) hiring/credibility audiences**. The page is one scroll that
answers their questions in the order they actually ask them:

| # | Section | Serves | Rationale |
|---|---|---|---|
| — | Hero (poster lockup + thesis + Guide-entry receipt card) | all | Brand identity + the locked elevator pitch and autonomy premise in the first viewport. Hero copy reused from the approved prototype — it is the strongest statement of the premise and is already operator-vetted. |
| 01 | **What it is** — definition + three pillar cards (Evidence / Independence / Governed spend) | a, b | AEO entity anchoring demands a dense definition block near the top (full name, category noun phrase, stack, deployment posture). The prototype never *defined* the product in prose; answer engines and first-time visitors need this. |
| 02 | **How the factory works** — six-station assembly line (S1 intake-lint → S6 policy-gated merge) + merge-bar tier table | a, b | **Replaces the cut Evidence Bar simulator.** The same content (tiers, gates, fail-closed, kill switch) presented as a static narrative: faster to comprehend, zero JS, screenshot-able, and it teaches the *pipeline* — the thing a new visitor actually can't infer. The tier table states the merge disposition per tier with correct semantics (Emerald = autonomous merge verdicts, Vermilion = human-gate/escalation rows). |
| 03 | **Proof by incident** — Sleeve Cream magazine bento (4× HOLD, $0.00, $0.92, 2 DAYS, grant-level immutability) | a, c | Reused from the prototype nearly verbatim: it is the best material the brand has ("ask your harness for its incident ledger") and the light band gives the page its editorial rhythm. |
| 04 | **Versus** — power tool vs. control plane | b | The category-defining comparison; AEO playbook's contrastive table in brand form. |
| 05 | **Five enterprise questions** (`<details>` Swiss index) + **5-minute golden path** | b, a | The five governance blockers are the enterprise pitch; the golden path converts skeptics ("clone it now, zero GitHub ceremony"). Copy-to-clipboard is the page's single client component. |
| 07 | **Reading room** — cards: Field Guide (on-site, featured), Gap Ledger (GitHub), Architecture/ADRs (GitHub), Source/README (GitHub), SOLO Protocol (lineage) | c, a | New section. Surfaces the collateral the operator wants surfaced, routes each artifact per the mirror-vs-link policy below, and carries the radical-honesty message (gap ledger, in public). Serves the hiring audience: the documents *are* the portfolio. |

**What was cut and why:** the interactive Evidence Bar (operator decision —
simulator JS removed entirely; its pedagogical content moved into §02's static
assembly line + tier table). The "0115" ghost numeral, slash, ticker, tape
strips, and receipt card stay — they are style-layer, not IA.

### Surfacing strategy per artifact (mirror vs. link)

Principle: **docs live in the repo; the site must not fork them.** Any mirrored
page is a *generated snapshot* of a repo file — never hand-edited — so the repo
stays the single source of truth and drift is a build problem, not an editorial
one.

| Artifact | Recommendation | Maintenance-cost rationale |
|---|---|---|
| `docs/software-factory-field-guide.md` | **Mirror into site** (build-time remark render + "canonical source" banner linking to GitHub) | Operator wants it featured; it is the flagship long-read and deserves brand typography, OG metadata, and AEO extraction. Regeneration = refresh one markdown file and rebuild; zero editorial fork. |
| `docs/enterprise-gap-ledger.md` | **Link to GitHub** (v1); candidate for a filterable `/audit` mirror in v2 per guide §6 | Changes with every remediation; a stale mirror of an honesty document is worse than none. The message is *stronger* when the reader lands on the live repo file. |
| `docs/architecture/` (ref. architecture + ADRs) | **Link to GitHub** | Deep-audience material, ~20 cross-linked files with relative links — highest mirror cost, lowest conversion value. |
| `README.md` | **Link to GitHub** | The repo landing page is its native rendering; duplicating it creates two competing front doors. |
| `docs/mambo-rebrand-plan.md` | **Do not surface** | Internal planning document. |
| SOLO Protocol | **External link** (`marioguerra.xyz/solo-protocol/`) | Lineage anchor per guide §2 and the AEO semantic graph. |

**Rename dependency:** site links target `github.com/mario-guerra/salsa` today
(GitHub will redirect after the rename, then update in one sweep). Exception:
the golden-path block clones `github.com/mario-guerra/mambo` (brand-correct
copy) — **it 404s until the rename lands**; flagged in Open Questions.

---

## 2. Page-by-Page Content Plan

| Page | Copy sources | Notes |
|---|---|---|
| **Landing `/`** | Hero/incidents/versus/questions/golden-path copy reused from prototype-04 where it serves; §01 definition and §02 assembly-line copy written new from `BRAND-LOCK.md`, the AEO playbook, and the field guide's supervised-autonomy definition | Locked rules enforced: autonomy premise verbatim in spirit (*merges autonomously when the evidence bar clears; fails closed and escalates otherwise; ≥10% sampling floor; `kill --all` always one command away*); never "a human always clicks Merge"; Emerald only on verified states (`VERIFY-CHAIN: CLEAN`, auto-merge verdicts), Vermilion only on refusals (HOLD, ESCALATED, T3 human gate, DON'T PANIC). |
| **Docs: `/docs/field-guide/`** | `docs/software-factory-field-guide.md` @ `main` (build-time snapshot) | Obsidian masthead (tilted title + tape = the page's only off-kilter elements), Sleeve Cream reading canvas, dead-straight article surfaces. Snapshot banner with date + canonical GitHub link; relative repo links rewritten to GitHub blob URLs at build time. |
| **Docs hub `/docs/` (v1.1)** | Artifact abstracts new; **Q&A blocks copied exactly from AEO playbook Part 1.2** as `<details>` rows + `FAQPage` JSON-LD | This is where answer engines get quotable Q&A on `mambo.build` itself. |
| **`/audit`, `/incidents` (v2)** | Guide §6 Phase-2 | Only once an evidence-export script exists; GitHub links carry it until then. |

---

## 3. Tech Stack (decided): Next.js static export

**Stack is an operator decision — Next.js, `output: 'export'`, GitHub Pages.**
Implementation notes and the Pages constraints it must honor:

- **Pinned toolchain:** Node 26 LTS via `site/.nvmrc`; exact-version deps in `site/package.json` + committed `package-lock.json` (`next@16.4.6`, `react@19.3.1`, `react-dom@19.3.1`).
- **Markdown at build time:** `remark@15` + `remark-gfm@4` + `remark-html@16` render docs snapshots inside the server component during `next build` — no client-side fetching, no runtime markdown JS shipped. Each dep justified: `remark` is the processor core; `remark-gfm` because repo docs use GFM (autolinks, tables elsewhere); `remark-html` as the smallest HTML serializer (`sanitize:false` is safe — input is our own repo-committed markdown). `gray-matter` *omitted*: the docs carry no frontmatter.
- **Export mode:** `output: 'export'` → fully static `out/`; Pages has no server runtime, so no SSR/ISR/middleware/route handlers anywhere.
- **`trailingSlash: true`** → routes export as `<route>/index.html`, matching Pages' directory-URL resolution (no 404s on `/docs/field-guide/`).
- **`images.unoptimized: true`** → the Next image optimizer needs a server; all brand art is inline SVG anyway.
- **`basePath`/`assetPrefix` via `NEXT_PUBLIC_BASE_PATH`** → set to `/salsa` to host at `https://mario-guerra.github.io/salsa/` before the custom domain is live; unset once `mambo.build` serves at the root. `next/link` and bundled CSS are basePath-aware automatically; `public/` asset references go through `lib/base-path.js`'s `asset()` helper. Verified: a `NEXT_PUBLIC_BASE_PATH=/salsa` build serves correctly from the subpath with zero unprefixed root URLs.
- **`.nojekyll`** in `site/public/` → lands in `out/` root; stops Pages' Jekyll pass from dropping `_next/*`.
- **`CNAME`** (`mambo.build`) in `site/public/` → lands in `out/` root as Pages requires.
- **Case-sensitive paths:** all routes/assets lowercase; keep it that way in review.
- **Canonical URLs** on every page point at `https://mambo.build/...`, neutralizing the `github.io` interim as a duplicate-content risk.
- **Fidelity guardrails honored:** prototype CSS custom properties imported essentially unchanged into `app/globals.css` (guide §3 `--mambo-*` names); inline SVG grain filter preserved exactly (URL-encoded in CSS, so no JSX attribute-casing risk); logo geometry byte-identical in `LogoMark.jsx` (SVG attributes converted mechanically: `stop-color`→`stopColor`, `stroke-width`→`strokeWidth`); the only client component is the clipboard copy button.

---

## 4. Deployment: GitHub Pages (operator decision)

Deploy via the `actions/deploy-pages` flow (not legacy branch Pages), building
`site/` and uploading `out/`.

**Ready-to-use workflow** (operator action: save as
`.github/workflows/pages.yml` on `main` — intentionally **not** created on this
branch because `.github/workflows/*` is locked in `.lockedfiles` / T3):

```yaml
name: Deploy mambo.build (GitHub Pages)
on:
  push:
    branches: [main]
    paths: ['site/**']
  workflow_dispatch:
permissions:
  contents: read
  pages: write
  id-token: write
concurrency:
  group: pages
  cancel-in-progress: true
jobs:
  deploy:
    runs-on: ubuntu-latest
    environment:
      name: github-pages
      url: ${{ steps.deployment.outputs.page_url }}
    defaults:
      run: { working-directory: site }
    steps:
      - uses: actions/checkout@v4
      - uses: actions/setup-node@v4
        with:
          node-version-file: site/.nvmrc
          cache: npm
          cache-dependency-path: site/package-lock.json
      - run: npm ci
      - run: npm run build
        # Before the custom domain is live, deploy to the project subpath with:
        # env: { NEXT_PUBLIC_BASE_PATH: /salsa }
        # Remove once mambo.build DNS + CNAME are active (CNAME file ships in out/).
      - uses: actions/configure-pages@v5
      - uses: actions/upload-pages-artifact@v3
        with:
          path: site/out
      - id: deployment
        uses: actions/deploy-pages@v4
```

**DNS for `mambo.build`** (at the registrar/DNS host):

| Record | Name | Value |
|---|---|---|
| `A` | `@` | `185.199.108.153`, `185.199.109.153`, `185.199.110.153`, `185.199.111.153` |
| `AAAA` (optional) | `@` | `2606:50c0:8000::153`, `:8001::153`, `:8002::153`, `:8003::153` |
| `CNAME` | `www` | `mario-guerra.github.io` |

Then: **Settings → Pages → Custom domain** = `mambo.build`, wait for the
Let's Encrypt certificate, tick **Enforce HTTPS**, and verify the domain at the
account level (prevents domain takeover).

**`mostlyautonomous.dev` 301 (guide §2):** GitHub Pages cannot emit a 301 for a
second domain. Operator options, in order of recommendation:

1. **DNS-provider redirect** — e.g. Cloudflare free (proxied placeholder record + Redirect Rule `*mostlyautonomous.dev/* → https://mambo.build/$2`, status 301, TLS terminated by the provider) or registrar "permanent URL forwarding" (check it forwards HTTPS, not just HTTP).
2. **Second one-page Pages repo with `<meta refresh>`** — *not recommended*: returns 200, not 301, and risks duplicate-content (guide forbids serving content on both domains).

Acceptance check (guide §8): `curl -sI https://mostlyautonomous.dev | grep -i '^location: https://mambo.build'` with status `301`.

---

## 5. SEO / AEO Plan (per the playbook)

- **Entity anchoring:** first prose mention on every page = **MAMBO — Mostly Autonomous, Managed Build Orchestration** + `mambo.build`; category noun phrase ("agentic build control plane") within 12 words — landing §01 opens with exactly this sentence shape.
- **Structured data:** `SoftwareApplication` JSON-LD sitewide (name, URL, `DeveloperApplication`, `macOS, Linux`, `Rust`, `alternateName: mostlyautonomous.dev`, author → Mario Guerra → SOLO Protocol semantic graph). v1.1: `FAQPage` on the docs hub, `TechArticle` on the field guide.
- **Q&A extraction surfaces:** landing five-questions `<details>` (native semantic markup) now; playbook Part 1.2 canonical Q&As verbatim on `/docs/` in v1.1.
- **Canonical + OG/Twitter** tags on every page (shipped via the Next metadata API); **OG image** `og-image.png` 1200×630 per guide §4 from brand sheet 13 Quadrant 1 — referenced already, generation is an operator/design step (raster crop of a locked asset, not improvised here).
- **`sitemap.xml` + `robots.txt`:** static files in `site/public/` listing `/` and `/docs/field-guide/`; add in the v1 polish pass.
- **Numeric specificity preserved everywhere** ($0.92, $0.68, $0.00, 4× HOLD, seq 115, 76 AJV, 64-way) — answer engines reward it; the voice rules require it.

---

## 6. Open Questions for the Operator

1. **Repo rename timing:** the golden path clones `github.com/mario-guerra/mambo` — 404 until the rename. Rename before launch, or point that line at `salsa` temporarily?
2. **`og-image.png`:** generate from brand sheet 13 Quadrant 1, or will you supply it? (Both pages already reference it.)
3. **Snapshot cadence:** manual field-guide snapshot refresh per deploy acceptable for v1, or should the Pages workflow copy `docs/software-factory-field-guide.md` → `site/content/` before `npm run build` so every deploy re-snapshots `main` automatically (one extra `run` step)?
4. **`mostlyautonomous.dev` DNS host:** which provider fronts it? Determines Cloudflare Redirect Rule vs. registrar forwarding.
5. **Fonts:** keep Google Fonts `<link>` (offline fallbacks specified), or self-host woff2 in `site/public/` for zero third-party requests? (Recommended v1.1; licenses permit.)

---

## 7. Addendum — `/architecture` Diagram Showcase (v1.3, 2026-12-02)

### IA

New top-level route `/architecture/` (exports as `architecture/index.html`),
added to the primary nav on both existing pages, the footer, and as a
full-width teaser card at the end of the landing Reading Room (§07). Page
structure: Obsidian masthead (kicker / title / Amber tape, matching the docs
masthead) → mirror-provenance notice → five numbered diagram sections in
reading order (system architecture → planning loop → plan-request sequence →
evidence data flow → request lifecycle), each with 2–4 sentences of context
grounded in `architecture-artifacts/README.md`, the PNG snapshot, and two
actions: **INTERACTIVE DOCUMENT ↗** and **JSON SOURCE OF TRUTH ↗** (GitHub) →
maintenance-contract footnote. Chrome uses Amber only; Emerald/Vermilion
appear solely inside the diagrams, where they are semantic.

### Embed strategy: PNG-first, click-to-open full-page interactive

Each diagram renders as its static PNG snapshot (lazy-loaded below the fold,
explicit dimensions so there is no layout shift) that links to the
self-contained Archify HTML in a new tab. Rationale: iframing five ~720 KB
interactive documents would force ~3.6 MB of JS-bearing HTML onto every page
view and trap the documents' own pan/zoom/scroll handling inside nested
scroll containers; a lightbox would add the site's second client component
for no gain over a new tab. Click-to-open is zero-JS, fully static-export
compatible (the artifacts are plain files in `public/architecture/`, served
directly by Pages and reached via the `asset()` base-path helper, so the
`/salsa` subpath build works unchanged), gives the interactive document the
full viewport its guided-views/present-mode UI is designed for, and degrades
on mobile automatically — small screens read the PNGs (complete renderings)
and the page says so, while the interactive links remain available.

### Asset mirror & refresh contract

`site/public/architecture/` holds **mirrored, generated artifacts**: the five
Archify HTML documents and five PNG snapshots copied verbatim from
`architecture-artifacts/` on `main`. Per the §1 mirror-vs-link policy these
are build inputs, never editorial forks: the JSON sources in
`architecture-artifacts/` remain the single source of truth, the HTML/PNG are
generated from them (Archify deliver → MAMBO theme postprocessor → Chrome
headless screenshot, per the artifact README), and the site copies must
**never be hand-edited**. Refresh step, joining the field-guide snapshot in
the site's snapshot-sync story (Open Question 3): whenever the diagrams are
regenerated, re-run

```sh
cp architecture-artifacts/*.html site/public/architecture/
cp architecture-artifacts/png/*.png site/public/architecture/
```

and rebuild; if the Pages workflow ever adopts automatic pre-build snapshot
copying, these two lines belong in the same `run` step. A stale mirror is a
build problem, not an editorial one.
