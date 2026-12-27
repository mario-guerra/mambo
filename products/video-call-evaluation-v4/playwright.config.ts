import { defineConfig, devices } from "@playwright/test";

/**
 * MAMBO-4752-10-BROWSERSUITE — Playwright configuration for the headless
 * Chromium activation suite.
 *
 * Servable surface: the suite drives the test-only harness page
 * `tests/playwright/harness/index.html`, which imports the production
 * `BrowserCaptureAdapter` and `createSourceManager` verbatim. Nothing in
 * `app/` links to it, so no production route or page is added. The page is
 * served by the `webServer` below using this product's already-installed
 * `vite` dev server (`package.json` devDependency `vite: 8.4.6`), which
 * transforms the production TypeScript modules on request; no new dependency
 * and no production build output is involved.
 *
 * Chromium runs headless with fake media devices so microphone, camera, and
 * display capture resolve without physical hardware, credentials, or network
 * access. Each source's stream is a real `MediaStream` whose tracks report
 * `readyState === "ended"` once stopped.
 */
const HOST = "127.0.0.1";
const PORT = 4312;
const BASE_URL = `http://${HOST}:${PORT}`;
const HARNESS_PATH = "/tests/playwright/harness/index.html";

export default defineConfig({
  testDir: "./tests/playwright",
  fullyParallel: true,
  forbidOnly: true,
  retries: 0,
  reporter: "list",
  timeout: 30_000,
  expect: { timeout: 5_000 },
  use: {
    baseURL: BASE_URL,
    headless: true,
    trace: "retain-on-failure",
  },
  projects: [
    {
      name: "chromium",
      use: {
        ...devices["Desktop Chrome"],
        launchOptions: {
          args: [
            "--use-fake-device-for-media-stream",
            "--use-fake-ui-for-media-stream",
          ],
        },
      },
    },
  ],
  webServer: {
    // `--bypass-lock` skips Vite 8's dev-command lock, which keys off the
    // owning PID: when an earlier dev server's process is not reaped (a
    // container with a non-reaping init), the stale lock rejects every later
    // run. `--strictPort` still guarantees this server owns the pinned port.
    command: `pnpm exec vite --host ${HOST} --port ${PORT} --strictPort --bypass-lock`,
    url: `${BASE_URL}${HARNESS_PATH}`,
    reuseExistingServer: !process.env.CI,
    timeout: 60_000,
  },
});
