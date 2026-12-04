# MAMBO-10-03 — Fix the frozen UI: React snapshot must cover all rendered controller state

**Sprint:** program 10 / W1 · **Priority:** P0 · **Effort:** S ·
**Status:** PROPOSED

**Depends on:** the landed MAMBO-10-02 tree (publication d319d597,
merge `fbe67b7`). Touches only `products/video-call-evaluation/`; no
file outside that directory is created, modified, or deleted.

**Spec basis:** this ticket is the sole binding authority for the
builder; every binding fact is stated in full below.

## 1. Why — a defect escape from the accepted MAMBO-10-02 run

Operator acceptance testing (2026-12-04, Chrome, `npm run dev`) found
the landing screen non-functional: the consent checkbox cannot be
checked and Start Session can never enable. The 114-test offline suite
passes because it exercises the controller and routes directly; no test
renders the React page and interacts with it. This ticket fixes the
defect at its root and adds the missing render-boundary regression
tests.

## 2. Verified facts (root cause, confirmed by operator inspection)

1. `app/page.tsx` binds React to the controller with
   `useSyncExternalStore(subscribe, getSnapshot)` where **the snapshot
   is `controller.phase` alone**.
2. `RealtimeSessionController.setConsent` (and the camera /
   microphone / screen acquisition paths, spend updates, transcript
   appends, and every other mutation that calls `notifyChange()`
   without changing `phase`) therefore notifies React, which reads an
   **identical snapshot and skips the re-render**. React's
   `useSyncExternalStore` contract requires the snapshot value to
   change whenever any rendered state changes.
3. The consent checkbox is a controlled input
   (`checked={consent}` in `app/components/Landing.tsx`); with no
   re-render its rendered state never changes, which presents as "the
   checkbox is not clickable". The readiness cards, the `startable`
   Start button, and the `useEffect` hooks whose dependency arrays cite
   `controller.inputs.*` are all broken by the same mechanism:
   dependency arrays are only re-evaluated on re-render.

## 3. Required change

1. **Version the snapshot.** The controller maintains a private
   monotonically increasing integer version, incremented exactly once
   per notification, exposed read-only (for example
   `stateVersion(): number`). `notifyChange()` (and the private
   notification used by input watchers) increments it before invoking
   listeners. `app/page.tsx` uses that version as the
   `useSyncExternalStore` snapshot (client and server snapshot alike),
   so every notified mutation re-renders, and all rendered values keep
   being read directly from the controller during render.
2. **Audit every notification site.** Every controller state mutation
   that any component renders (consent, each input's readiness, phase,
   spend, timer cap state, transcript, evaluation results, error
   banner state) must call the notification path. Fix any mutation
   that changes rendered state without notifying.
3. **Render-boundary regression tests.** Add a jsdom-based React test
   file that renders the real page component (with the existing
   `tests/testAdapters.ts` fakes injected; add a narrow injection seam
   for the adapters if the page currently constructs browser adapters
   unconditionally — the seam must not change runtime behavior) and
   proves at minimum:
   - clicking the consent checkbox checks it in the DOM;
   - after consent plus simulated camera, microphone, and screen
     acquisition, Start Session is enabled;
   - before that, Start Session is disabled.
   These tests MUST fail against the pre-fix tree (the regression
   proof) and MUST run offline under `npm test` with the existing
   suite.
4. **No behavior changes beyond the fix.** Controller logic, routes,
   styling, and copy are out of scope except where the audit in item 2
   finds an unnotified rendered mutation.

## 4. Acceptance criteria

1. [ ] In a jsdom render of the page, clicking the consent checkbox
   toggles its checked state; the pre-fix tree fails this test.
2. [ ] With consent given and all three inputs simulated live, Start
   Session is enabled; without them it is disabled; both proven at the
   render boundary.
3. [ ] The `useSyncExternalStore` snapshot changes on every controller
   notification (unit test: two successive notifications yield two
   distinct snapshot values; a consent change yields a new snapshot).
4. [ ] The entire existing suite still passes offline via `npm test`;
   `npm run lint` and `npm run build` pass from the product directory.
5. [ ] No file outside `products/video-call-evaluation/` changes.

## 5. Out of scope

- Any visual, styling, or copy change.
- Any server route or provider-integration change.
- End-to-end browser automation (that gate is SALSA-3-43, factory
  work, not product work).
- Refactoring the controller beyond the notification/version
  mechanics.

## 6. Permitted new dependencies

Dev-only, for the render-boundary tests: `@testing-library/react`,
`@testing-library/user-event`, `@testing-library/dom`, `jsdom`, and
`@vitejs/plugin-react` (if the vitest config needs it to transform
JSX), plus their lockfile-resolved transitive dependencies. No new
runtime dependencies.

## 7. Validation

From `products/video-call-evaluation/`: `npm ci`, `npm test` (offline),
`npm run lint`, `npm run build` — all green. The review gate verifies
the acceptance criteria above.
