# MAMBO-8-01 — Factory Floor: brand-aligned, interactive pipeline dashboard

**Sprint:** 8 · **Priority:** P0 · **Effort:** L · **Status:** PLANNED
(operator signoff on the mockup recorded 2026-12-09; ground truth
committed at `docs/design/mambo-8-01-mockup.html`).

**Depends on:** nothing open. Builds over the landed MAMBO-5-04/5-10/
5-12/6-02 read models and routes — presentation only.

**Spec basis:** operator directive (2026-12-09): "I wanted a full
pipeline view, first class UI that was interactive, using MAMBO
website stylings." Refined by operator ruling (2026-12-09, mockup v1
review): "The primary goal is to build a world class UI for MAMBO, not
doggedly stick to any given scheme" — the dashboard is brand-ALIGNED,
not brand-identical; legibility outranks brand idiom. Density target:
Linear-grade. Design references: Stripe, Linear, Vercel. MAMBO-5-12
quoted the earlier form of this directive ("excellent UI") in its spec
basis and then contradicted it in its own Part C ("preserve the
existing visual language") and Out of scope ("no client-side rendering
frameworks") — the function landed, the experience did not. This
ticket reverses those two constraints BY OPERATOR RULING and carries
the experience. Gap-ledger row pending for the directive-to-ticket
fidelity failure.

## 1. Why — the dashboard is the demo

The dashboard is the factory's demo-facing cockpit and the surface an
operator lives in during a run. Today it renders the correct facts in
an austere utilitarian style that contradicts the product's public
face (mambo.build, "Blue Note Cleanroom — Off-Kilter Edition"). A
visitor who walks from the website to the factory floor should
recognize the same product. An operator supervising a dogfood run
should get glanceable state, not archaeology.

## 2. Required change

### 2.1 Ground truth: the signed-off mockup

The operator-approved mockup is the normative design artifact. It is
committed at `docs/design/mambo-8-01-mockup.html` (signoff recorded
2026-12-09). **The final result must align with the mockup or the work
is not done** (operator ruling, 2026-12-09). "Align" means: same
information architecture, same component inventory, same semantic
color discipline, same interaction inventory, same copy for labels,
pills, and state names. Pixel-identical rendering is not demanded;
discrepancies that change hierarchy, interaction, or semantics are
defects.

**No improvisation (operator ruling, 2026-12-09):** builders MUST NOT
deviate from, reinterpret, "improve", or omit any part of the design.
Where the mockup and this ticket's prose disagree, the mockup wins.
Where the mockup is silent (e.g. an animation easing, an empty state
it doesn't show), the builder picks the quietest option consistent
with the mockup's design system and records the choice in the stage
report for the AC8 review — it does not invent new visual language.
Any conflict between the mockup and a technical constraint is an
escalation, not a judgment call.

### 2.2 Design language — brand-adjacent instrument panel

The dashboard uses its own design system, derived from but not
identical to the site brand ("the instrument panel, not the poster"):

1. **Typography discipline:** Inter for everything read; JetBrains
   Mono ONLY for identifiers, SHAs, money, timestamps, and commands;
   Space Grotesk ONLY for page titles and large KPI figures. No
   uppercase-letterspaced treatment on body or table content (micro
   labels for column/section headers only). Fonts are self-hosted
   static assets served by the dashboard binary (no third-party font
   CDN at runtime; the factory floor must render offline).
2. **Dual theme, user-selectable:** dark and light token sets via CSS
   custom properties; default follows `prefers-color-scheme`; an
   explicit toggle persists the choice (localStorage). Both themes
   must meet WCAG AA contrast for all text roles.
3. **Quiet surfaces:** grouping by elevation and spacing, not
   box-borders-in-boxes; neutral surface palette; amber is the single
   brand accent so state color stays legible.
4. **Semantic locks are law:** emerald styles VERIFIED states only
   (chain verify, test pass, happy-gate, merged); vermilion styles
   REFUSALS only (holds, escalations, kills, rejections). Amber is
   brand/attention/working. A lint-style unit test walks the stylesheet
   and templates asserting no emerald/vermilion class is applied
   outside an allowlisted set of verified/refusal state names.
5. **One flourish:** the tilted MERGED stamp on terminal verdicts is
   the ONLY rotated element. No ticker band, no grain overlay, no
   other marketing idioms in working surfaces.

### 2.3 Surfaces (both shown in the mockup)

4. **Pipelines index ("Factory Floor")** — health-first: a KPI row
   (evidence-chain status, first-pass yield, operator-minutes per
   merged ticket, spend today vs daily cap); a "Needs your move"
   section rendered ONLY when nonempty, carrying the exact disposition
   command per item (empty = good news); a pipeline table with
   segmented filters that filter in place (all / in-flight / your move
   / merged / terminal), each row showing ticket id + title, tier,
   two-plane mini stage strip with hover tooltips, state pill, spend,
   and age.
5. **Unified pipeline run view**: header with plane lineage (plan id →
   exec ids) and a state stamp; an action banner when the operator
   owns the next move, carrying the EXACT disposition command;
   full-width two-plane stage flow (nodes joined by state-colored
   tracks, planning → dispatch → execution) where every non-pending
   stage node opens an in-card **stage inspector**; generation blocks
   (newest prominent, older
   collapsed) with expandable attempt rows — verdict chips, defect
   lists, per-attempt spend/duration, inline transcript viewer
   (terminal-styled, lazy-loaded); right rail with unified spend
   (total + per-plane split bar + reserved/attributed/daily),
   time-ordered merged timeline with plane tags and semantic dots, and
   the evidence-chain card. Timeline events are interactive: each
   expands in place to its evidence facts (sequence number, actor,
   verdict/budget detail), and events backed by a stage attempt carry
   a deep link that scrolls to, opens, and highlights that attempt.

   **Stage inspector (per the mockup):** clicking a non-pending stage
   node opens a panel inside the flow card showing the stage's primary
   artifact — the architect's plan, the critique verdict, the emitted
   ticket summary, gate results, builder stage reports, the review
   attempt history, the escalation stop facts. The panel carries: a
   title (`stage — role`), a verdict pill obeying the semantic locks
   (neutral chip for artifacts like PLAN/GO/EMITTED/ACCEPTED, emerald
   only for VERIFIED/PASS, vermilion only for HOLD, amber for YOUR
   MOVE), an attempt-provenance label for execution stages ("attempt N
   of M · gen G"; planning stages have no generations), a meta line
   (model · duration · cost · evidence seq; deterministic stages show
   no model and no cost), the artifact body as real markup, and footer
   evidence facts with deep links: "View attempt" to the backing
   attempt row, "Gen 1 history" where a superseded generation touched
   the stage, "Disposition options" from the escalation panel to the
   your-move card (the card is the single source of truth for
   disposition wording and commands — the inspector never re-lists
   them). Clickable stage names carry a resting dotted-underline
   affordance; the selected stage is marked by an amber underline
   (visible even on the pulsing escalated node). Accessibility is
   load-bearing: nodes are buttons with `aria-expanded` kept in sync,
   the inspector is a labeled region that receives focus on open,
   close (✕ or Escape) returns focus to the stage node, and focus
   rings render for keyboard interaction only (`:focus-visible`).
   Every number shown in the inspector MUST come from the same
   evidence facts as the attempt rows and timeline — the three
   surfaces must never disagree.

### 2.4 Interactivity (reversing 5-12's constraint, by operator ruling)

6. A light client-side layer is PERMITTED and required: in-place
   queue filtering, expand/collapse attempts, stage-node → inspector
   opening with attempt deep links, timeline-event drill-down, theme
   toggle, transcript lazy-load, and live polling that updates
   state in place (no full-page reload). Vanilla JS or a minimal
   no-build approach preferred; a build-step framework requires a
   named entry under Permitted new dependencies — there is none, so:
   no npm toolchain, no bundler. Progressive enhancement: every
   surface must render complete and readable with JS disabled
   (filters degrade to links, attempts to open `<details>`, polling
   to manual refresh).
7. Read-only invariants unchanged: SELECT-only pool, loopback bind,
   no mutation surface, bounded queries. The action banner renders a
   command for the OPERATOR to run; the dashboard never executes
   anything.

### 2.5 Fidelity harness

8. Golden-fixture rendering tests: the existing dashboard test
   fixtures render through the new templates; assertions cover the
   component inventory (KPI band, your-move card, filter group, table
   rows, mini strips, stage flow, state pills, MERGED stamp,
   generations, timeline, spend split, evidence card) and the
   semantic-color lint of §2.2.4. A side-by-side review artifact
   (rendered fixture
   HTML) is attached to the stage report for the operator's
   mockup-alignment verdict.

## 3. Acceptance criteria

1. [ ] Operator signoff recorded on the mockup BEFORE dispatch; the
   signed-off mockup is committed at
   `docs/design/mambo-8-01-mockup.html` and referenced by the stage
   report.
2. [ ] Pipelines index matches the mockup's information architecture:
   KPI health row, conditional "Needs your move" section (absent when
   empty), segmented in-place filtering, pipeline rows with two-plane
   mini strips and hover tooltips; verified against fixtures for all
   five row states (working, your-move, escalated, merged,
   terminal-rejected) plus the empty your-move case.
3. [ ] Unified run view matches the mockup: action banner with exact
   disposition command, two-plane stage flow where every non-pending
   node opens the stage inspector of §2.3 (artifact body, semantic
   verdict pill, attempt-provenance label, meta line, evidence-fact
   footer with View attempt / Gen 1 history / Disposition links,
   focus management and `aria-expanded` as specified), generation
   grouping newest-first, expandable attempts with defect lists and
   transcript viewer, right-rail spend split + merged timeline +
   evidence card; timeline events expand to evidence facts and
   deep-link to their attempts; inspector, attempt rows, and timeline
   render from the same facts and never disagree (no-JS fallback:
   plain anchors).
4. [ ] Semantic-color lint test passes: emerald only on verified
   states, vermilion only on refusals, enforced over templates and
   stylesheet. The MERGED stamp is the only rotated element.
5. [ ] Progressive enhancement proven: a no-JS fixture render contains
   all content and working `<details>`/link fallbacks; with JS, queue
   filtering and in-place polling work (asserted via the existing
   test approach for the live polling script).
6. [ ] Fonts and all assets served by the dashboard itself; zero
   external network requests at runtime (asserted by grepping the
   rendered HTML for external origins).
7. [ ] Existing route contract preserved: every current URL renders
   (redirects per 5-12 Part B untouched); read-only pool and loopback
   bind unchanged; no schema or evidence changes.
8. [ ] Operator alignment verdict: the operator compares the rendered
   fixture pages against the mockup and records PASS — this criterion
   is the definition of done and cannot be self-certified by the
   builder.
9. [ ] Theme toggle works: dark and light render from the same
   templates via token sets; default follows `prefers-color-scheme`;
   explicit choice persists across reloads; both themes pass an AA
   contrast check on the fixture pages.
10. [ ] DoD: `cargo fmt --check`, `cargo clippy --workspace
    --all-targets -- -D warnings`, `cargo test --workspace` green from
    `crates/`.

## 4. Out of scope

- New data, queries beyond presentation needs, or write surfaces.
- MCP server and CLI changes.
- Site (mambo.build) changes — the site is the style SOURCE, not a
  deliverable here.
- Historical data backfill or evidence-schema changes.

## 5. Permitted new dependencies

None. Self-hosted font files are static assets (licensed for
self-hosting: Space Grotesk, Inter, JetBrains Mono — all OFL), not
dependencies. No npm toolchain, no bundler, no CSS framework.

## Live seams

1. **Fixture-rendered templates vs the live read models** — rendering
   tests run on golden fixtures, not the live database. Live check:
   `docker compose build dashboard && docker compose up -d dashboard`,
   then every mockup surface is loaded at `http://127.0.0.1:8088/`
   against the real Postgres read models during the AC8 operator
   review, including at least one live in-flight run (the dogfood run)
   to prove in-place polling updates without reload.
2. **Semantic-color lint vs rendered output** — the lint walks
   templates/stylesheet statically. Live check: the AC8 review
   explicitly verifies on-screen that verified states render emerald
   and refusals render vermilion on the live pages.

## 6. Validation

- Fixture-driven rendering tests per §2.5 plus the semantic-color
  lint, the no-JS render, and the zero-external-origin assertion.
- Live check: `docker compose build dashboard && docker compose up -d
  dashboard`, then operator review at `http://127.0.0.1:8088/` against
  the mockup (AC8).
