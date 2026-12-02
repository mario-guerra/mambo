# MAMBO website (`mambo.build`) — initial prototype

Next.js **static export** implementing the locked brand system. Style source of
truth: `docs/_branding/WEBSITE-BUILD-GUIDE.md` + the approved style reference
`docs/_branding/prototypes/prototype-04-unleashed.html` (tokens, typography,
off-kilter geometry, SVG grain, semantic color locks). Information architecture
is original — see `docs/_branding/06-website-proposal.md` §2 for the rationale.

## Layout

| Path | What it is |
|---|---|
| `app/page.jsx` | Landing page: hero → What it is → How the factory works (assembly line + merge-bar tier table) → Proof by incident → Versus → Five questions + golden path → Reading room. |
| `app/docs/field-guide/page.jsx` | Docs proof-of-concept: build-time remark rendering of the field guide snapshot on a Sleeve Cream editorial canvas. No client-side fetching. |
| `content/software-factory-field-guide.md` | **Snapshot** of `docs/software-factory-field-guide.md` @ `main` (2026-12-01), verbatim. Repo copy stays canonical; the page banners this. |
| `app/globals.css` | Full brand stylesheet — `--mambo-*` tokens per guide §3, prototype-derived component styles. |
| `components/` | `LogoMark` (folded-ribbon M, exact geometry), `Ticker`, `SiteNav`, `SiteFooter`, `CopyButton` (the only client component). |
| `public/` | Logo SVGs (copied unmodified from `docs/_branding/assets/`), generated `favicon.svg`, `CNAME` (`mambo.build`), `.nojekyll`. |

## Dependencies (pinned, minimal)

`next` / `react` / `react-dom` — the decided stack. `remark` + `remark-gfm` +
`remark-html` — build-time markdown→HTML for docs pages (GFM needed for the
repo docs' autolinks/strikethrough/tables; `sanitize:false` is safe because the
input is our own repo-committed markdown). Nothing else.

## Develop / build / view

```bash
cd site
npm ci                 # Node per .nvmrc (26.x LTS)
npm run dev            # dev server at http://localhost:3000
npm run build          # static export → out/
npm run serve          # serve out/ locally
```

To simulate GitHub Pages **project-subpath** hosting (before the custom domain
is live): `NEXT_PUBLIC_BASE_PATH=/salsa npm run build`, then serve `out/` under
`/salsa/`. With the custom domain, build with the variable unset.

## Deploy

GitHub Pages via Actions — ready-to-use workflow snippet, DNS records, and the
`mostlyautonomous.dev` 301 options: `docs/_branding/06-website-proposal.md` §4.

## Locked rules honored

- Emerald = verified states only; Vermilion = refusals/stops only; Amber = brand.
- Autonomy premise: MAMBO merges autonomously when the evidence bar clears;
  fail-closed escalation otherwise. (Never "a human always clicks Merge".)
- 90/10 off-kilter: tilt only hero lockup, tape, CTAs, stamps, panic block.
- No turntables/vinyl/dancers/purple-AI-glow; no SaaS claims; deferred gap-ledger
  items never presented as shipped.
