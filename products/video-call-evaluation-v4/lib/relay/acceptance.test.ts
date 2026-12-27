/**
 * MAMBO-4752-09-RELAYACCEPTANCE — relay envelope acceptance predicate suite.
 *
 * PHASE-0 VERIFIED FACTS (read directly from the live tree before this suite
 * was written; every citation is `path:line` in this repository):
 *
 * - Shared relay contract: `products/video-call-evaluation-v4/lib/contracts/index.ts:12`
 *   (`RelaySchemaVersion = "relay.v1"`), `:170-182` (`RelayKind`,
 *   `RelaySource`, `RelayEnvelope`), `:271-275` (the five `RELAY_*`
 *   `ErrorCode` values), `:63` (`sourceSelection`), `:87-91`
 *   (`sourceReport`), `:134-141` (`SourceState`).
 * - Session/readiness authorities consumed only through injected seams:
 *   `products/video-call-evaluation-v4/lib/session/lifecycle.ts:175`
 *   (`parseSessionInstantMs`), `:286-309` (`active` -> `ending` safe-end
 *   edges), `:385` (`applyTransition`);
 *   `products/video-call-evaluation-v4/lib/session/repository.ts:237`
 *   (`getSession`), `:263` (`transition`);
 *   `products/video-call-evaluation-v4/lib/readiness/evaluateReadiness.ts:643`
 *   (`evaluateReadiness`; canonical `capturePermitted` at `:11-16`,
 *   `:640-641`).
 * - Provider facts: `products/video-call-evaluation-v4/lib/provider-facts/index.ts:19`
 *   (`openai_realtime`), `:270-352` (nine fact claims), `:429-500`
 *   (capabilities disabled), `:502` (empty tariffs). No audio encoding
 *   bytes-per-second fact exists; the suite therefore supplies the injected
 *   `audioBytesPerSecond` seam directly and verifies audio fails closed when
 *   it is absent or non-positive.
 * - N-04 bounds: `docs/tickets/01a2a98d-6aac-7612-868b-8798da0bc650/spec.md:65`
 *   (audio <= 64 KiB and <= 1 s; visual <= 256 KiB and >= 10 s, <= 6/min).
 * - `.lockedfiles:5-18` protects none of `lib/relay/*`.
 * - Registered commands: `config/test-commands.v2.toml:115-128`;
 *   `products/video-call-evaluation-v4/vitest.config.ts:21-25` collects
 *   `lib/**\/*.test.{ts,tsx}`.
 */

import { describe, expect, it, vi } from "vitest";

import {
  acceptEnvelope,
  RELAY_AUDIO_MAX_BYTES,
  RELAY_REJECTION_CODES,
  RELAY_VISUAL_MAX_BYTES,
  zeroize,
} from "./acceptance";
import type {
  RelayAcceptanceDeps,
  RelayAcceptanceResult,
  RelayEnvelopeMeta,
  RelayRejectionCode,
  RelaySessionView,
  RelayVisualTransmissionProof,
} from "./acceptance";

const BASE_NOW = "2026-12-27T00:00:00.000Z";
const BASE_NOW_MS = Date.parse(BASE_NOW);
const DEFAULT_EXPIRES_AT = "2026-12-27T00:10:00.000Z";
const DEFAULT_EXPIRES_AT_MS = Date.parse(DEFAULT_EXPIRES_AT);
const DEFAULT_AUDIO_BYTES_PER_SECOND = 16_000;

let sessionSequence = 0;

function nextSessionId(label = "session"): string {
  sessionSequence += 1;
  return `relay-${label}-${sessionSequence}`;
}

type TestClock = {
  readonly now: () => string;
  readonly nowMs: () => number;
  readonly set: (ms: number) => void;
  readonly advance: (ms: number) => void;
};

function createClock(initialMs: number = BASE_NOW_MS): TestClock {
  let current = initialMs;
  return {
    now: () => new Date(current).toISOString(),
    nowMs: () => current,
    set: (ms: number) => {
      current = ms;
    },
    advance: (ms: number) => {
      current += ms;
    },
  };
}

function makeView(overrides: Partial<RelaySessionView> = {}): RelaySessionView {
  return {
    phase: "active",
    authorizationGeneration: 2,
    relayAuthorized: true,
    expiresAt: DEFAULT_EXPIRES_AT,
    sourceSelection: { camera: true, screen: true },
    sourceStates: { microphone: "active", camera: "active", screen: "active" },
    ...overrides,
  };
}

function makeMeta(
  overrides: Partial<RelayEnvelopeMeta> = {},
): RelayEnvelopeMeta {
  return {
    schema_version: "relay.v1",
    authorizationGeneration: 2,
    kind: "audio",
    source: "microphone",
    sequence: 1,
    ...overrides,
  };
}

function visualMeta(
  overrides: Partial<RelayEnvelopeMeta> = {},
): RelayEnvelopeMeta {
  return makeMeta({
    kind: "visual",
    source: "camera",
    ...overrides,
  });
}

function makeDeps(
  clock: TestClock,
  overrides: Partial<RelayAcceptanceDeps> = {},
): RelayAcceptanceDeps {
  return {
    now: clock.now,
    getSessionView: () => makeView(),
    recheckReadiness: () => ({ capturePermitted: true }),
    audioBytesPerSecond: DEFAULT_AUDIO_BYTES_PER_SECOND,
    ...overrides,
  };
}

function payloadOfLength(length: number, fill = 7): Uint8Array {
  const buffer = new Uint8Array(length);
  buffer.fill(fill);
  return buffer;
}

function expectRejected(
  result: RelayAcceptanceResult,
  code: RelayRejectionCode,
): void {
  expect(result).toEqual({ ok: false, code });
  expect(Object.keys(result).sort()).toEqual(["code", "ok"]);
  expect(RELAY_REJECTION_CODES).toContain(code);
}

describe("acceptEnvelope — audio acceptance", () => {
  it("accepts an active, authorized, current-generation audio envelope", () => {
    const clock = createClock();
    const sessionId = nextSessionId("audio-ok");
    const payload = payloadOfLength(1_024);
    const result = acceptEnvelope(
      sessionId,
      makeMeta({ sequence: 9 }),
      payload,
      makeDeps(clock),
    );

    expect(result).toEqual({
      ok: true,
      sessionId,
      kind: "audio",
      source: "microphone",
      sequence: 9,
      authorizationGeneration: 2,
      acceptedAt: BASE_NOW,
    });
    expect(Object.isFrozen(result)).toBe(true);
    expect(payload.every((byte) => byte === 7)).toBe(true);
  });

  it("accepts while the injected clock is strictly before expiresAt", () => {
    const clock = createClock(DEFAULT_EXPIRES_AT_MS - 1);
    const sessionId = nextSessionId("expiry-edge");
    const result = acceptEnvelope(
      sessionId,
      makeMeta(),
      payloadOfLength(16),
      makeDeps(clock),
    );

    expect(result.ok).toBe(true);
    expect(result).toMatchObject({
      acceptedAt: "2026-12-27T00:09:59.999Z",
    });
  });

  it("rejects with RELAY_SESSION_INACTIVE when the session view is missing or unreadable", () => {
    const clock = createClock();
    const sessionId = nextSessionId("missing-view");
    const depsList: RelayAcceptanceDeps[] = [
      makeDeps(clock, { getSessionView: () => null }),
      makeDeps(clock, {
        getSessionView: () =>
          undefined as unknown as RelaySessionView | null,
      }),
      makeDeps(clock, {
        getSessionView: () => {
          throw new Error("session store unavailable");
        },
      }),
    ];

    for (const deps of depsList) {
      expectRejected(
        acceptEnvelope(sessionId, makeMeta(), payloadOfLength(8), deps),
        "RELAY_SESSION_INACTIVE",
      );
    }
  });

  it("rejects with RELAY_SESSION_INACTIVE for every non-active phase", () => {
    const clock = createClock();
    const sessionId = nextSessionId("phase");
    const phases = [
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

    for (const phase of phases) {
      const deps = makeDeps(clock, {
        getSessionView: () => makeView({ phase }),
      });
      expectRejected(
        acceptEnvelope(sessionId, makeMeta(), payloadOfLength(8), deps),
        "RELAY_SESSION_INACTIVE",
      );
    }
  });

  it("rejects with RELAY_SESSION_INACTIVE when relayAuthorized is not true", () => {
    const clock = createClock();
    const sessionId = nextSessionId("relay-unauthorized");
    const deps = makeDeps(clock, {
      getSessionView: () => makeView({ relayAuthorized: false }),
    });

    expectRejected(
      acceptEnvelope(sessionId, makeMeta(), payloadOfLength(8), deps),
      "RELAY_SESSION_INACTIVE",
    );
  });

  it("rejects with RELAY_SESSION_INACTIVE at and after expiresAt", () => {
    const clock = createClock();
    const sessionId = nextSessionId("expired");
    const deps = makeDeps(clock);

    clock.set(DEFAULT_EXPIRES_AT_MS);
    expectRejected(
      acceptEnvelope(sessionId, makeMeta(), payloadOfLength(8), deps),
      "RELAY_SESSION_INACTIVE",
    );
    clock.set(DEFAULT_EXPIRES_AT_MS + 1);
    expectRejected(
      acceptEnvelope(sessionId, makeMeta(), payloadOfLength(8), deps),
      "RELAY_SESSION_INACTIVE",
    );
  });

  it("rejects with RELAY_SESSION_INACTIVE for a malformed clock, expiry, generation, or session id", () => {
    const clock = createClock();
    const sessionId = nextSessionId("malformed-session");
    const cases: Array<() => RelayAcceptanceResult> = [
      () =>
        acceptEnvelope(
          sessionId,
          makeMeta(),
          payloadOfLength(8),
          makeDeps(clock, { now: () => "not-an-instant" }),
        ),
      () =>
        acceptEnvelope(
          sessionId,
          makeMeta(),
          payloadOfLength(8),
          makeDeps(clock, {
            now: () => {
              throw new Error("clock unavailable");
            },
          }),
        ),
      () =>
        acceptEnvelope(
          sessionId,
          makeMeta(),
          payloadOfLength(8),
          makeDeps(clock, {
            getSessionView: () =>
              makeView({ expiresAt: "not-an-instant" }),
          }),
        ),
      () =>
        acceptEnvelope(
          sessionId,
          makeMeta(),
          payloadOfLength(8),
          makeDeps(clock, {
            getSessionView: () =>
              makeView({
                authorizationGeneration: "2" as unknown as number,
              }),
          }),
        ),
      () =>
        acceptEnvelope(
          sessionId,
          makeMeta(),
          payloadOfLength(8),
          makeDeps(clock, {
            getSessionView: () =>
              makeView({ authorizationGeneration: 2.5 }),
          }),
        ),
      () =>
        acceptEnvelope(
          "",
          makeMeta(),
          payloadOfLength(8),
          makeDeps(clock),
        ),
      () =>
        acceptEnvelope(
          "   ",
          makeMeta(),
          payloadOfLength(8),
          makeDeps(clock),
        ),
      () =>
        acceptEnvelope(
          undefined as unknown as string,
          makeMeta(),
          payloadOfLength(8),
          makeDeps(clock),
        ),
    ];

    for (const run of cases) {
      expectRejected(run(), "RELAY_SESSION_INACTIVE");
    }
  });

  it("rejects with RELAY_GENERATION_STALE before consulting readiness", () => {
    const clock = createClock();
    const sessionId = nextSessionId("stale");
    const recheckReadiness = vi.fn(() => ({ capturePermitted: true }));
    const deps = makeDeps(clock, { recheckReadiness });

    expectRejected(
      acceptEnvelope(
        sessionId,
        makeMeta({ authorizationGeneration: 1 }),
        payloadOfLength(8),
        deps,
      ),
      "RELAY_GENERATION_STALE",
    );
    expectRejected(
      acceptEnvelope(
        sessionId,
        makeMeta({ authorizationGeneration: 3 }),
        payloadOfLength(8),
        deps,
      ),
      "RELAY_GENERATION_STALE",
    );
    expect(recheckReadiness).not.toHaveBeenCalled();
  });

  it("rejects with RELAY_READINESS_INVALID when capturePermitted is false or the recheck fails", () => {
    const clock = createClock();
    const sessionId = nextSessionId("readiness");
    const failedResults: Array<() => unknown> = [
      () => ({ capturePermitted: false }),
      () => ({ capturePermitted: "true" }),
      () => ({ capturePermitted: 1 }),
      () => ({ state: "supported" }),
      () => null,
      () => undefined,
      () => {
        throw new Error("readiness verifier unavailable");
      },
    ];

    for (const readiness of failedResults) {
      const deps = makeDeps(clock, {
        recheckReadiness: () =>
          readiness() as { readonly capturePermitted: boolean },
      });
      expectRejected(
        acceptEnvelope(sessionId, makeMeta(), payloadOfLength(8), deps),
        "RELAY_READINESS_INVALID",
      );
    }
  });

  it("consumes capturePermitted verbatim without re-interpreting or reading reason codes", () => {
    const clock = createClock();
    const sessionId = nextSessionId("readiness-verbatim");
    const calls: Array<[string, string]> = [];
    let otherFieldReads = 0;

    const result = acceptEnvelope(
      sessionId,
      makeMeta(),
      payloadOfLength(8),
      makeDeps(clock, {
        recheckReadiness: (id, now) => {
          calls.push([id, now]);
          const decision = { capturePermitted: true };
          Object.defineProperty(decision, "reasonCodes", {
            enumerable: true,
            get() {
              otherFieldReads += 1;
              throw new Error("reasonCodes must not be read");
            },
          });
          Object.defineProperty(decision, "state", {
            enumerable: true,
            get() {
              otherFieldReads += 1;
              throw new Error("state must not be read");
            },
          });
          return decision;
        },
      }),
    );

    expect(result.ok).toBe(true);
    expect(calls).toEqual([[sessionId, BASE_NOW]]);
    expect(otherFieldReads).toBe(0);
  });

  it("rejects with RELAY_READINESS_INVALID when capturePermitted is false despite supporting reason codes", () => {
    const clock = createClock();
    const sessionId = nextSessionId("readiness-polarity");
    const result = acceptEnvelope(
      sessionId,
      makeMeta(),
      payloadOfLength(8),
      makeDeps(clock, {
        recheckReadiness: () => ({
          capturePermitted: false,
          reasonCodes: ["READINESS_SUPPORTED"],
          state: "supported",
        } as unknown as { readonly capturePermitted: boolean }),
      }),
    );

    expectRejected(result, "RELAY_READINESS_INVALID");
  });

  it("rejects malformed metadata and payload with RELAY_ENVELOPE_INVALID", () => {
    const clock = createClock();
    const sessionId = nextSessionId("malformed-envelope");
    const deps = makeDeps(clock);
    const base = makeMeta();
    const badMetas: unknown[] = [
      null,
      undefined,
      "relay.v1",
      [],
      42,
      { ...base, schema_version: "relay.v2" },
      { ...base, schema_version: undefined },
      { ...base, kind: "video" },
      { ...base, kind: undefined },
      { ...base, source: "speaker" },
      { ...base, source: undefined },
      { ...base, sequence: -1 },
      { ...base, sequence: 1.5 },
      { ...base, sequence: Number.NaN },
      { ...base, sequence: Number.POSITIVE_INFINITY },
      { ...base, sequence: "1" },
      { ...base, authorizationGeneration: 2.5 },
      { ...base, authorizationGeneration: "2" },
      { ...base, extra: true },
      { ...base, capturedAtServerMonotonicHint: 123 },
      {
        schema_version: "relay.v1",
        kind: "audio",
        source: "microphone",
        sequence: 1,
      },
    ];

    for (const meta of badMetas) {
      expectRejected(
        acceptEnvelope(
          sessionId,
          meta as RelayEnvelopeMeta,
          payloadOfLength(8),
          deps,
        ),
        "RELAY_ENVELOPE_INVALID",
      );
    }

    const badPayloads: unknown[] = [
      null,
      undefined,
      [],
      new ArrayBuffer(8),
      "payload",
      { byteLength: 8 },
    ];
    for (const payload of badPayloads) {
      expectRejected(
        acceptEnvelope(
          sessionId,
          makeMeta(),
          payload as Uint8Array,
          deps,
        ),
        "RELAY_ENVELOPE_INVALID",
      );
    }
  });

  it("rejects malformed envelopes before consulting session or readiness accessors", () => {
    const clock = createClock();
    const sessionId = nextSessionId("structure-first");
    const getSessionView = vi.fn(() => makeView());
    const recheckReadiness = vi.fn(() => ({ capturePermitted: true }));
    const deps = makeDeps(clock, { getSessionView, recheckReadiness });

    expectRejected(
      acceptEnvelope(
        sessionId,
        makeMeta({ schema_version: "relay.v2" as never }),
        payloadOfLength(8),
        deps,
      ),
      "RELAY_ENVELOPE_INVALID",
    );
    expect(getSessionView).not.toHaveBeenCalled();
    expect(recheckReadiness).not.toHaveBeenCalled();
  });

  it("rejects with RELAY_SOURCE_INELIGIBLE when the microphone is not active", () => {
    const clock = createClock();
    const sessionId = nextSessionId("mic-state");
    const states = [
      "not_requested",
      "requesting",
      "denied",
      "ended",
      "unavailable",
      "blocked",
      undefined,
    ] as const;

    for (const microphone of states) {
      const deps = makeDeps(clock, {
        getSessionView: () =>
          makeView({
            sourceStates: { microphone, camera: "active", screen: "active" },
          }),
      });
      expectRejected(
        acceptEnvelope(sessionId, makeMeta(), payloadOfLength(8), deps),
        "RELAY_SOURCE_INELIGIBLE",
      );
    }
  });

  it("rejects with RELAY_SOURCE_INELIGIBLE when kind and source do not pair", () => {
    const clock = createClock();
    const sessionId = nextSessionId("pairing");
    const metaCases: RelayEnvelopeMeta[] = [
      makeMeta({ kind: "audio", source: "camera" }),
      makeMeta({ kind: "audio", source: "screen" }),
      visualMeta({ source: "microphone" }),
    ];

    for (const meta of metaCases) {
      expectRejected(
        acceptEnvelope(sessionId, meta, payloadOfLength(8), makeDeps(clock)),
        "RELAY_SOURCE_INELIGIBLE",
      );
    }
  });

  it("rejects with RELAY_SOURCE_INELIGIBLE when source selection or state views are malformed", () => {
    const clock = createClock();
    const sessionId = nextSessionId("malformed-source-view");
    const views: unknown[] = [
      makeView({ sourceStates: null as unknown as RelaySessionView["sourceStates"] }),
      makeView({ sourceSelection: null as unknown as RelaySessionView["sourceSelection"] }),
      makeView({
        sourceSelection: { camera: "true" as unknown as boolean, screen: true },
      }),
    ];

    for (const view of views) {
      const deps = makeDeps(clock, {
        getSessionView: () => view as RelaySessionView,
      });
      expectRejected(
        acceptEnvelope(sessionId, visualMeta(), payloadOfLength(8), deps),
        "RELAY_SOURCE_INELIGIBLE",
      );
    }
  });
});

describe("acceptEnvelope — N-04 payload bounds and audio duration", () => {
  it("accepts audio exactly at the 64 KiB and 1.0 s boundary", () => {
    const clock = createClock();
    const sessionId = nextSessionId("audio-max");
    const result = acceptEnvelope(
      sessionId,
      makeMeta(),
      payloadOfLength(RELAY_AUDIO_MAX_BYTES),
      makeDeps(clock, { audioBytesPerSecond: RELAY_AUDIO_MAX_BYTES }),
    );

    expect(result.ok).toBe(true);
  });

  it("rejects audio one byte above the 64 KiB cap even when duration would fit", () => {
    const clock = createClock();
    const sessionId = nextSessionId("audio-over");
    const result = acceptEnvelope(
      sessionId,
      makeMeta(),
      payloadOfLength(RELAY_AUDIO_MAX_BYTES + 1),
      makeDeps(clock, { audioBytesPerSecond: RELAY_AUDIO_MAX_BYTES + 1 }),
    );

    expectRejected(result, "RELAY_ENVELOPE_INVALID");
  });

  it("derives audio duration from the injected verified bytes-per-second fact", () => {
    const clock = createClock();
    const sessionId = nextSessionId("audio-duration");
    const deps = makeDeps(clock, {
      audioBytesPerSecond: DEFAULT_AUDIO_BYTES_PER_SECOND,
    });

    expect(
      acceptEnvelope(
        sessionId,
        makeMeta(),
        payloadOfLength(DEFAULT_AUDIO_BYTES_PER_SECOND),
        deps,
      ).ok,
    ).toBe(true);
    expectRejected(
      acceptEnvelope(
        sessionId,
        makeMeta(),
        payloadOfLength(DEFAULT_AUDIO_BYTES_PER_SECOND + 1),
        deps,
      ),
      "RELAY_ENVELOPE_INVALID",
    );
  });

  it("rejects an in-cap audio payload whose derived duration exceeds 1.0 s", () => {
    const clock = createClock();
    const sessionId = nextSessionId("audio-long");
    const result = acceptEnvelope(
      sessionId,
      makeMeta(),
      payloadOfLength(RELAY_AUDIO_MAX_BYTES),
      makeDeps(clock, { audioBytesPerSecond: 32_768 }),
    );

    expectRejected(result, "RELAY_ENVELOPE_INVALID");
  });

  it("fails closed when the audio bytes-per-second fact is absent or invalid", () => {
    const clock = createClock();
    const sessionId = nextSessionId("audio-bps-invalid");
    const invalidByteRates: unknown[] = [
      0,
      -1,
      Number.NaN,
      Number.POSITIVE_INFINITY,
      undefined,
      "16000",
    ];

    for (const audioBytesPerSecond of invalidByteRates) {
      const deps = makeDeps(clock, {
        audioBytesPerSecond: audioBytesPerSecond as number,
      });
      expectRejected(
        acceptEnvelope(sessionId, makeMeta(), payloadOfLength(8), deps),
        "RELAY_ENVELOPE_INVALID",
      );
    }
  });

  it("accepts visual envelopes exactly at 256 KiB and rejects one byte above", () => {
    const clock = createClock();
    const sessionId = nextSessionId("visual-max");
    const deps = makeDeps(clock);

    expect(
      acceptEnvelope(
        sessionId,
        visualMeta({ sequence: 1 }),
        payloadOfLength(RELAY_VISUAL_MAX_BYTES),
        deps,
      ).ok,
    ).toBe(true);
    clock.advance(10_000);
    expectRejected(
      acceptEnvelope(
        sessionId,
        visualMeta({ sequence: 2 }),
        payloadOfLength(RELAY_VISUAL_MAX_BYTES + 1),
        deps,
      ),
      "RELAY_ENVELOPE_INVALID",
    );
  });

  it("does not require the audio bytes-per-second fact for visual envelopes", () => {
    const clock = createClock();
    const sessionId = nextSessionId("visual-no-bps");
    const result = acceptEnvelope(
      sessionId,
      visualMeta(),
      payloadOfLength(64),
      makeDeps(clock, { audioBytesPerSecond: 0 }),
    );

    expect(result.ok).toBe(true);
  });
});

describe("acceptEnvelope — visual acceptance, C12 hook, and cadence", () => {
  it("accepts selected active camera and screen visuals and invokes the hook with metadata only", () => {
    const clock = createClock();
    const sessionId = nextSessionId("visual-hook");
    const proofs: RelayVisualTransmissionProof[] = [];
    const deps = makeDeps(clock, {
      onVisualTransmissionAccepted: (proof) => {
        proofs.push(proof);
      },
    });

    const cameraResult = acceptEnvelope(
      sessionId,
      visualMeta({ source: "camera", sequence: 1 }),
      payloadOfLength(64),
      deps,
    );

    expect(cameraResult).toEqual({
      ok: true,
      sessionId,
      kind: "visual",
      source: "camera",
      sequence: 1,
      authorizationGeneration: 2,
      acceptedAt: BASE_NOW,
    });
    expect(proofs).toHaveLength(1);
    expect(proofs[0]).toEqual({
      sessionId,
      kind: "visual",
      source: "camera",
      sequence: 1,
      authorizationGeneration: 2,
      acceptedAt: BASE_NOW,
    });
    expect(Object.isFrozen(proofs[0])).toBe(true);
    expect(
      "payload" in (proofs[0] as unknown as Record<string, unknown>),
    ).toBe(false);

    clock.advance(10_000);
    const screenResult = acceptEnvelope(
      sessionId,
      visualMeta({ source: "screen", sequence: 2 }),
      payloadOfLength(64),
      deps,
    );

    expect(screenResult.ok).toBe(true);
    expect(proofs).toHaveLength(2);
    expect(proofs[1]?.source).toBe("screen");
    expect(proofs[1]?.sequence).toBe(2);
  });

  it("does not invoke the visual hook for accepted audio envelopes", () => {
    const clock = createClock();
    const sessionId = nextSessionId("audio-no-hook");
    const hook = vi.fn();
    const result = acceptEnvelope(
      sessionId,
      makeMeta(),
      payloadOfLength(64),
      makeDeps(clock, { onVisualTransmissionAccepted: hook }),
    );

    expect(result.ok).toBe(true);
    expect(hook).not.toHaveBeenCalled();
  });

  it("rejects with RELAY_SOURCE_INELIGIBLE when a visual source is not selected or not active", () => {
    const clock = createClock();
    const sessionId = nextSessionId("visual-source");
    const cases: Array<{ source: "camera" | "screen"; view: RelaySessionView }> =
      [
        {
          source: "camera",
          view: makeView({ sourceSelection: { camera: false, screen: true } }),
        },
        {
          source: "camera",
          view: makeView({
            sourceStates: {
              microphone: "active",
              camera: "requesting",
              screen: "active",
            },
          }),
        },
        {
          source: "screen",
          view: makeView({ sourceSelection: { camera: true, screen: false } }),
        },
        {
          source: "screen",
          view: makeView({
            sourceStates: {
              microphone: "active",
              camera: "active",
              screen: "blocked",
            },
          }),
        },
      ];

    for (const testCase of cases) {
      const deps = makeDeps(clock, {
        getSessionView: () => testCase.view,
      });
      expectRejected(
        acceptEnvelope(
          sessionId,
          visualMeta({ source: testCase.source }),
          payloadOfLength(64),
          deps,
        ),
        "RELAY_SOURCE_INELIGIBLE",
      );
    }
  });

  it("enforces the 10 s minimum visual sampling interval", () => {
    const clock = createClock();
    const sessionId = nextSessionId("cadence-interval");
    const deps = makeDeps(clock);

    expect(
      acceptEnvelope(
        sessionId,
        visualMeta({ sequence: 1 }),
        payloadOfLength(64),
        deps,
      ).ok,
    ).toBe(true);

    clock.set(BASE_NOW_MS + 9_999);
    expectRejected(
      acceptEnvelope(
        sessionId,
        visualMeta({ sequence: 2 }),
        payloadOfLength(64),
        deps,
      ),
      "RELAY_SOURCE_INELIGIBLE",
    );

    clock.set(BASE_NOW_MS + 10_000);
    expect(
      acceptEnvelope(
        sessionId,
        visualMeta({ sequence: 2 }),
        payloadOfLength(64),
        deps,
      ).ok,
    ).toBe(true);
  });

  it("rejects the seventh visual when six were accepted within the trailing 60 s and prunes after 60 s", () => {
    const clock = createClock();
    const sessionId = nextSessionId("cadence-six");
    const deps = makeDeps(clock);

    for (let index = 0; index < 6; index += 1) {
      clock.set(BASE_NOW_MS + index * 10_000);
      expect(
        acceptEnvelope(
          sessionId,
          visualMeta({ sequence: index + 1 }),
          payloadOfLength(64),
          deps,
        ).ok,
      ).toBe(true);
    }

    clock.set(BASE_NOW_MS + 60_000);
    expectRejected(
      acceptEnvelope(
        sessionId,
        visualMeta({ sequence: 7 }),
        payloadOfLength(64),
        deps,
      ),
      "RELAY_SOURCE_INELIGIBLE",
    );

    clock.set(BASE_NOW_MS + 60_001);
    expect(
      acceptEnvelope(
        sessionId,
        visualMeta({ sequence: 7 }),
        payloadOfLength(64),
        deps,
      ).ok,
    ).toBe(true);
  });

  it("resets cadence when the session generation changes", () => {
    const clock = createClock();
    const sessionId = nextSessionId("cadence-generation");
    let view = makeView({ authorizationGeneration: 2 });
    const deps = makeDeps(clock, { getSessionView: () => view });

    expect(
      acceptEnvelope(
        sessionId,
        visualMeta({ authorizationGeneration: 2, sequence: 1 }),
        payloadOfLength(64),
        deps,
      ).ok,
    ).toBe(true);

    view = makeView({ authorizationGeneration: 3 });
    clock.set(BASE_NOW_MS + 1_000);
    expect(
      acceptEnvelope(
        sessionId,
        visualMeta({ authorizationGeneration: 3, sequence: 2 }),
        payloadOfLength(64),
        deps,
      ).ok,
    ).toBe(true);
  });

  it("resets cadence when the session becomes inactive", () => {
    const clock = createClock();
    const sessionId = nextSessionId("cadence-inactive");
    let view = makeView({ phase: "active" });
    const deps = makeDeps(clock, { getSessionView: () => view });

    expect(
      acceptEnvelope(
        sessionId,
        visualMeta({ sequence: 1 }),
        payloadOfLength(64),
        deps,
      ).ok,
    ).toBe(true);

    view = makeView({ phase: "ending" });
    clock.set(BASE_NOW_MS + 1_000);
    expectRejected(
      acceptEnvelope(
        sessionId,
        visualMeta({ sequence: 2 }),
        payloadOfLength(64),
        deps,
      ),
      "RELAY_SESSION_INACTIVE",
    );

    view = makeView({ phase: "active" });
    clock.set(BASE_NOW_MS + 2_000);
    expect(
      acceptEnvelope(
        sessionId,
        visualMeta({ sequence: 2 }),
        payloadOfLength(64),
        deps,
      ).ok,
    ).toBe(true);
  });

  it("resets cadence when the session expires", () => {
    const clock = createClock();
    const sessionId = nextSessionId("cadence-expired");
    const deps = makeDeps(clock);

    expect(
      acceptEnvelope(
        sessionId,
        visualMeta({ sequence: 1 }),
        payloadOfLength(64),
        deps,
      ).ok,
    ).toBe(true);

    clock.set(DEFAULT_EXPIRES_AT_MS);
    expectRejected(
      acceptEnvelope(
        sessionId,
        visualMeta({ sequence: 2 }),
        payloadOfLength(64),
        deps,
      ),
      "RELAY_SESSION_INACTIVE",
    );

    clock.set(BASE_NOW_MS + 2_000);
    expect(
      acceptEnvelope(
        sessionId,
        visualMeta({ sequence: 2 }),
        payloadOfLength(64),
        deps,
      ).ok,
    ).toBe(true);
  });

  it("does not reset cadence for a client stale-generation envelope", () => {
    const clock = createClock();
    const sessionId = nextSessionId("cadence-stale");
    const deps = makeDeps(clock);

    expect(
      acceptEnvelope(
        sessionId,
        visualMeta({ authorizationGeneration: 2, sequence: 1 }),
        payloadOfLength(64),
        deps,
      ).ok,
    ).toBe(true);

    clock.set(BASE_NOW_MS + 1_000);
    expectRejected(
      acceptEnvelope(
        sessionId,
        visualMeta({ authorizationGeneration: 1, sequence: 2 }),
        payloadOfLength(64),
        deps,
      ),
      "RELAY_GENERATION_STALE",
    );

    clock.set(BASE_NOW_MS + 2_000);
    expectRejected(
      acceptEnvelope(
        sessionId,
        visualMeta({ authorizationGeneration: 2, sequence: 3 }),
        payloadOfLength(64),
        deps,
      ),
      "RELAY_SOURCE_INELIGIBLE",
    );
  });

  it("does not count rejected visuals toward cadence", () => {
    const clock = createClock();
    const sessionId = nextSessionId("cadence-reject");
    let capturePermitted = false;
    const deps = makeDeps(clock, {
      recheckReadiness: () => ({ capturePermitted }),
    });

    expectRejected(
      acceptEnvelope(
        sessionId,
        visualMeta({ sequence: 1 }),
        payloadOfLength(64),
        deps,
      ),
      "RELAY_READINESS_INVALID",
    );

    capturePermitted = true;
    clock.set(BASE_NOW_MS + 1_000);
    expect(
      acceptEnvelope(
        sessionId,
        visualMeta({ sequence: 2 }),
        payloadOfLength(64),
        deps,
      ).ok,
    ).toBe(true);
  });

  it("fails closed with RELAY_SOURCE_INELIGIBLE and consumes no cadence when the visual hook throws", () => {
    const clock = createClock();
    const sessionId = nextSessionId("cadence-hook-fail");
    const throwingDeps = makeDeps(clock, {
      onVisualTransmissionAccepted: () => {
        throw new Error("evidence sink unavailable");
      },
    });

    expectRejected(
      acceptEnvelope(
        sessionId,
        visualMeta({ sequence: 1 }),
        payloadOfLength(64),
        throwingDeps,
      ),
      "RELAY_SOURCE_INELIGIBLE",
    );

    const recordedPass = acceptEnvelope(
      sessionId,
      visualMeta({ sequence: 1 }),
      payloadOfLength(64),
      makeDeps(clock),
    );
    expect(recordedPass.ok).toBe(true);
  });

  it("does not invoke the visual hook for rejected visuals", () => {
    const clock = createClock();
    const sessionId = nextSessionId("hook-rejected");
    const hook = vi.fn();
    const deps = makeDeps(clock, {
      onVisualTransmissionAccepted: hook,
      recheckReadiness: () => ({ capturePermitted: false }),
    });

    expectRejected(
      acceptEnvelope(
        sessionId,
        visualMeta(),
        payloadOfLength(64),
        deps,
      ),
      "RELAY_READINESS_INVALID",
    );
    expect(hook).not.toHaveBeenCalled();
  });

  it("retains no payload reference after return", () => {
    const clock = createClock();
    const sessionId = nextSessionId("no-media-ref");
    const payload = payloadOfLength(32, 5);
    const proofs: RelayVisualTransmissionProof[] = [];
    const result = acceptEnvelope(
      sessionId,
      visualMeta(),
      payload,
      makeDeps(clock, {
        onVisualTransmissionAccepted: (proof) => {
          proofs.push(proof);
        },
      }),
    );

    expect(result.ok).toBe(true);
    zeroize(payload);
    expect(Array.from(payload)).toEqual(new Array<number>(32).fill(0));
    expect(Object.keys(result).sort()).toEqual([
      "acceptedAt",
      "authorizationGeneration",
      "kind",
      "ok",
      "sequence",
      "sessionId",
      "source",
    ]);
    expect(JSON.stringify(result)).not.toContain("payload");
    expect(JSON.stringify(proofs)).not.toContain("payload");
    expect(proofs).toHaveLength(1);
  });
});

describe("acceptEnvelope — purity, dependency validation, and no network", () => {
  it("does not mutate frozen metadata or session views", () => {
    const clock = createClock();
    const sessionId = nextSessionId("frozen-inputs");
    const meta = Object.freeze(makeMeta());
    const selection = Object.freeze({ camera: true, screen: true });
    const states = Object.freeze({
      microphone: "active" as const,
      camera: "active" as const,
      screen: "active" as const,
    });
    const view = Object.freeze(
      makeView({ sourceSelection: selection, sourceStates: states }),
    );

    const result = acceptEnvelope(
      sessionId,
      meta,
      payloadOfLength(16),
      makeDeps(clock, { getSessionView: () => view }),
    );

    expect(result.ok).toBe(true);
    expect(meta).toEqual(makeMeta());
    expect(view.phase).toBe("active");
  });

  it("performs zero network calls on accept and reject paths", () => {
    const clock = createClock();
    const sessionId = nextSessionId("no-network");
    const fetchSpy = vi.fn(() => {
      throw new Error("network access must not occur");
    });
    vi.stubGlobal("fetch", fetchSpy);
    try {
      expect(
        acceptEnvelope(
          sessionId,
          makeMeta(),
          payloadOfLength(16),
          makeDeps(clock),
        ).ok,
      ).toBe(true);
      expectRejected(
        acceptEnvelope(
          sessionId,
          makeMeta(),
          payloadOfLength(RELAY_AUDIO_MAX_BYTES + 1),
          makeDeps(clock),
        ),
        "RELAY_ENVELOPE_INVALID",
      );
      expect(
        acceptEnvelope(
          sessionId,
          visualMeta(),
          payloadOfLength(16),
          makeDeps(clock),
        ).ok,
      ).toBe(true);
    } finally {
      vi.unstubAllGlobals();
    }
    expect(fetchSpy).not.toHaveBeenCalled();
  });

  it("throws TypeError when the injected dependency surface is structurally invalid", () => {
    const clock = createClock();
    const validDeps = makeDeps(clock);
    const invalidDeps: unknown[] = [
      null,
      undefined,
      {},
      { ...validDeps, now: "not-a-function" },
      { ...validDeps, getSessionView: undefined },
      { ...validDeps, recheckReadiness: null },
      { ...validDeps, onVisualTransmissionAccepted: "callback" },
    ];

    for (const deps of invalidDeps) {
      expect(() =>
        acceptEnvelope(
          nextSessionId("bad-deps"),
          makeMeta(),
          payloadOfLength(8),
          deps as RelayAcceptanceDeps,
        ),
      ).toThrow(TypeError);
    }
  });

  it("maps representative failures onto exactly the five stable rejection codes", () => {
    const clock = createClock();
    const sessionId = nextSessionId("five-codes");
    const cases: Array<[RelayRejectionCode, RelayAcceptanceResult]> = [
      [
        "RELAY_SESSION_INACTIVE",
        acceptEnvelope(
          sessionId,
          makeMeta(),
          payloadOfLength(8),
          makeDeps(clock, { getSessionView: () => null }),
        ),
      ],
      [
        "RELAY_GENERATION_STALE",
        acceptEnvelope(
          sessionId,
          makeMeta({ authorizationGeneration: 9 }),
          payloadOfLength(8),
          makeDeps(clock),
        ),
      ],
      [
        "RELAY_READINESS_INVALID",
        acceptEnvelope(
          sessionId,
          makeMeta(),
          payloadOfLength(8),
          makeDeps(clock, {
            recheckReadiness: () => ({ capturePermitted: false }),
          }),
        ),
      ],
      [
        "RELAY_SOURCE_INELIGIBLE",
        acceptEnvelope(
          sessionId,
          makeMeta(),
          payloadOfLength(8),
          makeDeps(clock, {
            getSessionView: () =>
              makeView({
                sourceStates: { microphone: "ended", camera: "active", screen: "active" },
              }),
          }),
        ),
      ],
      [
        "RELAY_ENVELOPE_INVALID",
        acceptEnvelope(
          sessionId,
          makeMeta(),
          payloadOfLength(RELAY_AUDIO_MAX_BYTES + 1),
          makeDeps(clock, { audioBytesPerSecond: RELAY_AUDIO_MAX_BYTES + 1 }),
        ),
      ],
    ];

    for (const [code, result] of cases) {
      expectRejected(result, code);
    }
    expect(RELAY_REJECTION_CODES).toHaveLength(5);
  });
});

describe("zeroize", () => {
  it("overwrites every byte with zero in place and returns no reference", () => {
    const buffer = new Uint8Array([1, 2, 255, 128, 0, 42]);
    const returned = zeroize(buffer);

    expect(returned).toBeUndefined();
    expect(Array.from(buffer)).toEqual([0, 0, 0, 0, 0, 0]);
  });

  it("clears only the bytes covered by a subarray view", () => {
    const backing = new Uint8Array([9, 8, 7, 6, 5]);
    const view = backing.subarray(1, 4);

    zeroize(view);

    expect(Array.from(backing)).toEqual([9, 0, 0, 0, 5]);
  });

  it("handles empty and already-zero buffers", () => {
    const empty = new Uint8Array(0);
    expect(() => zeroize(empty)).not.toThrow();
    expect(empty.byteLength).toBe(0);

    const zeros = new Uint8Array(4);
    zeroize(zeros);
    expect(Array.from(zeros)).toEqual([0, 0, 0, 0]);
  });

  it("throws TypeError for a non-Uint8Array input", () => {
    const invalidInputs: unknown[] = [
      null,
      undefined,
      [0, 1],
      new ArrayBuffer(4),
      new DataView(new ArrayBuffer(4)),
    ];

    for (const value of invalidInputs) {
      expect(() => zeroize(value as Uint8Array)).toThrow(TypeError);
    }
  });
});
