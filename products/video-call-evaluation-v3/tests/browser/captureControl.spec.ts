import { test, expect, type Page } from "@playwright/test";

/**
 * MAMBO-69249-03-02 browser-path integration check (operator Ruling #1,
 * `docs/operations/operator-rulings.md`). Proves, against a real
 * browser and the real, unmodified production setup route (`/`,
 * `app/page.tsx`), `CaptureSetup` capture control, and its production
 * media controller/adapter, that:
 *
 * 1. a genuine, trusted `page.click()` reaches the controlled
 *    `navigator.mediaDevices.getUserMedia` platform boundary beneath the
 *    production adapter, and the resulting state is presented as
 *    `active`; and
 * 2. an untrusted synthetic `click` event, dispatched directly against
 *    the DOM node via script, never reaches that boundary at all.
 *
 * This suite visits `/`, the actual participant-facing production setup
 * route -- never a separate test-only page. The route can only ever
 * coherently render `capturePermitted: true` (and therefore mount the
 * interactive capture controls at all) when
 * `REHEARSAL_V3_ENABLE_PLAYWRIGHT_HARNESS` is set to a fresh 256-bit
 * random hex token, a server-process environment variable
 * `playwright.config.ts`'s `webServer.env` sets (generating a new token
 * every run) and `app/page.tsx`'s own `playwrightOnlyPermittedOverride()`
 * reads -- never from any request input, query parameter, header, or
 * cookie (see that function's docstring for the full rationale and
 * scoping, including why this is a high-entropy generated token rather
 * than a fixed flag value). Every
 * layer above that one gate -- the production
 * `CaptureSetup`/capture-control click handler, its `isTrusted` check,
 * the guarded media controller, and the production `BrowserMediaAdapter`
 * -- is the real, committed product code, completely unmodified
 * ("Live seams": "controls `navigator.mediaDevices` only beneath the
 * production adapter").
 *
 * `navigator.mediaDevices.getUserMedia`/`getDisplayMedia` are stubbed
 * via `page.addInitScript`, installed before any page script runs.
 */

const PRODUCTION_SETUP_ROUTE = "/";

async function installMediaDevicesStub(page: Page): Promise<void> {
  await page.addInitScript(() => {
    const calls: { getUserMedia: unknown[]; getDisplayMedia: unknown[] } = {
      getUserMedia: [],
      getDisplayMedia: [],
    };
    (window as unknown as { __captureCalls: typeof calls }).__captureCalls = calls;

    function fakeTrack() {
      return {
        kind: "audio",
        stop() {},
        addEventListener() {},
        removeEventListener() {},
      };
    }

    function fakeStream() {
      return { getTracks: () => [fakeTrack()] };
    }

    if (!("mediaDevices" in navigator)) {
      Object.defineProperty(navigator, "mediaDevices", { value: {}, configurable: true });
    }

    Object.defineProperty(navigator.mediaDevices, "getUserMedia", {
      value: (constraints: unknown) => {
        calls.getUserMedia.push(constraints);
        return Promise.resolve(fakeStream());
      },
      configurable: true,
      writable: true,
    });

    Object.defineProperty(navigator.mediaDevices, "getDisplayMedia", {
      value: (constraints: unknown) => {
        calls.getDisplayMedia.push(constraints);
        return Promise.resolve(fakeStream());
      },
      configurable: true,
      writable: true,
    });
  });
}

function getUserMediaCallCount(page: Page): Promise<number> {
  return page.evaluate(
    () => (window as unknown as { __captureCalls: { getUserMedia: unknown[] } }).__captureCalls.getUserMedia.length,
  );
}

test.describe("production capture control — trusted interaction boundary", () => {
  test("a genuine trusted click reaches the production handler, controller, and adapter, invoking the stubbed platform boundary", async ({
    page,
  }) => {
    await installMediaDevicesStub(page);
    await page.goto(PRODUCTION_SETUP_ROUTE);

    const requestButton = page.getByTestId("request-source-microphone");
    await expect(requestButton).toBeVisible();
    await expect(page.getByTestId("source-state-microphone")).toHaveText("Not requested");

    // A real Playwright `click()` dispatches genuine, trusted input
    // events through the browser's own input pipeline
    // (`isTrusted: true`), exactly like a real user interaction.
    await requestButton.click();

    await expect(page.getByTestId("source-state-microphone")).toHaveText("Active");
    expect(await getUserMediaCallCount(page)).toBe(1);
  });

  test("an untrusted synthetic click never reaches the platform media boundary", async ({ page }) => {
    await installMediaDevicesStub(page);
    await page.goto(PRODUCTION_SETUP_ROUTE);

    const requestButton = page.getByTestId("request-source-microphone");
    await expect(requestButton).toBeVisible();

    await page.evaluate(() => {
      const button = document.querySelector('[data-testid="request-source-microphone"]') as HTMLButtonElement;
      // A script-dispatched event is never trusted
      // (https://developer.mozilla.org/en-US/docs/Web/API/Event/isTrusted):
      // only events generated by the user agent in response to a
      // genuine user action have `isTrusted === true`. This is exactly
      // the untrusted-activation path the production handler must
      // reject before ever calling the controller or adapter.
      button.dispatchEvent(new MouseEvent("click", { bubbles: true, cancelable: true }));
    });

    // Give any (incorrectly) in-flight acquisition a chance to resolve
    // before asserting nothing happened.
    await page.waitForTimeout(250);

    await expect(page.getByTestId("source-state-microphone")).toHaveText("Not requested");
    expect(await getUserMediaCallCount(page)).toBe(0);
  });
});
