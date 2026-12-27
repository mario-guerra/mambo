/**
 * MAMBO-4752-10-CAPTURECORE — C9 source manager deterministic suite.
 *
 * PHASE-0 VERIFIED FACTS (read from the pinned-base tree 63da85f before this
 * suite was written; see `docs/reports/MAMBO-4752-10-verified-facts.md`):
 *
 * - `products/video-call-evaluation-v4/lib/contracts/index.ts:103-115`
 *   declares the closed `Phase` union and `:134-141` the closed `SourceState`
 *   union this module consumes verbatim.
 * - `products/video-call-evaluation-v4/lib/relay/acceptance.ts:131-137`
 *   fixes the N-04 visual cadence (10,000 ms minimum interval, 60,000 ms
 *   rolling window, at most 6 per window); `:448-453` retains timestamps at
 *   `now - ts <= 60_000` and `:561-566` rejects interval `< 10_000` or a
 *   retained count `>= 6`. The sampling assertions mirror those boundaries.
 * - `products/video-call-evaluation-v4/vitest.config.ts:21-25` already
 *   collects `lib/**\/*.test.{ts,tsx}` under the registered `pnpm run test`.
 * - `.lockedfiles:5-18` protects none of `lib/capture/*`.
 *
 * Every test is offline, deterministic, and uses an injected clock through
 * the adapter's `nowMs()` seam; no browser media, network, storage, or
 * ambient time is used. Test counters on `adapter.calls` prove zero media
 * acquisitions on every fail-closed path.
 */

import { readFileSync } from "node:fs";
import { dirname, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import type {
  ActivationGesture,
  CaptureAuthoritySnapshot,
  CaptureErrorCode,
  CaptureSourceSelection,
  InvalidationEvent,
  SourceKind,
  SourceManager,
  SourceState,
  VisualSampleEvent,
} from "./sourceManager";
import {
  CAPTURE_ERROR_CODES,
  CaptureError,
  createSourceManager,
  isCaptureError,
} from "./sourceManager";
import {
  CaptureAdapterError,
  type MediaCaptureAdapter,
  type MediaStreamLike,
  type MediaTrackReadyState,
} from "../../components/capture/CaptureAdapter";

const BASE_MS = 1_800_000_000_000;

const GENUINE_GESTURE: ActivationGesture = Object.freeze({
  isTrusted: true,
  controlConnected: true,
  controlDisabled: false,
});

class FakeTrack {
  readyState: MediaTrackReadyState;
  stopCalls = 0;
  readonly endedListeners = new Set<() => void>();

  constructor(initial: MediaTrackReadyState = "live") {
    this.readyState = initial;
  }

  stop(): void {
    this.stopCalls += 1;
    this.readyState = "ended";
  }

  addEventListener(_type: "ended", listener: () => void): void {
    this.endedListeners.add(listener);
  }

  removeEventListener(_type: "ended", listener: () => void): void {
    this.endedListeners.delete(listener);
  }

  fireEnded(): void {
    this.readyState = "ended";
    for (const listener of [...this.endedListeners]) {
      listener();
    }
  }
}

class FakeStream {
  readonly tracks: readonly FakeTrack[];

  constructor(tracks: readonly FakeTrack[]) {
    this.tracks = tracks;
  }

  getTracks(): readonly FakeTrack[] {
    return this.tracks;
  }
}

function liveStream(trackCount = 1): FakeStream {
  return new FakeStream(
    Array.from({ length: trackCount }, () => new FakeTrack("live")),
  );
}

type Deferred<T> = {
  readonly promise: Promise<T>;
  readonly resolve: (value: T) => void;
  readonly reject: (reason?: unknown) => void;
};

function deferred<T>(): Deferred<T> {
  let resolveFn: ((value: T) => void) | undefined;
  let rejectFn: ((reason?: unknown) => void) | undefined;
  const promise = new Promise<T>((resolvePromise, rejectPromise) => {
    resolveFn = resolvePromise;
    rejectFn = rejectPromise;
  });
  return {
    promise,
    resolve: (value: T) => {
      if (resolveFn === undefined) throw new Error("deferred not initialised");
      resolveFn(value);
    },
    reject: (reason?: unknown) => {
      if (rejectFn === undefined) throw new Error("deferred not initialised");
      rejectFn(reason);
    },
  };
}

type AcquireHandler = () => Promise<MediaStreamLike>;

class FakeCaptureAdapter implements MediaCaptureAdapter {
  readonly calls: SourceKind[] = [];
  readonly handlers: Partial<Record<SourceKind, AcquireHandler>> = {};
  readonly pageHideListeners = new Set<() => void>();
  readonly defaultStreams: Partial<Record<SourceKind, FakeStream>> = {};
  attachTrackEndedCalls = 0;
  stopStreamCalls = 0;

  constructor(private readonly clock: () => number) {}

  private acquire(kind: SourceKind): Promise<MediaStreamLike> {
    this.calls.push(kind);
    const handler = this.handlers[kind];
    if (handler !== undefined) {
      return handler();
    }
    const stream = this.defaultStreams[kind] ?? liveStream();
    this.defaultStreams[kind] = stream as FakeStream;
    return Promise.resolve(stream);
  }

  getMicrophoneStream(): Promise<MediaStreamLike> {
    return this.acquire("microphone");
  }

  getCameraStream(): Promise<MediaStreamLike> {
    return this.acquire("camera");
  }

  getScreenStream(): Promise<MediaStreamLike> {
    return this.acquire("screen");
  }

  stopStream(stream: MediaStreamLike): void {
    this.stopStreamCalls += 1;
    for (const track of stream.getTracks()) {
      track.stop();
    }
  }

  attachTrackEnded(
    stream: MediaStreamLike,
    listener: () => void,
  ): () => void {
    this.attachTrackEndedCalls += 1;
    const tracks = stream.getTracks();
    for (const track of tracks) {
      (track as FakeTrack).addEventListener("ended", listener);
    }
    return () => {
      for (const track of tracks) {
        (track as FakeTrack).removeEventListener("ended", listener);
      }
    };
  }

  attachPageHide(listener: () => void): () => void {
    this.pageHideListeners.add(listener);
    return () => {
      this.pageHideListeners.delete(listener);
    };
  }

  triggerPageHide(): void {
    for (const listener of [...this.pageHideListeners]) {
      listener();
    }
  }

  nowMs(): number {
    return this.clock();
  }
}

type SnapshotOverrides = Partial<
  Omit<CaptureAuthoritySnapshot, "selection">
> & {
  readonly selection?: Partial<CaptureSourceSelection>;
};

function makeSnapshot(
  overrides: SnapshotOverrides = {},
): CaptureAuthoritySnapshot {
  const { selection, ...rest } = overrides;
  return {
    sessionId: "session-1",
    authorizationGeneration: 1,
    phase: "active",
    readinessCapturePermitted: true,
    sessionAuthorityValid: true,
    ...rest,
    selection: {
      microphone: true,
      camera: true,
      screen: true,
      ...selection,
    },
  };
}

type HarnessOptions = {
  readonly onInvalidated?: (event: InvalidationEvent) => void;
  readonly onVisualSample?: (event: VisualSampleEvent) => void;
  readonly nowMs?: () => number;
};

function createHarness(options: HarnessOptions = {}) {
  let manualNow = BASE_MS;
  const now = options.nowMs ?? (() => manualNow);
  const invalidations: InvalidationEvent[] = [];
  const samples: VisualSampleEvent[] = [];
  const adapter = new FakeCaptureAdapter(now);
  const manager = createSourceManager({
    adapter,
    onInvalidated: (event) => {
      invalidations.push(event);
      options.onInvalidated?.(event);
    },
    ...(options.onVisualSample === undefined
      ? {}
      : {
          onVisualSample: (event: VisualSampleEvent) => {
            samples.push(event);
            options.onVisualSample?.(event);
          },
        }),
  });
  return {
    manager,
    adapter,
    invalidations,
    samples,
    clock: {
      now: now,
      set: (value: number) => {
        manualNow = value;
      },
      advance: (delta: number) => {
        manualNow += delta;
      },
    },
  };
}

async function prepareReady(
  harness: ReturnType<typeof createHarness>,
  snapshot: CaptureAuthoritySnapshot = makeSnapshot(),
): Promise<void> {
  harness.manager.acknowledgeDisclosure();
  harness.manager.reconcile(snapshot);
}

function sourceState(manager: SourceManager, kind: SourceKind): SourceState {
  return manager.getSourceView(kind).state;
}

describe("disclosure gating", () => {
  it("defaults disclosure to false and rejects before any adapter call", async () => {
    const h = createHarness();
    h.manager.reconcile(makeSnapshot());

    expect(h.manager.getSnapshot().disclosureAccepted).toBe(false);
    const rejection = h.manager.requestSource("microphone", GENUINE_GESTURE);
    await expect(rejection).rejects.toMatchObject({
      code: "DISCLOSURE_REQUIRED",
    });
    expect(h.adapter.calls).toHaveLength(0);
    expect(sourceState(h.manager, "microphone")).toBe("not_requested");
  });

  it("acknowledgement is the only transition and is idempotent", async () => {
    const h = createHarness();
    h.manager.reconcile(makeSnapshot());
    await expect(
      h.manager.requestSource("microphone", GENUINE_GESTURE),
    ).rejects.toMatchObject({ code: "DISCLOSURE_REQUIRED" });

    h.manager.acknowledgeDisclosure();
    h.manager.acknowledgeDisclosure();
    expect(h.manager.getSnapshot().disclosureAccepted).toBe(true);

    await h.manager.requestSource("microphone", GENUINE_GESTURE);
    expect(h.adapter.calls).toEqual(["microphone"]);
    expect(sourceState(h.manager, "microphone")).toBe("active");
  });
});

describe("genuine activation validation", () => {
  it("rejects a synthetic event before any adapter call", async () => {
    const h = createHarness();
    await prepareReady(h);

    await expect(
      h.manager.requestSource("microphone", {
        isTrusted: false,
        controlConnected: true,
        controlDisabled: false,
      }),
    ).rejects.toMatchObject({ code: "SYNTHETIC_ACTIVATION_REJECTED" });
    expect(h.adapter.calls).toHaveLength(0);
    expect(sourceState(h.manager, "microphone")).toBe("not_requested");
  });

  it("rejects malformed or missing activation evidence as synthetic", async () => {
    const h = createHarness();
    await prepareReady(h);

    const missing = undefined as unknown as ActivationGesture;
    await expect(
      h.manager.requestSource("microphone", missing),
    ).rejects.toMatchObject({ code: "SYNTHETIC_ACTIVATION_REJECTED" });
    await expect(
      h.manager.requestSource("microphone", {
        controlConnected: true,
        controlDisabled: false,
      } as unknown as ActivationGesture),
    ).rejects.toMatchObject({ code: "SYNTHETIC_ACTIVATION_REJECTED" });
    expect(h.adapter.calls).toHaveLength(0);
  });

  it.each([
    ["disconnected control", { isTrusted: true, controlConnected: false, controlDisabled: false }],
    ["disabled control", { isTrusted: true, controlConnected: true, controlDisabled: true }],
    ["missing control state", { isTrusted: true } as unknown as ActivationGesture],
  ])("rejects %s before any adapter call", async (_label, gesture) => {
    const h = createHarness();
    await prepareReady(h);

    await expect(
      h.manager.requestSource("microphone", gesture),
    ).rejects.toMatchObject({ code: "CONTROL_DISABLED" });
    expect(h.adapter.calls).toHaveLength(0);
    expect(sourceState(h.manager, "microphone")).toBe("not_requested");
  });

  it("reaches the adapter for a trusted gesture on an enabled connected control", async () => {
    const h = createHarness();
    await prepareReady(h);

    await h.manager.requestSource("microphone", GENUINE_GESTURE);
    expect(h.adapter.calls).toEqual(["microphone"]);
    expect(sourceState(h.manager, "microphone")).toBe("active");
    expect(h.manager.getSourceView("microphone").liveTrack).toBe(true);
  });
});

describe("fail-closed gates reject with zero media calls", () => {
  type GateCase = {
    readonly name: string;
    readonly expectedCode: CaptureErrorCode;
    readonly setup: (
      harness: ReturnType<typeof createHarness>,
    ) => Promise<void> | void;
    readonly gesture?: ActivationGesture;
  };

  const cases: readonly GateCase[] = [
    {
      name: "disclosure pending",
      expectedCode: "DISCLOSURE_REQUIRED",
      setup: (h) => {
        h.manager.reconcile(makeSnapshot());
      },
    },
    {
      name: "no snapshot",
      expectedCode: "SNAPSHOT_STALE",
      setup: (h) => {
        h.manager.acknowledgeDisclosure();
      },
    },
    {
      name: "stale snapshot",
      expectedCode: "SNAPSHOT_STALE",
      setup: (h) => {
        h.manager.acknowledgeDisclosure();
        h.manager.reconcile(makeSnapshot());
        h.clock.advance(15_001);
      },
    },
    {
      name: "readiness false",
      expectedCode: "READINESS_BLOCKED",
      setup: (h) =>
        prepareReady(h, makeSnapshot({ readinessCapturePermitted: false })),
    },
    {
      name: "session authority invalid",
      expectedCode: "SESSION_AUTHORITY_INVALID",
      setup: (h) =>
        prepareReady(h, makeSnapshot({ sessionAuthorityValid: false })),
    },
    {
      name: "phase ending",
      expectedCode: "PHASE_CAPTURE_DISALLOWED",
      setup: (h) => prepareReady(h, makeSnapshot({ phase: "ending" })),
    },
    {
      name: "source unselected",
      expectedCode: "SOURCE_NOT_SELECTED",
      setup: (h) =>
        prepareReady(h, makeSnapshot({ selection: { microphone: false } })),
    },
    {
      name: "synthetic activation",
      expectedCode: "SYNTHETIC_ACTIVATION_REJECTED",
      setup: (h) => prepareReady(h),
      gesture: {
        isTrusted: false,
        controlConnected: true,
        controlDisabled: false,
      },
    },
    {
      name: "disconnected control",
      expectedCode: "CONTROL_DISABLED",
      setup: (h) => prepareReady(h),
      gesture: {
        isTrusted: true,
        controlConnected: false,
        controlDisabled: false,
      },
    },
  ];

  it.each(cases)("$name -> $expectedCode, no media call", async (gate) => {
    const h = createHarness();
    await gate.setup(h);

    await expect(
      h.manager.requestSource("microphone", gate.gesture ?? GENUINE_GESTURE),
    ).rejects.toMatchObject({ code: gate.expectedCode });
    expect(h.adapter.calls).toHaveLength(0);
    expect(sourceState(h.manager, "microphone")).toBe("not_requested");
  });

  it("rejects every phase other than active with PHASE_CAPTURE_DISALLOWED", async () => {
    const disallowed = [
      "admitted",
      "ending",
      "settling",
      "settled",
      "released",
      "unsettled",
      "evaluating",
      "evaluation_failed",
      "report_ready",
      "expired",
      "lost",
    ] as const;
    for (const phase of disallowed) {
      const h = createHarness();
      await prepareReady(h, makeSnapshot({ phase }));
      await expect(
        h.manager.requestSource("microphone", GENUINE_GESTURE),
      ).rejects.toMatchObject({ code: "PHASE_CAPTURE_DISALLOWED" });
      expect(h.adapter.calls).toHaveLength(0);
    }
  });

  it("rejects duplicate requests while requesting or active without extra calls", async () => {
    const h = createHarness();
    await prepareReady(h);
    const pending = deferred<MediaStreamLike>();
    h.adapter.handlers.microphone = () => pending.promise;

    const first = h.manager.requestSource("microphone", GENUINE_GESTURE);
    expect(sourceState(h.manager, "microphone")).toBe("requesting");
    await expect(
      h.manager.requestSource("microphone", GENUINE_GESTURE),
    ).rejects.toMatchObject({ code: "SOURCE_ALREADY_REQUESTING" });
    expect(h.adapter.calls).toEqual(["microphone"]);

    pending.resolve(liveStream());
    await first;
    await expect(
      h.manager.requestSource("microphone", GENUINE_GESTURE),
    ).rejects.toMatchObject({ code: "SOURCE_ALREADY_ACTIVE" });
    expect(h.adapter.calls).toEqual(["microphone"]);
  });
});

describe("independent per-source states", () => {
  it("acquires and stops each source independently", async () => {
    const h = createHarness();
    await prepareReady(h);

    await h.manager.requestSource("microphone", GENUINE_GESTURE);
    await h.manager.requestSource("camera", GENUINE_GESTURE);

    expect(h.adapter.calls).toEqual(["microphone", "camera"]);
    expect(h.manager.getSourceView("microphone").state).toBe("active");
    expect(h.manager.getSourceView("camera").state).toBe("active");
    expect(h.manager.getSourceView("screen").state).toBe("not_requested");

    const micStream = h.adapter.defaultStreams.microphone;
    const cameraStream = h.adapter.defaultStreams.camera;
    expect(micStream).toBeDefined();
    expect(cameraStream).toBeDefined();

    h.manager.stopSource("microphone");
    expect(h.manager.getSourceView("microphone").state).toBe("ended");
    expect(h.manager.getSourceView("camera").state).toBe("active");
    expect(micStream?.tracks[0].readyState).toBe("ended");
    expect(cameraStream?.tracks[0].readyState).toBe("live");
    expect(h.manager.isRelayEligible("microphone", 1)).toBe(false);
    expect(h.manager.isRelayEligible("camera", 1)).toBe(true);
  });

  it("maps adapter failures per source without disturbing other active sources", async () => {
    const h = createHarness();
    await prepareReady(h);
    await h.manager.requestSource("microphone", GENUINE_GESTURE);

    const denial = new CaptureAdapterError("SOURCE_PERMISSION_DENIED");
    const unavailable = new CaptureAdapterError("SOURCE_UNAVAILABLE");
    const blocked = new CaptureAdapterError("SOURCE_BLOCKED");
    h.adapter.handlers.camera = () => Promise.reject(denial);
    h.adapter.handlers.screen = () => Promise.reject(unavailable);

    await expect(
      h.manager.requestSource("camera", GENUINE_GESTURE),
    ).rejects.toMatchObject({ code: "SOURCE_PERMISSION_DENIED" });
    expect(sourceState(h.manager, "camera")).toBe("denied");

    await expect(
      h.manager.requestSource("screen", GENUINE_GESTURE),
    ).rejects.toMatchObject({ code: "SOURCE_UNAVAILABLE" });
    expect(sourceState(h.manager, "screen")).toBe("unavailable");

    h.adapter.handlers.camera = () => Promise.reject(blocked);
    await expect(
      h.manager.requestSource("camera", GENUINE_GESTURE),
    ).rejects.toMatchObject({ code: "SOURCE_BLOCKED" });
    expect(sourceState(h.manager, "camera")).toBe("blocked");

    expect(sourceState(h.manager, "microphone")).toBe("active");
    expect(h.manager.isRelayEligible("microphone", 1)).toBe(true);
    expect(h.manager.isRelayEligible("camera", 1)).toBe(false);
  });

  it("classifies unknown adapter failures as blocked", async () => {
    const h = createHarness();
    await prepareReady(h);
    h.adapter.handlers.microphone = () =>
      Promise.reject(new Error("unexpected platform failure"));

    await expect(
      h.manager.requestSource("microphone", GENUINE_GESTURE),
    ).rejects.toMatchObject({ code: "SOURCE_BLOCKED" });
    expect(sourceState(h.manager, "microphone")).toBe("blocked");
  });

  it("allows a retry after an unsuccessful acquisition state", async () => {
    const h = createHarness();
    await prepareReady(h);
    h.adapter.handlers.microphone = () =>
      Promise.reject(new CaptureAdapterError("SOURCE_PERMISSION_DENIED"));
    await expect(
      h.manager.requestSource("microphone", GENUINE_GESTURE),
    ).rejects.toMatchObject({ code: "SOURCE_PERMISSION_DENIED" });
    expect(sourceState(h.manager, "microphone")).toBe("denied");

    delete h.adapter.handlers.microphone;
    await h.manager.requestSource("microphone", GENUINE_GESTURE);
    expect(sourceState(h.manager, "microphone")).toBe("active");
    expect(h.adapter.calls).toEqual(["microphone", "microphone"]);
  });
});

describe("generation capture and atomic post-resolution revalidation", () => {
  it("captures the authorization generation before the adapter call", async () => {
    const h = createHarness();
    await prepareReady(h);
    const pending = deferred<MediaStreamLike>();
    let observedCallCount = 0;
    h.adapter.handlers.microphone = () => {
      observedCallCount = h.adapter.calls.length;
      // Change the authoritative generation while the adapter call is open.
      // A generation captured after the adapter call would see generation 2.
      h.manager.reconcile(makeSnapshot({ authorizationGeneration: 2 }));
      return pending.promise;
    };

    const request = h.manager.requestSource("microphone", GENUINE_GESTURE);
    expect(observedCallCount).toBe(1);
    expect(h.adapter.calls).toEqual(["microphone"]);
    expect(sourceState(h.manager, "microphone")).toBe("blocked");

    const stream = liveStream(2);
    const rejection = expect(request).rejects.toMatchObject({
      code: "STALE_ACQUISITION_DISCARDED",
    });
    pending.resolve(stream);
    await rejection;

    expect(stream.tracks.map((t) => t.readyState)).toEqual(["ended", "ended"]);
    expect(sourceState(h.manager, "microphone")).toBe("blocked");
    expect(h.manager.getSourceView("microphone").liveTrack).toBe(false);
    expect(h.adapter.attachTrackEndedCalls).toBe(0);
    expect(h.manager.isRelayEligible("microphone", 1)).toBe(false);
    expect(h.manager.isRelayEligible("microphone", 2)).toBe(false);
  });

  type MismatchScenario = {
    readonly name: string;
    readonly updated: SnapshotOverrides;
    readonly cause: InvalidationEvent["cause"];
  };

  const mismatchScenarios: readonly MismatchScenario[] = [
    {
      name: "generation change",
      updated: { authorizationGeneration: 2 },
      cause: "generation_changed",
    },
    {
      name: "readiness change",
      updated: { readinessCapturePermitted: false },
      cause: "readiness_invalidated",
    },
    {
      name: "session authority change",
      updated: { sessionAuthorityValid: false },
      cause: "session_authority_invalid",
    },
    {
      name: "selection change",
      updated: { selection: { microphone: false } },
      cause: "selection_changed",
    },
    {
      name: "phase change",
      updated: { phase: "ending" },
      cause: "phase_disallowed",
    },
    {
      name: "session id change",
      updated: { sessionId: "session-2" },
      cause: "session_authority_invalid",
    },
  ];

  it.each(mismatchScenarios)(
    "$name during acquisition: stops all tracks, never active, rejects STALE_ACQUISITION_DISCARDED",
    async (scenario) => {
      const h = createHarness();
      await prepareReady(h);
      const pending = deferred<MediaStreamLike>();
      h.adapter.handlers.microphone = () => pending.promise;

      const request = h.manager.requestSource("microphone", GENUINE_GESTURE);
      expect(sourceState(h.manager, "microphone")).toBe("requesting");

      h.manager.reconcile(makeSnapshot(scenario.updated));
      expect(sourceState(h.manager, "microphone")).toBe("blocked");
      expect(h.invalidations).toHaveLength(1);
      expect(h.invalidations[0]).toMatchObject({
        source: "microphone",
        cause: scenario.cause,
      });

      const stream = liveStream(2);
      const rejection = expect(request).rejects.toMatchObject({
        code: "STALE_ACQUISITION_DISCARDED",
      });
      pending.resolve(stream);
      await rejection;

      expect(stream.tracks.map((t) => t.readyState)).toEqual([
        "ended",
        "ended",
      ]);
      expect(stream.tracks.every((t) => t.stopCalls === 1)).toBe(true);
      expect(h.adapter.attachTrackEndedCalls).toBe(0);
      expect(sourceState(h.manager, "microphone")).toBe("blocked");
      expect(h.manager.getSourceView("microphone").liveTrack).toBe(false);
      expect(h.manager.isRelayEligible("microphone", 1)).toBe(false);
    },
  );

  it("revalidates snapshot freshness on resolution and emits invalidation", async () => {
    const h = createHarness();
    await prepareReady(h);
    const pending = deferred<MediaStreamLike>();
    h.adapter.handlers.camera = () => pending.promise;

    const request = h.manager.requestSource("camera", GENUINE_GESTURE);
    h.clock.advance(15_001);

    const stream = liveStream(1);
    const rejection = expect(request).rejects.toMatchObject({
      code: "STALE_ACQUISITION_DISCARDED",
    });
    pending.resolve(stream);
    await rejection;

    expect(stream.tracks[0].readyState).toBe("ended");
    expect(sourceState(h.manager, "camera")).toBe("blocked");
    expect(h.invalidations).toHaveLength(1);
    expect(h.invalidations[0]).toMatchObject({
      source: "camera",
      cause: "snapshot_stale",
      sessionId: "session-1",
      authorizationGeneration: 1,
    });
  });

  it("rejects a resolved stream with no live track as TRACK_ENDED", async () => {
    const h = createHarness();
    await prepareReady(h);
    const stream = new FakeStream([new FakeTrack("ended")]);
    h.adapter.handlers.microphone = () => Promise.resolve(stream);

    await expect(
      h.manager.requestSource("microphone", GENUINE_GESTURE),
    ).rejects.toMatchObject({ code: "TRACK_ENDED" });
    expect(sourceState(h.manager, "microphone")).toBe("blocked");
    expect(h.invalidations).toHaveLength(1);
    expect(h.invalidations[0]).toMatchObject({
      source: "microphone",
      cause: "track_ended",
    });
    expect(h.adapter.attachTrackEndedCalls).toBe(0);
  });
});

describe("snapshot freshness at exactly 15,000 ms", () => {
  it("accepts a snapshot at age 15,000 ms and rejects at 15,001 ms", async () => {
    const fresh = createHarness();
    await prepareReady(fresh);
    fresh.clock.advance(15_000);

    await fresh.manager.requestSource("microphone", GENUINE_GESTURE);
    expect(sourceState(fresh.manager, "microphone")).toBe("active");
    expect(fresh.manager.isRelayEligible("microphone", 1)).toBe(true);

    const stale = createHarness();
    await prepareReady(stale);
    stale.clock.advance(15_001);

    await expect(
      stale.manager.requestSource("microphone", GENUINE_GESTURE),
    ).rejects.toMatchObject({ code: "SNAPSHOT_STALE" });
    expect(stale.adapter.calls).toHaveLength(0);
  });

  it("honours an explicit receivedAtMs boundary", async () => {
    const fresh = createHarness();
    fresh.manager.acknowledgeDisclosure();
    fresh.manager.reconcile(makeSnapshot(), fresh.clock.now() - 15_000);
    await fresh.manager.requestSource("microphone", GENUINE_GESTURE);
    expect(sourceState(fresh.manager, "microphone")).toBe("active");

    const stale = createHarness();
    stale.manager.acknowledgeDisclosure();
    stale.manager.reconcile(makeSnapshot(), stale.clock.now() - 15_001);
    await expect(
      stale.manager.requestSource("microphone", GENUINE_GESTURE),
    ).rejects.toMatchObject({ code: "SNAPSHOT_STALE" });
    expect(stale.adapter.calls).toHaveLength(0);
  });

  it("isRelayEligible synchronously invalidates all sources when the snapshot is stale", async () => {
    const h = createHarness();
    await prepareReady(h);
    await h.manager.requestSource("microphone", GENUINE_GESTURE);
    await h.manager.requestSource("camera", GENUINE_GESTURE);
    await h.manager.requestSource("screen", GENUINE_GESTURE);

    const tracks = [
      h.adapter.defaultStreams.microphone?.tracks[0],
      h.adapter.defaultStreams.camera?.tracks[0],
      h.adapter.defaultStreams.screen?.tracks[0],
    ];
    expect(tracks.every((track) => track?.readyState === "live")).toBe(true);

    h.clock.advance(15_000);
    expect(h.manager.isRelayEligible("microphone", 1)).toBe(true);
    expect(h.invalidations).toHaveLength(0);

    h.clock.advance(1);
    expect(h.manager.isRelayEligible("microphone", 1)).toBe(false);

    expect(tracks.map((track) => track?.readyState)).toEqual([
      "ended",
      "ended",
      "ended",
    ]);
    for (const kind of ["microphone", "camera", "screen"] as const) {
      expect(sourceState(h.manager, kind)).toBe("blocked");
      expect(h.manager.getSourceView(kind).liveTrack).toBe(false);
      expect(h.manager.isRelayEligible(kind, 1)).toBe(false);
    }
    expect(h.invalidations.map((event) => event.source)).toEqual([
      "microphone",
      "camera",
      "screen",
    ]);
    for (const event of h.invalidations) {
      expect(event).toMatchObject({
        cause: "snapshot_stale",
        sessionId: "session-1",
        authorizationGeneration: 1,
        atMs: h.clock.now(),
      });
    }
  });

  it("reconcile with an already-stale receivedAtMs invalidates active sources", async () => {
    const h = createHarness();
    await prepareReady(h);
    await h.manager.requestSource("camera", GENUINE_GESTURE);
    const track = h.adapter.defaultStreams.camera?.tracks[0];
    expect(track?.readyState).toBe("live");

    h.manager.reconcile(makeSnapshot(), h.clock.now() - 15_001);
    expect(track?.readyState).toBe("ended");
    expect(sourceState(h.manager, "camera")).toBe("blocked");
    expect(h.invalidations.at(-1)).toMatchObject({
      source: "camera",
      cause: "snapshot_stale",
    });
  });
});

describe("isRelayEligible truth table", () => {
  it("is true only when fresh snapshot, active phase, readiness, authority, selection, live active track, and generation match", async () => {
    const h = createHarness();
    await prepareReady(h);
    expect(h.manager.isRelayEligible("microphone", 1)).toBe(false);

    await h.manager.requestSource("microphone", GENUINE_GESTURE);
    expect(h.manager.isRelayEligible("microphone", 1)).toBe(true);
    expect(h.manager.isRelayEligible("microphone", 2)).toBe(false);
    expect(h.manager.isRelayEligible("microphone", 0)).toBe(false);
    expect(h.manager.isRelayEligible("microphone", 1.5)).toBe(false);
    expect(h.manager.isRelayEligible("camera", 1)).toBe(false);
    expect(h.manager.isRelayEligible("screen", 1)).toBe(false);
  });

  it.each([
    ["phase", { phase: "settling" as const }],
    ["readiness", { readinessCapturePermitted: false }],
    ["session authority", { sessionAuthorityValid: false }],
    ["selection", { selection: { microphone: false } }],
  ])("is false when %s is invalid", async (_label, updated) => {
    const h = createHarness();
    await prepareReady(h);
    await h.manager.requestSource("microphone", GENUINE_GESTURE);
    h.manager.reconcile(makeSnapshot(updated));
    expect(h.manager.isRelayEligible("microphone", 1)).toBe(false);
  });

  it("is false for an active source whose track silently stopped being live", async () => {
    const h = createHarness();
    await prepareReady(h);
    await h.manager.requestSource("camera", GENUINE_GESTURE);
    const track = h.adapter.defaultStreams.camera?.tracks[0];
    expect(track).toBeDefined();
    if (track !== undefined) {
      track.readyState = "ended";
    }
    expect(h.manager.isRelayEligible("camera", 1)).toBe(false);
    expect(h.manager.getSourceView("camera").liveTrack).toBe(false);
  });

  it("is false after stop, dispose, or missing snapshot", async () => {
    const noSnapshot = createHarness();
    noSnapshot.manager.acknowledgeDisclosure();
    expect(noSnapshot.manager.isRelayEligible("microphone", 1)).toBe(false);

    const h = createHarness();
    await prepareReady(h);
    await h.manager.requestSource("microphone", GENUINE_GESTURE);
    h.manager.stopSource("microphone");
    expect(h.manager.isRelayEligible("microphone", 1)).toBe(false);

    const disposed = createHarness();
    await prepareReady(disposed);
    await disposed.manager.requestSource("microphone", GENUINE_GESTURE);
    disposed.manager.dispose();
    expect(disposed.manager.isRelayEligible("microphone", 1)).toBe(false);
  });
});

describe("onInvalidated payloads and synchronous delivery", () => {
  it("delivers source, cause, session, generation, and clock synchronously after state cleanup", async () => {
    const ref: {
      manager: SourceManager | undefined;
      track: FakeTrack | undefined;
    } = { manager: undefined, track: undefined };
    const observations: {
      readonly event: InvalidationEvent;
      readonly state: SourceState;
      readonly trackReadyState: MediaTrackReadyState | undefined;
    }[] = [];
    const h = createHarness({
      onInvalidated: (event) => {
        observations.push({
          event,
          state:
            ref.manager === undefined
              ? "not_requested"
              : ref.manager.getSourceView(event.source).state,
          trackReadyState: ref.track?.readyState,
        });
      },
    });
    ref.manager = h.manager;
    await prepareReady(h);
    await h.manager.requestSource("microphone", GENUINE_GESTURE);
    ref.track = h.adapter.defaultStreams.microphone?.tracks[0];

    h.manager.reconcile(makeSnapshot({ phase: "ending" }));

    expect(observations).toHaveLength(1);
    expect(observations[0]).toMatchObject({
      event: {
        source: "microphone",
        cause: "phase_disallowed",
        sessionId: "session-1",
        authorizationGeneration: 1,
        atMs: BASE_MS,
      },
      state: "blocked",
      trackReadyState: "ended",
    });
    expect(h.invalidations).toHaveLength(1);
  });

  it.each([
    ["readiness change", { readinessCapturePermitted: false }, "readiness_invalidated"],
    ["authority change", { sessionAuthorityValid: false }, "session_authority_invalid"],
    ["generation change", { authorizationGeneration: 2 }, "generation_changed"],
    ["selection change", { selection: { camera: false } }, "selection_changed"],
  ] as const)("reports %s with cause %s", async (_label, updated, cause) => {
    const h = createHarness();
    await prepareReady(h);
    await h.manager.requestSource("camera", GENUINE_GESTURE);
    h.manager.reconcile(makeSnapshot(updated));

    expect(h.invalidations).toHaveLength(1);
    expect(h.invalidations[0]).toMatchObject({
      source: "camera",
      cause,
      sessionId: "session-1",
      authorizationGeneration: 1,
      atMs: BASE_MS,
    });
  });

  it("emits track_ended and page_hide causes on native end and navigation cleanup", async () => {
    const ended = createHarness();
    await prepareReady(ended);
    await ended.manager.requestSource("camera", GENUINE_GESTURE);
    const track = ended.adapter.defaultStreams.camera?.tracks[0];
    track?.fireEnded();
    expect(ended.invalidations).toHaveLength(1);
    expect(ended.invalidations[0]).toMatchObject({
      source: "camera",
      cause: "track_ended",
      sessionId: "session-1",
      authorizationGeneration: 1,
    });
    expect(sourceState(ended.manager, "camera")).toBe("ended");

    const hidden = createHarness();
    await prepareReady(hidden);
    await hidden.manager.requestSource("microphone", GENUINE_GESTURE);
    await hidden.manager.requestSource("screen", GENUINE_GESTURE);
    hidden.adapter.triggerPageHide();
    expect(hidden.invalidations.map((event) => event.source)).toEqual([
      "microphone",
      "screen",
    ]);
    for (const event of hidden.invalidations) {
      expect(event.cause).toBe("page_hide");
    }
    expect(sourceState(hidden.manager, "microphone")).toBe("ended");
    expect(sourceState(hidden.manager, "screen")).toBe("ended");
  });
});

describe("cleanup paths are idempotent", () => {
  it("stopSource stops tracks once and emits one invalidation", async () => {
    const h = createHarness();
    await prepareReady(h);
    await h.manager.requestSource("microphone", GENUINE_GESTURE);
    const track = h.adapter.defaultStreams.microphone?.tracks[0];

    h.manager.stopSource("microphone");
    expect(track?.readyState).toBe("ended");
    expect(track?.stopCalls).toBe(1);
    expect(track?.endedListeners.size).toBe(0);
    expect(h.invalidations).toHaveLength(1);
    expect(h.invalidations[0].cause).toBe("source_stopped");
    const stopCallsAfterFirst = h.adapter.stopStreamCalls;

    expect(() => h.manager.stopSource("microphone")).not.toThrow();
    expect(h.invalidations).toHaveLength(1);
    expect(h.adapter.stopStreamCalls).toBe(stopCallsAfterFirst);
    expect(sourceState(h.manager, "microphone")).toBe("ended");
  });

  it("stopAll stops every live source once with no duplicate callbacks", async () => {
    const h = createHarness();
    await prepareReady(h);
    await h.manager.requestSource("microphone", GENUINE_GESTURE);
    await h.manager.requestSource("camera", GENUINE_GESTURE);
    const micTrack = h.adapter.defaultStreams.microphone?.tracks[0];
    const cameraTrack = h.adapter.defaultStreams.camera?.tracks[0];

    h.manager.stopAll();
    expect(micTrack?.readyState).toBe("ended");
    expect(cameraTrack?.readyState).toBe("ended");
    expect(micTrack?.endedListeners.size).toBe(0);
    expect(cameraTrack?.endedListeners.size).toBe(0);
    expect(h.invalidations.map((event) => event.source)).toEqual([
      "microphone",
      "camera",
    ]);
    expect(h.invalidations.every((event) => event.cause === "stop_all")).toBe(
      true,
    );

    expect(() => h.manager.stopAll()).not.toThrow();
    expect(h.invalidations).toHaveLength(2);
  });

  it("handleRelayFailure invalidates all sources or only the requested one", async () => {
    const all = createHarness();
    await prepareReady(all);
    await all.manager.requestSource("microphone", GENUINE_GESTURE);
    await all.manager.requestSource("camera", GENUINE_GESTURE);
    all.manager.handleRelayFailure();
    expect(all.invalidations.map((event) => event.source)).toEqual([
      "microphone",
      "camera",
    ]);
    expect(all.invalidations.every((event) => event.cause === "relay_failure")).toBe(
      true,
    );
    expect(sourceState(all.manager, "microphone")).toBe("blocked");
    expect(sourceState(all.manager, "camera")).toBe("blocked");
    expect(() => all.manager.handleRelayFailure()).not.toThrow();
    expect(all.invalidations).toHaveLength(2);

    const one = createHarness();
    await prepareReady(one);
    await one.manager.requestSource("microphone", GENUINE_GESTURE);
    await one.manager.requestSource("camera", GENUINE_GESTURE);
    one.manager.handleRelayFailure("camera");
    expect(one.invalidations).toHaveLength(1);
    expect(one.invalidations[0]).toMatchObject({
      source: "camera",
      cause: "relay_failure",
    });
    expect(sourceState(one.manager, "camera")).toBe("blocked");
    expect(sourceState(one.manager, "microphone")).toBe("active");
  });

  it("track ended cleanup is idempotent and removes track listeners", async () => {
    const h = createHarness();
    await prepareReady(h);
    await h.manager.requestSource("camera", GENUINE_GESTURE);
    const track = h.adapter.defaultStreams.camera?.tracks[0];
    expect(track).toBeDefined();

    track?.fireEnded();
    expect(h.invalidations).toHaveLength(1);
    expect(track?.endedListeners.size).toBe(0);
    track?.fireEnded();
    expect(h.invalidations).toHaveLength(1);
    expect(sourceState(h.manager, "camera")).toBe("ended");
  });

  it("pagehide cleanup is idempotent until disposal removes the listener", async () => {
    const h = createHarness();
    await prepareReady(h);
    await h.manager.requestSource("microphone", GENUINE_GESTURE);
    expect(h.adapter.pageHideListeners.size).toBe(1);

    h.adapter.triggerPageHide();
    expect(h.invalidations).toHaveLength(1);
    h.adapter.triggerPageHide();
    expect(h.invalidations).toHaveLength(1);
    expect(sourceState(h.manager, "microphone")).toBe("ended");

    h.manager.dispose();
    expect(h.adapter.pageHideListeners.size).toBe(0);
  });

  it("dispose twice produces no additional callbacks and throws nothing", async () => {
    const h = createHarness();
    await prepareReady(h);
    await h.manager.requestSource("microphone", GENUINE_GESTURE);
    await h.manager.requestSource("camera", GENUINE_GESTURE);
    const micTrack = h.adapter.defaultStreams.microphone?.tracks[0];
    const cameraTrack = h.adapter.defaultStreams.camera?.tracks[0];

    expect(() => h.manager.dispose()).not.toThrow();
    expect(micTrack?.readyState).toBe("ended");
    expect(cameraTrack?.readyState).toBe("ended");
    expect(micTrack?.endedListeners.size).toBe(0);
    expect(cameraTrack?.endedListeners.size).toBe(0);
    expect(h.adapter.pageHideListeners.size).toBe(0);
    expect(h.invalidations.map((event) => event.source)).toEqual([
      "microphone",
      "camera",
    ]);
    expect(h.invalidations.every((event) => event.cause === "disposed")).toBe(
      true,
    );
    expect(h.manager.getSnapshot().disposed).toBe(true);
    const invalidationsAfterFirst = h.invalidations.length;
    const stopCallsAfterFirst = h.adapter.stopStreamCalls;

    expect(() => h.manager.dispose()).not.toThrow();
    expect(h.invalidations).toHaveLength(invalidationsAfterFirst);
    expect(h.adapter.stopStreamCalls).toBe(stopCallsAfterFirst);

    await expect(
      h.manager.requestSource("microphone", GENUINE_GESTURE),
    ).rejects.toMatchObject({ code: "DISPOSED" });
    expect(h.adapter.calls).toEqual(["microphone", "camera"]);
    expect(() => h.manager.acknowledgeDisclosure()).toThrowError(CaptureError);
  });

  it("dispose with nothing active emits no callbacks and removes the pagehide listener", () => {
    const h = createHarness();
    expect(() => h.manager.dispose()).not.toThrow();
    expect(h.invalidations).toHaveLength(0);
    expect(h.adapter.pageHideListeners.size).toBe(0);
    expect(() => h.manager.dispose()).not.toThrow();
    expect(h.invalidations).toHaveLength(0);
  });
});

describe("bounded visual sampling", () => {
  beforeEach(() => {
    vi.useFakeTimers();
    vi.setSystemTime(BASE_MS);
  });

  afterEach(() => {
    vi.useRealTimers();
  });

  function createSamplingHarness() {
    return createHarness({
      nowMs: () => Date.now(),
      onVisualSample: () => {},
    });
  }

  it("enforces at least 10,000 ms between samples and emits the documented payload", async () => {
    const h = createSamplingHarness();
    await prepareReady(h);
    await h.manager.requestSource("camera", GENUINE_GESTURE);

    vi.advanceTimersByTime(9_999);
    expect(h.samples).toHaveLength(0);
    vi.advanceTimersByTime(1);
    expect(h.samples).toHaveLength(1);
    expect(h.samples[0]).toEqual({
      sessionId: "session-1",
      source: "camera",
      sequence: 1,
      authorizationGeneration: 1,
      sampledAtMs: BASE_MS + 10_000,
    });

    vi.advanceTimersByTime(9_999);
    expect(h.samples).toHaveLength(1);
    vi.advanceTimersByTime(1);
    expect(h.samples).toHaveLength(2);
    expect(h.samples[1].sampledAtMs).toBe(BASE_MS + 20_000);
    expect(h.samples[1].sampledAtMs - h.samples[0].sampledAtMs).toBe(10_000);
    expect(h.samples[1].sequence).toBe(2);
  });

  it("caps samples at 6 per rolling 60 s globally across camera and screen", async () => {
    const h = createSamplingHarness();
    await prepareReady(h);
    await h.manager.requestSource("camera", GENUINE_GESTURE);
    await h.manager.requestSource("screen", GENUINE_GESTURE);

    vi.advanceTimersByTime(600_000);

    expect(h.samples.length).toBeGreaterThan(6);
    for (let index = 1; index < h.samples.length; index += 1) {
      expect(
        h.samples[index].sampledAtMs - h.samples[index - 1].sampledAtMs,
      ).toBeGreaterThanOrEqual(10_000);
    }
    for (const sample of h.samples) {
      const inRollingWindow = h.samples.filter((other) => {
        const delta = sample.sampledAtMs - other.sampledAtMs;
        return delta >= 0 && delta <= 60_000;
      });
      expect(inRollingWindow.length).toBeLessThanOrEqual(6);
    }
    expect(new Set(h.samples.map((sample) => sample.source))).toEqual(
      new Set(["camera", "screen"]),
    );
    expect(h.samples.map((sample) => sample.sequence)).toEqual(
      h.samples.map((_sample, index) => index + 1),
    );
  });

  it("resets the per-session sampling budget when the session changes", async () => {
    const h = createSamplingHarness();
    await prepareReady(h);
    await h.manager.requestSource("camera", GENUINE_GESTURE);
    vi.advanceTimersByTime(10_000);
    expect(h.samples).toHaveLength(1);
    expect(h.samples[0].sequence).toBe(1);

    h.manager.reconcile(makeSnapshot({ sessionId: "session-2" }));
    expect(sourceState(h.manager, "camera")).toBe("blocked");

    h.adapter.handlers.camera = () => Promise.resolve(liveStream());
    await h.manager.requestSource("camera", GENUINE_GESTURE);
    vi.advanceTimersByTime(10_000);
    expect(h.samples).toHaveLength(2);
    expect(h.samples[1]).toMatchObject({
      sessionId: "session-2",
      source: "camera",
      sequence: 1,
      sampledAtMs: BASE_MS + 20_000,
    });
  });

  it.each([
    [
      "stopSource",
      (h: ReturnType<typeof createHarness>) => {
        h.manager.stopSource("camera");
      },
    ],
    [
      "reconcile invalidation",
      (h: ReturnType<typeof createHarness>) => {
        h.manager.reconcile(makeSnapshot({ readinessCapturePermitted: false }));
      },
    ],
    [
      "source end",
      (h: ReturnType<typeof createHarness>) => {
        h.adapter.defaultStreams.camera?.tracks[0].fireEnded();
      },
    ],
    [
      "relay failure",
      (h: ReturnType<typeof createHarness>) => {
        h.manager.handleRelayFailure();
      },
    ],
    [
      "pagehide",
      (h: ReturnType<typeof createHarness>) => {
        h.adapter.triggerPageHide();
      },
    ],
    [
      "dispose",
      (h: ReturnType<typeof createHarness>) => {
        h.manager.dispose();
      },
    ],
  ])("cancels the sampling timer on %s", async (_label, cleanup) => {
    const h = createSamplingHarness();
    await prepareReady(h);
    await h.manager.requestSource("camera", GENUINE_GESTURE);

    vi.advanceTimersByTime(9_999);
    expect(h.samples).toHaveLength(0);
    cleanup(h);
    vi.advanceTimersByTime(600_000);
    expect(h.samples).toHaveLength(0);
    expect(vi.getTimerCount()).toBe(0);
  });

  it("does not require a visual-sample callback to activate camera or screen", async () => {
    const h = createHarness({ nowMs: () => Date.now() });
    await prepareReady(h);
    await h.manager.requestSource("camera", GENUINE_GESTURE);
    await h.manager.requestSource("screen", GENUINE_GESTURE);
    expect(sourceState(h.manager, "camera")).toBe("active");
    expect(sourceState(h.manager, "screen")).toBe("active");
    expect(vi.getTimerCount()).toBe(0);
  });
});

describe("static source constraints", () => {
  const here = dirname(fileURLToPath(import.meta.url));
  const sourceManagerPath = resolve(here, "sourceManager.ts");
  const adapterPath = resolve(
    here,
    "../../components/capture/CaptureAdapter.ts",
  );

  it("sourceManager.ts contains no direct browser media API reference", () => {
    const source = readFileSync(sourceManagerPath, "utf8");
    expect(source).not.toMatch(/navigator\s*\.\s*mediaDevices/);
    expect(source).not.toMatch(/getUserMedia|getDisplayMedia/);
  });

  it("capture modules contain no storage, persistence, logging, credential, or network APIs", () => {
    const forbidden =
      /localStorage|sessionStorage|indexedDB|document\.cookie|console\.(log|info|warn|error|debug)|fetch\(|XMLHttpRequest|WebSocket|Authorization|Bearer/;
    expect(readFileSync(sourceManagerPath, "utf8")).not.toMatch(forbidden);
    expect(readFileSync(adapterPath, "utf8")).not.toMatch(forbidden);
  });

  it("keeps the stable capture error taxonomy exported", () => {
    expect(CAPTURE_ERROR_CODES).toEqual([
      "DISCLOSURE_REQUIRED",
      "SYNTHETIC_ACTIVATION_REJECTED",
      "CONTROL_DISABLED",
      "READINESS_BLOCKED",
      "SESSION_AUTHORITY_INVALID",
      "PHASE_CAPTURE_DISALLOWED",
      "SOURCE_NOT_SELECTED",
      "SOURCE_ALREADY_REQUESTING",
      "SOURCE_ALREADY_ACTIVE",
      "SOURCE_PERMISSION_DENIED",
      "SOURCE_UNAVAILABLE",
      "SOURCE_BLOCKED",
      "STALE_ACQUISITION_DISCARDED",
      "SNAPSHOT_STALE",
      "TRACK_ENDED",
      "RELAY_FAILURE",
      "DISPOSED",
    ]);
    expect(isCaptureError(new CaptureError("DISPOSED"))).toBe(true);
    expect(isCaptureError(new Error("not capture"))).toBe(false);
  });
});
