# Rehearsal v2 — Rehearsal Dark static mockup

**Ticket:** MAMBO-7528-01-01 (member ticket `MAMBO-7528-01`, epic
`MAMBO-20-01`). **Status:** static design baseline only. No runtime
code, provider integration, or media permission call exists in this
directory.

This directory contains a single, self-contained, offline-reviewable
HTML/CSS/Markdown artifact: a Rehearsal Dark visual mockup of the three
Rehearsal v2 screens (Landing, Live Session, Results) and the finite
state matrix and authority search that ground it.

## Files

- `index.html` — the mockup. Opens directly via `file://`; embeds all
  CSS inline; no external stylesheet, font, image, iframe, script, or
  network dependency.
- `state-matrix.md` — the eighteen-row finite state matrix (3 screens ×
  6 required states), with authority citations or the ratification-
  required fallback for every behavioral field.
- `verified-facts.md` — the committed-authority search this matrix is
  built from: what was searched, what was found, what cites what, and
  the explicit no-inference statement.
- `README.md` — this file.

## Local review walkthrough (no server, no build, no install)

1. **Open the mockup.** In a file manager or terminal, open
   `products/video-call-evaluation-v2/index.html` directly in an
   evergreen browser (double-click it, or use "File → Open File…", or
   run e.g. `open products/video-call-evaluation-v2/index.html` /
   `xdg-open products/video-call-evaluation-v2/index.html`). The
   address bar will show a `file://` URL. No `npm install`, dev server,
   or build step is needed or possible — there is no package manifest
   in this directory.
2. **Review the default desktop presentation.** With the browser window
   at a typical desktop width (roughly 1200px or wider), scroll through
   Landing, Live Session, and Results. Each screen section contains six
   cards — Loading, Empty, Error, Denied permission, Draining, Terminal
   cap — laid out in a multi-column grid. Each card is explicitly
   labeled "Static design representation — not a functioning runtime
   state."
3. **Switch to responsive/device mode at 390×844.** Open DevTools
   (e.g. Chrome/Edge: F12 or Cmd/Ctrl+Shift+M for device toolbar;
   Firefox: Ctrl+Shift+M), pick "Responsive" and set the viewport to
   390×844 (or select an equivalent device preset). Confirm: the state
   cards reflow to a single column; Live Session's connection/time/
   spend status tiles stack to one column while remaining visible at
   the top of each Live Session card; the end-session control spans the
   full card width at a comfortable touch height; the Results category
   breakdown reflows to one column per category row and stays readable.
4. **Tab through focus order.** Click into the page body, then press
   Tab repeatedly (and Shift+Tab to go backward) to move through every
   native interactive control — the skip link, the top navigation
   links, the Landing inputs/textareas/buttons, the Live Session
   buttons/links, and the Results buttons/links. Confirm a thick,
   high-contrast yellow outline (`--color-focus: #ffd60a`) is visible
   around the focused control against the `#0a1018` background at every
   stop.
5. **Emulate reduced motion.** In Chrome/Edge DevTools, open the
   Rendering tab ("More tools → Rendering") and set "Emulate CSS media
   feature `prefers-reduced-motion`" to "reduce" (Firefox:
   `about:config` → `ui.prefersReducedMotion` → `1`, or the
   Accessibility panel's "Simulate prefers-reduced-motion"). Confirm the
   Live Session "Connected"/"Loading" connection dot stops pulsing and
   every skeleton-loading shimmer stops animating; no motion continues
   to loop.
6. **Review contrast notes, `verified-facts.md`, and `state-matrix.md`.**
   Read the contrast table below against the rendered page, open
   `verified-facts.md` to see exactly what committed authority was
   searched for and found (or not found), and open `state-matrix.md` to
   see the full eighteen-row state matrix with its authority citations.
7. **Confirm no server, package installation, or runtime environment is
   required.** There is no `package.json`, lockfile, build config, or
   script anywhere in this directory — `ls products/video-call-
   evaluation-v2/` shows only the four files listed above. Opening
   `index.html` makes zero network requests (confirm in your browser's
   Network panel: with DevTools open and the Network tab recording,
   reload the `file://` page and observe the request list stays empty
   apart from the top-level document load itself).

## Contrast ratios and intended WCAG AA treatment

All five required foreground/background pairings are computed against
the Rehearsal Dark page background `--color-bg: #0a1018`, using the
standard WCAG 2.x relative-luminance contrast formula
(`(L1 + 0.05) / (L2 + 0.05)`, lighter over darker). AA requires at
least 4.5:1 for normal text and 3:1 for large text (≥24px, or ≥19px
bold) and for non-text UI/focus indicators.

| Role | Token | Hex | Background | Contrast ratio | AA target | Result |
|---|---|---|---|---|---|---|
| Primary text | `--color-text-primary` | `#eef3f8` | `--color-bg` `#0a1018` | **17.10 : 1** | 4.5:1 (normal text) | Pass, with large margin |
| Secondary text | `--color-text-secondary` | `#a9bacb` | `--color-bg` `#0a1018` | **9.61 : 1** | 4.5:1 (normal text) | Pass |
| Accent / action | `--color-accent` | `#54c7ff` | `--color-bg` `#0a1018` | **9.99 : 1** | 3:1 (large text / UI) — treated here at the stricter 4.5:1 bar since accent labels body-sized link and button text | Pass |
| Error | `--color-error` | `#ff8080` | `--color-bg` `#0a1018` | **7.86 : 1** | 4.5:1 (normal text) | Pass |
| Focus indicator | `--color-focus` | `#ffd60a` | `--color-bg` `#0a1018` | **13.52 : 1** | 3:1 (non-text UI component) | Pass, with large margin |

Supporting pairing also used throughout the mockup (panel surfaces, not
one of the five required pairings, included for completeness): primary
text on `--color-surface` `#111a25` is 15.70:1; secondary text on
`--color-surface` is 8.82:1; accent on `--color-surface` is 9.17:1;
error on `--color-surface` is 7.22:1. All exceed the 4.5:1 normal-text
bar.

The primary CTA button (`.btn--primary`) reverses the accent as a
background with `--color-accent-ink: #061018` as its text color; that
pairing computes at **10.04 : 1**, comfortably above 4.5:1.

Ratios above were computed with the standard sRGB → linear → relative
luminance → contrast-ratio procedure; the computation is reproducible
from the hex values in this table and the token values in `index.html`.

## What this artifact is not

- Not a Next.js app, not a build target, not a runtime: there is no
  `package.json`, lockfile, bundler config, or script in this
  directory.
- Not a claim that any transition, recovery, permission, retry, timer,
  spend, or session-ending behavior shown is ratified runtime behavior
  — see `verified-facts.md` and `state-matrix.md` for exactly which
  fields are supported by a committed citation and which are explicitly
  marked `Requires ratification — no committed authority found`.
- Not a claim that any transcript, score, spend, or report content shown
  reflects a real rehearsal session or a real evaluation. All such
  content is illustrative sample copy.
