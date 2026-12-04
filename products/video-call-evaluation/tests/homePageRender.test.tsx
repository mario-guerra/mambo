// @vitest-environment jsdom
import { describe, it, expect, afterEach, vi } from "vitest";
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import Page from "@/app/page";

/**
 * Replaces the real browser adapter construction (`navigator.mediaDevices`,
 * `RTCPeerConnection`, `fetch`) with the repository's existing offline
 * `tests/testAdapters.ts` fakes, by mocking the one module the real page
 * component (`app/page.tsx` -> `app/components/HomeView.tsx`) imports it
 * from. This is narrower than an injection-prop seam: it requires no
 * production source change at all, and `app/page.tsx`'s default export is
 * rendered completely unmodified below, so breaking or removing its
 * `HomeView` wiring would make these tests fail (they would be unable to
 * resolve the mocked module through a path that is no longer exercised).
 * A fresh fake-adapters instance is constructed on every
 * `createBrowserAdapters(...)` call so each test's `<Page />` mount gets
 * its own isolated controller state, matching the pre-existing per-test
 * `makeFakeAdapters()` call shape.
 */
vi.mock("@/src/browser/adapters", async () => {
  const { makeFakeAdapters: makeFakeAdaptersForMock } = await import("./testAdapters");
  return {
    createBrowserAdapters: () => makeFakeAdaptersForMock().adapters,
  };
});

afterEach(() => {
  cleanup();
});

function startButton(): HTMLButtonElement {
  return screen.getByRole("button", { name: "Start Session" }) as HTMLButtonElement;
}

/**
 * Renders the real page component (app/page.tsx), not a copied or
 * simplified tree, driven by the repository's existing offline
 * `tests/testAdapters.ts` fakes through the `createBrowserAdapters` module
 * mock above. No live media device, browser capture API, provider service,
 * network request, or credential is used: `makeFakeAdapters` resolves
 * `getUserMedia`/`getDisplayMedia` with in-memory fake MediaStream-like
 * objects.
 *
 * These tests depend on the controller's centralized
 * notification -> `stateVersion()` -> `useSyncExternalStore` snapshot ->
 * page rerender chain: consent and camera/microphone/screen readiness
 * mutate controller fields without ever changing `controller.phase`, so a
 * phase-only (or otherwise unversioned) external-store snapshot leaves the
 * rendered Start Session button stuck in its initial disabled state even
 * though the underlying controller state did change.
 */
describe("real page render boundary — consent and readiness gating", () => {
  it("renders Start Session disabled on initial render", () => {
    render(<Page />);

    expect(startButton().disabled).toBe(true);
  });

  it("checks the consent checkbox on click and keeps Start Session disabled through consent-only and each partial-readiness state, enabling it only once consent plus camera, microphone, and screen readiness are all represented", async () => {
    render(<Page />);

    const consentCheckbox = screen.getByRole("checkbox") as HTMLInputElement;

    // Initial state.
    expect(consentCheckbox.checked).toBe(false);
    expect(startButton().disabled).toBe(true);

    // Consent only: still disabled.
    fireEvent.click(consentCheckbox);
    expect(consentCheckbox.checked).toBe(true);
    expect(startButton().disabled).toBe(true);

    // Consent + camera/microphone only (screen still missing): still disabled.
    fireEvent.click(screen.getByRole("button", { name: "Enable" }));
    await waitFor(() => expect(screen.getAllByText("Ready").length).toBe(1));
    expect(startButton().disabled).toBe(true);

    // Consent + camera/microphone + screen: every required input is now
    // represented by current controller state, so Start Session enables.
    fireEvent.click(screen.getByRole("button", { name: "Share" }));
    await waitFor(() => expect(startButton().disabled).toBe(false));
  });

  it("keeps Start Session disabled when camera/microphone/screen are ready but consent has not been given", async () => {
    render(<Page />);

    fireEvent.click(screen.getByRole("button", { name: "Enable" }));
    fireEvent.click(screen.getByRole("button", { name: "Share" }));
    await waitFor(() => expect(screen.getAllByText("Ready").length).toBe(2));

    expect((screen.getByRole("checkbox") as HTMLInputElement).checked).toBe(false);
    expect(startButton().disabled).toBe(true);
  });
});
