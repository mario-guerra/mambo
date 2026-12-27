# Verified facts — MAMBO-4752-10-CAPTURECORE (C9 browser capture, adapter seam)

Access date: 2026-12-27. Pinned base: `63da85fb57b3aabb7fca8eac6861a994b19cb43b`
(`git rev-parse HEAD`, working tree clean before any edit in this take). Every
`file:line` citation below was read directly from the pinned-base tree before
any deliverable file was created or edited.

## 1. Deliverable-file existence and content (Phase-0 obligation 1)

Ticket deliverable paths:

- `products/video-call-evaluation-v4/docs/reports/MAMBO-4752-10-verified-facts.md`
  (this report) — **absent at the pinned base**: `ls
  products/video-call-evaluation-v4/docs/reports/MAMBO-4752-10-verified-facts.md`
  reported `No such file or directory`. Created in this take.
- `products/video-call-evaluation-v4/lib/capture/sourceManager.ts` —
  **absent at the pinned base**: `ls
  products/video-call-evaluation-v4/lib/capture` reported `No such file or
  directory` and `git ls-files
  products/video-call-evaluation-v4/lib/capture` printed nothing. The existing
  `lib/` directories are `capability`, `contracts`, `provider`, `provider-facts`,
  `readiness`, `relay`, `session`, `spend` (observed from `find
  products/video-call-evaluation-v4/lib -maxdepth 2 -type f`). Created in this
  take.
- `products/video-call-evaluation-v4/components/capture/CaptureAdapter.ts` —
  **absent at the pinned base**: `ls
  products/video-call-evaluation-v4/components/capture` reported `No such file
  or directory` and `git ls-files
  products/video-call-evaluation-v4/components` printed nothing; there is no
  `components/` directory in the product at the pinned base (observed from
  `find products/video-call-evaluation-v4/app products/video-call-evaluation-v4/components`).
  Created in this take.

Because all three deliverable paths are new, there was no pre-existing file
content to audit or preserve; the two source files are authored from the
ticket's module contract. In-product tests are added under the already-collected
`lib/capture/` path (`products/video-call-evaluation-v4/vitest.config.ts:21-25`
collects `lib/**/*.test.{ts,tsx}`): `lib/capture/sourceManager.test.ts` and
`lib/capture/browserCaptureAdapter.test.ts`. Those test paths were also absent
at the pinned base (`git ls-files` over `lib/capture` printed nothing).

## 2. `.lockedfiles` protection status (Phase-0 obligation 2)

- `.lockedfiles:5-18` lists the complete protected glob set:
  `contracts/schemas/*` (`:5`), `contracts/tests/*` (`:6`),
  `docs/policies/*` (`:7`), `docs/architecture/adr/*` (`:8`),
  `docs/architecture/reference-architecture.md` (`:9`),
  `docs/critiques/*` (`:10`), `docs/tickets/phase-1/*` (`:11`),
  `.agent/workflows/*` (`:12`), `.github/workflows/*` (`:13`),
  `infra/plane-b/*` (`:14`), `infra/plane-b/sudoers.d/*` (`:15`),
  `.lockedfiles` (`:16`), `.gitignore` (`:17`), `AGENTS.md` (`:18`).
- **Status: no blocker.** None of the deliverable paths or test paths
  (`products/video-call-evaluation-v4/docs/reports/MAMBO-4752-10-verified-facts.md`,
  `products/video-call-evaluation-v4/lib/capture/sourceManager.ts`,
  `products/video-call-evaluation-v4/components/capture/CaptureAdapter.ts`,
  `products/video-call-evaluation-v4/lib/capture/sourceManager.test.ts`,
  `products/video-call-evaluation-v4/lib/capture/browserCaptureAdapter.test.ts`)
  matches any `.lockedfiles` glob. No locked file was created, modified, or
  deleted in this take. (`docs/critiques/*` at `.lockedfiles:10` protects the
  repository-root `docs/critiques/`, not `docs/reports/` under the product.)

## 3. Package manager and scripts (Phase-0 obligation 3)

- `products/video-call-evaluation-v4/package.json:5`:
  `"packageManager": "pnpm@10.34.10"`; Node engine `>=20.9.0`
  (`package.json:6-8`).
- `products/video-call-evaluation-v4/package.json:9-16` defines the product
  scripts: `dev = next dev` (`:10`), `build = next build` (`:11`),
  `start = next start` (`:12`), `test = vitest run` (`:13`),
  `lint = eslint . --max-warnings=0 && tsc --noEmit` (`:14`),
  `test:browser = playwright test` (`:15`).
- Deterministic dependency state is `products/video-call-evaluation-v4/pnpm-lock.yaml`
  (`pnpm-lock.yaml:1` `lockfileVersion: '9.0'`).
- Registered repository commands (`config/test-commands.v2.toml:114-128`):
  install `pnpm install --frozen-lockfile --ignore-workspace`
  (`:114-116`), build `pnpm run build` (`:118-120`), test `pnpm run test`
  (`:122-124`), lint `pnpm run lint` (`:126-128`), all with
  `cwd = "products/video-call-evaluation-v4"`. The registry comment at
  `config/test-commands.v2.toml:110-112` states `test` runs only the Vitest
  suite and never invokes Playwright or downloads a browser.
- Executed from `products/video-call-evaluation-v4` in this take:
  `pnpm install --frozen-lockfile --ignore-workspace` succeeded from the
  committed lockfile with no dependency added.

## 4. Playwright pins and lockfile state (Phase-0 obligation 4)

- Direct devDependency pins in
  `products/video-call-evaluation-v4/package.json:23`
  (`"@playwright/test": "1.65.2"`) and `package.json:34`
  (`"playwright": "1.65.2"`).
- Lockfile importer entries: `pnpm-lock.yaml:21-23` pins
  `@playwright/test` specifier/version `1.65.2`; `pnpm-lock.yaml:54-56` pins
  `playwright` specifier/version `1.65.2`.
- Lockfile package records: `pnpm-lock.yaml:551-554` (`@playwright/test@1.65.2`),
  `pnpm-lock.yaml:2045-2048` (`playwright-core@1.65.2`), and
  `pnpm-lock.yaml:2050-2053` (`playwright@1.65.2`). Dependency edges:
  `pnpm-lock.yaml:3004-3006` (`@playwright/test@1.65.2` -> `playwright: 1.65.2`)
  and `pnpm-lock.yaml:4567-4571` (`playwright-core@1.65.2`,
  `playwright@1.65.2` -> `playwright-core: 1.65.2`).
- Lockfile state: no lockfile edit is required or made by this ticket; the
  pins are already present and the frozen install succeeded. No browser binary
  download or Playwright execution is part of the registered `pnpm run test`
  command (`config/test-commands.v2.toml:110-112`).

## 5. Playwright config and test entrypoint (Phase-0 obligation 5)

- `products/video-call-evaluation-v4/playwright.config.ts:1-19` configures
  Playwright: `testDir: "./tests/browser"` (`:4`), `fullyParallel: true`
  (`:5`), `forbidOnly: true` (`:6`), `retries: 0` (`:7`), `reporter: "list"`
  (`:8`), base URL `http://127.0.0.1:3000` (`:10`), `trace:
  "on-first-retry"` (`:11`), and one `chromium` project using
  `devices["Desktop Chrome"]` (`:13-18`).
- Test entrypoint: `package.json:15` defines `test:browser = playwright test`;
  the `tests/browser` directory is **absent at the pinned base** (`ls
  products/video-call-evaluation-v4/tests/browser` reported `No such file or
  directory`; `tests/` contains only the Vitest suites listed at
  `ls products/video-call-evaluation-v4/tests`). This ticket's stage deliverable
  paths do not include a Playwright spec, and the registered `test` command
  explicitly excludes Playwright execution (`config/test-commands.v2.toml:110-112`).
- Offline Vitest entrypoint: `package.json:13` (`vitest run`);
  `vitest.config.ts:12-27` runs in the `node` environment (`:13`) and collects
  `tests/**/*.test.{ts,tsx}` (`:22`), `lib/**/*.test.{ts,tsx}` (`:23`), and
  `app/**/*.test.{ts,tsx}` (`:24`), excluding `tests/browser/**` (`:26`).

## 6. App-router / harness integration path (Phase-0 obligation 6)

- The product is a Next.js App Router application (`next: 16.5.3` at
  `package.json:18`; `build = next build` at `package.json:11`):
  `app/layout.tsx:1-16` is the root layout (imports `./globals.css` at `:3`,
  renders `<html lang="en"><body>{children}</body></html>` at `:11-14`);
  `app/page.tsx:1-10` is the root page; `next.config.ts:3-5` sets
  `reactStrictMode: true`.
- Server route handlers live under the App Router `app/api/**` tree, e.g.
  `app/api/sessions/route.ts` and `app/api/sessions/[id]` (observed from
  `find products/video-call-evaluation-v4/app -maxdepth 3`); their colocated
  suites are collected by `app/**/*.test.{ts,tsx}` (`vitest.config.ts:24`).
- Path mapping for client components: `tsconfig.json:12-14` maps `@/*` to
  `./*`, and `vitest.config.ts:7-11` mirrors that alias to the product root.
  `tsconfig.json:21` includes `**/*.ts`/`**/*.tsx`, so the new
  `components/capture/CaptureAdapter.ts` and `lib/capture/sourceManager.ts`
  are covered by `tsc --noEmit` without any config edit.
- There is no `components/` directory at the pinned base. The planned wiring is
  `lib/capture/sourceManager.ts` importing the adapter seam types from
  `../../components/capture/CaptureAdapter`, with the production
  `BrowserCaptureAdapter` the only module that touches the browser media API
  surface; `sourceManager.ts` contains no direct `navigator.mediaDevices`
  access (verified statically by a committed test and by source scan).

## 7. Type-check and compile command (Validation obligation)

Product-local command recorded for this member:
`pnpm run lint` (`eslint . --max-warnings=0 && tsc --noEmit`,
`package.json:14`) from `products/video-call-evaluation-v4`, plus the focused
`pnpm exec tsc --noEmit`. Result recorded in §8 after execution.

## 8. Executed verification record

Executed from `products/video-call-evaluation-v4` after creating the two new
source files and their in-product Vitest suites:

- `pnpm exec tsc --noEmit` — passed with no diagnostics (`tsconfig.json:5`
  `strict: true`); both `lib/capture/sourceManager.ts` and
  `components/capture/CaptureAdapter.ts` type-check under the product setup
  recorded in §6.
- `pnpm run lint` — passed (`eslint . --max-warnings=0 && tsc --noEmit`,
  `package.json:14`), no warnings or errors.
- `pnpm run test` — `Test Files  17 passed (17)`, `Tests  985 passed (985)`,
  including 90 new tests across `lib/capture/sourceManager.test.ts` (69) and
  `lib/capture/browserCaptureAdapter.test.ts` (21). Focused run
  `pnpm exec vitest run lib/capture` — `Test Files  2 passed (2)`,
  `Tests  90 passed (90)`.
- `pnpm run build` — Next.js 16.5.3 production build: compiled successfully,
  TypeScript check finished, five static pages generated.
- Static check: `grep -n "navigator\.mediaDevices\|getUserMedia\|getDisplayMedia"`
  over `lib/capture/sourceManager.ts` returned no matches; the committed
  `sourceManager.test.ts` static suite asserts the same and also scans both
  modules for storage, persistence, logging, credential, and network APIs.

Acceptance-criteria notes for this member:

- The disclosure gate rejects before any adapter call; the test adapter's
  `calls` counter is asserted empty on every fail-closed gate path.
- Synthetic/disconnected/disabled activation rejects with zero adapter calls;
  a genuine trusted gesture on an enabled connected control reaches both the
  fake adapter and the production `BrowserCaptureAdapter`.
- Generation is captured before the adapter call; a synchronous reconcile
  during the open acquisition cannot make the stale stream active, and every
  returned track is asserted `readyState === "ended"` on each revalidation
  mismatch class (generation, readiness, session authority, selection, phase,
  session id, and snapshot freshness).
- Snapshot freshness is asserted at the exact 15,000 ms boundary (15,000 fresh,
  15,001 stale) for `requestSource`, explicit `receivedAtMs`, and
  `isRelayEligible`; stale `isRelayEligible` synchronously stops all live
  sources and emits `snapshot_stale` invalidations before returning false.
- Visual sampling assertions show at least 10,000 ms between samples and at
  most 6 samples in every rolling 60 s window across camera and screen, with
  timers cancelled on stop, source end, invalidation, relay failure, pagehide,
  and dispose.
- `dispose()` twice emits no additional invalidations, stops no additional
  streams, and throws nothing; listeners and timers are removed.
