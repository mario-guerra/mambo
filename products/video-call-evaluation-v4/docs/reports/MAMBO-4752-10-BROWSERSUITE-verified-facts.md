# Verified facts — MAMBO-4752-10-BROWSERSUITE (real-browser Playwright harness and activation suite)

Access date: 2026-12-27. Pinned base: `79d5370b1aeb6cdb5101eb3a4563c034cc2dcd37`
(`git rev-parse HEAD`, working tree clean apart from this take's new and
edited files). Every `file:line` citation below was read directly from this
tree.

## 1. Deliverable-file state at the pinned base

Ticket `Deliverable paths:` block, and what was found:

- `products/video-call-evaluation-v4/tests/playwright/activation.spec.ts` —
  **absent** at the pinned base (`ls products/video-call-evaluation-v4/tests`
  listed only the Vitest suites `provider-facts.test.ts`,
  `scaffold.test.ts`, `session-create.test.ts`,
  `recovery-snapshot-route.test.ts`, `contracts.test.ts`, `log-seam.test.ts`,
  `lifecycle-route.test.ts`; no `tests/playwright` directory existed).
  Created in this take.
- `products/video-call-evaluation-v4/tests/playwright/harness/index.html` —
  **absent** at the pinned base. Created in this take (the minimal
  test-only harness: one HTML file with one inline module script).
- `products/video-call-evaluation-v4/playwright.config.ts` — **present**
  (`testDir: "./tests/browser"` at `:4`, base URL `http://127.0.0.1:3000` at
  `:10`, one `chromium` project at `:13-18`, no `webServer`, no headless
  fake-media flags). Edited in this take.
- `products/video-call-evaluation-v4/package.json` — **present**
  (`test:browser` = `playwright test` at `:15`). Edited in this take: the
  `test:browser` script now runs the deterministic install step first
  (see §5). No dependency entry was changed.
- `products/video-call-evaluation-v4/package-lock.json` — **does not exist
  and is not created by this take**. This product is pnpm-owned
  (`package.json:5` `"packageManager": "pnpm@10.34.10"`) and its lockfile of
  record is `pnpm-lock.yaml`, as recorded in
  `docs/reports/MAMBO-4752-10-verified-facts.md` §3-§4. Creating a second
  lockfile would contradict the product's package manager and add a
  dependency artifact outside the Playwright pins. See §3.

No production UI file and no server route is created or modified: the
changed non-test paths are `playwright.config.ts` and the `test:browser`
script in `package.json`, plus this report.

## 2. `.lockedfiles` protection status

- `.lockedfiles:5-18` protects `contracts/schemas/*`, `contracts/tests/*`,
  `docs/policies/*`, `docs/architecture/adr/*`,
  `docs/architecture/reference-architecture.md`, `docs/critiques/*`,
  `docs/tickets/phase-1/*`, `.agent/workflows/*`, `.github/workflows/*`,
  `infra/plane-b/*`, `infra/plane-b/sudoers.d/*`, `.lockedfiles`,
  `.gitignore`, `AGENTS.md`.
- **Status: no blocker.** The paths created or modified in this take
  (`tests/playwright/activation.spec.ts`,
  `tests/playwright/harness/index.html`, `playwright.config.ts`,
  `package.json`, and this report) match none of those globs. No locked
  file was created, modified, or deleted.

## 3. Playwright pins and lockfile state

- Direct devDependency pins, read from the pinned base and unchanged:
  `package.json:23` `"@playwright/test": "1.65.2"` and `package.json:34`
  `"playwright": "1.65.2"` — exact versions, no caret or tilde range.
- Lockfile importer entries, unchanged:
  `pnpm-lock.yaml:21-23` (`'@playwright/test'` specifier/version `1.65.2`)
  and `pnpm-lock.yaml:54-56` (`playwright` specifier/version `1.65.2`).
- Lockfile package records, unchanged: `pnpm-lock.yaml:551`
  (`'@playwright/test@1.65.2'`), `:2045` (`playwright-core@1.65.2`), `:2050`
  (`playwright@1.65.2`); dependency edges at `:3004-3006`
  (`@playwright/test@1.65.2` -> `playwright: 1.65.2`) and `:4569-4571`
  (`playwright@1.65.2` -> `playwright-core: 1.65.2`).
- **No lockfile change is required or made.** Evidence: `pnpm install
  --frozen-lockfile --ignore-workspace` from
  `products/video-call-evaluation-v4` succeeded against the committed
  lockfile with no dependency added (executed in this take, §7).
- Offline browser toolchain: `PLAYWRIGHT_BROWSERS_PATH=/usr/local/playwright-browsers`
  contains `chromium-1255`, `chromium_headless_shell-1255`, and
  `ffmpeg-1013`; `playwright-core@1.65.2`'s `browsers.json` requires
  `chromium=1255`, `chromium-headless-shell=1255`, `ffmpeg=1013`. The
  revision matches the pinned Playwright version, so no browser download
  occurs during the suite.

## 4. Product test entrypoint and `config/test-commands.v2.toml`

**Case applied: `config/test-commands.v2.toml` is unchanged, and the suite is
reachable from the product's registered Playwright entrypoint without a
registration change.**

Evidence:

- The verified-facts report consumed by this member
  (`docs/reports/MAMBO-4752-10-verified-facts.md` §5) records the product's
  Playwright test entrypoint as `package.json:15`, `test:browser = playwright
  test`, and records that the registered repository command `pnpm run test`
  is the Vitest suite only and "explicitly excludes Playwright execution
  (`config/test-commands.v2.toml:110-112`)".
- `config/test-commands.v2.toml:103-128` registers four commands for this
  product, in order: `pnpm install --frozen-lockfile --ignore-workspace`
  (`:114-116`), `pnpm run build` (`:118-120`), `pnpm run test` (`:122-124`),
  `pnpm run lint` (`:126-128`). The comment at `:110-112` documents that
  `test` runs the committed Vitest suite only and never invokes Playwright or
  downloads a browser; that contract is preserved by leaving
  `package.json:13` (`"test": "vitest run"`) untouched.
- Therefore the product test entrypoint that executes the suite is the
  product-local `test:browser` script (`package.json:15`), which this take
  points at the committed suite through `playwright.config.ts`
  (`testDir: "./tests/playwright"`). No command was added to, removed from,
  or reordered in `config/test-commands.v2.toml`.
- This matches the repository's existing precedent: product v3 ships
  `tests/browser/captureControl.spec.ts` behind its own
  `test:browser = playwright test` script
  (`products/video-call-evaluation-v3/package.json`) and registers only
  `pnpm run test` (Vitest) in `config/test-commands.v2.toml`.
- Making `pnpm run test` invoke Playwright instead would falsify the
  unchanged registry comment at `config/test-commands.v2.toml:110-112` and
  would make the registered stage command depend on a browser and a dev
  server, which the registry documents it does not do. The registration-only
  exception in the ticket's fifth acceptance criterion was therefore neither
  necessary nor used.

Deterministic install before the suite: `package.json:15` now reads
`"test:browser": "pnpm install --frozen-lockfile --ignore-workspace &&
playwright test"`, the exact deterministic install the registry itself uses
(`config/test-commands.v2.toml:114-116`).

## 5. Harness integration path and serving

- The product is a Next.js App Router application (`app/layout.tsx`,
  `app/page.tsx`, `app/api/**` route handlers; see
  `docs/reports/MAMBO-4752-10-verified-facts.md` §6). **No Next.js route,
  page, layout, or component is added.** The harness is a static, test-only
  page at `tests/playwright/harness/index.html`; the committed suite asserts
  that no file under `app/` references `tests/playwright`, `playwright/harness`,
  or the harness global `__captureHarness`.
- The harness page imports the production modules by relative path — the same
  mechanism the product already uses for client-side modules under the
  `@/*` alias (`tsconfig.json:12-14`; `vitest.config.ts:7-11` mirrors it):
  `components/capture/CaptureAdapter.ts` and
  `lib/capture/sourceManager.ts`. It adds no capture behavior: every state
  transition, gate, and cleanup belongs to `createSourceManager` and
  `BrowserCaptureAdapter`.
- Because the harness imports TypeScript directly, `playwright.config.ts`
  runs the product's already-installed `vite` dev server
  (`package.json:38`, `vite: 8.4.6`, already a devDependency of this product)
  as the Playwright `webServer`, rooted at the product directory so
  `/tests/playwright/harness/index.html` and the imported
  `/lib/...`, `/components/...` modules are served inside the project root.
  No dependency is added; no build output is produced; the server is
  test-only and binds `127.0.0.1:4312` with `--strictPort`.
- `--bypass-lock` is passed to the dev server: Vite 8's dev-command lock keys
  off the owning PID and rejects a later run when an earlier dev server's
  process was left unreaped (observed in this sandbox as a zombie PID holding
  the lock record under `node_modules/.vite/lock/`). `--strictPort` still
  guarantees the pinned port is owned by the current run.
- Headless Chromium is launched with `--use-fake-device-for-media-stream` and
  `--use-fake-ui-for-media-stream` (`playwright.config.ts`, `chromium`
  project `launchOptions.args`), so microphone, camera, and display capture
  resolve without credentials or physical hardware.
- Observed in this sandbox: `navigator.mediaDevices.getUserMedia` returns a
  live fake track for `{audio: true, video: false}` and `{audio: false,
  video: true}`, `track.stop()` sets `readyState` to `"ended"`, and
  `getDisplayMedia({video: true, audio: false})` resolves headless from a
  genuine click's transient activation. The harness nevertheless keeps the
  documented fallback: if display capture is unavailable it records
  `screenCapture { source: "boundary-video-stream", available: false,
  reason }` and supplies a boundary video stream, still through the
  production adapter; the suite asserts whichever truthful state occurred.

## 6. What the harness records

Counters and event records only — adapter call counts per source, browser
`getUserMedia`/`getDisplayMedia` call counts and requested constraints,
invalidation events, visual sample events, rejection codes, disposal
observations (active-render sources, visual sample count, relay-eligible
sources, rendered labels, stopped track `readyState`), acquisition track
`readyState`, storage-write counters, and raw-media console counters. It holds
track handles only to read `readyState`; no media bytes, data URLs, blob URLs,
or storage writes are produced or retained.

## 7. Executed verification record

All commands run from `products/video-call-evaluation-v4`:

- `pnpm install --frozen-lockfile --ignore-workspace` — succeeded against the
  committed lockfile, no dependency change.
- `pnpm run test:browser` (`pnpm install --frozen-lockfile --ignore-workspace
  && playwright test`) — `49 passed (5.1s)`, total wall time 6.1 s, well
  inside the 120 s suite budget.
- `pnpm run test` (Vitest) — `Test Files  17 passed (17)`, `Tests  985 passed
  (985)`; the new spec is not collected by Vitest (`tests/playwright/*.spec.ts`
  matches no `vitest.config.ts` include pattern).
- `pnpm run lint` (`eslint . --max-warnings=0 && tsc --noEmit`) — clean, no
  warnings or errors; the spec and `playwright.config.ts` type-check under the
  product's `strict: true` config.
- `pnpm run build` (`next build`) — compiled successfully, TypeScript check
  finished, five static pages generated.

Suite content (49 tests):

- disclosure rendered before the source controls, every source control
  disabled before acceptance, zero adapter calls;
- dispatched activation before disclosure acceptance ->
  `DISCLOSURE_REQUIRED`, zero adapter calls;
- genuine click reaches `BrowserCaptureAdapter` for microphone
  (`{audio: true, video: false}`), camera (`{audio: false, video: true}`), and
  screen (`getDisplayMedia({video: true, audio: false})`);
- synthetic `element.click()` and `dispatchEvent` -> 
  `SYNTHETIC_ACTIVATION_REJECTED`, zero adapter calls;
- independent microphone/camera/screen states;
- every pre-call rejection path (`SNAPSHOT_STALE` absent and stale,
  `READINESS_BLOCKED`, `SESSION_AUTHORITY_INVALID`,
  `PHASE_CAPTURE_DISALLOWED`, `SOURCE_NOT_SELECTED`) with zero adapter calls;
- delayed-resolution invalidation classes (generation changed, readiness
  invalidated, session authority lost, selection removed, phase ending) for
  camera plus generation change for microphone: all returned tracks
  `readyState === "ended"`, zero active render, zero visual samples, zero
  relay eligibility at the moment of disposal;
- snapshot reconciliation, the exact 15,000 ms / 15,001 ms boundary (both on
  `isRelayEligible` and on a genuine activation), and refresh by
  re-reconciliation;
- `isRelayEligible` truth table, including non-integer generations,
  non-active sources, wrong generation, and invalid source kind;
- `onInvalidated` delivery for `source_stopped`, `stop_all`, `track_ended`,
  `relay_failure`, `page_hide`, and `disposed`, plus per-source relay-failure
  scoping and `dispose` idempotence with pagehide listener detachment;
- bounded visual sampling (>= 10,000 ms spacing, <= 6 per rolling 60 s) and
  no sample after stop, stop-all, source end, invalidation, relay failure,
  pagehide, and dispose;
- instrumentation hygiene: no `localStorage`, `sessionStorage`, cookie, or
  `IndexedDB` writes, no raw-media console content, no `data:`/`blob:` URLs;
- harness isolation from `app/`.
