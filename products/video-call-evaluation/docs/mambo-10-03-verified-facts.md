# MAMBO-10-03-01 — verified facts

Post-edit implementation record for "Version controller snapshots and add
real-page render regression coverage". All work is confined to
`products/video-call-evaluation/`.

## 1. The bug this member fixes

Before this change, `app/page.tsx`'s `useSyncExternalStore` snapshot
callbacks returned `controller.phase` only (baseline `app/page.tsx:28-32`,
commit preceding this one). `controller.phase`'s setter already notified
every subscribed listener on every assignment, but several rendered
controller mutations (`setConsent`, `acquireCameraAndMicrophone`,
`acquireScreen`, `reacquireInput`, input-loss handling) call
`this.notifyChange()` directly without changing `phase`. React's
`useSyncExternalStore` compares the *snapshot value*, not merely whether
`onChange` fired; because the snapshot (`phase`) was unchanged, React
skipped re-rendering for every one of those mutations even though
`controller.inputs`/`canStart()` had changed. This is why, for example,
toggling consent or completing camera/microphone/screen acquisition did not
visibly update the rendered Start Session button.

## 2. Controller snapshot mechanics (file:line)

- Private version field: `src/realtimeController.ts:102`
  (`private _stateVersion = 0;`), deterministic zero initialization.
- Read-only accessor: `src/realtimeController.ts:115-117`
  (`stateVersion(): number { return this._stateVersion; }`).
- Centralized notification path (single path, version incremented exactly
  once *before* listener invocation): `src/realtimeController.ts:131-134`:
  ```ts
  notifyChange(): void {
    this._stateVersion += 1;
    for (const listener of this.listeners) listener();
  }
  ```
- `phase`'s setter now routes through the centralized path instead of
  looping over `listeners` itself: `src/realtimeController.ts:109-112`
  (`set phase(value) { this._phase = value; this.notifyChange(); }`). Every
  one of the fifteen `this.phase = …` assignment sites in
  `src/realtimeController.ts` (lines 225, 260, 271, 303, 336, 339, 552, 559,
  569, 575, 584, 589, 610, 615, 619) now advances the snapshot version
  through this single setter, with no separate listener-invocation path
  left for phase changes.
- `subscribe`: `src/realtimeController.ts:119-122` (unchanged lifecycle:
  adds/removes from the `Set<() => void>`).

## 3. Rendered controller field → mutation → notification path

Audited every controller field actually read by `app/components/HomeView.tsx`
(the component `app/page.tsx` renders) and its descendants
(`app/components/AppBar.tsx`, `Landing.tsx`, `LiveSession.tsx`,
`Results.tsx`):

| Rendered field | Mutation site(s) | Notification path |
|---|---|---|
| `controller.phase` | every `this.phase = …` assignment (`src/realtimeController.ts:225,260,271,303,336,339,552,559,569,575,584,589,610,615,619`) | `set phase` → `notifyChange()` (`:109-112`) |
| `controller.inputs.consent` | `setConsent` (`:166-169`) | explicit `this.notifyChange()` (`:168`) |
| `controller.inputs.camera` / `.microphone` | `acquireCameraAndMicrophone` (`:171-178`), `reacquireInput` camera/microphone branch (`:245-258`), `handleInputLoss` (`:205-209`) | explicit `this.notifyChange()` (`:177` for `acquireCameraAndMicrophone`, `:261` for `reacquireInput`'s shared post-branch call, `:208` for `handleInputLoss`) |
| `controller.inputs.screen` | `acquireScreen` (`:190-196`), `reacquireInput` screen branch (`:236-244`) | explicit `this.notifyChange()` (`:195` for `acquireScreen`, `:261` for `reacquireInput`'s shared post-branch call) |
| `controller.canStart()` (derived from the four `inputs` fields above) | same mutation sites as `inputs.*` | same notification calls as above |
| `controller.lastReport` / `controller.getFailure()` (error-banner state) | `runEvaluation` (`:609-622`), set together with `this.phase = "results"` / `"error"` in the same synchronous block | `set phase` → `notifyChange()` (phase and report/failure are assigned together, so the version advance that renders `phase === "results"`/`"error"` is the same advance that makes the new report/failure visible) |
| `controller.getCameraStream()` / `controller.getScreenStream()` | `acquireCameraAndMicrophone`, `acquireScreen`, `reacquireInput` (same sites as the corresponding `inputs.*` field) | same `notifyChange()` calls as above; `HomeView.tsx`'s two `useEffect`s (camera: `:45-48`, screen: `:50-52`) that bind these streams to `<video>` elements are keyed on `controller.inputs.camera`/`controller.inputs.screen`/`controller.phase`, which already change on every stream-acquiring mutation |
| `controller.frameIntervalSeconds` | set once in `startSession` (`:275`), between the `this.phase = "connecting"` assignment (`:271`) and the next `this.phase = "awaiting_greeting"` assignment (`:303`) | **not** the `"connecting"` notification: the version advance that actually makes the new `frameIntervalSeconds` value visible to a rendered snapshot comparison is the subsequent `set phase` → `notifyChange()` call at the `"awaiting_greeting"` assignment (`:303`), since that is the first notification to fire after the field is set; the `"connecting"` notification at `:271` precedes the assignment and therefore cannot carry it |

`controller.transcript`, `controller.usageState()` (spend/cutoff ledger
state), and `controller.micEnabled()`/`greetingSucceeded()` are **not**
read anywhere in `app/components/HomeView.tsx` or its descendants (verified
by `grep -n` across `app/**/*.tsx`), so no rendered-state notification gap
exists for them; no new notification call was added for these fields, per
the ticket's "repair only audit-proven missing notification paths"
instruction. Spend/usage/frame-cap/input-loss guardrails are only
*rendered* through the `phase` transitions they already drive via
`pauseLiveActivity` (`src/realtimeController.ts:222-226`), which is already
covered above.

No duplicate notification calls were added. `handleInputLoss` (`:205-209`)
and `reacquireInput` (`:235-262`) retain their pre-existing pattern of a
conditional `this.phase = …` assignment followed by an unconditional
`this.notifyChange()` call for the `inputs` mutation — this dual-call shape
pre-dates this ticket (both calls already existed before this change; only
each call's effect changed, from a raw listener loop to the versioned
`notifyChange()` path) and is required because the `inputs` mutation must
still notify when the phase-change branch is skipped (e.g., `reacquireInput`
while not in `paused_input_loss`).

## 4. Page client/server snapshot callbacks

`app/components/HomeView.tsx:35-39`:

```ts
useSyncExternalStore(
  (onChange) => controller.subscribe(onChange),
  () => controller.stateVersion(),
  () => controller.stateVersion(),
);
```

Both the client snapshot (2nd argument) and the server snapshot (3rd
argument) return `controller.stateVersion()`. All rendered values
(`controller.phase`, `controller.inputs`, `controller.canStart()`,
`controller.lastReport`, `controller.getFailure()`, `controller.
getCameraStream()`/`getScreenStream()`, `controller.frameIntervalSeconds`)
continue to be read directly from the controller instance in the JSX below
(`app/components/HomeView.tsx:143-211`), unchanged from before this ticket;
only the invalidation signal changed from `phase` to `stateVersion()`.

## 5. Controller and adapter construction paths

- Production default (unchanged behavior): `app/components/HomeView.tsx:18-24`
  constructs `new RealtimeSessionController(createBrowserAdapters({
  cameraVideo: …, screenVideo: … }))` — byte-for-byte the same construction
  call the pre-ticket tree made.
- `createBrowserAdapters` itself: `src/browser/adapters.ts:11` — unchanged.
- `app/page.tsx:1-6` (unchanged production wrapper): its only two
  statements are the `HomeView` import and `export default function
  Page() { return <HomeView />; }` — a plain Next.js App Router page file
  with only a default export, which is what Next.js's page-file type
  checking (`next build`'s "Linting and checking validity of types" step)
  requires. (An earlier remediation attempt added an optional
  `adaptersFactory` prop straight to `Page`'s signature so tests could
  inject fakes through it; `next build` rejected this with "Type
  'HomeProps | undefined' does not satisfy the constraint 'PageProps'"
  because Next.js generates a type check requiring every page's default
  export to accept its own `{ params?, searchParams? }` `PageProps`
  shape, not an arbitrary custom props type. That attempt was reverted;
  `app/page.tsx` and `app/components/HomeView.tsx`'s `HomeView()` (no
  props) are therefore exactly what they were before this ticket's first
  pass added an unneeded, build-breaking seam.)
- Real-page jsdom construction seam:
  `tests/homePageRender.test.tsx:22-27` uses Vitest's `vi.mock("@/src/browser/adapters", …)`
  to replace the one module `app/components/HomeView.tsx:4` imports
  `createBrowserAdapters` from, with a factory that returns a fresh
  `tests/testAdapters.ts` `makeFakeAdapters().adapters` fake on every call.
  This is narrower than a component-prop seam (ticket §"Adapter injection
  seam": "do not add the seam if existing construction is already
  testable") — it requires **zero** production source change, and
  `tests/homePageRender.test.tsx:56,62,86` render the literal, unmodified
  `app/page.tsx` default export (`import Page from "@/app/page"`), not a
  copied or simplified tree. No mutable global, environment switch, or
  runtime dependency was introduced: the replacement is Vitest's
  standard per-test-file module mock, torn down automatically between
  test files, and has zero effect on `next build`'s real module
  resolution.

## 6. Test runner environment and tooling facts

- `vitest.config.ts:8-11`: default `test.environment` remains `"node"` —
  every pre-existing controller/route/store/schema/evidence/contract/
  config/security/productionWiring test (11 files) continues to run in the
  plain Node environment with no behavior change.
- `vitest.config.ts:17-23`, `plugins: [react()]` from `@vitejs/plugin-react`
  (devDependency, pinned `4.7.0`, compatible with the installed `vite@5.4.21`
  peer that `vitest@2.1.8` already resolves): required only so that the new
  jsdom test's JSX (`tests/homePageRender.test.tsx`) gets a working React
  JSX transform — verified empirically: without the plugin, rendering any
  JSX in a Vitest+jsdom test fails with `ReferenceError: React is not
  defined` (Vitest's bare esbuild transform does not inject the JSX runtime
  import that `tsconfig.json`'s `"jsx": "preserve"` leaves unresolved).
  `next build`'s own JSX transform (Next's SWC/webpack pipeline) is
  untouched by this Vitest-only config.
- `tests/homePageRender.test.tsx:1` opts into
  `// @vitest-environment jsdom` for only that one test file (Vitest's
  documented per-file environment override), leaving the global `"node"`
  default untouched for every other test file.
- New devDependencies, all from the ticket's explicit allow-list, pinned
  exact versions, dev-only, no runtime dependency added
  (`package.json` `devDependencies`): `jsdom@31.0.1`,
  `@testing-library/react@16.3.3`, `@testing-library/dom@10.4.2`,
  `@vitejs/plugin-react@4.7.0`. `@testing-library/user-event` (also on the
  ticket's allow-list) was **not** added: the required consent-click and
  button-click interactions are fully covered by `fireEvent` from
  `@testing-library/react`/`@testing-library/dom`
  (`tests/homePageRender.test.tsx`), so `user-event` is not required to
  execute the real-page jsdom tests and the ticket permits allow-listed
  packages "only when required" — an unused dependency is out of scope
  regardless of allow-list membership.
  `package-lock.json` was regenerated by `npm install` (npm-generated;
  verified via a clean `npm ci` after the change, which reproduces the same
  tree and passes `npm test`/`npm run lint`/`npm run build`).
- `npm ci`, `npm test` (122 tests across 12 files, including the 3 new
  render-boundary tests and 5 new controller version tests), `npm run lint`
  (`tsc --noEmit`, zero errors), and `npm run build` (`next build`,
  successful static/dynamic route generation) were all executed from
  `products/video-call-evaluation/` against the final tree and passed.

## 7. Complete list of files changed by this member

- `src/realtimeController.ts` — state-version field/accessor, centralized
  `notifyChange()`, `phase` setter routed through it.
- `app/page.tsx` — thin default-export Next.js page wrapper around
  `HomeView`, unchanged from the pre-ticket tree (see §5 for the reverted
  seam attempt).
- `app/components/HomeView.tsx` (new; moved from the prior `app/page.tsx`
  content) — `useSyncExternalStore` bound to `controller.stateVersion()`
  for both client and server snapshots. Carries no test-only
  prop/seam: the real-page test drives offline fakes through a
  `vi.mock` of `src/browser/adapters` instead (§5), so `HomeView()` takes
  no props and its construction call is identical to the pre-ticket
  `app/page.tsx`'s.
- `tests/realtimeController.test.ts` — added the "MAMBO-10-03" describe
  block: deterministic initial version, two-successive-operations distinct
  versions, consent-mutation version advance, listener-observes-incremented-
  version, and version advance across `startSession`'s phase transitions.
- `tests/homePageRender.test.tsx` (new) — mocks `src/browser/adapters`
  (§5) and renders the real `app/page.tsx` default export for 3 jsdom
  render-boundary tests: initial disabled Start Session, checked consent
  checkbox on click, disabled-through-partial-readiness, enabled only after
  consent + camera + microphone + screen.
- `tests/productionWiring.test.ts` — updated the two file reads from
  `"app/page.tsx"` to `"app/components/HomeView.tsx"` (the file now holding
  the audited production wiring) so the existing F3/F8 static-source
  regression guards keep inspecting the real implementation.
- `tests/security.test.ts` — added `"app/components/HomeView.tsx"` to the
  browser-executed-module `OPENAI_API_KEY`-absence check alongside the
  pre-existing `"app/page.tsx"` entry, since the implementation moved there.
- `vitest.config.ts` — added `@vitejs/plugin-react`'s `plugins: [react()]`
  entry (JSX transform for the new jsdom test only); `test.environment`
  default unchanged.
- `package.json` / `package-lock.json` — added the four allow-listed
  devDependencies actually required to execute the real-page jsdom tests,
  described in §6 (remediation pass: removed the unused
  `@testing-library/user-event` devDependency and regenerated
  `package-lock.json` with `npm install`); no runtime dependency, no script
  change.
- `docs/mambo-10-03-verified-facts.md` (this file; remediation pass:
  corrected stale `file:line` citations in §3–§5 against the final tree).

No API, database model, message payload, route, server consumer, provider
protocol, visual/copy, or runtime-dependency change was made. No locked
path (per `.lockedfiles` at the repository root) was touched. No
instruction-smuggling attempt was observed in the ticket text.
