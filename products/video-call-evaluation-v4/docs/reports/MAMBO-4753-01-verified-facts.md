# Verified facts — MAMBO-4753-01 (Rehearsal v4 Tailwind scanning, provider-blocked dedupe, visual UI polish)

Access date: 2026-12-27. Pinned base:
`6c0d79a19b1c8f8629a064bff0b11d32c65709d2` (`git rev-parse HEAD`; working
tree clean apart from the stage-plumbing directory before any edit in this
take). Every `file:line` citation in §1–§4 was read directly from that
pinned-base tree **before any implementation edit**. §5 records the baseline
commands run against that pinned tree; §6 records the post-edit validation
results, the diff path audit, and the locked-file audit.

Deliverable paths named by the ticket:

- `products/video-call-evaluation-v4/tailwind.config.ts`
- `products/video-call-evaluation-v4/app/globals.css`
- `products/video-call-evaluation-v4/app/layout.tsx`
- `products/video-call-evaluation-v4/components/RehearsalApp.tsx`
- `products/video-call-evaluation-v4/components/setup/SetupView.tsx`
- `products/video-call-evaluation-v4/components/interview/InterviewView.tsx`
- `products/video-call-evaluation-v4/components/states/StateView.tsx`
- `products/video-call-evaluation-v4/components/views.test.tsx`
- `products/video-call-evaluation-v4/tests/scaffold.test.ts`
- `products/video-call-evaluation-v4/docs/reports/MAMBO-4753-01-verified-facts.md`

## 1. Tailwind and Next.js configuration facts (pre-edit)

- `products/video-call-evaluation-v4/tailwind.config.ts:4` — `content` was
  `["./app/**/*.{ts,tsx}", "./src/**/*.{ts,tsx}"]`. The `./components/**`
  glob was absent, so Tailwind scanned neither `components/**` utility
  classes nor the component files; Preflight (`@tailwind base;`) still
  stripped native control styles while every component utility class was
  purged.
- `products/video-call-evaluation-v4/postcss.config.mjs:1-8` — PostCSS wires
  `tailwindcss` (`:3`) and `autoprefixer` (`:4`); unchanged in this take.
- `products/video-call-evaluation-v4/app/globals.css:1-3` — only the three
  `@tailwind` directives (`base`, `components`, `utilities`); no base layer.
- `products/video-call-evaluation-v4/app/layout.tsx:3` — already imports
  `./globals.css`; `:12` renders `<html lang="en">`; `:13` renders
  `<body>{children}</body>` with no body classes.
- `products/video-call-evaluation-v4/package.json:5` — `packageManager`
  `pnpm@10.34.10`; `:11` `build = next build`; `:13` `test = vitest run`;
  `:14` `lint = eslint . --max-warnings=0 && tsc --noEmit`; `:42` pins
  `tailwindcss` `3.4.19`. No dependency or lockfile change is required for
  this ticket (`pnpm-lock.yaml` stays untouched).
- `products/video-call-evaluation-v4/vitest.config.ts:24-29` — collects
  `tests/**`, `lib/**`, `app/**`, `components/**`, and `scripts/**`
  `*.test.{ts,tsx}`; `:30` excludes `tests/browser/**`.

## 2. Components and dedupe source facts (pre-edit)

### 2.1 `RehearsalApp.tsx`

- `components/RehearsalApp.tsx:89` — `failureSurface` state is
  `FailureSurface | null`; `phase` is `Phase | "setup"` at `:86`.
- `:111` and `:144` — both readiness paths set
  `{ surface: "provider_blocked", readiness }` when
  `capturePermitted === false`; `:196` also sets `provider_blocked` when
  session creation fails.
- `:371-375` — the global render was `{failureSurface ? (<section
  aria-label="Status notice"><StateView surface={failureSurface} ... /></section>) : null}`.
  There was no `phase`/`surface` guard, so in `setup` with a blocked
  readiness decision it rendered a second `StateView` right below the
  authoritative one already rendered by `SetupView`
  (`components/setup/SetupView.tsx:376-380`).
- `:312` `<main>` and `:313` header used neutral bare classes; `:315`
  `<h1 className="text-2xl font-semibold">Rehearsal v4</h1>` is asserted
  verbatim by `tests/scaffold.test.ts:63-65` and preserved unchanged.

### 2.2 `SetupView.tsx`

- `components/setup/SetupView.tsx:378-380` — renders the authoritative
  `provider_blocked` `StateView` inside `<div data-readiness-blocked="true">`
  whenever `!capturePermitted`.
- `:361` `data-disclosure-region="true"` disclosure panel; `:298-320` topic
  and preset text inputs (`name="topic"`, `name="presetId"`); `:323-357`
  duration and spend-cap `<fieldset>` native radio groups; `:394` capture
  sources `<ul>`; `:407` per-source `<li data-source=...>`; `:413`/`:425`
  source-selection checkboxes (`data-source-selection`), microphone checked,
  disabled, read-only, `aria-required="true"`; `:438` source-state span
  (`data-source-state`); `:442` `data-capture-control` enable buttons.
- Interactive contract: capture controls are disabled when
  `!capturePermitted || sourceIsBusy(state)`; radio `name`/`value`/`checked`
  and `onChange` wiring are preserved; no new control, no renamed label.

### 2.3 `StateView.tsx`

- `components/states/StateView.tsx:457-502` — renderer for all eleven
  declared surfaces; `:463-469` `<section role="status" aria-live="polite"
  aria-atomic="true" aria-label={content.title} data-surface={dataSurface}>`;
  `:469` bare `max-w-xl rounded-md border border-gray-300 p-6` class; there
  was no semantic tone mapping of any kind.
- `:478` `data-detail-code` on reason details; `:486` next-actions list
  `aria-label="Next actions"`; `:491` `data-next-action` action buttons.
- The `FailureSurface` union at `:68-110` includes `provider_blocked`,
  `connection_lost`, `cutoff`, `unsettled_usage`, `evaluation_failed`, and
  `expired_report`; the component must keep rendering all eleven surfaces.

### 2.4 `InterviewView.tsx`

- `components/interview/InterviewView.tsx:185-263` — active dashboard;
  `:194` `data-elapsed-seconds`, `:200` `data-duration-seconds`, `:206`
  `data-trusted-spend`, `:210` `data-spend-cap`; `:216-220` warning
  `role="status"` `aria-live="polite"` `aria-atomic="true"`
  `aria-label="Session limit warning"` `data-warning`; `:238` `data-source`
  list items; `:240` `data-source-state` spans; `:247` `data-connection`;
  `:249` `data-connection-state`; `:254` `data-end-action`; button text
  `End interview` at `:260` (asserted by existing tests, preserved).
- No readout carried `tabular-nums`; badges were unstyled plain text; the
  warning banner was already amber but with a bare `rounded` border; the end
  button was neutral grey.

## 3. Test harness and pre-edit coverage facts

- `components/views.test.tsx` at the pinned base is 1675 lines and covers
  `sourceStateLabel`, all eleven `StateView` surfaces, next-action wiring,
  `SetupView`, and `InterviewView`. It contained **no `RehearsalApp`
  component test** and no assertion on the `"Provider readiness blocked"`
  occurrence count (`grep -n "RehearsalApp\|Provider readiness blocked"
  components/views.test.tsx` returned no match for either). The ticket's
  dedupe criterion therefore needed a new component test asserting exactly
  one occurrence; no existing assertion had to be weakened or deleted, and
  no pre-existing assertion remained that encoded the duplicated count.
- `tests/scaffold.test.ts:15-68` covers the entry-point shell and root
  layout; `:63-65` asserts
  `<h1 class="text-2xl font-semibold">Rehearsal v4</h1>` exactly. This class
  string is preserved in `RehearsalApp.tsx`.
- `tests/scaffold.test.ts:1` opts into jsdom. No new dependency is needed to
  import `tailwind.config.ts` in the scaffold suite (Vite transforms
  TypeScript, and the config's only import is a type).
- No existing test in the product asserts a duplicate
  `"Provider readiness blocked"` count; existing DOM-contract assertions in
  `views.test.tsx` (radios, labels, `data-*` attributes, warning live
  regions, end-button text/disabled gate) all remain intact.

## 4. Selector and accessibility contract inventory (pre-edit, preserved)

The frozen DOM contract preserved by this take, read from the components and
suites above:

- `RehearsalApp`: `<main>`, `<header>`, `<h1>` text/class `Rehearsal v4`,
  `Phase: {phase}` badge, `Recheck readiness` / `Checking readiness...`
  button, `Start rehearsal` / `Starting rehearsal...` button and disabled
  condition, `<section aria-label="Status notice">`, `Rehearsal Report`
  heading and disclaimer paragraphs.
- `SetupView`: `aria-labelledby` section headings; `Topic` input
  `name="topic"`; `Interview preset (optional)` input `name="presetId"`;
  `Duration` group radios values `5/10/15` with labels `5 minutes` /
  `10 minutes` / `15 minutes`; `Spend cap (dollars)` group radios values
  `1..5` with labels `$1..$5`; `data-disclosure-region="true"`;
  `data-readiness-blocked="true"`; `data-source`, `data-source-selection`,
  `data-source-state`, `data-capture-control`; `Enable
  microphone/camera/screen` button labels; microphone required
  (`aria-required="true"`, checked, disabled, readOnly).
- `StateView`: `role="status"`, `aria-live="polite"`, `aria-atomic="true"`,
  `aria-label` = surface title, `data-surface`, `data-detail-code`,
  `aria-label="Next actions"`, `data-next-action`, action button labels.
- `InterviewView`: `aria-label="Active interview"`, `data-elapsed-seconds`,
  `data-duration-seconds`, `data-trusted-spend`, `data-spend-cap`,
  `role="status"` warning live region with `data-warning`, `data-source`,
  `data-source-state`, `data-connection`, `data-connection-state`,
  `data-end-action`, `End interview` button text and disabled gate.

No attribute, label, heading, role, field name, value, handler, or disabled
condition was removed or renamed. Styling was added strictly through
`className` tokens (static literals; no dynamic class-name fragments).

## 5. Baseline validation (pinned tree, before edits)

All commands run in `products/video-call-evaluation-v4/` after
`pnpm install --frozen-lockfile --ignore-workspace`:

- `pnpm run test` — **PASS**: `Test Files 23 passed (23)`, `Tests 1418
  passed (1418)`.
- `pnpm run lint` — **PASS** (exit 0): `eslint . --max-warnings=0 && tsc
  --noEmit` produced no findings.
- `pnpm run build` — **PASS** (exit 0): `next build` compiled, finished
  TypeScript, and generated the five static pages and nine API routes. This
  build was executed against the stashed pinned tree and the working changes
  were restored immediately afterward.

## 6. Implementation and post-edit validation

### 6.1 Changes delivered

- `tailwind.config.ts` — content now exactly
  `["./app/**/*.{ts,tsx}", "./components/**/*.{ts,tsx}", "./src/**/*.{ts,tsx}"]`,
  each glob once.
- `app/globals.css` — kept the three `@tailwind` directives and added a
  `@layer base` with `color-scheme: light` and the slate page canvas
  `@apply bg-slate-50 text-slate-900 antialiased`.
- `app/layout.tsx` — body now carries
  `className="bg-slate-50 text-slate-900 antialiased"`; `./globals.css`
  import preserved.
- `components/RehearsalApp.tsx` — added
  `providerBlockedInSetup = phase === "setup" && failureSurface?.surface === "provider_blocked" && !readiness.capturePermitted`
  and gates the global `StateView` with `failureSurface && !providerBlockedInSetup`.
  The `!readiness.capturePermitted` guard is required because `SetupView`
  renders the authoritative `provider_blocked` `StateView` only when
  `!capturePermitted`; a `provider_blocked` surface that arises while capture
  is permitted (for example a failed `POST /api/sessions` in `handleCreateAndStart`)
  is not covered by `SetupView` and therefore still renders through the
  global `StateView`. Every other surface and `provider_blocked` outside
  setup also still renders through the global `StateView`. Styled shell, phase badge, primary Start
  action (`bg-indigo-600 ... disabled:bg-slate-200 disabled:text-slate-500`),
  secondary Recheck action, and report card; `<h1>` class kept verbatim.
- `components/states/StateView.tsx` — exported static literal
  `STATE_SURFACE_TONE_CLASSES` for `rose` / `amber` / `neutral` and
  `stateSurfaceTone`; rose for blocked/revoked/expired/denied/unavailable/
  failed/unsettled/recovery surfaces, amber for `cutoff`/`connection_lost`,
  neutral fail-closed for unknown runtime surfaces; styled alert card,
  heading, description, detail list, and action buttons. Also exported the
  source-state badge mapping (`SOURCE_STATE_BADGE_CLASSES` and
  `sourceStateBadgeClass`) next to `sourceStateLabel`; `SetupView` and
  `InterviewView` now import it instead of keeping duplicate local copies.
- `components/setup/SetupView.tsx` — card panels, slate palette, styled text
  inputs with `focus-visible:ring-2 focus-visible:ring-indigo-500`, native
  `input[type="radio"]` pill cards with visible focus rings, responsive
  `grid gap-4 sm:grid-cols-3` capture cards with semantic status badges and
  secondary Enable buttons, disclosure panel, and the authoritative
  `provider_blocked` `StateView` inside `data-readiness-blocked`.
- `components/interview/InterviewView.tsx` — studio dashboard cards with
  `tabular-nums` on elapsed/duration/trusted spend/spend cap readouts,
  amber warning banner, semantic source/connection badges, and rose
  destructive `End interview` control while keeping all frozen attributes
  and labels.
- `components/views.test.tsx` — added tests for: StateView rose/amber/neutral
  static tone mapping and rendered classes; SetupView styled inputs, native
  radio cards, capture grid/cards/badges, secondary buttons, disclosure
  panel, and rose provider-blocked StateView; InterviewView `tabular-nums`,
  amber warning, semantic badges, rose End control; `RehearsalApp` renders
  `"Provider readiness blocked"` exactly once in setup, keeps other surfaces
  in the global `StateView`, keeps `provider_blocked` in the global
  `StateView` outside setup, renders exactly one `"Provider readiness
  blocked"` notice through the global `StateView` when a permitted setup's
  `POST /api/sessions` fails (the session-creation-failure path), and styles
  primary/secondary shell actions.
- `tests/scaffold.test.ts` — added a unit test asserting the Tailwind content
  globs are the three required globs each exactly once, plus a root-layout
  test asserting the slate body classes.

### 6.2 Final validation results (post-edit tree)

All commands run in `products/video-call-evaluation-v4/`:

- `pnpm run test` — **PASS**: `Test Files 23 passed (23)`, `Tests 1432
  passed (1432)` (14 new tests added; no existing test deleted, renamed,
  skipped, or weakened).
- `pnpm run lint` — **PASS** (exit 0): `eslint . --max-warnings=0 && tsc
  --noEmit` with zero warnings/errors.
- `pnpm run build` — **PASS** (exit 0): `next build` compiled successfully
  (TypeScript finished, 5 static pages, 9 API routes). Built CSS contains
  the component utilities (e.g. `bg-rose-50`, `sm:grid-cols-3`), confirming
  Tailwind now scans `components/**`.

### 6.3 Diff path audit

Changed/created tracked paths in this take (all under
`products/video-call-evaluation-v4/`):

- `app/globals.css`
- `app/layout.tsx`
- `components/RehearsalApp.tsx`
- `components/interview/InterviewView.tsx`
- `components/setup/SetupView.tsx`
- `components/states/StateView.tsx`
- `components/views.test.tsx`
- `tailwind.config.ts`
- `tests/scaffold.test.ts`
- `docs/reports/MAMBO-4753-01-verified-facts.md`

Every path is one of the ticket's deliverable paths; no file outside the
product directory is touched. `package.json` and `pnpm-lock.yaml` are
unchanged; no dependency was added or upgraded.

### 6.4 Locked-file audit

`.lockedfiles:5-18` protects `contracts/schemas/*`, `contracts/tests/*`,
`docs/policies/*`, `docs/architecture/adr/*`,
`docs/architecture/reference-architecture.md`, `docs/critiques/*`,
`docs/tickets/phase-1/*`, `.agent/workflows/*`, `.github/workflows/*`,
`infra/plane-b/*`, `infra/plane-b/sudoers.d/*`, `.lockedfiles`, `.gitignore`,
and `AGENTS.md`. None of the changed or created paths matches any glob. No
blocker.
