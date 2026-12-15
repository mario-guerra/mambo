import { randomBytes } from "node:crypto";
import { defineConfig, devices } from "@playwright/test";

/**
 * MAMBO-69249-03-02 browser-test configuration (operator Ruling #1,
 * `docs/operations/operator-rulings.md`: "Playwright is authorized as a
 * development-only dependency for `products/` test suites"). Runs only
 * the real-browser integration checks under `tests/browser/`; `vitest`
 * (`vitest.config.ts`) owns every other test in this product and
 * explicitly excludes this directory, so the two runners never pick up
 * each other's files.
 *
 * The `webServer` below runs this product's real, committed production
 * build (`next build`, the same command this ticket's Acceptance
 * Criteria separately require to exit zero) and then serves it with
 * `next start`, rather than `next dev`: direct reproduction during this
 * remediation pass confirmed a genuine Playwright `page.click()`'s React
 * `onClick` dispatch never fires under `next dev`, under *either*
 * Turbopack or the legacy webpack dev bundler (see
 * `docs/mambo-69249-03-02-verified-facts.md` §4) -- a `next dev` server
 * would silently invalidate the "genuine trusted click reaches the
 * adapter" proof this suite exists to make.
 *
 * `REHEARSAL_V3_ENABLE_PLAYWRIGHT_HARNESS` is set, for this entire
 * `command` (both the `next build` step and the `next start` step it
 * chains to), to a fresh 256-bit random hex token generated fresh below
 * on every `test:browser` invocation -- never a predictable fixed value
 * like `"1"`, and never written to any committed file -- as a host
 * environment variable, never from request input. `app/page.tsx`'s
 * `playwrightOnlyPermittedOverride()` requires this exact
 * high-entropy-token shape (see that function's own docstring for the
 * full rationale: a short, guessable fixed flag is a deployable
 * authorization-bypass risk in a way a freshly generated random token is
 * not) before it ever substitutes its fixture `capturePermitted: true`
 * decision for the real, always fail-closed `readinessEnvelope()` one.
 * The Playwright test below mounts this exact route -- never a separate
 * test-only page -- so the genuine trusted-click/untrusted-synthetic-
 * event proof runs against the real production capture control, served
 * by the real production build.
 */
const PORT = 4310;
const BASE_URL = `http://127.0.0.1:${PORT}`;
const PLAYWRIGHT_HARNESS_TOKEN = randomBytes(32).toString("hex");

export default defineConfig({
  testDir: "./tests/browser",
  fullyParallel: true,
  forbidOnly: !!process.env.CI,
  retries: 0,
  reporter: [["list"]],
  use: {
    baseURL: BASE_URL,
    trace: "retain-on-failure",
  },
  projects: [{ name: "chromium", use: { ...devices["Desktop Chrome"] } }],
  webServer: {
    command: `npm run build && npm start -- --port ${PORT}`,
    url: `${BASE_URL}/`,
    reuseExistingServer: !process.env.CI,
    timeout: 180_000,
    env: { REHEARSAL_V3_ENABLE_PLAYWRIGHT_HARNESS: PLAYWRIGHT_HARNESS_TOKEN },
  },
});
