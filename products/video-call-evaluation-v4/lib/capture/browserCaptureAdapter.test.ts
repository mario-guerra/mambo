/**
 * MAMBO-4752-10-CAPTURECORE — BrowserCaptureAdapter seam suite.
 *
 * PHASE-0 VERIFIED FACTS (read from the pinned-base tree 63da85f; see
 * `docs/reports/MAMBO-4752-10-verified-facts.md`):
 *
 * - `products/video-call-evaluation-v4/tsconfig.json:4-5` includes the DOM
 *   lib under `strict: true`, so the adapter compiles against standard
 *   `MediaStreamTrack` / `MediaStream` structural shapes.
 * - `products/video-call-evaluation-v4/vitest.config.ts:13` runs in the `node`
 *   environment: every browser API is injected explicitly, so no browser
 *   media or hardware is required and the suite is deterministic.
 * - `products/video-call-evaluation-v4/vitest.config.ts:21-25` collects this
 *   `lib/capture/*.test.ts` path under the registered `pnpm run test`.
 * - `.lockedfiles:5-18` protects none of `components/capture/*` or
 *   `lib/capture/*`.
 *
 * Assertions exercise the public adapter seam and the production adapter
 * wired through `createSourceManager`, including exact acquisition
 * constraints, absent-API mapping without fallback, error-name mapping,
 * synchronous stop-all of every track, listener attachment/detachment, and
 * injected clock propagation.
 */

import { describe, expect, it, vi } from "vitest";

import {
  BrowserCaptureAdapter,
  CaptureAdapterError,
  classifyBrowserMediaError,
  isCaptureAdapterError,
  type BrowserMediaDevices,
  type BrowserPageHideTarget,
  type CaptureDisplayMediaConstraints,
  type CaptureMediaConstraints,
  type MediaStreamLike,
  type MediaTrackReadyState,
} from "../../components/capture/CaptureAdapter";
import {
  createSourceManager,
  type CaptureAuthoritySnapshot,
  type InvalidationEvent,
  type SourceState,
} from "./sourceManager";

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

type FakeMediaDevicesHarness = {
  readonly mediaDevices: BrowserMediaDevices;
  readonly userMediaCalls: CaptureMediaConstraints[];
  readonly displayMediaCalls: CaptureDisplayMediaConstraints[];
  readonly streams: FakeStream[];
};

function createFakeMediaDevices(): FakeMediaDevicesHarness {
  const userMediaCalls: CaptureMediaConstraints[] = [];
  const displayMediaCalls: CaptureDisplayMediaConstraints[] = [];
  const streams: FakeStream[] = [];
  const mediaDevices: BrowserMediaDevices = {
    getUserMedia: (constraints) => {
      userMediaCalls.push({ ...constraints });
      const stream = liveStream();
      streams.push(stream);
      return Promise.resolve(stream);
    },
    getDisplayMedia: (constraints) => {
      displayMediaCalls.push({ ...constraints });
      const stream = liveStream();
      streams.push(stream);
      return Promise.resolve(stream);
    },
  };
  return { mediaDevices, userMediaCalls, displayMediaCalls, streams };
}

function namedError(name: string): Error {
  const error = new Error(`synthetic ${name}`);
  error.name = name;
  return error;
}

describe("BrowserCaptureAdapter acquisition constraints", () => {
  it("requests only the exact media constraints for each independent source", async () => {
    const fake = createFakeMediaDevices();
    const adapter = new BrowserCaptureAdapter({
      mediaDevices: fake.mediaDevices,
      pageHideTarget: null,
      nowMs: () => 42,
    });

    const microphone = await adapter.getMicrophoneStream();
    const camera = await adapter.getCameraStream();
    const screen = await adapter.getScreenStream();

    expect(fake.userMediaCalls).toEqual([
      { audio: true, video: false },
      { audio: false, video: true },
    ]);
    expect(fake.displayMediaCalls).toEqual([{ video: true, audio: false }]);
    expect(fake.streams).toEqual([microphone, camera, screen]);
    expect(adapter.nowMs()).toBe(42);
  });

  it("maps absent mediaDevices to SOURCE_UNAVAILABLE without any fallback", async () => {
    const adapter = new BrowserCaptureAdapter({
      mediaDevices: null,
      pageHideTarget: null,
    });

    for (const acquire of [
      () => adapter.getMicrophoneStream(),
      () => adapter.getCameraStream(),
      () => adapter.getScreenStream(),
    ]) {
      await expect(acquire()).rejects.toMatchObject({
        name: "CaptureAdapterError",
        code: "SOURCE_UNAVAILABLE",
      });
    }
  });

  it("maps a missing getDisplayMedia to SOURCE_UNAVAILABLE and never calls getUserMedia", async () => {
    const userMedia = vi.fn(async () => liveStream() as MediaStreamLike);
    const adapter = new BrowserCaptureAdapter({
      mediaDevices: { getUserMedia: userMedia },
      pageHideTarget: null,
    });

    await expect(adapter.getScreenStream()).rejects.toMatchObject({
      code: "SOURCE_UNAVAILABLE",
    });
    expect(userMedia).not.toHaveBeenCalled();
  });

  it("maps a missing getUserMedia to SOURCE_UNAVAILABLE", async () => {
    const displayMedia = vi.fn(async () => liveStream() as MediaStreamLike);
    const adapter = new BrowserCaptureAdapter({
      mediaDevices: { getDisplayMedia: displayMedia },
      pageHideTarget: null,
    });

    await expect(adapter.getMicrophoneStream()).rejects.toMatchObject({
      code: "SOURCE_UNAVAILABLE",
    });
    await expect(adapter.getCameraStream()).rejects.toMatchObject({
      code: "SOURCE_UNAVAILABLE",
    });
    expect(displayMedia).not.toHaveBeenCalled();
  });

  it("maps a malformed acquisition result to SOURCE_BLOCKED", async () => {
    const adapter = new BrowserCaptureAdapter({
      mediaDevices: {
        getUserMedia: async () => null as unknown as MediaStreamLike,
      },
      pageHideTarget: null,
    });

    await expect(adapter.getMicrophoneStream()).rejects.toMatchObject({
      code: "SOURCE_BLOCKED",
    });
  });
});

describe("BrowserCaptureAdapter error taxonomy mapping", () => {
  it.each([
    ["NotAllowedError", "SOURCE_PERMISSION_DENIED"],
    ["SecurityError", "SOURCE_PERMISSION_DENIED"],
    ["NotFoundError", "SOURCE_UNAVAILABLE"],
    ["OverconstrainedError", "SOURCE_UNAVAILABLE"],
    ["NotReadableError", "SOURCE_UNAVAILABLE"],
    ["AbortError", "SOURCE_UNAVAILABLE"],
    ["TypeError", "SOURCE_BLOCKED"],
    ["UnknownPlatformError", "SOURCE_BLOCKED"],
  ] as const)("maps %s to %s", async (errorName, expectedCode) => {
    const adapter = new BrowserCaptureAdapter({
      mediaDevices: {
        getUserMedia: () => Promise.reject(namedError(errorName)),
        getDisplayMedia: () => Promise.reject(namedError(errorName)),
      },
      pageHideTarget: null,
    });

    await expect(adapter.getMicrophoneStream()).rejects.toMatchObject({
      name: "CaptureAdapterError",
      code: expectedCode,
    });
    await expect(adapter.getScreenStream()).rejects.toMatchObject({
      name: "CaptureAdapterError",
      code: expectedCode,
    });
  });

  it("fails closed to SOURCE_BLOCKED for non-error rejections and preserves adapter errors", async () => {
    const adapter = new BrowserCaptureAdapter({
      mediaDevices: {
        getUserMedia: () => Promise.reject("not an error object"),
        getDisplayMedia: () =>
          Promise.reject(new CaptureAdapterError("SOURCE_UNAVAILABLE")),
      },
      pageHideTarget: null,
    });

    await expect(adapter.getMicrophoneStream()).rejects.toMatchObject({
      code: "SOURCE_BLOCKED",
    });
    await expect(adapter.getScreenStream()).rejects.toMatchObject({
      code: "SOURCE_UNAVAILABLE",
    });
    expect(classifyBrowserMediaError(namedError("NotAllowedError"))).toBe(
      "SOURCE_PERMISSION_DENIED",
    );
    expect(classifyBrowserMediaError(null)).toBe("SOURCE_BLOCKED");
    expect(
      isCaptureAdapterError(new CaptureAdapterError("SOURCE_BLOCKED")),
    ).toBe(true);
    expect(isCaptureAdapterError(new Error("plain"))).toBe(false);
  });
});

describe("BrowserCaptureAdapter stream stopping and listener cleanup", () => {
  it("stopStream synchronously stops every track", () => {
    const stream = liveStream(2);
    const adapter = new BrowserCaptureAdapter({
      mediaDevices: null,
      pageHideTarget: null,
    });

    adapter.stopStream(stream);

    expect(stream.tracks.map((track) => track.readyState)).toEqual([
      "ended",
      "ended",
    ]);
    expect(stream.tracks.map((track) => track.stopCalls)).toEqual([1, 1]);
    adapter.stopStream(stream);
    expect(stream.tracks.every((track) => track.readyState === "ended")).toBe(
      true,
    );
  });

  it("attachTrackEnded observes every track and its detach removes every listener", () => {
    const stream = liveStream(2);
    const adapter = new BrowserCaptureAdapter({
      mediaDevices: null,
      pageHideTarget: null,
    });
    const listener = vi.fn();

    const detach = adapter.attachTrackEnded(stream, listener);
    expect(stream.tracks.map((track) => track.endedListeners.size)).toEqual([
      1, 1,
    ]);

    stream.tracks[0].fireEnded();
    expect(listener).toHaveBeenCalledTimes(1);

    detach();
    detach();
    expect(stream.tracks.map((track) => track.endedListeners.size)).toEqual([
      0, 0,
    ]);
    stream.tracks[1].fireEnded();
    expect(listener).toHaveBeenCalledTimes(1);
  });

  it("attachPageHide attaches and detaches the pagehide listener idempotently", () => {
    const listeners = new Set<() => void>();
    const addedTypes: string[] = [];
    const removedTypes: string[] = [];
    const target: BrowserPageHideTarget = {
      addEventListener(type, listener) {
        addedTypes.push(type);
        listeners.add(listener);
      },
      removeEventListener(type, listener) {
        removedTypes.push(type);
        listeners.delete(listener);
      },
    };
    const adapter = new BrowserCaptureAdapter({
      mediaDevices: null,
      pageHideTarget: target,
    });
    const listener = vi.fn();

    const detach = adapter.attachPageHide(listener);
    expect(addedTypes).toEqual(["pagehide"]);
    expect(listeners.size).toBe(1);
    for (const registered of [...listeners]) {
      registered();
    }
    expect(listener).toHaveBeenCalledTimes(1);

    detach();
    detach();
    expect(removedTypes).toEqual(["pagehide"]);
    expect(listeners.size).toBe(0);
  });

  it("attachPageHide is a no-op detach when no pagehide target exists", () => {
    const adapter = new BrowserCaptureAdapter({
      mediaDevices: null,
      pageHideTarget: null,
    });
    const detach = adapter.attachPageHide(() => {});
    expect(() => detach()).not.toThrow();
  });

  it("nowMs returns the injected monotonic clock and defaults to a finite clock", () => {
    const injected = new BrowserCaptureAdapter({
      mediaDevices: null,
      pageHideTarget: null,
      nowMs: () => 7_654,
    });
    expect(injected.nowMs()).toBe(7_654);

    const defaulted = new BrowserCaptureAdapter({
      mediaDevices: null,
      pageHideTarget: null,
    });
    expect(Number.isFinite(defaulted.nowMs())).toBe(true);
  });
});

describe("production adapter wired through the source manager", () => {
  const snapshot: CaptureAuthoritySnapshot = Object.freeze({
    sessionId: "session-prod",
    authorizationGeneration: 1,
    phase: "active",
    readinessCapturePermitted: true,
    sessionAuthorityValid: true,
    selection: Object.freeze({
      microphone: true,
      camera: true,
      screen: true,
    }),
  });

  it("makes zero browser media API calls before disclosure, after gate failure, and for synthetic activation", async () => {
    const getUserMedia = vi.fn(async () => liveStream());
    const getDisplayMedia = vi.fn(async () => liveStream());
    const adapter = new BrowserCaptureAdapter({
      mediaDevices: { getUserMedia, getDisplayMedia },
      pageHideTarget: null,
      nowMs: () => 1_000,
    });
    const manager = createSourceManager({ adapter });
    const genuine = {
      isTrusted: true,
      controlConnected: true,
      controlDisabled: false,
    };

    manager.reconcile(snapshot);
    await expect(
      manager.requestSource("microphone", genuine),
    ).rejects.toMatchObject({ code: "DISCLOSURE_REQUIRED" });
    expect(getUserMedia).not.toHaveBeenCalled();
    expect(getDisplayMedia).not.toHaveBeenCalled();

    manager.acknowledgeDisclosure();
    manager.reconcile({ ...snapshot, readinessCapturePermitted: false });
    await expect(
      manager.requestSource("microphone", genuine),
    ).rejects.toMatchObject({ code: "READINESS_BLOCKED" });
    expect(getUserMedia).not.toHaveBeenCalled();
    expect(getDisplayMedia).not.toHaveBeenCalled();

    manager.reconcile(snapshot);
    await expect(
      manager.requestSource("microphone", {
        isTrusted: false,
        controlConnected: true,
        controlDisabled: false,
      }),
    ).rejects.toMatchObject({ code: "SYNTHETIC_ACTIVATION_REJECTED" });
    expect(getUserMedia).not.toHaveBeenCalled();
    expect(getDisplayMedia).not.toHaveBeenCalled();

    await manager.requestSource("camera", genuine);
    expect(getUserMedia).toHaveBeenCalledTimes(1);
    expect(getUserMedia).toHaveBeenCalledWith({ audio: false, video: true });
    expect(getDisplayMedia).not.toHaveBeenCalled();
  });

  it("rejects synthetic activation with zero media calls and reaches the production adapter for a genuine gesture", async () => {
    const userMediaCalls: CaptureMediaConstraints[] = [];
    const streams: FakeStream[] = [];
    const mediaDevices: BrowserMediaDevices = {
      getUserMedia: (constraints) => {
        userMediaCalls.push({ ...constraints });
        const stream = liveStream();
        streams.push(stream);
        return Promise.resolve(stream);
      },
      getDisplayMedia: () => Promise.reject(namedError("NotAllowedError")),
    };
    const adapter = new BrowserCaptureAdapter({
      mediaDevices,
      pageHideTarget: null,
      nowMs: () => 1_000,
    });
    const invalidations: InvalidationEvent[] = [];
    const manager = createSourceManager({
      adapter,
      onInvalidated: (event) => invalidations.push(event),
    });
    manager.acknowledgeDisclosure();
    manager.reconcile(snapshot);

    await expect(
      manager.requestSource("microphone", {
        isTrusted: false,
        controlConnected: true,
        controlDisabled: false,
      }),
    ).rejects.toMatchObject({ code: "SYNTHETIC_ACTIVATION_REJECTED" });
    expect(userMediaCalls).toHaveLength(0);

    await manager.requestSource("microphone", {
      isTrusted: true,
      controlConnected: true,
      controlDisabled: false,
    });
    expect(userMediaCalls).toEqual([{ audio: true, video: false }]);
    expect(manager.getSourceView("microphone").state).toBe("active");
    expect(manager.isRelayEligible("microphone", 1)).toBe(true);

    const track = streams[0].tracks[0];
    manager.stopSource("microphone");
    expect(track.readyState).toBe("ended");
    expect(manager.getSourceView("microphone").state).toBe("ended");
    expect(invalidations.map((event) => event.cause)).toEqual([
      "source_stopped",
    ]);

    await expect(manager.requestSource("screen", {
      isTrusted: true,
      controlConnected: true,
      controlDisabled: false,
    })).rejects.toMatchObject({
      code: "SOURCE_PERMISSION_DENIED",
    });
    const screenState: SourceState = manager.getSourceView("screen").state;
    expect(screenState).toBe("denied");
  });
});
