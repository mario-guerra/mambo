# MAMBO-V4-UI-01 — Rehearsal v4 Tailwind CSS fix, StateView deduplication, and visual UI polish

**Sprint:** S6
**Priority:** P0
**Effort:** S
**Status:** PROPOSED
**Depends on:** None
**Spec basis:** MAMBO-E-03 epic AC-14, AC-21, AC-24, AC-29; architecture C10.

## 1. Why

When running `products/video-call-evaluation-v4` locally, the browser renders completely unstyled raw HTML with a duplicated "Provider readiness blocked" block:

1. `products/video-call-evaluation-v4/tailwind.config.ts` only scans `./app/**/*.{ts,tsx}` and `./src/**/*.{ts,tsx}` — it omits `./components/**/*.{ts,tsx}`. Tailwind Preflight (`@tailwind base;`) strips all native browser button, input, heading, and list styles, while Tailwind purges every utility class inside `components/`.
2. `SetupView` already renders `<StateView surface={{ surface: "provider_blocked", readiness }} />` when `!readiness.capturePermitted`, and `RehearsalApp` renders a second `<StateView>` for `provider_blocked` right below it.
3. The original epic omitted visual design direction, leaving `SetupView`, `InterviewView`, and `StateView` as bare wireframes.

## 2. Required change

Deliverable paths:
- products/video-call-evaluation-v4/tailwind.config.ts
- products/video-call-evaluation-v4/app/globals.css
- products/video-call-evaluation-v4/app/layout.tsx
- products/video-call-evaluation-v4/components/RehearsalApp.tsx
- products/video-call-evaluation-v4/components/setup/SetupView.tsx
- products/video-call-evaluation-v4/components/interview/InterviewView.tsx
- products/video-call-evaluation-v4/components/states/StateView.tsx
- products/video-call-evaluation-v4/components/views.test.tsx
- products/video-call-evaluation-v4/tests/scaffold.test.ts

Invariants:
- INV-02
- INV-04
- INV-08

### 2.1 Fix Tailwind CSS content scanning
- Update `products/video-call-evaluation-v4/tailwind.config.ts` so `content` includes `"./app/**/*.{ts,tsx}"`, `"./components/**/*.{ts,tsx}"`, and `"./src/**/*.{ts,tsx}"`.
- Ensure `app/layout.tsx` imports `./globals.css` and sets clean base body classes (`bg-slate-50 text-slate-900 antialiased`).

### 2.2 Deduplicate `provider_blocked` notice in `RehearsalApp`
- While `phase === "setup"`, `SetupView` already renders the authoritative `provider_blocked` `StateView`. `RehearsalApp` must not render a duplicate `<StateView>` when `phase === "setup"` and `failureSurface?.surface === "provider_blocked"`.
- Non-duplicate surfaces (e.g., `connection_lost`, `cutoff`, `unsettled_usage`, `evaluation_failed`, `expired_report`, or `provider_blocked` outside setup) must continue to render via `StateView`.

### 2.3 Visual design and UI polish
Apply a cohesive, high-contrast modern light studio aesthetic using Tailwind utility classes only (no new dependencies):
- **Palette & surfaces:** Page canvas `bg-slate-50`; elevated cards `bg-white rounded-xl border border-slate-200 shadow-sm p-6`; calm disclosure panel `bg-slate-50 border border-slate-200 rounded-xl p-5`; deep slate headings (`text-slate-900`), readable body (`text-slate-700`), muted secondary copy (`text-slate-500`).
- **Typography & numerals:** Crisp typographic hierarchy with `tabular-nums` on elapsed time, duration, and dollar spend readouts.
- **Interactive controls:**
  - Text inputs with visible border, rounded corners, padding, placeholder styling, and `focus-visible:ring-2 focus-visible:ring-indigo-500`.
  - Duration (`5`, `10`, `15 minutes`) and spend cap (`$1`–`$5`) radio groups styled as clean selectable pill/card labels while keeping native `<input type="radio">` semantics intact.
  - Primary actions (`Start rehearsal`) styled with `bg-indigo-600 text-white hover:bg-indigo-700 disabled:bg-slate-200 disabled:text-slate-500 disabled:cursor-not-allowed`.
  - Secondary actions (`Recheck readiness`, `Enable microphone/camera/screen`) styled as crisp bordered buttons with clear hover, focus-visible, and disabled states.
  - Destructive/end action (`End rehearsal`) styled cleanly with high-visibility rose/red styling.
- **Semantic state & status badges:**
  - `StateView`: Styled semantic alert cards (rose tint/border for blocked/revoked/expired/denied/unavailable/failed states; amber tint/border for cutoff/connection_lost) with clear heading, explanation, reason list, and styled action buttons.
  - `SetupView` capture sources: Responsive card layout (`grid gap-4 sm:grid-cols-3`) with per-source status badge, checkbox control, and enable button.
  - `InterviewView`: Clear studio dashboard layout with prominent time and spend cards (`tabular-nums`), semantic amber warning banner when warning is active, source status badges, connection badge, and end button.
- **Strict contract and test preservation:**
  - Preserve every existing `data-*` attribute, ARIA role/label/live region, form field name, label text, and behavioral contract across `SetupView`, `InterviewView`, `StateView`, and `RehearsalApp`.
  - Do not weaken, skip, or delete any existing test.

## 3. Acceptance criteria
- [ ] `products/video-call-evaluation-v4/tailwind.config.ts` includes `"./components/**/*.{ts,tsx}"` in `content`, verified by a unit test.
- [ ] When `RehearsalApp` renders in `setup` phase with blocked readiness, `"Provider readiness blocked"` appears exactly once in the DOM (no duplicate `StateView`), verified by a component test.
- [ ] `SetupView`, `InterviewView`, `StateView`, and `RehearsalApp` use cohesive Tailwind card, form, button, badge, and alert styling while preserving all existing `data-*` attributes, ARIA semantics, and truthful state rendering.
- [ ] `pnpm run test`, `pnpm run lint`, and `pnpm run build` all pass in `products/video-call-evaluation-v4/` with zero warnings and zero skipped/deleted tests.

## 4. Out of scope
Provider readiness verification logic, API route contracts, session lifecycle authority, media capture adapter internals, evaluation engine, retention jobs, and any files outside `products/video-call-evaluation-v4/`.

## 5. Permitted new dependencies
None. Use only the existing pinned Tailwind CSS (`3.4.19`), React, and Next.js packages.

## 6. Validation
Run from `products/video-call-evaluation-v4/`:
- `pnpm run test`
- `pnpm run lint`
- `pnpm run build`
