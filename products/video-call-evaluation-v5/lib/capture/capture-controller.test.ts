import { describe, expect, it } from "vitest";

import type { Clock, Metrics, MetricName, SourceKind } from "../contracts";
import { ManualScheduler } from "../session/scheduler";
import { createCaptureController } from "./controller";
import type {
  BrowserMediaEnvironment,
  BrowserMediaStreamLike,
  BrowserMediaTrackLike,
  CaptureAuthorityPort,
  CaptureAuthorizationContext,
  CaptureInvalidationEvent,
  CaptureNavigationPort,
  VisualSampleEvent,
} from "./types";
import {
  CaptureError,
  VISUAL_SAMPLE_MAX_PER_WINDOW,
  VISUAL_SAMPLE_MIN_INTERVAL_MS,
  VISUAL_SAMPLE_WINDOW_MS,
} from "./types";

class FakeTrack implements BrowserMediaTrackLike {
  readonly kind = "audio";
  readyState = "live";
  stopCalls = 0;
  readonly listeners = new Set<() => void>();

  stop(): void {
    this.stopCalls += 1;
    this.readyState = "ended";
  }

  addEventListener(_type: "ended", listener: () => void): void {
    this.listeners.add(listener);
  }

  removeEventListener(_type: "ended", listener: () => void): void {
    this.listeners.delete(listener);
  }

  fireEnded(): void {
    this.readyState = "ended";
    for (const listener of [...this.listeners]) {
      listener();
    }
  }
}

class FakeStream implements BrowserMediaStreamLike {
  constructor(readonly tracks: FakeTrack[]) {}

  getTracks(): readonly BrowserMediaTrackLike[] {
    return this.tracks;
  }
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
    resolve: (value) => resolveFn?.(value),
    reject: (reason) => rejectFn?.(reason),
  };
}

class FakeMediaEnvironment implements BrowserMediaEnvironment {
  readonly userMediaCalls: Array<"microphone" | "camera"> = [];
  displayMediaCalls = 0;
  readonly streams: Record<SourceKind, FakeStream[]> = {
    microphone: [],
    camera: [],
    screen: [],
  };
  readonly handlers: Partial<
    Record<SourceKind, () => Promise<BrowserMediaStreamLike>>
  > = {};
  readonly endedSubscriptions: Array<{ track: FakeTrack; listener: () => void }> =
    [];
  detached = 0;

  requestUserMedia(
    source: "microphone" | "camera",
  ): Promise<BrowserMediaStreamLike> {
    this.userMediaCalls.push(source);
    return this.#acquire(source);
  }

  requestDisplayMedia(): Promise<BrowserMediaStreamLike> {
    this.displayMediaCalls += 1;
    return this.#acquire("screen");
  }

  #acquire(source: SourceKind): Promise<BrowserMediaStreamLike> {
    const handler = this.handlers[source];
    if (handler !== undefined) {
      return handler();
    }
    const stream = new FakeStream([new FakeTrack()]);
    this.streams[source].push(stream);
    return Promise.resolve(stream);
  }

  getTracks(stream: BrowserMediaStreamLike): readonly BrowserMediaTrackLike[] {
    return stream.getTracks();
  }

  stopTrack(track: BrowserMediaTrackLike): void {
    track.stop();
  }

  subscribeTrackEnded(
    track: BrowserMediaTrackLike,
    listener: () => void,
  ): () => void {
    const fakeTrack = track as FakeTrack;
    fakeTrack.addEventListener("ended", listener);
    this.endedSubscriptions.push({ track: fakeTrack, listener });
    return () => {
      fakeTrack.removeEventListener("ended", listener);
      this.detached += 1;
    };
  }
}

class FakeAuthority implements CaptureAuthorityPort {
  context: CaptureAuthorizationContext | null;
  readCalls = 0;
  readonly listeners = new Set<() => void>();
  subscribeCalls = 0;
  unsubscribeCalls = 0;

  constructor(context: CaptureAuthorizationContext | null) {
    this.context = context;
  }

  readContext(): CaptureAuthorizationContext | null {
    this.readCalls += 1;
    if (this.context === null) {
      return null;
    }
    return {
      ...this.context,
      sourceSelections: { ...this.context.sourceSelections },
    };
  }

  subscribe(listener: () => void): () => void {
    this.subscribeCalls += 1;
    this.listeners.add(listener);
    return () => {
      this.unsubscribeCalls += 1;
      this.listeners.delete(listener);
    };
  }

  notify(): void {
    for (const listener of [...this.listeners]) {
      listener();
    }
  }

  set(overrides: Partial<CaptureAuthorizationContext>): void {
    const base = this.context ?? baseContext();
    this.context = {
      ...base,
      ...overrides,
      sourceSelections: {
        ...base.sourceSelections,
        ...(overrides.sourceSelections ?? {}),
      },
    };
  }
}

class FakeNavigation implements CaptureNavigationPort {
  readonly listeners = new Set<() => void>();
  unsubscribeCalls = 0;

  onPageHide(listener: () => void): () => void {
    this.listeners.add(listener);
    return () => {
      this.unsubscribeCalls += 1;
      this.listeners.delete(listener);
    };
  }

  pageHide(): void {
    for (const listener of [...this.listeners]) {
      listener();
    }
  }
}

function baseContext(
  overrides: Partial<CaptureAuthorizationContext> = {},
): CaptureAuthorizationContext {
  return {
    sessionId: "session-fixture-1",
    authorizationGeneration: 1,
    selectionRevision: 2,
    phase: "created",
    capturePermitted: true,
    sessionAuthorityCurrent: true,
    sourceSelections: { microphone: true, camera: true, screen: true },
    ...overrides,
  };
}

const GENUINE = { trusted: true, userActivationActive: true } as const;

function createFixture(options: {
  context?: CaptureAuthorizationContext | null;
  nowMs?: number;
} = {}) {
  let nowMs = options.nowMs ?? Date.parse("2026-03-02T09:00:00.000Z");
  const clock: Clock = { nowServer: () => new Date(nowMs) };
  const scheduler = new ManualScheduler(clock);
  const media = new FakeMediaEnvironment();
  const authority = new FakeAuthority(
    options.context === undefined ? baseContext() : options.context,
  );
  const navigation = new FakeNavigation();
  const samples: VisualSampleEvent[] = [];
  const invalidations: CaptureInvalidationEvent[] = [];
  const metricCalls: Array<{ name: MetricName; value: number }> = [];
  const metrics: Metrics = {
    record(name, value) {
      metricCalls.push({ name, value });
    },
  };
  const controller = createCaptureController({
    media,
    clock,
    scheduler,
    authority,
    navigation,
    onVisualSample: (event) => samples.push(event),
    onInvalidated: (event) => invalidations.push(event),
    metrics,
  });
  return {
    controller,
    media,
    authority,
    navigation,
    clock,
    scheduler,
    samples,
    invalidations,
    metricCalls,
    advance(ms: number) {
      nowMs += ms;
    },
    tick() {
      return scheduler.runDue();
    },
    nowMs: () => nowMs,
  };
}

async function rejection(promise: Promise<unknown>): Promise<CaptureError> {
  try {
    await promise;
  } catch (error) {
    expect(error).toBeInstanceOf(CaptureError);
    return error as CaptureError;
  }
  throw new Error("expected promise to reject");
}

describe("CaptureController: activation gating", () => {
  it("rejects synthetic activation before any browser media API call", async () => {
    const fixture = createFixture();
    const error = await rejection(
      fixture.controller.begin(
        "microphone",
        { trusted: false, userActivationActive: true },
        1,
        2,
      ),
    );
    expect(error.code).toBe("synthetic_activation_rejected");
    expect(fixture.media.userMediaCalls).toEqual([]);
    expect(fixture.media.displayMediaCalls).toBe(0);
    expect(fixture.controller.stateOf("microphone")).toBe("not_requested");
  });

  it("rejects disabled activation before any browser media API call", async () => {
    const fixture = createFixture();
    const error = await rejection(
      fixture.controller.begin(
        "camera",
        { trusted: true, userActivationActive: false },
        1,
        2,
      ),
    );
    expect(error.code).toBe("activation_disabled");
    expect(fixture.media.userMediaCalls).toEqual([]);
    expect(fixture.controller.stateOf("camera")).toBe("not_requested");
  });

  it("rejects a malformed activation before any browser media API call", async () => {
    const fixture = createFixture();
    const error = await rejection(
      fixture.controller.begin(
        "screen",
        null as unknown as { trusted: boolean; userActivationActive: boolean },
        1,
        2,
      ),
    );
    expect(error.code).toBe("activation_invalid");
    expect(fixture.media.displayMediaCalls).toBe(0);
  });
});

describe("CaptureController: pre-invocation gates", () => {
  const cases: Array<{
    name: string;
    context: CaptureAuthorizationContext | null;
    source: SourceKind;
    generation?: number;
    revision?: number;
    code: string;
  }> = [
    {
      name: "blocked readiness",
      context: baseContext({ capturePermitted: false }),
      source: "microphone",
      code: "readiness_blocked",
    },
    {
      name: "stale session authority",
      context: baseContext({ sessionAuthorityCurrent: false }),
      source: "microphone",
      code: "session_authority_invalid",
    },
    {
      name: "missing context",
      context: null,
      source: "microphone",
      code: "session_authority_invalid",
    },
    {
      name: "non-permitted lifecycle phase",
      context: baseContext({ phase: "ending" }),
      source: "microphone",
      code: "phase_not_permitted",
    },
    {
      name: "unselected source",
      context: baseContext({
        sourceSelections: { microphone: true, camera: false, screen: true },
      }),
      source: "camera",
      code: "source_not_selected",
    },
    {
      name: "microphone required",
      context: baseContext({
        sourceSelections: { microphone: false, camera: true, screen: true },
      }),
      source: "camera",
      code: "microphone_required",
    },
    {
      name: "stale authorization generation argument",
      context: baseContext({ authorizationGeneration: 2 }),
      source: "microphone",
      generation: 1,
      code: "stale_authorization",
    },
    {
      name: "stale selection revision",
      context: baseContext({ selectionRevision: 3 }),
      source: "microphone",
      revision: 2,
      code: "stale_selection",
    },
  ];

  for (const testCase of cases) {
    it(`rejects ${testCase.name} before invoking the browser media API`, async () => {
      const fixture = createFixture({ context: testCase.context });
      const error = await rejection(
        fixture.controller.begin(
          testCase.source,
          GENUINE,
          testCase.generation ?? 1,
          testCase.revision ?? 2,
        ),
      );
      expect(error.code).toBe(testCase.code);
      expect(fixture.media.userMediaCalls).toEqual([]);
      expect(fixture.media.displayMediaCalls).toBe(0);
      expect(fixture.controller.stateOf(testCase.source)).toBe("not_requested");
    });
  }
});

describe("CaptureController: per-source acquisition and independence", () => {
  it("activates microphone with audio getUserMedia and returns the contract result", async () => {
    const fixture = createFixture();
    const result = await fixture.controller.begin(
      "microphone",
      GENUINE,
      1,
      2,
    );
    expect(result).toEqual({
      source: "microphone",
      state: "active",
      authorizationGeneration: 1,
      staleDisposed: false,
    });
    expect(fixture.media.userMediaCalls).toEqual(["microphone"]);
    expect(fixture.media.displayMediaCalls).toBe(0);
    expect(fixture.controller.stateOf("microphone")).toBe("active");
    expect(fixture.controller.snapshot()).toEqual({
      disposed: false,
      sources: { microphone: "active", camera: "not_requested", screen: "not_requested" },
    });
    expect(fixture.controller.isRelayEligible("microphone")).toBe(true);
  });

  it("activates camera and screen independently and keeps microphone independent", async () => {
    const fixture = createFixture();
    const camera = await fixture.controller.begin("camera", GENUINE, 1, 2);
    const screen = await fixture.controller.begin("screen", GENUINE, 1, 2);

    expect(camera.state).toBe("active");
    expect(screen.state).toBe("active");
    expect(fixture.media.userMediaCalls).toEqual(["camera"]);
    expect(fixture.media.displayMediaCalls).toBe(1);
    expect(fixture.controller.stateOf("microphone")).toBe("not_requested");

    const cameraTracks = fixture.media.streams.camera[0].tracks;
    fixture.controller.stop("camera");
    expect(fixture.controller.stateOf("camera")).toBe("ended");
    expect(fixture.controller.stateOf("screen")).toBe("active");
    expect(cameraTracks[0].stopCalls).toBe(1);
    expect(fixture.controller.isRelayEligible("camera")).toBe(false);
    expect(fixture.controller.isRelayEligible("screen")).toBe(true);
  });

  it("rejects duplicate begin while requesting or active without a second media call", async () => {
    const fixture = createFixture();
    const pending = deferred<BrowserMediaStreamLike>();
    fixture.media.handlers.microphone = () => pending.promise;

    const first = fixture.controller.begin("microphone", GENUINE, 1, 2);
    const requestingError = await rejection(
      fixture.controller.begin("microphone", GENUINE, 1, 2),
    );
    expect(requestingError.code).toBe("source_already_requesting");
    expect(fixture.media.userMediaCalls).toEqual(["microphone"]);

    pending.resolve(new FakeStream([new FakeTrack()]));
    await expect(first).resolves.toMatchObject({ state: "active" });
    const activeError = await rejection(
      fixture.controller.begin("microphone", GENUINE, 1, 2),
    );
    expect(activeError.code).toBe("source_already_active");
    expect(fixture.media.userMediaCalls).toEqual(["microphone"]);
  });

  it("rejects an invalid source kind without touching the media environment", async () => {
    const fixture = createFixture();
    const error = await rejection(
      fixture.controller.begin(
        "unknown" as SourceKind,
        GENUINE,
        1,
        2,
      ),
    );
    expect(error.code).toBe("invalid_source");
    expect(fixture.media.userMediaCalls).toEqual([]);
  });
});

describe("CaptureController: post-resolution revalidation", () => {
  class FakeTrack implements BrowserMediaTrackLike {
    readonly kind = "video";
    readyState = "live";
    stopCalls = 0;
    addEventListener(): void {}
    removeEventListener(): void {}
    stop(): void {
      this.stopCalls += 1;
      this.readyState = "ended";
    }
  }

  class FakeStream implements BrowserMediaStreamLike {
    constructor(readonly tracks: FakeTrack[]) {}
    getTracks(): readonly BrowserMediaTrackLike[] {
      return this.tracks;
    }
  }

  const mismatchCases: Array<{
    name: string;
    mutate: (authority: FakeAuthority) => void;
  }> = [
    {
      name: "generation changed",
      mutate: (authority) => authority.set({ authorizationGeneration: 9 }),
    },
    {
      name: "readiness invalidated",
      mutate: (authority) => authority.set({ capturePermitted: false }),
    },
    {
      name: "session authority invalidated",
      mutate: (authority) => authority.set({ sessionAuthorityCurrent: false }),
    },
    {
      name: "selection changed",
      mutate: (authority) =>
        authority.set({
          sourceSelections: { microphone: true, camera: false, screen: true },
        }),
    },
    {
      name: "selection revision changed",
      mutate: (authority) => authority.set({ selectionRevision: 5 }),
    },
    {
      name: "lifecycle phase changed",
      mutate: (authority) => authority.set({ phase: "ending" }),
    },
    {
      name: "session identity changed",
      mutate: (authority) => authority.set({ sessionId: "session-fixture-2" }),
    },
  ];

  for (const testCase of mismatchCases) {
    it(`stops every returned track when ${testCase.name} during acquisition`, async () => {
      const fixture = createFixture();
      const tracks = [new FakeTrack(), new FakeTrack()];
      const pending = deferred<BrowserMediaStreamLike>();
      fixture.media.handlers.camera = () => pending.promise;

      const beginPromise = fixture.controller.begin("camera", GENUINE, 1, 2);
      expect(fixture.authority.readCalls).toBe(1);
      testCase.mutate(fixture.authority);
      pending.resolve(new FakeStream(tracks));

      const result = await beginPromise;
      expect(result).toEqual({
        source: "camera",
        state: "blocked",
        authorizationGeneration: 1,
        staleDisposed: true,
      });
      expect(tracks.map((track) => track.stopCalls)).toEqual([1, 1]);
      expect(fixture.controller.stateOf("camera")).toBe("blocked");
      expect(fixture.controller.isRelayEligible("camera")).toBe(false);
      fixture.controller.markSourceSent("camera");
      expect(fixture.controller.sampleVisual("camera")).toBeNull();
      expect(fixture.invalidations.map((event) => event.source)).toContain("camera");
      expect(
        fixture.metricCalls.filter(
          (call) => call.name === "stale_acquisition_disposals",
        ),
      ).toEqual([{ name: "stale_acquisition_disposals", value: 1 }]);
    });
  }

  it("performs exactly one synchronous post-resolution revalidation read", async () => {
    const fixture = createFixture();
    const pending = deferred<BrowserMediaStreamLike>();
    fixture.media.handlers.microphone = () => pending.promise;

    const beginPromise = fixture.controller.begin("microphone", GENUINE, 1, 2);
    expect(fixture.authority.readCalls).toBe(1);
    pending.resolve(new FakeStream([new FakeTrack()]));
    await expect(beginPromise).resolves.toMatchObject({ state: "active" });
    expect(fixture.authority.readCalls).toBe(2);
    expect(fixture.controller.stateOf("microphone")).toBe("active");
  });
});

describe("CaptureController: acquisition failures and per-source states", () => {
  const errorCases: Array<{
    name: string;
    errorName: string;
    state: string;
    code: string;
  }> = [
    {
      name: "permission denied",
      errorName: "NotAllowedError",
      state: "denied",
      code: "permission_denied",
    },
    {
      name: "missing device",
      errorName: "NotFoundError",
      state: "unavailable",
      code: "source_unavailable",
    },
    {
      name: "unsupported browser API",
      errorName: "NotSupportedError",
      state: "blocked",
      code: "source_blocked",
    },
  ];

  for (const testCase of errorCases) {
    it(`maps ${testCase.name} to the ${testCase.state} source state`, async () => {
      const fixture = createFixture();
      fixture.media.handlers.microphone = () => {
        const error = new Error("fake media failure");
        error.name = testCase.errorName;
        return Promise.reject(error);
      };
      const error = await rejection(
        fixture.controller.begin("microphone", GENUINE, 1, 2),
      );
      expect(error.code).toBe(testCase.code);
      expect(fixture.controller.stateOf("microphone")).toBe(testCase.state);
      expect(fixture.controller.isRelayEligible("microphone")).toBe(false);
      expect(fixture.controller.sampleVisual("microphone")).toBeNull();
    });
  }

  it("fails closed when a resolved stream contains no tracks", async () => {
    const fixture = createFixture();
    fixture.media.handlers.screen = () =>
      Promise.resolve(new FakeStream([]));
    const error = await rejection(
      fixture.controller.begin("screen", GENUINE, 1, 2),
    );
    expect(error.code).toBe("source_unavailable");
    expect(fixture.controller.stateOf("screen")).toBe("unavailable");
  });
});

describe("CaptureController: stop, track end, and pending disposal", () => {
  it("stops every track on stop and stopAll", async () => {
    const fixture = createFixture();
    await fixture.controller.begin("microphone", GENUINE, 1, 2);
    await fixture.controller.begin("camera", GENUINE, 1, 2);
    const micTracks = fixture.media.streams.microphone[0].tracks;
    const cameraTracks = fixture.media.streams.camera[0].tracks;

    fixture.controller.stop("microphone");
    expect(fixture.controller.stateOf("microphone")).toBe("ended");
    expect(micTracks[0].stopCalls).toBe(1);
    expect(fixture.controller.stateOf("camera")).toBe("active");

    fixture.controller.stopAll();
    expect(fixture.controller.stateOf("microphone")).toBe("ended");
    expect(fixture.controller.stateOf("camera")).toBe("ended");
    expect(cameraTracks[0].stopCalls).toBe(1);
    expect(fixture.controller.stateOf("screen")).toBe("not_requested");
  });

  it("disposes a track resolved after stop and never activates it", async () => {
    const fixture = createFixture();
    const track = new FakeTrack();
    const pending = deferred<BrowserMediaStreamLike>();
    fixture.media.handlers.microphone = () => pending.promise;

    const beginPromise = fixture.controller.begin("microphone", GENUINE, 1, 2);
    fixture.controller.stop("microphone");
    expect(fixture.controller.stateOf("microphone")).toBe("ended");
    pending.resolve(new FakeStream([track]));

    const result = await beginPromise;
    expect(result).toEqual({
      source: "microphone",
      state: "ended",
      authorizationGeneration: 1,
      staleDisposed: true,
    });
    expect(track.stopCalls).toBe(1);
    expect(fixture.controller.stateOf("microphone")).toBe("ended");
    expect(fixture.media.endedSubscriptions).toHaveLength(0);
  });

  it("transitions to ended on track end and stops the remaining tracks", async () => {
    const fixture = createFixture();
    const tracks = [new FakeTrack(), new FakeTrack()];
    fixture.media.handlers.screen = () => Promise.resolve(new FakeStream(tracks));
    await fixture.controller.begin("screen", GENUINE, 1, 2);

    tracks[0].fireEnded();
    expect(fixture.controller.stateOf("screen")).toBe("ended");
    expect(tracks[0].stopCalls).toBe(1);
    expect(tracks[1].stopCalls).toBe(1);
    expect(fixture.invalidations.at(-1)).toMatchObject({
      source: "screen",
      reason: "track_ended",
      state: "ended",
    });
    expect(fixture.controller.isRelayEligible("screen")).toBe(false);
    expect(fixture.controller.sampleVisual("screen")).toBeNull();
  });
});

describe("CaptureController: subscription, scheduler, and navigation invalidation", () => {
  it("invalidates active sources when the authority subscription reports a change", async () => {
    const fixture = createFixture();
    await fixture.controller.begin("microphone", GENUINE, 1, 2);
    const tracks = fixture.media.streams.microphone[0].tracks;

    fixture.authority.set({ capturePermitted: false });
    fixture.authority.notify();

    expect(tracks[0].stopCalls).toBe(1);
    expect(fixture.controller.stateOf("microphone")).toBe("blocked");
    expect(fixture.invalidations.at(-1)).toMatchObject({
      source: "microphone",
      reason: "readiness_changed",
      state: "blocked",
    });
    expect(fixture.controller.isRelayEligible("microphone")).toBe(false);
  });

  it("keeps active sources when a subscription notification still revalidates", async () => {
    const fixture = createFixture();
    await fixture.controller.begin("microphone", GENUINE, 1, 2);
    const tracks = fixture.media.streams.microphone[0].tracks;

    fixture.authority.notify();
    expect(fixture.controller.stateOf("microphone")).toBe("active");
    expect(tracks[0].stopCalls).toBe(0);
  });

  it("re-checks with the injected scheduler and invalidates changed state", async () => {
    const fixture = createFixture();
    await fixture.controller.begin("microphone", GENUINE, 1, 2);
    const tracks = fixture.media.streams.microphone[0].tracks;
    expect(fixture.scheduler.pendingCount).toBe(1);

    fixture.advance(15_000);
    expect(fixture.tick()).toBe(1);
    expect(fixture.controller.stateOf("microphone")).toBe("active");
    expect(fixture.scheduler.pendingCount).toBe(1);

    fixture.authority.set({ authorizationGeneration: 4 });
    fixture.advance(15_000);
    fixture.tick();
    expect(tracks[0].stopCalls).toBe(1);
    expect(fixture.controller.stateOf("microphone")).toBe("blocked");
    expect(fixture.scheduler.pendingCount).toBe(0);
  });

  it("stops every active source on navigation page hide", async () => {
    const fixture = createFixture();
    await fixture.controller.begin("microphone", GENUINE, 1, 2);
    await fixture.controller.begin("camera", GENUINE, 1, 2);
    const micTracks = fixture.media.streams.microphone[0].tracks;
    const cameraTracks = fixture.media.streams.camera[0].tracks;

    fixture.navigation.pageHide();
    expect(micTracks[0].stopCalls).toBe(1);
    expect(cameraTracks[0].stopCalls).toBe(1);
    expect(fixture.controller.stateOf("microphone")).toBe("ended");
    expect(fixture.controller.stateOf("camera")).toBe("ended");
    expect(fixture.invalidations.at(-1)?.reason).toBe("navigation_cleanup");
  });

  it("unsubscribes authority and navigation and stops sources on dispose", async () => {
    const fixture = createFixture();
    await fixture.controller.begin("microphone", GENUINE, 1, 2);
    const tracks = fixture.media.streams.microphone[0].tracks;

    fixture.controller.dispose();
    expect(tracks[0].stopCalls).toBe(1);
    expect(fixture.controller.disposed).toBe(true);
    expect(fixture.authority.unsubscribeCalls).toBe(1);
    expect(fixture.navigation.unsubscribeCalls).toBe(1);
    const error = await rejection(
      fixture.controller.begin("microphone", GENUINE, 1, 2),
    );
    expect(error.code).toBe("disposed");
  });
});

describe("CaptureController: bounded visual sampling", () => {
  it("omits unsupported, unsent, unavailable, ended, stale, and unauthorized sources", async () => {
    const fixture = createFixture();
    await fixture.controller.begin("microphone", GENUINE, 1, 2);
    await fixture.controller.begin("camera", GENUINE, 1, 2);

    // Unsupported source kind for visual sampling.
    expect(fixture.controller.sampleVisual("microphone")).toBeNull();
    // Active camera not yet sent over relay.
    expect(fixture.controller.sampleVisual("camera")).toBeNull();

    fixture.controller.markSourceSent("camera");
    expect(fixture.controller.sampleVisual("camera")).not.toBeNull();

    // Stale generation.
    fixture.authority.set({ authorizationGeneration: 10 });
    expect(fixture.controller.sampleVisual("camera")).toBeNull();
    fixture.authority.set({ authorizationGeneration: 1 });

    // Unauthorized readiness.
    fixture.authority.set({ capturePermitted: false });
    expect(fixture.controller.sampleVisual("camera")).toBeNull();
    fixture.authority.set({ capturePermitted: true });

    // Ended source.
    fixture.controller.stop("camera");
    expect(fixture.controller.sampleVisual("camera")).toBeNull();

    // Unavailable source.
    fixture.media.handlers.screen = () => {
      const error = new Error("no display");
      error.name = "NotFoundError";
      return Promise.reject(error);
    };
    await rejection(fixture.controller.begin("screen", GENUINE, 1, 2));
    fixture.controller.markSourceSent("screen");
    expect(fixture.controller.sampleVisual("screen")).toBeNull();

    expect(fixture.samples).toHaveLength(1);
  });

  it("emits metadata-only samples with bounded cadence and emits no raw media", async () => {
    const fixture = createFixture();
    await fixture.controller.begin("camera", GENUINE, 1, 2);
    fixture.controller.markSourceSent("camera");

    const first = fixture.controller.sampleVisual("camera");
    expect(first).toEqual({
      sessionId: "session-fixture-1",
      source: "camera",
      sequence: 1,
      authorizationGeneration: 1,
      sampledAtMs: fixture.nowMs(),
    });
    expect(Object.keys(first ?? {}).sort()).toEqual([
      "authorizationGeneration",
      "sampledAtMs",
      "sequence",
      "sessionId",
      "source",
    ]);

    fixture.advance(VISUAL_SAMPLE_MIN_INTERVAL_MS - 1);
    expect(fixture.controller.sampleVisual("camera")).toBeNull();
    fixture.advance(1);
    expect(fixture.controller.sampleVisual("camera")?.sequence).toBe(2);
    expect(fixture.samples).toHaveLength(2);
  });

  it("enforces the per-window sample cap across camera and screen", async () => {
    const fixture = createFixture();
    await fixture.controller.begin("camera", GENUINE, 1, 2);
    await fixture.controller.begin("screen", GENUINE, 1, 2);
    fixture.controller.markSourceSent("camera");
    fixture.controller.markSourceSent("screen");

    for (let index = 0; index < VISUAL_SAMPLE_MAX_PER_WINDOW; index += 1) {
      const source = index % 2 === 0 ? "camera" : "screen";
      expect(fixture.controller.sampleVisual(source)).not.toBeNull();
      fixture.advance(VISUAL_SAMPLE_MIN_INTERVAL_MS);
    }
    // Now at t0 + 60_000: the first sample is still inside the inclusive window.
    expect(fixture.controller.sampleVisual("camera")).toBeNull();

    fixture.advance(1);
    const allowed = fixture.controller.sampleVisual("camera");
    expect(allowed?.sequence).toBe(VISUAL_SAMPLE_MAX_PER_WINDOW + 1);

    fixture.advance(VISUAL_SAMPLE_WINDOW_MS);
    expect(fixture.controller.sampleVisual("screen")).not.toBeNull();
  });
});
