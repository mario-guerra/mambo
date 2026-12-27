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

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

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
  RelayEnvelope,
  RelayEnvelopeMeta,
  RelayRejectionCode,
  RelaySessionView,
  RelayVisualTransmissionProof,
} from "./acceptance";
import { SpendAuthority } from "../spend/authority";
import type { TariffLookup } from "../spend/authority";
import {
  createProviderTransport,
  isProviderTransportError,
  PROVIDER_CIRCUIT_HALF_OPEN_MS,
  PROVIDER_CREDENTIAL_ENV_VAR,
  PROVIDER_ENDPOINT,
  PROVIDER_PER_CALL_TIMEOUT_MS,
  PROVIDER_SEND_MAX_RETRIES,
  PROVIDER_TOTAL_OPERATION_BUDGET_MS,
  ProviderTransportError,
  resetProviderCircuitBreaker,
} from "../provider/transport";
import type {
  ProductionProviderAdapterSelection,
  ProviderAdapterSelection,
  ProviderEnvironment,
  ProviderSocketFactory,
  ProviderSocketLike,
  ProviderSocketMessageEvent,
  ProviderSocketMessageListener,
  ProviderSocketRequest,
  ProviderTransport,
  ProviderUsageSink,
  TestProviderAdapterSelection,
} from "../provider/transport";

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

/* ========================================================================== */
/* MAMBO-4752-09-PROVIDERTRANSPORT — provider transport adapter, retry policy */
/* and server-observed usage intake                                           */
/* ========================================================================== */

const TEST_CREDENTIAL_VALUE = "local-test-credential-value";

class MockProviderSocket implements ProviderSocketLike {
  readonly sentPayloads: Uint8Array[] = [];
  readonly listeners = new Set<ProviderSocketMessageListener>();
  closeCalls = 0;
  sendImpl: (data: Uint8Array) => Promise<void> | void = () => undefined;
  closeImpl: () => Promise<void> | void = () => undefined;

  send(data: Uint8Array): Promise<void> | void {
    this.sentPayloads.push(data);
    return this.sendImpl(data);
  }

  close(): Promise<void> | void {
    this.closeCalls += 1;
    return this.closeImpl();
  }

  addEventListener(
    type: "message",
    listener: ProviderSocketMessageListener,
  ): void {
    if (type === "message") this.listeners.add(listener);
  }

  removeEventListener(
    type: "message",
    listener: ProviderSocketMessageListener,
  ): void {
    if (type === "message") this.listeners.delete(listener);
  }

  emit(data: unknown): void {
    const event: ProviderSocketMessageEvent = { data };
    for (const listener of [...this.listeners]) listener(event);
  }
}

function isoClockFromSystemTime(): string {
  return new Date(Date.now()).toISOString();
}

function defaultProviderEnv(
  credential: string = TEST_CREDENTIAL_VALUE,
): ProviderEnvironment {
  return { [PROVIDER_CREDENTIAL_ENV_VAR]: credential };
}

function makeUsageTariffLookup(): TariffLookup {
  return ({ tariffId, modality }) => {
    if (tariffId !== `tariff_${modality}`) return undefined;
    return {
      tariffId,
      modality,
      unit: "minute",
      tariffDecimal: "0.01",
      effectiveFrom: "2026-01-01",
      sourceRef: "test-tariff",
    };
  };
}

function makeUsageAuthority(sessionId: string): SpendAuthority {
  return new SpendAuthority({
    sessionId,
    durationMinutes: 5,
    spendCapDollars: 1,
    startedAt: new Date(BASE_NOW),
    tariffLookup: makeUsageTariffLookup(),
  });
}

type ProviderSelectionOptions = {
  readonly sessionId: string;
  readonly socketFactory: ProviderSocketFactory;
  readonly usageSink: ProviderUsageSink;
  readonly clock?: () => string;
  readonly env?: ProviderEnvironment;
};

function makeProductionSelection(
  options: ProviderSelectionOptions,
): ProductionProviderAdapterSelection {
  return {
    mode: "production",
    sessionId: options.sessionId,
    socketFactory: options.socketFactory,
    clock: options.clock ?? isoClockFromSystemTime,
    usageSink: options.usageSink,
    env: options.env ?? defaultProviderEnv(),
  };
}

function makeTestSelection(
  options: ProviderSelectionOptions,
): TestProviderAdapterSelection {
  return {
    mode: "test",
    sessionId: options.sessionId,
    socketFactory: options.socketFactory,
    clock: options.clock ?? isoClockFromSystemTime,
    usageSink: options.usageSink,
    ...(options.env === undefined ? {} : { env: options.env }),
  };
}

function relayEnvelopeForSend(
  overrides: Partial<RelayEnvelope> = {},
): RelayEnvelope {
  return {
    schema_version: "relay.v1",
    authorizationGeneration: 2,
    kind: "audio",
    source: "microphone",
    sequence: 1,
    payload: payloadOfLength(32, 4),
    ...overrides,
  };
}

async function expectProviderError(
  promise: Promise<unknown>,
  code: string,
): Promise<ProviderTransportError> {
  try {
    await promise;
  } catch (error) {
    if (!isProviderTransportError(error)) {
      throw new Error("expected a typed ProviderTransportError");
    }
    expect(error.code).toBe(code);
    return error;
  }
  throw new Error(`expected rejection with ${code}`);
}

function expectAdapterInvalid(selection: unknown): void {
  let caught: unknown;
  try {
    createProviderTransport(selection as ProviderAdapterSelection);
  } catch (error) {
    caught = error;
  }
  expect(isProviderTransportError(caught)).toBe(true);
  expect((caught as ProviderTransportError).code).toBe(
    "PROVIDER_ADAPTER_INVALID",
  );
}

function referencesRetainedValue(root: unknown, target: unknown): boolean {
  const seen = new Set<unknown>();
  const stack: unknown[] = [root];
  while (stack.length > 0) {
    const current = stack.pop();
    if (current === target) return true;
    if (current === null || typeof current !== "object") continue;
    if (current instanceof Uint8Array || current instanceof ArrayBuffer) {
      continue;
    }
    if (seen.has(current)) continue;
    seen.add(current);
    if (Array.isArray(current)) {
      for (const item of current) stack.push(item);
      continue;
    }
    for (const key of Object.keys(current)) {
      // The injected socket is an external dependency, not transport state.
      if (key === "socket") continue;
      stack.push((current as Record<string, unknown>)[key]);
    }
  }
  return false;
}

function fakeTimersWithSystemClock(): () => string {
  vi.useFakeTimers();
  vi.setSystemTime(new Date(BASE_NOW));
  return isoClockFromSystemTime;
}

beforeEach(() => {
  resetProviderCircuitBreaker();
});

afterEach(() => {
  vi.useRealTimers();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
  vi.unstubAllEnvs();
  resetProviderCircuitBreaker();
});

describe("provider transport — adapter selection contract", () => {
  it("rejects missing, empty, and every other mode with PROVIDER_ADAPTER_INVALID", () => {
    const sessionId = nextSessionId("adapter-invalid");
    const socket = new MockProviderSocket();
    const base = {
      sessionId,
      socketFactory: () => socket,
      clock: isoClockFromSystemTime,
      usageSink: makeUsageAuthority(sessionId),
      env: defaultProviderEnv(),
    };
    const invalidSelections: unknown[] = [
      undefined,
      null,
      [],
      "production",
      1,
      { ...base },
      { ...base, mode: "" },
      { ...base, mode: "prod" },
      { ...base, mode: "Production" },
      { ...base, mode: "production " },
      { ...base, mode: "TEST" },
      { ...base, mode: "staging" },
      { ...base, mode: true },
      { ...base, mode: 1 },
      { ...base, mode: null },
    ];

    for (const selection of invalidSelections) {
      expectAdapterInvalid(selection);
    }
  });

  it("returns the production adapter only on literal production and the test adapter only on literal test", () => {
    const sessionId = nextSessionId("adapter-modes");
    const socket = new MockProviderSocket();
    const usageSink = makeUsageAuthority(sessionId);

    const production = createProviderTransport(
      makeProductionSelection({
        sessionId,
        socketFactory: () => socket,
        usageSink,
      }),
    );
    const test = createProviderTransport(
      makeTestSelection({
        sessionId,
        socketFactory: () => socket,
        usageSink,
      }),
    );

    expect(production.mode).toBe("production");
    expect(test.mode).toBe("test");
  });

  it("throws TypeError for structurally invalid selections after mode validation", () => {
    const sessionId = nextSessionId("adapter-deps");
    const socket = new MockProviderSocket();
    const base = {
      mode: "production" as const,
      sessionId,
      socketFactory: () => socket,
      clock: isoClockFromSystemTime,
      usageSink: makeUsageAuthority(sessionId),
      env: defaultProviderEnv(),
    };
    const invalidSelections: unknown[] = [
      { ...base, sessionId: "" },
      { ...base, socketFactory: "not-a-function" },
      { ...base, clock: null },
      { ...base, usageSink: {} },
      { ...base, env: null },
      { ...base, mode: "test", sessionId: "" },
      { ...base, mode: "test", usageSink: { applyUsageEvent: 1 } },
    ];

    for (const selection of invalidSelections) {
      expect(() =>
        createProviderTransport(selection as ProviderAdapterSelection),
      ).toThrow(TypeError);
    }
  });

  it("never falls back to the test adapter from NODE_ENV or ambient environment", async () => {
    vi.stubEnv("NODE_ENV", "test");
    vi.stubEnv("VITEST", "true");
    vi.stubEnv(PROVIDER_CREDENTIAL_ENV_VAR, "ambient-process-value");
    const sessionId = nextSessionId("no-env-fallback");
    const socket = new MockProviderSocket();
    let factoryCalls = 0;
    const transport = createProviderTransport(
      makeProductionSelection({
        sessionId,
        socketFactory: () => {
          factoryCalls += 1;
          return socket;
        },
        usageSink: makeUsageAuthority(sessionId),
        env: {},
      }),
    );

    expect(transport.mode).toBe("production");
    await expectProviderError(
      transport.start(),
      "PROVIDER_CREDENTIAL_UNAVAILABLE",
    );
    expect(factoryCalls).toBe(0);
  });

  it("keeps explicit test selection even when NODE_ENV is production and ignores injected credentials", async () => {
    vi.stubEnv("NODE_ENV", "production");
    const sessionId = nextSessionId("test-explicit");
    const socket = new MockProviderSocket();
    const requests: ProviderSocketRequest[] = [];
    const transport = createProviderTransport(
      makeTestSelection({
        sessionId,
        socketFactory: (request) => {
          requests.push(request);
          return socket;
        },
        usageSink: makeUsageAuthority(sessionId),
        env: defaultProviderEnv(),
      }),
    );

    expect(transport.mode).toBe("test");
    await transport.start();
    expect(requests).toHaveLength(1);
    expect(requests[0].credential).toBeNull();
    await transport.stop();
  });

  it("refuses production construction when a browser window global exists", () => {
    vi.stubGlobal("window", {});
    const sessionId = nextSessionId("server-only");
    const socket = new MockProviderSocket();

    let caught: unknown;
    try {
      createProviderTransport(
        makeProductionSelection({
          sessionId,
          socketFactory: () => socket,
          usageSink: makeUsageAuthority(sessionId),
        }),
      );
    } catch (error) {
      caught = error;
    }
    expect(isProviderTransportError(caught)).toBe(true);
    expect((caught as ProviderTransportError).code).toBe(
      "PROVIDER_TRANSPORT_SERVER_ONLY",
    );
    expect(() =>
      createProviderTransport(
        makeTestSelection({
          sessionId,
          socketFactory: () => socket,
          usageSink: makeUsageAuthority(sessionId),
        }),
      ),
    ).not.toThrow();
  });

  it("reads the production credential from injected server env at start() time", async () => {
    const sessionId = nextSessionId("credential-start-time");
    const env: Record<string, string | undefined> = {};
    const socket = new MockProviderSocket();
    const requests: ProviderSocketRequest[] = [];
    const transport = createProviderTransport(
      makeProductionSelection({
        sessionId,
        socketFactory: (request) => {
          requests.push(request);
          return socket;
        },
        usageSink: makeUsageAuthority(sessionId),
        env,
      }),
    );

    expect(requests).toHaveLength(0);
    env[PROVIDER_CREDENTIAL_ENV_VAR] = TEST_CREDENTIAL_VALUE;
    await transport.start();
    expect(requests).toHaveLength(1);
    expect(requests[0].credential).toBe(TEST_CREDENTIAL_VALUE);
    await transport.stop();

    const secondEnv: Record<string, string | undefined> =
      defaultProviderEnv();
    const second = createProviderTransport(
      makeProductionSelection({
        sessionId: nextSessionId("credential-removed"),
        socketFactory: () => new MockProviderSocket(),
        usageSink: makeUsageAuthority(sessionId),
        env: secondEnv,
      }),
    );
    delete secondEnv[PROVIDER_CREDENTIAL_ENV_VAR];
    await expectProviderError(
      second.start(),
      "PROVIDER_CREDENTIAL_UNAVAILABLE",
    );
  });

  it("never exposes the production credential in the handle, usage events, or serialized errors", async () => {
    const sessionId = nextSessionId("credential-redaction");
    const credential = TEST_CREDENTIAL_VALUE;
    const failingFactory: ProviderSocketFactory = () => {
      throw new Error(`socket construction failed with ${credential}`);
    };
    const failing = createProviderTransport(
      makeProductionSelection({
        sessionId,
        socketFactory: failingFactory,
        usageSink: makeUsageAuthority(sessionId),
        env: defaultProviderEnv(credential),
      }),
    );
    const startError = await expectProviderError(
      failing.start(),
      "PROVIDER_TRANSPORT_START_FAILED",
    );
    const serializedStartError = JSON.stringify({
      name: startError.name,
      message: startError.message,
      code: startError.code,
      retryable: startError.retryable,
      stack: startError.stack,
    });
    expect(serializedStartError).not.toContain(credential);
    expect(String(startError)).not.toContain(credential);
    expect("cause" in startError).toBe(false);

    const socket = new MockProviderSocket();
    const sink = makeUsageAuthority(sessionId);
    const transport = createProviderTransport(
      makeProductionSelection({
        sessionId,
        socketFactory: () => socket,
        usageSink: sink,
        env: defaultProviderEnv(credential),
      }),
    );
    await transport.start();
    const listener = vi.fn();
    transport.onUsageEvent(listener);
    socket.emit(
      JSON.stringify({
        type: "usage",
        providerEventId: "evt-redaction",
        modality: "audio_in",
        quantity: 1,
        tariffId: "tariff_audio_in",
      }),
    );

    expect(JSON.stringify(transport)).not.toContain(credential);
    expect(Object.values(transport).map(String).join(" ")).not.toContain(
      credential,
    );
    expect(JSON.stringify(listener.mock.calls)).not.toContain(credential);
    expect(JSON.stringify(sink.getLedgerEntries())).not.toContain(credential);
    await transport.stop();
  });
});

describe("provider transport — production lifecycle against a mock socket", () => {
  it("constructs, starts, sends accepted envelopes, and stops idempotently via the injected factory", async () => {
    const sessionId = nextSessionId("prod-lifecycle");
    const socket = new MockProviderSocket();
    const requests: ProviderSocketRequest[] = [];
    const transport = createProviderTransport(
      makeProductionSelection({
        sessionId,
        socketFactory: (request) => {
          requests.push(request);
          return socket;
        },
        usageSink: makeUsageAuthority(sessionId),
      }),
    );

    await transport.start();
    expect(requests).toHaveLength(1);
    expect(requests[0].endpoint).toEqual(PROVIDER_ENDPOINT);
    expect(PROVIDER_ENDPOINT).toEqual({
      providerId: "openai_realtime",
      modelId: "gpt-realtime",
      transportContract: "server-owned-websocket.v1",
    });
    expect(requests[0].sessionId).toBe(sessionId);
    expect(requests[0].credential).toBe(TEST_CREDENTIAL_VALUE);
    expect(socket.listeners.size).toBe(1);

    const envelope = relayEnvelopeForSend();
    await transport.send(envelope);
    expect(socket.sentPayloads).toHaveLength(1);
    expect(socket.sentPayloads[0]).toBe(envelope.payload);

    await transport.stop();
    expect(socket.closeCalls).toBe(1);
    expect(socket.listeners.size).toBe(0);
    await transport.stop();
    expect(socket.closeCalls).toBe(1);
  });

  it("times out start after 5 s and closes a socket that resolves late", async () => {
    fakeTimersWithSystemClock();
    const sessionId = nextSessionId("start-timeout");
    const lateSocket = new MockProviderSocket();
    let resolveFactory: ((socket: ProviderSocketLike) => void) | null = null;
    const transport = createProviderTransport(
      makeProductionSelection({
        sessionId,
        socketFactory: () =>
          new Promise<ProviderSocketLike>((resolve) => {
            resolveFactory = resolve;
          }),
        usageSink: makeUsageAuthority(sessionId),
      }),
    );

    const startPromise = transport.start();
    const startAssertion = expectProviderError(
      startPromise,
      "PROVIDER_TRANSPORT_TIMEOUT",
    );
    await vi.advanceTimersByTimeAsync(PROVIDER_PER_CALL_TIMEOUT_MS);
    await startAssertion;
    expect(resolveFactory).not.toBeNull();
    (resolveFactory as unknown as (socket: ProviderSocketLike) => void)(
      lateSocket,
    );
    await vi.advanceTimersByTimeAsync(0);
    expect(lateSocket.closeCalls).toBe(1);
  });

  it("rejects start with a typed failure when the injected factory throws or returns an invalid socket", async () => {
    const sessionId = nextSessionId("start-failure");
    const throwing = createProviderTransport(
      makeProductionSelection({
        sessionId,
        socketFactory: () => {
          throw new Error("factory failed");
        },
        usageSink: makeUsageAuthority(sessionId),
      }),
    );
    await expectProviderError(
      throwing.start(),
      "PROVIDER_TRANSPORT_START_FAILED",
    );

    const invalid = createProviderTransport(
      makeProductionSelection({
        sessionId: nextSessionId("start-invalid-socket"),
        socketFactory: () => ({}) as unknown as ProviderSocketLike,
        usageSink: makeUsageAuthority(sessionId),
      }),
    );
    await expectProviderError(
      invalid.start(),
      "PROVIDER_TRANSPORT_START_FAILED",
    );
  });

  it("rejects sends before start and forwards only structurally valid relay envelopes", async () => {
    const sessionId = nextSessionId("envelope-validation");
    const socket = new MockProviderSocket();
    const transport = createProviderTransport(
      makeProductionSelection({
        sessionId,
        socketFactory: () => socket,
        usageSink: makeUsageAuthority(sessionId),
      }),
    );

    await expectProviderError(
      transport.send(relayEnvelopeForSend()),
      "PROVIDER_TRANSPORT_NOT_STARTED",
    );

    await transport.start();
    const malformedEnvelopes: unknown[] = [
      null,
      { ...relayEnvelopeForSend(), schema_version: "relay.v2" },
      { ...relayEnvelopeForSend(), payload: "not-bytes" },
      { ...relayEnvelopeForSend(), kind: "visual", source: "microphone" },
      { ...relayEnvelopeForSend(), kind: "audio", source: "camera" },
      { ...relayEnvelopeForSend(), sequence: -1 },
      { ...relayEnvelopeForSend(), authorizationGeneration: 1.5 },
      {
        ...relayEnvelopeForSend(),
        capturedAtServerMonotonicHint: 123,
      },
      { ...relayEnvelopeForSend(), unexpected: true },
      {
        ...relayEnvelopeForSend(),
        payload: payloadOfLength(RELAY_AUDIO_MAX_BYTES + 1),
      },
      {
        ...relayEnvelopeForSend(),
        kind: "visual",
        source: "camera",
        payload: payloadOfLength(RELAY_VISUAL_MAX_BYTES + 1),
      },
    ];
    for (const envelope of malformedEnvelopes) {
      await expectProviderError(
        transport.send(envelope as RelayEnvelope),
        "PROVIDER_ENVELOPE_INVALID",
      );
    }
    expect(socket.sentPayloads).toHaveLength(0);

    await transport.send(
      relayEnvelopeForSend({
        kind: "visual",
        source: "screen",
        payload: payloadOfLength(64, 1),
      }),
    );
    expect(socket.sentPayloads).toHaveLength(1);
    await transport.stop();
  });

  it("does not retain the payload buffer after resolution or rejection", async () => {
    const sessionId = nextSessionId("payload-retention");
    const socket = new MockProviderSocket();
    const transport = createProviderTransport(
      makeProductionSelection({
        sessionId,
        socketFactory: () => socket,
        usageSink: makeUsageAuthority(sessionId),
      }),
    );
    await transport.start();

    const resolvedPayload = payloadOfLength(24, 9);
    const sendResult = await transport.send(
      relayEnvelopeForSend({ payload: resolvedPayload }),
    );
    expect(sendResult).toBeUndefined();
    zeroize(resolvedPayload);
    expect(Array.from(resolvedPayload)).toEqual(new Array<number>(24).fill(0));
    expect(referencesRetainedValue(transport, resolvedPayload)).toBe(false);

    vi.useFakeTimers();
    vi.spyOn(Math, "random").mockReturnValue(0);
    socket.sendImpl = () => Promise.reject(new Error("offline"));
    const rejectedPayload = payloadOfLength(24, 7);
    const sendPromise = transport.send(
      relayEnvelopeForSend({ payload: rejectedPayload }),
    );
    const assertion = expectProviderError(
      sendPromise,
      "PROVIDER_TRANSPORT_FAILURE",
    );
    await vi.advanceTimersByTimeAsync(10);
    const error = await assertion;
    expect(JSON.stringify(error)).not.toContain("payload");
    expect(Object.keys(error)).not.toContain("payload");
    expect(referencesRetainedValue(transport, rejectedPayload)).toBe(false);
    zeroize(rejectedPayload);
    await vi.advanceTimersByTimeAsync(1_000);
    expect(socket.sentPayloads).toHaveLength(1 + 3);
    await transport.stop();
  });

  it("stops idempotently within 5 s, removes listeners, and rejects sends after stop", async () => {
    vi.useFakeTimers();
    const sessionId = nextSessionId("stop-idempotent");
    const socket = new MockProviderSocket();
    socket.closeImpl = () => new Promise<void>(() => undefined);
    const transport = createProviderTransport(
      makeProductionSelection({
        sessionId,
        socketFactory: () => socket,
        usageSink: makeUsageAuthority(sessionId),
      }),
    );
    await transport.start();
    expect(socket.listeners.size).toBe(1);

    const firstStop = transport.stop();
    const secondStop = transport.stop();
    expect(secondStop).toBe(firstStop);
    let settled = false;
    void firstStop.then(() => {
      settled = true;
    });
    await vi.advanceTimersByTimeAsync(4_999);
    expect(settled).toBe(false);
    expect(socket.closeCalls).toBe(1);
    await vi.advanceTimersByTimeAsync(1);
    await firstStop;
    expect(settled).toBe(true);
    expect(socket.listeners.size).toBe(0);
    await expectProviderError(
      transport.send(relayEnvelopeForSend()),
      "PROVIDER_TRANSPORT_STOPPED",
    );
    const noopUnsubscribe = transport.onUsageEvent(vi.fn());
    expect(noopUnsubscribe).toBeTypeOf("function");
  });

  it("clears queued retry handles on stop and rejects the pending send", async () => {
    fakeTimersWithSystemClock();
    vi.spyOn(Math, "random").mockReturnValue(0.5);
    const sessionId = nextSessionId("stop-queued");
    const socket = new MockProviderSocket();
    socket.sendImpl = () => Promise.reject(new Error("offline"));
    const transport = createProviderTransport(
      makeProductionSelection({
        sessionId,
        socketFactory: () => socket,
        usageSink: makeUsageAuthority(sessionId),
      }),
    );
    await transport.start();

    const sendPromise = transport.send(relayEnvelopeForSend());
    const sendAssertion = expectProviderError(
      sendPromise,
      "PROVIDER_TRANSPORT_STOPPED",
    );
    await vi.advanceTimersByTimeAsync(0);
    expect(socket.sentPayloads).toHaveLength(1);
    await transport.stop();
    await sendAssertion;
    await vi.advanceTimersByTimeAsync(1_000);
    expect(socket.sentPayloads).toHaveLength(1);
    expect(socket.closeCalls).toBe(1);
  });
});

describe("provider transport — retry, backoff, timeout, and budget", () => {
  it("retries transient failures with 250 ms base x2 exponential backoff and full jitter", async () => {
    const clock = fakeTimersWithSystemClock();
    vi.spyOn(Math, "random").mockReturnValue(0.5);
    const sessionId = nextSessionId("retry-backoff");
    const socket = new MockProviderSocket();
    let calls = 0;
    socket.sendImpl = () => {
      calls += 1;
      if (calls <= 2) return Promise.reject(new Error("transient"));
      return Promise.resolve();
    };
    const transport = createProviderTransport(
      makeProductionSelection({
        sessionId,
        socketFactory: () => socket,
        usageSink: makeUsageAuthority(sessionId),
        clock,
      }),
    );
    await transport.start();

    const sendPromise = transport.send(relayEnvelopeForSend());
    await vi.advanceTimersByTimeAsync(0);
    expect(calls).toBe(1);
    await vi.advanceTimersByTimeAsync(124);
    expect(calls).toBe(1);
    await vi.advanceTimersByTimeAsync(1);
    expect(calls).toBe(2);
    await vi.advanceTimersByTimeAsync(249);
    expect(calls).toBe(2);
    await vi.advanceTimersByTimeAsync(1);
    expect(calls).toBe(3);
    await sendPromise;
    expect(socket.sentPayloads).toHaveLength(3);
    await transport.stop();
  });

  it("never retries an acceptance rejection", async () => {
    const clock = fakeTimersWithSystemClock();
    vi.spyOn(Math, "random").mockReturnValue(0.5);
    const sessionId = nextSessionId("no-retry-rejection");
    const socket = new MockProviderSocket();
    socket.sendImpl = () =>
      Promise.reject(
        new ProviderTransportError("PROVIDER_ACCEPTANCE_REJECTED"),
      );
    const transport = createProviderTransport(
      makeProductionSelection({
        sessionId,
        socketFactory: () => socket,
        usageSink: makeUsageAuthority(sessionId),
        clock,
      }),
    );
    await transport.start();

    const sendPromise = transport.send(relayEnvelopeForSend());
    const sendAssertion = expectProviderError(
      sendPromise,
      "PROVIDER_ACCEPTANCE_REJECTED",
    );
    await vi.advanceTimersByTimeAsync(0);
    const error = await sendAssertion;
    expect(error.retryable).toBe(false);
    expect(socket.sentPayloads).toHaveLength(1);
    await vi.advanceTimersByTimeAsync(2_000);
    expect(socket.sentPayloads).toHaveLength(1);
    await transport.stop();
  });

  it("times out a per-attempt call at 5 s and stops after 2 retries", async () => {
    const clock = fakeTimersWithSystemClock();
    vi.spyOn(Math, "random").mockReturnValue(0);
    const sessionId = nextSessionId("per-call-timeout");
    const socket = new MockProviderSocket();
    socket.sendImpl = () => new Promise<void>(() => undefined);
    const transport = createProviderTransport(
      makeProductionSelection({
        sessionId,
        socketFactory: () => socket,
        usageSink: makeUsageAuthority(sessionId),
        clock,
      }),
    );
    await transport.start();

    const sendPromise = transport.send(relayEnvelopeForSend());
    const sendAssertion = expectProviderError(
      sendPromise,
      "PROVIDER_TRANSPORT_TIMEOUT",
    );
    await vi.advanceTimersByTimeAsync(0);
    expect(socket.sentPayloads).toHaveLength(1);
    await vi.advanceTimersByTimeAsync(PROVIDER_PER_CALL_TIMEOUT_MS - 1);
    expect(socket.sentPayloads).toHaveLength(1);
    await vi.runAllTimersAsync();
    const error = await sendAssertion;
    expect(error.retryable).toBe(false);
    expect(socket.sentPayloads).toHaveLength(
      PROVIDER_SEND_MAX_RETRIES + 1,
    );
    await transport.stop();
  });

  it("bounds the whole send operation within the 15 s total budget", async () => {
    const clock = fakeTimersWithSystemClock();
    vi.spyOn(Math, "random").mockReturnValue(0.5);
    const sessionId = nextSessionId("total-budget");
    const socket = new MockProviderSocket();
    socket.sendImpl = () => new Promise<void>(() => undefined);
    const transport = createProviderTransport(
      makeProductionSelection({
        sessionId,
        socketFactory: () => socket,
        usageSink: makeUsageAuthority(sessionId),
        clock,
      }),
    );
    await transport.start();

    const sendPromise = transport.send(relayEnvelopeForSend());
    const sendAssertion = expectProviderError(
      sendPromise,
      "PROVIDER_TRANSPORT_TIMEOUT",
    );
    let settled = false;
    void sendPromise.then(
      () => {
        settled = true;
      },
      () => {
        settled = true;
      },
    );
    await vi.advanceTimersByTimeAsync(0);
    await vi.advanceTimersByTimeAsync(
      PROVIDER_TOTAL_OPERATION_BUDGET_MS - 1,
    );
    await Promise.resolve();
    expect(settled).toBe(false);
    expect(socket.sentPayloads).toHaveLength(3);
    await vi.advanceTimersByTimeAsync(1);
    const error = await sendAssertion;
    expect(error.retryable).toBe(false);
    await transport.stop();
  });
});

describe("provider transport — per-endpoint circuit breaker", () => {
  function breakerTestSetup(): TestClock {
    vi.useFakeTimers();
    vi.spyOn(Math, "random").mockReturnValue(0);
    return createClock(BASE_NOW_MS);
  }

  async function startTransport(
    sessionId: string,
    socket: MockProviderSocket,
    clock: () => string,
  ): Promise<ProviderTransport> {
    const transport = createProviderTransport(
      makeProductionSelection({
        sessionId,
        socketFactory: () => socket,
        usageSink: makeUsageAuthority(sessionId),
        clock,
      }),
    );
    await transport.start();
    return transport;
  }

  async function failOneSend(transport: ProviderTransport): Promise<void> {
    const promise = transport.send(relayEnvelopeForSend());
    const assertion = expectProviderError(
      promise,
      "PROVIDER_TRANSPORT_FAILURE",
    );
    await vi.advanceTimersByTimeAsync(10);
    await assertion;
  }

  it("opens after 5 consecutive failures and rejects further sends with a typed failure", async () => {
    const clock = breakerTestSetup();
    const sessionId = nextSessionId("breaker-consecutive");
    const socket = new MockProviderSocket();
    socket.sendImpl = () => Promise.reject(new Error("offline"));
    const transport = await startTransport(sessionId, socket, clock.now);

    for (let index = 0; index < 5; index += 1) {
      await failOneSend(transport);
    }
    const attemptsAfterOpen = socket.sentPayloads.length;
    expect(attemptsAfterOpen).toBe(5 * (PROVIDER_SEND_MAX_RETRIES + 1));

    await expectProviderError(
      transport.send(relayEnvelopeForSend()),
      "PROVIDER_TRANSPORT_CIRCUIT_OPEN",
    );
    await vi.advanceTimersByTimeAsync(10);
    expect(socket.sentPayloads.length).toBe(attemptsAfterOpen);
  });

  it("requires at least 10 events before the 50% failure-rate rule opens the breaker", async () => {
    const clock = breakerTestSetup();
    const sessionId = nextSessionId("breaker-min-events");
    const socket = new MockProviderSocket();
    let failing = false;
    socket.sendImpl = () => {
      if (failing) return Promise.reject(new Error("offline"));
      return Promise.resolve();
    };
    const transport = await startTransport(sessionId, socket, clock.now);

    const nineEvents = [true, false, true, false, true, false, true, false, true];
    for (const fail of nineEvents) {
      failing = fail;
      if (fail) await failOneSend(transport);
      else await transport.send(relayEnvelopeForSend());
    }

    failing = false;
    await transport.send(relayEnvelopeForSend());
    failing = true;
    await expectProviderError(
      transport.send(relayEnvelopeForSend()),
      "PROVIDER_TRANSPORT_CIRCUIT_OPEN",
    );
  });

  it("opens at a 50% failure rate across the rolling 20-event window", async () => {
    const clock = breakerTestSetup();
    const sessionId = nextSessionId("breaker-rate-window");
    const socket = new MockProviderSocket();
    let failing = false;
    socket.sendImpl = () => {
      if (failing) return Promise.reject(new Error("offline"));
      return Promise.resolve();
    };
    const transport = await startTransport(sessionId, socket, clock.now);

    const outcomes = [
      true,
      false,
      true,
      false,
      true,
      false,
      true,
      false,
      false,
      false,
      true,
      false,
      true,
      false,
      true,
      false,
      true,
      false,
      true,
      true,
    ];
    for (const fail of outcomes) {
      failing = fail;
      if (fail) await failOneSend(transport);
      else await transport.send(relayEnvelopeForSend());
    }

    expect(outcomes.length).toBe(20);
    expect(outcomes.filter((outcome) => outcome)).toHaveLength(10);
    failing = false;
    await expectProviderError(
      transport.send(relayEnvelopeForSend()),
      "PROVIDER_TRANSPORT_CIRCUIT_OPEN",
    );
  });

  it("admits a half-open probe after 30 s only for a new session using the injected clock", async () => {
    const clock = breakerTestSetup();
    const sessionA = nextSessionId("breaker-half-a");
    const socketA = new MockProviderSocket();
    socketA.sendImpl = () => Promise.reject(new Error("offline"));
    const transportA = await startTransport(sessionA, socketA, clock.now);
    for (let index = 0; index < 5; index += 1) {
      await failOneSend(transportA);
    }

    clock.advance(PROVIDER_CIRCUIT_HALF_OPEN_MS - 1);
    const sessionB = nextSessionId("breaker-half-b");
    const socketB = new MockProviderSocket();
    const transportB = await startTransport(sessionB, socketB, clock.now);
    await expectProviderError(
      transportB.send(relayEnvelopeForSend()),
      "PROVIDER_TRANSPORT_CIRCUIT_OPEN",
    );

    clock.advance(1);
    await expectProviderError(
      transportA.send(relayEnvelopeForSend()),
      "PROVIDER_TRANSPORT_CIRCUIT_OPEN",
    );

    await transportB.send(relayEnvelopeForSend());
    expect(socketB.sentPayloads).toHaveLength(1);

    socketA.sendImpl = () => Promise.resolve();
    await transportA.send(relayEnvelopeForSend());
    expect(socketA.sentPayloads).toHaveLength(
      5 * (PROVIDER_SEND_MAX_RETRIES + 1) + 1,
    );
  });

  it("reopens on a failed half-open probe so only another new session may probe later", async () => {
    const clock = breakerTestSetup();
    const sessionA = nextSessionId("breaker-probe-a");
    const socketA = new MockProviderSocket();
    socketA.sendImpl = () => Promise.reject(new Error("offline"));
    const transportA = await startTransport(sessionA, socketA, clock.now);
    for (let index = 0; index < 5; index += 1) {
      await failOneSend(transportA);
    }

    clock.advance(PROVIDER_CIRCUIT_HALF_OPEN_MS);
    const sessionB = nextSessionId("breaker-probe-b");
    const socketB = new MockProviderSocket();
    socketB.sendImpl = () => Promise.reject(new Error("offline"));
    const transportB = await startTransport(sessionB, socketB, clock.now);
    await failOneSend(transportB);
    const attemptsAfterProbeFailure = socketB.sentPayloads.length;

    await expectProviderError(
      transportB.send(relayEnvelopeForSend()),
      "PROVIDER_TRANSPORT_CIRCUIT_OPEN",
    );
    clock.advance(PROVIDER_CIRCUIT_HALF_OPEN_MS);
    await expectProviderError(
      transportB.send(relayEnvelopeForSend()),
      "PROVIDER_TRANSPORT_CIRCUIT_OPEN",
    );
    expect(socketB.sentPayloads.length).toBe(attemptsAfterProbeFailure);

    const sessionC = nextSessionId("breaker-probe-c");
    const socketC = new MockProviderSocket();
    const transportC = await startTransport(sessionC, socketC, clock.now);
    await transportC.send(relayEnvelopeForSend());
    expect(socketC.sentPayloads).toHaveLength(1);

    socketB.sendImpl = () => Promise.resolve();
    await transportB.send(relayEnvelopeForSend());
    expect(socketB.sentPayloads.length).toBe(attemptsAfterProbeFailure + 1);
  });

  it("rejects a second concurrent half-open probe while the first probe is in flight", async () => {
    const clock = breakerTestSetup();
    const sessionA = nextSessionId("breaker-inflight-a");
    const socketA = new MockProviderSocket();
    socketA.sendImpl = () => Promise.reject(new Error("offline"));
    const transportA = await startTransport(sessionA, socketA, clock.now);
    for (let index = 0; index < 5; index += 1) {
      await failOneSend(transportA);
    }

    clock.advance(PROVIDER_CIRCUIT_HALF_OPEN_MS);
    const sessionB = nextSessionId("breaker-inflight-b");
    const socketB = new MockProviderSocket();
    let resolveProbe: (() => void) | null = null;
    socketB.sendImpl = () =>
      new Promise<void>((resolve) => {
        resolveProbe = resolve;
      });
    const transportB = await startTransport(sessionB, socketB, clock.now);
    const probePromise = transportB.send(relayEnvelopeForSend());
    await vi.advanceTimersByTimeAsync(0);
    expect(socketB.sentPayloads).toHaveLength(1);

    const sessionC = nextSessionId("breaker-inflight-c");
    const socketC = new MockProviderSocket();
    const transportC = await startTransport(sessionC, socketC, clock.now);
    await expectProviderError(
      transportC.send(relayEnvelopeForSend()),
      "PROVIDER_TRANSPORT_CIRCUIT_OPEN",
    );

    expect(resolveProbe).not.toBeNull();
    (resolveProbe as unknown as () => void)();
    await probePromise;
  });
});

describe("provider transport — server-observed usage intake", () => {
  async function startUsageTransport(
    sessionId: string,
    socket: MockProviderSocket,
    authority: SpendAuthority,
    clock: () => string = isoClockFromSystemTime,
  ): Promise<ProviderTransport> {
    const transport = createProviderTransport(
      makeProductionSelection({
        sessionId,
        socketFactory: () => socket,
        usageSink: authority,
        clock,
      }),
    );
    await transport.start();
    return transport;
  }

  function settleBlocked(authority: SpendAuthority) {
    authority.beginSettlement(new Date(BASE_NOW));
    return authority.settle(new Date(BASE_NOW), { usageComplete: true });
  }

  it("attaches context sessionId and server observedAt before handing the event to C6 and listeners", async () => {
    const clock = createClock();
    const sessionId = nextSessionId("usage-valid");
    const socket = new MockProviderSocket();
    const authority = makeUsageAuthority(sessionId);
    const transport = await startUsageTransport(
      sessionId,
      socket,
      authority,
      clock.now,
    );
    const listener = vi.fn();
    transport.onUsageEvent(listener);

    socket.emit(
      JSON.stringify({
        type: "usage",
        providerEventId: "evt-valid-1",
        modality: "audio_in",
        quantity: 2,
        tariffId: "tariff_audio_in",
      }),
    );

    const entries = authority.getLedgerEntries();
    expect(entries).toHaveLength(1);
    expect(entries[0]).toMatchObject({
      sessionId,
      modality: "audio_in",
      tariffId: "tariff_audio_in",
      quantity: 2,
      chargeCents: 2,
      sourceEventId: "evt-valid-1",
      createdAt: BASE_NOW,
    });
    expect(listener).toHaveBeenCalledTimes(1);
    const emitted = listener.mock.calls[0][0];
    expect(emitted).toEqual({
      schema_version: "usage.v1",
      providerEventId: "evt-valid-1",
      sessionId,
      modality: "audio_in",
      quantity: 2,
      tariffId: "tariff_audio_in",
      observedAt: BASE_NOW,
    });
    expect(Object.isFrozen(emitted)).toBe(true);
    expect(Object.keys(emitted).sort()).toEqual([
      "modality",
      "observedAt",
      "providerEventId",
      "quantity",
      "schema_version",
      "sessionId",
      "tariffId",
    ]);

    clock.advance(1_500);
    socket.emit(
      new TextEncoder().encode(
        JSON.stringify({
          type: "usage",
          providerEventId: "evt-valid-2",
          modality: "audio_out",
          quantity: 1,
          tariffId: "tariff_audio_out",
        }),
      ),
    );
    expect(listener).toHaveBeenCalledTimes(2);
    expect(listener.mock.calls[1][0].observedAt).toBe(clock.now());
    expect(authority.getLedgerEntries()).toHaveLength(2);
    await transport.stop();
  });

  it("routes malformed, unsupported, unattributable, and unknown-field provider events into the C6 settlement-block path", async () => {
    const cases: Array<{
      readonly label: string;
      readonly message: unknown;
      readonly expectedError:
        | "USAGE_MALFORMED"
        | "USAGE_UNSUPPORTED"
        | "USAGE_UNATTRIBUTABLE";
    }> = [
      { label: "malformed JSON", message: "{not-json", expectedError: "USAGE_MALFORMED" },
      {
        label: "unsupported modality",
        message: {
          type: "usage",
          providerEventId: "evt-unsupported",
          modality: "video_in",
          quantity: 1,
          tariffId: "tariff_audio_in",
        },
        expectedError: "USAGE_UNSUPPORTED",
      },
      {
        label: "unattributable session",
        message: {
          type: "usage",
          providerEventId: "evt-unattributable",
          sessionId: "other-session",
          modality: "audio_in",
          quantity: 1,
          tariffId: "tariff_audio_in",
        },
        expectedError: "USAGE_UNATTRIBUTABLE",
      },
      {
        label: "unknown field",
        message: {
          type: "usage",
          providerEventId: "evt-unknown-field",
          modality: "audio_in",
          quantity: 1,
          tariffId: "tariff_audio_in",
          extra: "unexpected",
        },
        expectedError: "USAGE_MALFORMED",
      },
      {
        label: "missing type marker",
        message: {
          providerEventId: "evt-no-type",
          modality: "audio_in",
          quantity: 1,
          tariffId: "tariff_audio_in",
        },
        expectedError: "USAGE_MALFORMED",
      },
      {
        label: "provider-supplied observedAt",
        message: {
          type: "usage",
          providerEventId: "evt-supplied-time",
          modality: "audio_in",
          quantity: 1,
          tariffId: "tariff_audio_in",
          observedAt: "2020-01-01T00:00:00.000Z",
        },
        expectedError: "USAGE_MALFORMED",
      },
    ];

    for (const testCase of cases) {
      const sessionId = nextSessionId(`usage-${testCase.label}`);
      const socket = new MockProviderSocket();
      const authority = makeUsageAuthority(sessionId);
      const transport = await startUsageTransport(sessionId, socket, authority);
      const listener = vi.fn();
      transport.onUsageEvent(listener);

      socket.emit(
        typeof testCase.message === "string"
          ? testCase.message
          : JSON.stringify(testCase.message),
      );

      expect(listener).not.toHaveBeenCalled();
      expect(authority.getLedgerEntries()).toHaveLength(0);
      const decision = settleBlocked(authority);
      expect(decision.state).toBe("blocked_unsettled");
      expect(decision.defectCount).toBe(1);
      expect(decision.defects[0].error).toBe(testCase.expectedError);
      await transport.stop();
    }
  });

  it("never introduces usage from send or client payload bytes", async () => {
    const sessionId = nextSessionId("usage-client-path");
    const socket = new MockProviderSocket();
    const authority = makeUsageAuthority(sessionId);
    const transport = await startUsageTransport(sessionId, socket, authority);
    const listener = vi.fn();
    transport.onUsageEvent(listener);

    const clientBytes = new TextEncoder().encode(
      JSON.stringify({
        type: "usage",
        providerEventId: "evt-client-forged",
        modality: "audio_in",
        quantity: 99,
        tariffId: "tariff_audio_in",
      }),
    );
    await transport.send(relayEnvelopeForSend({ payload: clientBytes }));

    expect(authority.getLedgerEntries()).toHaveLength(0);
    expect(listener).not.toHaveBeenCalled();

    socket.emit(
      JSON.stringify({
        type: "usage",
        providerEventId: "evt-server-observed",
        modality: "audio_in",
        quantity: 1,
        tariffId: "tariff_audio_in",
      }),
    );
    expect(authority.getLedgerEntries()).toHaveLength(1);
    expect(authority.getLedgerEntries()[0].sourceEventId).toBe(
      "evt-server-observed",
    );
    await transport.stop();
  });

  it("delivers usage only while started and stops notifying unsubscribed listeners after stop", async () => {
    const sessionId = nextSessionId("usage-listener-lifecycle");
    const socket = new MockProviderSocket();
    const authority = makeUsageAuthority(sessionId);
    const transport = await startUsageTransport(sessionId, socket, authority);
    const unsubscribed = vi.fn();
    const unsubscribe = transport.onUsageEvent(unsubscribed);
    unsubscribe();
    const active = vi.fn();
    transport.onUsageEvent(active);

    const usageMessage = JSON.stringify({
      type: "usage",
      providerEventId: "evt-listener-1",
      modality: "audio_in",
      quantity: 1,
      tariffId: "tariff_audio_in",
    });
    socket.emit(usageMessage);
    expect(unsubscribed).not.toHaveBeenCalled();
    expect(active).toHaveBeenCalledTimes(1);

    await transport.stop();
    expect(socket.listeners.size).toBe(0);
    socket.emit(usageMessage);
    expect(active).toHaveBeenCalledTimes(1);
    expect(authority.getLedgerEntries()).toHaveLength(1);
  });

  it("constructs its socket only through the injected factory and performs no network calls", async () => {
    const fetchSpy = vi.fn(() => {
      throw new Error("network access must not occur");
    });
    const webSocketSpy = vi.fn(() => {
      throw new Error("direct socket construction must not occur");
    });
    vi.stubGlobal("fetch", fetchSpy);
    vi.stubGlobal("WebSocket", webSocketSpy);

    const sessionId = nextSessionId("no-network");
    const socket = new MockProviderSocket();
    const authority = makeUsageAuthority(sessionId);
    const transport = await startUsageTransport(sessionId, socket, authority);
    await transport.send(relayEnvelopeForSend());
    socket.emit(
      JSON.stringify({
        type: "usage",
        providerEventId: "evt-no-network",
        modality: "audio_in",
        quantity: 1,
        tariffId: "tariff_audio_in",
      }),
    );
    await transport.stop();

    expect(fetchSpy).not.toHaveBeenCalled();
    expect(webSocketSpy).not.toHaveBeenCalled();
    expect(socket.sentPayloads).toHaveLength(1);
    expect(authority.getLedgerEntries()).toHaveLength(1);
  });
});
