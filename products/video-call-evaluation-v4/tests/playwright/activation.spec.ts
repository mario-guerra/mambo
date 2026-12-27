import { readdir, readFile } from "node:fs/promises";
import path from "node:path";
import { expect, test, type Page } from "@playwright/test";

/**
 * MAMBO-4752-10-BROWSERSUITE — headless Chromium activation suite for the
 * production capture layer.
 *
 * The suite drives `tests/playwright/harness/index.html`, a test-only page
 * that imports the production `BrowserCaptureAdapter`
 * (`components/capture/CaptureAdapter.ts`) and `createSourceManager`
 * (`lib/capture/sourceManager.ts`) verbatim. Every assertion below therefore
 * runs against the production code in a real browser:
 *
 * - disclosure gating, and genuine (trusted) versus synthetic activation;
 * - independent microphone, camera, and screen source states;
 * - every delayed-resolution invalidation class (generation, readiness,
 *   session authority, selection, phase);
 * - snapshot reconciliation, the 15,000 ms staleness boundary, the
 *   `isRelayEligible` truth table, and `onInvalidated` delivery;
 * - bounded visual sampling (10,000 ms spacing, six per rolling 60 s) and
 *   sampling cancellation on every cleanup path;
 * - instrumentation hygiene: counters, event records, and track `readyState`
 *   only — no storage writes, no raw-media logging, no data URLs.
 *
 * Chromium runs headless with `--use-fake-device-for-media-stream` and
 * `--use-fake-ui-for-media-stream` (see `playwright.config.ts`), so
 * microphone, camera, and display capture resolve without credentials or
 * physical hardware. Time is deterministic: Playwright's clock control is
 * installed before navigation, paused once the harness is ready, and advanced
 * only by `runFor`, which also drives the manager's injected `performance`
 * clock.
 */

const CLOCK_EPOCH = new Date("2026-01-01T00:00:00.000Z");
const HARNESS_PATH = "/tests/playwright/harness/index.html";
const SESSION_ID = "session-4752";
const PRODUCT_ROOT = path.resolve(__dirname, "..", "..");

const SOURCE_KINDS = ["microphone", "camera", "screen"] as const;

type SourceKind = (typeof SOURCE_KINDS)[number];

type SourceSelection = Record<SourceKind, boolean>;

type AuthoritySnapshot = {
  sessionId: string;
  authorizationGeneration: number;
  phase: string;
  readinessCapturePermitted: boolean;
  sessionAuthorityValid: boolean;
  selection: SourceSelection;
};

type HarnessSourceView = {
  state: string;
  liveTrack: boolean;
  authorizationGeneration: number | null;
  renderedState: string;
  renderedLive: string;
  controlDisabled: boolean;
};

type HarnessInvalidation = {
  source: SourceKind;
  cause: string;
  sessionId: string | null;
  authorizationGeneration: number | null;
  atMs: number;
};

type HarnessSample = {
  sessionId: string | null;
  source: SourceKind;
  sequence: number;
  authorizationGeneration: number | null;
  sampledAtMs: number;
};

type HarnessDisposal = {
  atMs: number;
  source: SourceKind | null;
  activeRenderSources: SourceKind[];
  visualSampleCount: number;
  relayEligibleSources: SourceKind[];
  renderedStates: Record<SourceKind, string>;
  renderedLive: Record<SourceKind, string>;
  renderedActiveSources: SourceKind[];
  stoppedTrackReadyStates: string[];
};

type HarnessAcquisition = {
  index: number;
  kind: SourceKind;
  failed: boolean;
  errorName: string | null;
  trackCount: number;
  trackReadyStates: string[];
};

type HarnessState = {
  clockMs: number;
  disclosureAccepted: boolean;
  disposed: boolean;
  authority: AuthoritySnapshot | null;
  authorityReceivedAtMs: number | null;
  sources: Record<SourceKind, HarnessSourceView>;
  adapterCalls: Record<SourceKind, number>;
  platformCalls: { getUserMedia: number; getDisplayMedia: number };
  lastConstraints: {
    getUserMedia: { audio: boolean; video: boolean } | null;
    getDisplayMedia: { video: boolean; audio: boolean } | null;
  };
  acquisitionMode: string;
  pendingAcquisitions: number;
  acquisitions: HarnessAcquisition[];
  invalidations: HarnessInvalidation[];
  samples: HarnessSample[];
  rejections: { source: SourceKind | null; code: string }[];
  disposals: HarnessDisposal[];
  screenCapture: { source: string; available: boolean | null; reason: string | null };
  storageWrites: {
    localStorage: number;
    sessionStorage: number;
    cookie: number;
    indexedDB: number;
  };
  mediaLogs: number;
  snapshotError: string | null;
};

type HarnessApi = {
  state(): HarnessState;
  relayEligible(kind: SourceKind, generation: number): boolean;
  setAcquisitionMode(mode: "device" | "deferred"): void;
  releaseAcquisition(): number;
};

type HarnessWindow = { readonly __captureHarness: HarnessApi };

const NO_ADAPTER_CALLS: Record<SourceKind, number> = {
  microphone: 0,
  camera: 0,
  screen: 0,
};

function authority(overrides: Partial<AuthoritySnapshot> = {}): AuthoritySnapshot {
  return {
    sessionId: SESSION_ID,
    authorizationGeneration: 1,
    phase: "active",
    readinessCapturePermitted: true,
    sessionAuthorityValid: true,
    selection: { microphone: true, camera: true, screen: true },
    ...overrides,
  };
}

/* ------------------------------------------------------------------------ *
 * Harness driving helpers.
 * ------------------------------------------------------------------------ */

async function openHarness(page: Page): Promise<void> {
  await page.clock.install({ time: CLOCK_EPOCH });
  await page.goto(HARNESS_PATH);
  await expect(page.getByTestId("harness-ready")).toHaveText("ready");
  // Pause after load so elapsed time is exact and only `advance` moves it.
  await page.clock.pauseAt(new Date(CLOCK_EPOCH.getTime() + 60_000));
}

function harness(page: Page) {
  return {
    state: () =>
      page.evaluate(
        () => (window as unknown as HarnessWindow).__captureHarness.state(),
      ),
    relayEligible: (kind: SourceKind, generation: number) =>
      page.evaluate(
        (probe) =>
          (window as unknown as HarnessWindow).__captureHarness.relayEligible(
            probe.kind,
            probe.generation,
          ),
        { kind, generation },
      ),
    setAcquisitionMode: (mode: "device" | "deferred") =>
      page.evaluate(
        (value) =>
          (window as unknown as HarnessWindow).__captureHarness.setAcquisitionMode(
            value,
          ),
        mode,
      ),
  };
}

async function advance(page: Page, deltaMs: number): Promise<void> {
  await page.clock.runFor(deltaMs);
}

async function acknowledgeDisclosure(page: Page): Promise<void> {
  await page.getByTestId("acknowledge-disclosure").click();
  await expect(page.getByTestId("disclosure-state")).toHaveText("accepted");
}

async function applySnapshot(
  page: Page,
  snapshot: AuthoritySnapshot,
): Promise<void> {
  await page.getByTestId("snapshot-json").fill(JSON.stringify(snapshot));
  await page.getByTestId("apply-snapshot").click();
  await expect(page.getByTestId("snapshot-error")).toHaveText("none");
}

async function acceptDisclosureAndSnapshot(
  page: Page,
  overrides: Partial<AuthoritySnapshot> = {},
): Promise<void> {
  await acknowledgeDisclosure(page);
  await applySnapshot(page, authority(overrides));
}

async function activate(page: Page, kind: SourceKind): Promise<void> {
  await page.getByTestId(`request-${kind}`).click();
  await expect(page.getByTestId(`state-${kind}`)).toHaveText("active");
  await expect(page.getByTestId(`live-${kind}`)).toHaveText("live-track");
}

async function selectSource(page: Page, kind: SourceKind): Promise<void> {
  await page.getByTestId("source-kind").selectOption(kind);
}

async function stopSource(page: Page, kind: SourceKind): Promise<void> {
  await selectSource(page, kind);
  await page.getByTestId("stop-source").click();
}

async function endSourceTrack(page: Page, kind: SourceKind): Promise<void> {
  await selectSource(page, kind);
  await page.getByTestId("end-source-track").click();
}

async function triggerRelayFailure(page: Page, kind: SourceKind | "all"): Promise<void> {
  await page.getByTestId("relay-failure-source").selectOption(kind);
  await page.getByTestId("trigger-relay-failure").click();
}

async function syntheticElementClick(page: Page, kind: SourceKind): Promise<void> {
  await page.evaluate((source) => {
    const control = document.querySelector(
      `[data-testid="request-${source}"]`,
    ) as HTMLButtonElement | null;
    control?.click();
  }, kind);
}

async function syntheticDispatchEvent(page: Page, kind: SourceKind): Promise<void> {
  await page.evaluate((source) => {
    const control = document.querySelector(`[data-testid="request-${source}"]`);
    control?.dispatchEvent(
      new MouseEvent("click", { bubbles: true, cancelable: true }),
    );
  }, kind);
}

async function expectRejection(page: Page, kind: SourceKind, code: string): Promise<void> {
  await expect
    .poll(async () => (await harness(page).state()).rejections)
    .toEqual([{ source: kind, code }]);
}

/* ------------------------------------------------------------------------ *
 * Disclosure gate and activation evidence.
 * ------------------------------------------------------------------------ */

test.describe("disclosure gate and activation evidence", () => {
  test("renders the disclosure before the source controls and disables every source control before acceptance", async ({
    page,
  }) => {
    await openHarness(page);

    const order = await page.evaluate(() => {
      const disclosure = document.querySelector('[data-testid="disclosure"]');
      const sources = document.querySelector('[data-testid="sources"]');
      if (disclosure === null || sources === null) {
        return "missing";
      }
      const relation = disclosure.compareDocumentPosition(sources);
      return relation & Node.DOCUMENT_POSITION_FOLLOWING
        ? "disclosure-first"
        : "sources-first";
    });
    expect(order).toBe("disclosure-first");

    await expect(page.getByTestId("disclosure-state")).toHaveText("not-accepted");
    for (const kind of SOURCE_KINDS) {
      await expect(page.getByTestId(`request-${kind}`)).toBeDisabled();
      await expect(page.getByTestId(`state-${kind}`)).toHaveText("not_requested");
    }

    const state = await harness(page).state();
    expect(state.disclosureAccepted).toBe(false);
    expect(state.adapterCalls).toEqual(NO_ADAPTER_CALLS);
    expect(state.platformCalls).toEqual({ getUserMedia: 0, getDisplayMedia: 0 });
  });

  test("a dispatched activation before disclosure acceptance rejects with DISCLOSURE_REQUIRED and zero adapter calls", async ({
    page,
  }) => {
    await openHarness(page);
    await syntheticDispatchEvent(page, "microphone");
    await expectRejection(page, "microphone", "DISCLOSURE_REQUIRED");

    const state = await harness(page).state();
    expect(state.adapterCalls).toEqual(NO_ADAPTER_CALLS);
    expect(state.platformCalls).toEqual({ getUserMedia: 0, getDisplayMedia: 0 });
    expect(state.sources.microphone.state).toBe("not_requested");
    await expect(page.getByTestId("request-microphone")).toBeDisabled();
  });

  test("a genuine click on the enabled microphone control reaches BrowserCaptureAdapter", async ({
    page,
  }) => {
    await openHarness(page);
    await acceptDisclosureAndSnapshot(page);
    await activate(page, "microphone");

    const state = await harness(page).state();
    expect(state.rejections).toEqual([]);
    expect(state.adapterCalls).toEqual({ microphone: 1, camera: 0, screen: 0 });
    expect(state.platformCalls).toEqual({ getUserMedia: 1, getDisplayMedia: 0 });
    expect(state.lastConstraints.getUserMedia).toEqual({
      audio: true,
      video: false,
    });
    expect(state.acquisitions).toHaveLength(1);
    expect(state.acquisitions[0]).toMatchObject({
      kind: "microphone",
      index: 0,
      failed: false,
      trackCount: 1,
      trackReadyStates: ["live"],
    });
    // Independence: the other sources were never requested.
    expect(state.sources.camera.state).toBe("not_requested");
    expect(state.sources.screen.state).toBe("not_requested");
    expect(state.sources.microphone.controlDisabled).toBe(true);
    expect(await harness(page).relayEligible("microphone", 1)).toBe(true);
  });

  test("a genuine click on the enabled camera control reaches BrowserCaptureAdapter", async ({
    page,
  }) => {
    await openHarness(page);
    await acceptDisclosureAndSnapshot(page);
    await activate(page, "camera");

    const state = await harness(page).state();
    expect(state.rejections).toEqual([]);
    expect(state.adapterCalls).toEqual({ microphone: 0, camera: 1, screen: 0 });
    expect(state.platformCalls).toEqual({ getUserMedia: 1, getDisplayMedia: 0 });
    expect(state.lastConstraints.getUserMedia).toEqual({
      audio: false,
      video: true,
    });
    expect(state.acquisitions[0]).toMatchObject({
      kind: "camera",
      failed: false,
      trackCount: 1,
      trackReadyStates: ["live"],
    });
    expect(state.sources.microphone.state).toBe("not_requested");
    expect(state.sources.screen.state).toBe("not_requested");
  });

  test("a genuine click on the enabled screen control reaches BrowserCaptureAdapter's display-media path", async ({
    page,
  }) => {
    await openHarness(page);
    await acceptDisclosureAndSnapshot(page);
    await activate(page, "screen");

    const state = await harness(page).state();
    expect(state.rejections).toEqual([]);
    expect(state.adapterCalls).toEqual({ microphone: 0, camera: 0, screen: 1 });
    expect(state.platformCalls).toEqual({ getUserMedia: 0, getDisplayMedia: 1 });
    expect(state.lastConstraints.getDisplayMedia).toEqual({
      video: true,
      audio: false,
    });
    expect(state.acquisitions[0]).toMatchObject({
      kind: "screen",
      failed: false,
      trackCount: 1,
      trackReadyStates: ["live"],
    });

    // Headless display capture is used when Chromium's fake device provides
    // it; otherwise the harness records that truthful unavailable state and
    // supplies a boundary video stream, still through the production adapter.
    if (state.screenCapture.available === true) {
      expect(state.screenCapture).toEqual({
        source: "chromium-fake-device",
        available: true,
        reason: null,
      });
    } else {
      expect(state.screenCapture.source).toBe("boundary-video-stream");
      expect(state.screenCapture.available).toBe(false);
      expect(state.screenCapture.reason).not.toBeNull();
    }
  });

  test("synthetic element.click() activation is rejected with SYNTHETIC_ACTIVATION_REJECTED and zero adapter calls", async ({
    page,
  }) => {
    await openHarness(page);
    await acceptDisclosureAndSnapshot(page);
    await syntheticElementClick(page, "microphone");
    await expectRejection(page, "microphone", "SYNTHETIC_ACTIVATION_REJECTED");

    const state = await harness(page).state();
    expect(state.adapterCalls).toEqual(NO_ADAPTER_CALLS);
    expect(state.platformCalls).toEqual({ getUserMedia: 0, getDisplayMedia: 0 });
    expect(state.sources.microphone.state).toBe("not_requested");
  });

  test("synthetic dispatchEvent activation is rejected with SYNTHETIC_ACTIVATION_REJECTED and zero adapter calls", async ({
    page,
  }) => {
    await openHarness(page);
    await acceptDisclosureAndSnapshot(page);
    await syntheticDispatchEvent(page, "camera");
    await expectRejection(page, "camera", "SYNTHETIC_ACTIVATION_REJECTED");

    const state = await harness(page).state();
    expect(state.adapterCalls).toEqual(NO_ADAPTER_CALLS);
    expect(state.platformCalls).toEqual({ getUserMedia: 0, getDisplayMedia: 0 });
    expect(state.sources.camera.state).toBe("not_requested");
  });

  test("microphone, camera, and screen states are independent", async ({ page }) => {
    await openHarness(page);
    await acceptDisclosureAndSnapshot(page);
    await activate(page, "microphone");
    await activate(page, "camera");
    await activate(page, "screen");

    const api = harness(page);
    let state = await api.state();
    expect(state.adapterCalls).toEqual({ microphone: 1, camera: 1, screen: 1 });
    for (const kind of SOURCE_KINDS) {
      expect(state.sources[kind]).toMatchObject({
        state: "active",
        liveTrack: true,
        renderedState: "active",
      });
    }

    await stopSource(page, "camera");
    await expect(page.getByTestId("state-camera")).toHaveText("ended");

    state = await api.state();
    expect(state.sources.microphone.state).toBe("active");
    expect(state.sources.screen.state).toBe("active");
    expect(state.sources.camera).toMatchObject({
      state: "ended",
      liveTrack: false,
      renderedState: "ended",
    });
    expect(state.acquisitions[0].trackReadyStates).toEqual(["live"]);
    expect(state.acquisitions[1].trackReadyStates).toEqual(["ended"]);
    expect(state.acquisitions[2].trackReadyStates).toEqual(["live"]);
    expect(await api.relayEligible("microphone", 1)).toBe(true);
    expect(await api.relayEligible("camera", 1)).toBe(false);
    expect(await api.relayEligible("screen", 1)).toBe(true);
  });
});

/* ------------------------------------------------------------------------ *
 * Pre-call rejection paths: every one makes zero adapter calls.
 * ------------------------------------------------------------------------ */

const PRE_CALL_REJECTIONS: readonly {
  name: string;
  prepare: (page: Page) => Promise<void>;
  expected: string;
}[] = [
  {
    name: "an absent authority snapshot",
    prepare: acknowledgeDisclosure,
    expected: "SNAPSHOT_STALE",
  },
  {
    name: "a snapshot older than 15,000 ms",
    prepare: async (page) => {
      await acceptDisclosureAndSnapshot(page);
      await advance(page, 15_001);
    },
    expected: "SNAPSHOT_STALE",
  },
  {
    name: "a snapshot that withholds capture readiness",
    prepare: (page) =>
      acceptDisclosureAndSnapshot(page, { readinessCapturePermitted: false }),
    expected: "READINESS_BLOCKED",
  },
  {
    name: "a snapshot with invalid session authority",
    prepare: (page) =>
      acceptDisclosureAndSnapshot(page, { sessionAuthorityValid: false }),
    expected: "SESSION_AUTHORITY_INVALID",
  },
  {
    name: "a snapshot in an ending phase",
    prepare: (page) => acceptDisclosureAndSnapshot(page, { phase: "ending" }),
    expected: "PHASE_CAPTURE_DISALLOWED",
  },
  {
    name: "a snapshot that removed the microphone selection",
    prepare: (page) =>
      acceptDisclosureAndSnapshot(page, {
        selection: { microphone: false, camera: true, screen: true },
      }),
    expected: "SOURCE_NOT_SELECTED",
  },
];

test.describe("pre-call rejection paths", () => {
  for (const rejection of PRE_CALL_REJECTIONS) {
    test(`a genuine click is rejected with ${rejection.expected} for ${rejection.name} and makes zero adapter calls`, async ({
      page,
    }) => {
      await openHarness(page);
      await rejection.prepare(page);
      await page.getByTestId("request-microphone").click();
      await expectRejection(page, "microphone", rejection.expected);

      const state = await harness(page).state();
      expect(state.adapterCalls).toEqual(NO_ADAPTER_CALLS);
      expect(state.platformCalls).toEqual({ getUserMedia: 0, getDisplayMedia: 0 });
      expect(state.sources.microphone.state).toBe("not_requested");
    });
  }
});

/* ------------------------------------------------------------------------ *
 * Delayed-resolution invalidation classes.
 * ------------------------------------------------------------------------ */

const DELAYED_INVALIDATION_CLASSES: readonly {
  name: string;
  cause: string;
  superseding: AuthoritySnapshot;
}[] = [
  {
    name: "generation changed",
    cause: "generation_changed",
    superseding: authority({ authorizationGeneration: 2 }),
  },
  {
    name: "readiness invalidated",
    cause: "readiness_invalidated",
    superseding: authority({ readinessCapturePermitted: false }),
  },
  {
    name: "session authority lost",
    cause: "session_authority_invalid",
    superseding: authority({ sessionAuthorityValid: false }),
  },
  {
    name: "selection removed",
    cause: "selection_changed",
    superseding: authority({
      selection: { microphone: true, camera: false, screen: true },
    }),
  },
  {
    name: "phase ending",
    cause: "phase_disallowed",
    superseding: authority({ phase: "ending" }),
  },
];

async function expectDelayedInvalidation(
  page: Page,
  kind: SourceKind,
  superseding: AuthoritySnapshot,
  cause: string,
): Promise<void> {
  await openHarness(page);
  await acceptDisclosureAndSnapshot(page);
  await harness(page).setAcquisitionMode("deferred");

  await page.getByTestId(`request-${kind}`).click();
  await expect(page.getByTestId(`state-${kind}`)).toHaveText("requesting");
  const inFlight = await harness(page).state();
  expect(inFlight.samples).toEqual([]);
  expect(inFlight.disposals).toEqual([]);

  // The authority changes while the acquisition is still unresolved.
  await applySnapshot(page, superseding);
  await expect(page.getByTestId(`state-${kind}`)).toHaveText("blocked");

  await page.getByTestId("release-acquisition").click();
  await expectRejection(page, kind, "STALE_ACQUISITION_DISCARDED");

  const api = harness(page);
  const state = await api.state();
  expect(state.invalidations).toEqual([
    expect.objectContaining({
      source: kind,
      cause,
      sessionId: SESSION_ID,
      authorizationGeneration: 1,
    }),
  ]);

  // At the moment of disposal: no active render, no visual sample, no relay
  // eligibility, and every returned track stopped.
  expect(state.disposals).toHaveLength(1);
  const disposal = state.disposals[0];
  expect(disposal.source).toBe(kind);
  expect(disposal.activeRenderSources).toEqual([]);
  expect(disposal.visualSampleCount).toBe(0);
  expect(disposal.relayEligibleSources).toEqual([]);
  expect(disposal.renderedActiveSources).toEqual([]);
  expect(disposal.renderedLive[kind]).toBe("no-track");
  expect(disposal.stoppedTrackReadyStates).toEqual(["ended"]);

  expect(state.samples).toEqual([]);
  expect(state.acquisitions).toHaveLength(1);
  expect(state.acquisitions[0]).toMatchObject({
    kind,
    failed: false,
    trackCount: 1,
    trackReadyStates: ["ended"],
  });
  expect(state.sources[kind]).toMatchObject({
    state: "blocked",
    liveTrack: false,
    renderedState: "blocked",
  });
  expect(state.adapterCalls).toEqual({
    ...NO_ADAPTER_CALLS,
    [kind]: 1,
  });
  expect(await api.relayEligible(kind, 1)).toBe(false);
}

test.describe("delayed-resolution invalidation classes", () => {
  for (const invalidation of DELAYED_INVALIDATION_CLASSES) {
    test(`a delayed camera acquisition superseded by ${invalidation.name} stops every returned track with zero active, sampled, or relay-eligible state`, async ({
      page,
    }) => {
      await expectDelayedInvalidation(
        page,
        "camera",
        invalidation.superseding,
        invalidation.cause,
      );
    });
  }

  test("a delayed microphone acquisition superseded by a generation change stops every returned track with zero active, sampled, or relay-eligible state", async ({
    page,
  }) => {
    await expectDelayedInvalidation(
      page,
      "microphone",
      authority({ authorizationGeneration: 2 }),
      "generation_changed",
    );
  });
});

/* ------------------------------------------------------------------------ *
 * Snapshot reconciliation, the 15,000 ms staleness boundary, isRelayEligible.
 * ------------------------------------------------------------------------ */

test.describe("snapshot reconciliation and staleness", () => {
  test("reconciling a changed authorization generation stops the active source before further relay input", async ({
    page,
  }) => {
    await openHarness(page);
    await acceptDisclosureAndSnapshot(page);
    await activate(page, "camera");
    const api = harness(page);
    expect(await api.relayEligible("camera", 1)).toBe(true);

    await applySnapshot(page, authority({ authorizationGeneration: 2 }));
    await expect(page.getByTestId("state-camera")).toHaveText("blocked");

    const state = await api.state();
    expect(state.invalidations).toEqual([
      expect.objectContaining({
        source: "camera",
        cause: "generation_changed",
        sessionId: SESSION_ID,
        authorizationGeneration: 1,
      }),
    ]);
    expect(state.disposals).toHaveLength(1);
    expect(state.disposals[0]).toMatchObject({
      source: "camera",
      activeRenderSources: [],
      relayEligibleSources: [],
      visualSampleCount: 0,
      stoppedTrackReadyStates: ["ended"],
    });
    expect(state.acquisitions[0].trackReadyStates).toEqual(["ended"]);
    expect(state.sources.camera).toMatchObject({
      state: "blocked",
      liveTrack: false,
    });
    expect(await api.relayEligible("camera", 1)).toBe(false);
    expect(await api.relayEligible("camera", 2)).toBe(false);
  });

  test("reconciling the same snapshot refreshes the 15,000 ms freshness window", async ({
    page,
  }) => {
    await openHarness(page);
    await acceptDisclosureAndSnapshot(page);
    await activate(page, "microphone");
    const api = harness(page);

    await advance(page, 10_000);
    expect(await api.relayEligible("microphone", 1)).toBe(true);
    await page.getByTestId("reconcile-current").click();
    // 25,000 ms after the first reconcile, exactly 15,000 ms after the refresh.
    await advance(page, 15_000);
    expect(await api.relayEligible("microphone", 1)).toBe(true);
    expect((await api.state()).sources.microphone.state).toBe("active");
    await advance(page, 1);
    expect(await api.relayEligible("microphone", 1)).toBe(false);
    expect((await api.state()).invalidations).toEqual([
      expect.objectContaining({
        source: "microphone",
        cause: "snapshot_stale",
      }),
    ]);
  });

  test("a snapshot reconciled 15,000 ms ago still permits a genuine activation", async ({
    page,
  }) => {
    await openHarness(page);
    await acceptDisclosureAndSnapshot(page);
    await advance(page, 15_000);

    await activate(page, "microphone");
    const state = await harness(page).state();
    expect(state.rejections).toEqual([]);
    expect(state.adapterCalls).toEqual({
      microphone: 1,
      camera: 0,
      screen: 0,
    });
    expect(state.sources.microphone.state).toBe("active");
  });

  test("a reconciled snapshot is fresh at exactly 15,000 ms and stale at 15,001 ms, and stale authority invalidates capture", async ({
    page,
  }) => {
    await openHarness(page);
    await acceptDisclosureAndSnapshot(page);
    await activate(page, "microphone");
    const api = harness(page);

    await advance(page, 15_000);
    expect(await api.relayEligible("microphone", 1)).toBe(true);
    expect((await api.state()).sources.microphone.state).toBe("active");

    await advance(page, 1);
    expect(await api.relayEligible("microphone", 1)).toBe(false);

    const state = await api.state();
    expect(state.invalidations).toEqual([
      expect.objectContaining({
        source: "microphone",
        cause: "snapshot_stale",
        sessionId: SESSION_ID,
        authorizationGeneration: 1,
      }),
    ]);
    expect(state.disposals).toHaveLength(1);
    expect(state.disposals[0]).toMatchObject({
      source: "microphone",
      activeRenderSources: [],
      visualSampleCount: 0,
      relayEligibleSources: [],
      stoppedTrackReadyStates: ["ended"],
    });
    expect(state.acquisitions[0].trackReadyStates).toEqual(["ended"]);
    expect(state.sources.microphone).toMatchObject({
      state: "blocked",
      liveTrack: false,
    });
  });
});

test.describe("isRelayEligible truth table", () => {
  test("reports true only for an active, live, selected source at the reconciled generation", async ({
    page,
  }) => {
    await openHarness(page);
    await acceptDisclosureAndSnapshot(page);
    await activate(page, "microphone");
    await activate(page, "camera");
    const api = harness(page);

    expect(await api.relayEligible("microphone", 1)).toBe(true);
    expect(await api.relayEligible("camera", 1)).toBe(true);
    expect(await api.relayEligible("screen", 1)).toBe(false);
    expect(await api.relayEligible("microphone", 0)).toBe(false);
    expect(await api.relayEligible("microphone", 2)).toBe(false);
    expect(await api.relayEligible("camera", 2)).toBe(false);
    expect(await api.relayEligible("microphone", 1.5)).toBe(false);
    expect(await api.relayEligible("microphone", Number.NaN)).toBe(false);

    const unknownSource = await page.evaluate(() => {
      try {
        (
          window as unknown as HarnessWindow
        ).__captureHarness.relayEligible("speaker" as SourceKind, 1);
        return "no-throw";
      } catch (error) {
        return error instanceof Error ? error.name : "unknown";
      }
    });
    expect(unknownSource).toBe("TypeError");
  });

  const DENIALS: readonly {
    name: string;
    superseding: AuthoritySnapshot;
  }[] = [
    {
      name: "readiness no longer permits capture",
      superseding: authority({ readinessCapturePermitted: false }),
    },
    {
      name: "session authority becomes invalid",
      superseding: authority({ sessionAuthorityValid: false }),
    },
    {
      name: "the phase leaves active",
      superseding: authority({ phase: "ending" }),
    },
    {
      name: "the microphone selection is removed",
      superseding: authority({
        selection: { microphone: false, camera: true, screen: true },
      }),
    },
    {
      name: "a different session is reconciled",
      superseding: authority({ sessionId: "session-4753" }),
    },
  ];

  for (const denial of DENIALS) {
    test(`reports false when ${denial.name}`, async ({ page }) => {
      await openHarness(page);
      await acceptDisclosureAndSnapshot(page);
      await activate(page, "microphone");
      const api = harness(page);
      expect(await api.relayEligible("microphone", 1)).toBe(true);

      await applySnapshot(page, denial.superseding);
      expect(await api.relayEligible("microphone", 1)).toBe(false);
      const state = await api.state();
      expect(state.sources.microphone.state).not.toBe("active");
      expect(state.acquisitions[0].trackReadyStates).toEqual(["ended"]);
    });
  }
});

/* ------------------------------------------------------------------------ *
 * onInvalidated delivery and cleanup on every path.
 * ------------------------------------------------------------------------ */

const CLEANUP_PATHS: readonly {
  name: string;
  cause: string;
  terminalState: string;
  perform: (page: Page) => Promise<void>;
}[] = [
  {
    name: "stopSource",
    cause: "source_stopped",
    terminalState: "ended",
    perform: (page) => stopSource(page, "camera"),
  },
  {
    name: "stopAll",
    cause: "stop_all",
    terminalState: "ended",
    perform: (page) => page.getByTestId("stop-all").click(),
  },
  {
    name: "source end",
    cause: "track_ended",
    terminalState: "ended",
    perform: (page) => endSourceTrack(page, "camera"),
  },
  {
    name: "relay failure",
    cause: "relay_failure",
    terminalState: "blocked",
    perform: (page) => triggerRelayFailure(page, "all"),
  },
  {
    name: "pagehide cleanup",
    cause: "page_hide",
    terminalState: "ended",
    perform: (page) => page.getByTestId("page-cleanup").click(),
  },
  {
    name: "dispose",
    cause: "disposed",
    terminalState: "blocked",
    perform: (page) => page.getByTestId("dispose").click(),
  },
];

test.describe("onInvalidated delivery and cleanup", () => {
  for (const cleanup of CLEANUP_PATHS) {
    test(`${cleanup.name} stops the returned track and delivers onInvalidated ${cleanup.cause}`, async ({
      page,
    }) => {
      await openHarness(page);
      await acceptDisclosureAndSnapshot(page);
      await activate(page, "camera");
      const api = harness(page);
      const before = await api.state();
      expect(await api.relayEligible("camera", 1)).toBe(true);

      await cleanup.perform(page);
      await expect(page.getByTestId("state-camera")).toHaveText(
        cleanup.terminalState,
      );

      const state = await api.state();
      expect(state.invalidations).toEqual([
        expect.objectContaining({
          source: "camera",
          cause: cleanup.cause,
          sessionId: SESSION_ID,
          authorizationGeneration: 1,
          atMs: before.clockMs,
        }),
      ]);
      expect(state.disposals).toHaveLength(1);
      expect(state.disposals[0]).toMatchObject({
        source: "camera",
        activeRenderSources: [],
        relayEligibleSources: [],
        visualSampleCount: 0,
        stoppedTrackReadyStates: ["ended"],
      });
      expect(state.disposals[0].renderedActiveSources).toEqual([]);
      expect(state.disposals[0].renderedLive.camera).toBe("no-track");
      expect(state.acquisitions[0].trackReadyStates).toEqual(["ended"]);
      expect(state.sources.camera).toMatchObject({
        state: cleanup.terminalState,
        liveTrack: false,
      });
      expect(await api.relayEligible("camera", 1)).toBe(false);
    });
  }

  test("relay failure for one source invalidates only that source", async ({
    page,
  }) => {
    await openHarness(page);
    await acceptDisclosureAndSnapshot(page);
    await activate(page, "microphone");
    await activate(page, "camera");

    await triggerRelayFailure(page, "camera");
    await expect(page.getByTestId("state-camera")).toHaveText("blocked");

    const state = await harness(page).state();
    expect(state.invalidations).toEqual([
      expect.objectContaining({ source: "camera", cause: "relay_failure" }),
    ]);
    expect(state.sources.microphone.state).toBe("active");
    expect(state.sources.camera).toMatchObject({
      state: "blocked",
      liveTrack: false,
    });
    expect(state.acquisitions[0].trackReadyStates).toEqual(["live"]);
    expect(state.acquisitions[1].trackReadyStates).toEqual(["ended"]);
    const api = harness(page);
    expect(await api.relayEligible("microphone", 1)).toBe(true);
    expect(await api.relayEligible("camera", 1)).toBe(false);
  });

  test("dispose is idempotent, detaches the production pagehide listener, and rejects later activations without adapter calls", async ({
    page,
  }) => {
    await openHarness(page);
    await acceptDisclosureAndSnapshot(page);
    await activate(page, "microphone");

    await page.getByTestId("dispose").click();
    await expect(page.getByTestId("state-microphone")).toHaveText("blocked");

    let state = await harness(page).state();
    expect(state.disposed).toBe(true);
    expect(state.invalidations).toHaveLength(1);
    expect(state.invalidations[0].cause).toBe("disposed");

    await page.getByTestId("page-cleanup").click();
    await page.getByTestId("dispose").click();
    state = await harness(page).state();
    expect(state.invalidations).toHaveLength(1);
    expect(state.acquisitions[0].trackReadyStates).toEqual(["ended"]);

    await page.getByTestId("request-microphone").click();
    await expectRejection(page, "microphone", "DISPOSED");
    state = await harness(page).state();
    expect(state.adapterCalls).toEqual({
      microphone: 1,
      camera: 0,
      screen: 0,
    });
  });
});

/* ------------------------------------------------------------------------ *
 * Bounded visual sampling.
 * ------------------------------------------------------------------------ */

test.describe("bounded visual sampling", () => {
  test("samples are at least 10,000 ms apart and never more than six in a rolling 60 s window", async ({
    page,
  }) => {
    await openHarness(page);
    await acceptDisclosureAndSnapshot(page);
    await activate(page, "camera");
    const api = harness(page);
    const activationClock = (await api.state()).clockMs;

    await advance(page, 120_000);

    const state = await api.state();
    const samples = state.samples;
    expect(samples.length).toBeGreaterThanOrEqual(10);
    expect(samples.length).toBeLessThanOrEqual(13);
    expect(samples[0].sampledAtMs - activationClock).toBeGreaterThanOrEqual(
      10_000,
    );
    for (let index = 1; index < samples.length; index += 1) {
      expect(
        samples[index].sampledAtMs - samples[index - 1].sampledAtMs,
      ).toBeGreaterThanOrEqual(10_000);
    }
    for (const sample of samples) {
      const inWindow = samples.filter(
        (other) =>
          other.sampledAtMs >= sample.sampledAtMs - 60_000 &&
          other.sampledAtMs <= sample.sampledAtMs,
      );
      expect(inWindow.length).toBeLessThanOrEqual(6);
    }
    expect(samples.map((sample) => sample.sequence)).toEqual(
      samples.map((_, index) => index + 1),
    );
    for (const sample of samples) {
      expect(sample.source).toBe("camera");
      expect(sample.sessionId).toBe(SESSION_ID);
      expect(sample.authorizationGeneration).toBe(1);
    }
  });

  test("a microphone-only capture emits no visual sample", async ({ page }) => {
    await openHarness(page);
    await acceptDisclosureAndSnapshot(page);
    await activate(page, "microphone");

    await advance(page, 60_000);
    const state = await harness(page).state();
    expect(state.samples).toEqual([]);
    expect(state.sources.microphone.state).toBe("active");
  });

  const QUIET_PATHS: readonly {
    name: string;
    perform: (page: Page) => Promise<void>;
  }[] = [
    { name: "stop", perform: (page) => stopSource(page, "camera") },
    {
      name: "stopAll",
      perform: (page) => page.getByTestId("stop-all").click(),
    },
    {
      name: "source end",
      perform: (page) => endSourceTrack(page, "camera"),
    },
    {
      name: "invalidation",
      perform: (page) =>
        applySnapshot(page, authority({ authorizationGeneration: 2 })),
    },
    {
      name: "relay failure",
      perform: (page) => triggerRelayFailure(page, "all"),
    },
    {
      name: "pagehide",
      perform: (page) => page.getByTestId("page-cleanup").click(),
    },
    { name: "dispose", perform: (page) => page.getByTestId("dispose").click() },
  ];

  for (const quiet of QUIET_PATHS) {
    test(`no visual sample is emitted after ${quiet.name}`, async ({ page }) => {
      await openHarness(page);
      await acceptDisclosureAndSnapshot(page);
      await activate(page, "camera");
      await advance(page, 15_000);
      const api = harness(page);
      const sampling = await api.state();
      expect(sampling.samples).toHaveLength(1);

      await quiet.perform(page);
      const afterCleanup = await api.state();
      expect(afterCleanup.samples).toHaveLength(1);

      await advance(page, 60_000);
      const state = await api.state();
      expect(state.samples).toHaveLength(1);
      expect(state.sources.camera.state).not.toBe("active");
      expect(state.sources.camera.liveTrack).toBe(false);
      expect(state.acquisitions[0].trackReadyStates).toEqual(["ended"]);
    });
  }
});

/* ------------------------------------------------------------------------ *
 * Instrumentation hygiene: counters, event records, track readyState only.
 * ------------------------------------------------------------------------ */

test.describe("instrumentation hygiene", () => {
  test("capture writes no browser storage and logs no raw media", async ({
    page,
  }) => {
    await openHarness(page);
    await acceptDisclosureAndSnapshot(page);
    await activate(page, "microphone");
    await activate(page, "camera");
    await activate(page, "screen");
    await advance(page, 15_000);
    await applySnapshot(page, authority({ authorizationGeneration: 2 }));

    const state = await harness(page).state();
    expect(state.adapterCalls).toEqual({ microphone: 1, camera: 1, screen: 1 });
    expect(state.samples.length).toBeGreaterThan(0);
    expect(state.storageWrites).toEqual({
      localStorage: 0,
      sessionStorage: 0,
      cookie: 0,
      indexedDB: 0,
    });
    expect(state.mediaLogs).toBe(0);

    const browserStorage = await page.evaluate(() => ({
      localStorageEntries: window.localStorage.length,
      sessionStorageEntries: window.sessionStorage.length,
      cookie: document.cookie,
    }));
    expect(browserStorage).toEqual({
      localStorageEntries: 0,
      sessionStorageEntries: 0,
      cookie: "",
    });

    const serialized = JSON.stringify(state);
    expect(serialized).not.toMatch(/data:/i);
    expect(serialized).not.toMatch(/blob:/i);
    const readyStates = state.acquisitions.flatMap(
      (acquisition) => acquisition.trackReadyStates,
    );
    expect(readyStates.length).toBe(3);
    expect(readyStates.every((readyState) => readyState === "ended")).toBe(true);
  });
});

/* ------------------------------------------------------------------------ *
 * Harness isolation from the production app.
 * ------------------------------------------------------------------------ */

async function collectProductionAppFiles(directory: string): Promise<string[]> {
  const entries = await readdir(directory, { withFileTypes: true });
  const files: string[] = [];
  for (const entry of entries) {
    const absolute = path.join(directory, entry.name);
    if (entry.isDirectory()) {
      files.push(...(await collectProductionAppFiles(absolute)));
      continue;
    }
    if (/\.(ts|tsx|js|jsx|json|css)$/.test(entry.name)) {
      files.push(absolute);
    }
  }
  return files;
}

test.describe("harness isolation", () => {
  test("no production page, layout, or route references the test-only harness", async () => {
    const appFiles = await collectProductionAppFiles(path.join(PRODUCT_ROOT, "app"));
    expect(appFiles.length).toBeGreaterThan(0);
    for (const file of appFiles) {
      const source = await readFile(file, "utf8");
      const relative = path.relative(PRODUCT_ROOT, file);
      expect(source, relative).not.toContain("tests/playwright");
      expect(source, relative).not.toContain("__captureHarness");
      expect(source, relative).not.toContain("playwright/harness");
    }
  });
});
