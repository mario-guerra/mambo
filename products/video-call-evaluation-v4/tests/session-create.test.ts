/**
 * MAMBO-4752-08-CREATE — session creation route suite.
 *
 * Verified seams consumed by `app/api/sessions/route.ts` at the pinned base:
 * - `lib/contracts/index.ts:57-64` `CreateSessionRequest`; `:66-75`
 *   `CreateSessionResponse`; `:124-132` `LimitView`; `:38-56`
 *   `ReadinessDecision`; `:248-277` `ErrorCode` (no shared HTTP mapping).
 * - `lib/readiness/evaluateReadiness.ts:643` `evaluateReadiness`;
 *   `:51` `SETTLEMENT_GRACE_MINUTES = 5`.
 * - `lib/session/repository.ts:157` `createSession`.
 * - `lib/spend/authority.ts:337` `SpendAuthority`; `:519` `deriveLimits`.
 * - `lib/capability/chain.ts:283` `issueInitial`.
 * - `lib/capability/recovery.ts:290` `issueCookie`; cookie attributes
 *   `HttpOnly`, `Secure`, `SameSite=Strict`, `Path=/api/sessions/{id}` and
 *   `Max-Age` bounded by session lifetime.
 * - `vitest.config.ts:19` collects `tests/**` and `lib/**`, so this suite runs
 *   through the registered `pnpm run test` command with no harness edit.
 *
 * Determinism and honesty: C2 is faked by module mock so a permitted decision
 * can be supplied; the other committed authorities run for real and are
 * observed through spies on their prototype/public seams. The route-local
 * test seam (`globalThis.__MAMBO_4752_CREATE_SESSION_TEST_SEAMS__`) drives the
 * injected clock and key resolver; no live provider call, credential, key
 * material or network access occurs.
 */

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { MockInstance } from "vitest";

import type { ReadinessReason } from "../lib/contracts";
import { PROVIDER_FACT_RECORD } from "../lib/provider-facts";
import {
  SETTLEMENT_GRACE_MINUTES,
  type ReadinessVerificationDecision,
  type ReadinessVerificationInput,
  type ReadinessWindow,
  type ServerInstant,
} from "../lib/readiness/evaluateReadiness";
import type { LimitState } from "../lib/spend/authority";

const {
  verifierSpy,
  actualVerifier,
  spendOptionsSpy,
  spendLimitsSpy,
  spendLimitsOverride,
} = vi.hoisted(() => ({
  verifierSpy: vi.fn<
    (
      input: ReadinessVerificationInput,
      now: ServerInstant,
      window: ReadinessWindow,
    ) => unknown
  >(),
  actualVerifier: {
    current: null as
      | (typeof import("../lib/readiness/evaluateReadiness"))["evaluateReadiness"]
      | null,
  },
  spendOptionsSpy: vi.fn<(options: unknown) => void>(),
  spendLimitsSpy: vi.fn<(limits: LimitState) => void>(),
  spendLimitsOverride: { current: null as LimitState | null },
}));

// Fakes the confirmed C2 verifier seam; every other export (constants, types)
// stays real.
vi.mock("../lib/readiness/evaluateReadiness", async (importOriginal) => {
  const actual =
    await importOriginal<typeof import("../lib/readiness/evaluateReadiness")>();
  actualVerifier.current = actual.evaluateReadiness;
  return {
    ...actual,
    evaluateReadiness: (
      input: ReadinessVerificationInput,
      now: ServerInstant,
      window: ReadinessWindow,
    ): unknown => verifierSpy(input, now, window),
  };
});

// Observes C6 construction and limit derivation while keeping the committed
// SpendAuthority behavior intact (unless a test explicitly overrides the C6
// return to prove the route copies rather than recomputes).
vi.mock("../lib/spend/authority", async (importOriginal) => {
  const actual =
    await importOriginal<typeof import("../lib/spend/authority")>();
  class TrackedSpendAuthority extends actual.SpendAuthority {
    constructor(
      options: ConstructorParameters<typeof actual.SpendAuthority>[0],
    ) {
      spendOptionsSpy(options);
      super(options);
    }

    deriveLimits(now: Date): LimitState {
      const limits = spendLimitsOverride.current ?? super.deriveLimits(now);
      spendLimitsSpy(limits);
      return limits;
    }
  }
  return { ...actual, SpendAuthority: TrackedSpendAuthority };
});

const CREATE_URL = "https://rehearsal.test/api/sessions";
const NOW_MS = Date.UTC(2026, 11, 25, 12, 0, 0, 0);
const NOW_ISO: ServerInstant = "2026-12-25T12:00:00.000Z";
const WINDOW_MS = 60_000;
const MAX_CREATES_PER_WINDOW = 6;
const TEST_PEER = "203.0.113.10";
const TOPIC_SECRET = "PRIVATE_TOPIC_TEXT_DO_NOT_ECHO";
const HOOK_KEY = "__MAMBO_4752_CREATE_SESSION_TEST_SEAMS__";
const TOKEN_PATTERN = /^[A-Za-z0-9_-]{43}$/;
const UUID_PATTERN =
  /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/;

const ALLOWLISTED_RESPONSE_FIELDS = [
  "bounds",
  "capability",
  "capabilityExpiresAt",
  "limits",
  "phase",
  "readiness",
  "schema_version",
  "sessionId",
];

const ALLOWLISTED_LIMIT_FIELDS = [
  "cutoffReached",
  "durationSeconds",
  "elapsedSeconds",
  "inFlightAttributableDollars",
  "spendCapDollars",
  "trustedSpendDollars",
  "warning",
];

const ALLOWLISTED_READINESS_FIELDS = [
  "binding",
  "capturePermitted",
  "decisionId",
  "evaluatedAt",
  "policyVersion",
  "providerPosture",
  "reasonCodes",
  "schema_version",
  "state",
  "validUntil",
  "window",
];

type RequestSpec = {
  readonly body?: BodyInit | null;
  readonly contentType?: string | null;
  readonly headers?: Record<string, string>;
  readonly peer?: string | null;
};

const BASE_DECISION: ReadinessVerificationDecision = {
  schema_version: "readiness.v1",
  state: "supported",
  capturePermitted: true,
  reasonCodes: ["READINESS_SUPPORTED"],
  evaluatedAt: NOW_ISO,
  validUntil: "2026-12-25T13:00:00.000Z",
  window: { durationMinutes: 10, settlementGraceMinutes: 5 },
  binding: {
    org: "org_rehearsal",
    project: "project_4752",
    model: "gpt-realtime",
    transportContract: "server-owned-websocket.v1",
  },
  providerPosture: {
    summary:
      "openai_realtime/gpt-realtime/server-owned-websocket.v1 privacy_posture=supported support_decision=supported",
  },
  policyVersion: "provider-facts.v1",
};

function decision(
  overrides: Partial<ReadinessVerificationDecision> & {
    readonly extra?: Record<string, unknown>;
  } = {},
): ReadinessVerificationDecision {
  const { extra, ...rest } = overrides;
  return { ...BASE_DECISION, ...rest, ...(extra ?? {}) };
}

function validBodyObject(
  overrides: Record<string, unknown> = {},
): Record<string, unknown> {
  return {
    schema_version: "session.v1",
    durationMinutes: 10,
    spendCapDollars: 3,
    presetId: "behavioral",
    topic: TOPIC_SECRET,
    sourceSelection: { camera: true, screen: false },
    ...overrides,
  };
}

const VALID_BODY = JSON.stringify(validBodyObject());

function buildRequest(spec: RequestSpec = {}): Request {
  const {
    body = VALID_BODY,
    contentType = "application/json",
    headers = {},
    peer = TEST_PEER,
  } = spec;

  const allHeaders: Record<string, string> = { ...headers };
  if (contentType !== null) {
    allHeaders["content-type"] = contentType;
  }

  const request = new Request(CREATE_URL, {
    method: "POST",
    headers: allHeaders,
    body,
  });
  if (peer !== null) {
    Object.defineProperty(request, "ip", { value: peer });
  }
  return request;
}

type RouteModule = typeof import("../app/api/sessions/route");

let route: RouteModule;
let createSessionSpy: MockInstance;
let issueInitialSpy: MockInstance;
let issueCookieSpy: MockInstance;
let currentNowMs = NOW_MS;
let currentClientKey = "test-client";
let seamState: {
  nowMs: () => number;
  resolveClientKey?: (request: Request) => unknown;
};

function installSeams(): void {
  seamState = { nowMs: () => currentNowMs };
  (globalThis as Record<string, unknown>)[HOOK_KEY] = seamState;
}

function setResolver(resolver: ((request: Request) => unknown) | undefined): void {
  if (resolver === undefined) {
    delete seamState.resolveClientKey;
  } else {
    seamState.resolveClientKey = resolver;
  }
}

async function post(spec: RequestSpec = {}): Promise<Response> {
  return route.POST(buildRequest(spec));
}

async function readJson(
  response: Response,
): Promise<Record<string, unknown>> {
  return (await response.json()) as Record<string, unknown>;
}

function collectKeys(value: unknown, keys = new Set<string>()): Set<string> {
  if (Array.isArray(value)) {
    for (const item of value) collectKeys(item, keys);
    return keys;
  }
  if (typeof value === "object" && value !== null) {
    for (const [key, nested] of Object.entries(value)) {
      keys.add(key);
      collectKeys(nested, keys);
    }
  }
  return keys;
}

function paddedValidBody(size: number): string {
  const baseBytes = Buffer.byteLength(VALID_BODY, "utf8");
  return VALID_BODY + " ".repeat(size - baseBytes);
}

function fullLimitState(overrides: Partial<LimitState> = {}): LimitState {
  return {
    elapsedSeconds: 0,
    durationSeconds: 600,
    reservationCents: 300,
    spendCapCents: 300,
    spendCapDollars: "$3",
    trustedSpendCents: 0,
    trustedSpendDollars: "$0.00",
    inFlightAttributableCents: 0,
    inFlightAttributableDollars: "$0.00",
    warning: "none",
    cutoffReached: false,
    cutoffReasons: [],
    settlementState: "none",
    stuckReservation: false,
    evaluationAuthorized: false,
    ...overrides,
  };
}

beforeEach(async () => {
  vi.restoreAllMocks();
  verifierSpy.mockReset();
  spendOptionsSpy.mockReset();
  spendLimitsSpy.mockReset();
  spendLimitsOverride.current = null;
  currentNowMs = NOW_MS;
  currentClientKey = "test-client";
  installSeams();
  setResolver(() => currentClientKey);
  verifierSpy.mockImplementation((_input, _now, window) =>
    decision({
      window: {
        durationMinutes: window.durationMinutes,
        settlementGraceMinutes: SETTLEMENT_GRACE_MINUTES,
      },
    }),
  );

  vi.resetModules();
  // Import and spy on the exact module instances the route will import after
  // the reset, so prototype spies observe the route's module-scope singletons.
  const repositoryModule = await import("../lib/session/repository");
  const chainModule = await import("../lib/capability/chain");
  const recoveryModule = await import("../lib/capability/recovery");
  createSessionSpy = vi.spyOn(
    repositoryModule.SessionRepository.prototype,
    "createSession",
  );
  issueInitialSpy = vi.spyOn(
    chainModule.CapabilityChain.prototype,
    "issueInitial",
  );
  issueCookieSpy = vi.spyOn(
    recoveryModule.RecoveryAuthority.prototype,
    "issueCookie",
  );
  route = await import("../app/api/sessions/route");
});

afterEach(() => {
  delete (globalThis as Record<string, unknown>)[HOOK_KEY];
  vi.useRealTimers();
});

describe("POST /api/sessions — successful creation", () => {
  it("returns 201 with a committed CreateSessionResponse, first capability and recovery cookie", async () => {
    const response = await post();
    const body = await readJson(response);
    const setCookie = response.headers.get("set-cookie");

    expect(response.status).toBe(201);
    expect(response.headers.get("cache-control")).toBe("no-store");
    expect(Object.keys(body).sort()).toEqual([...ALLOWLISTED_RESPONSE_FIELDS].sort());

    expect(body.schema_version).toBe("session.v1");
    expect(body.phase).toBe("admitted");
    expect(body.bounds).toEqual({ durationMinutes: 10, spendCapDollars: 3 });
    expect(typeof body.sessionId).toBe("string");
    expect(body.sessionId).toMatch(UUID_PATTERN);
    expect(body.capability).toMatch(TOKEN_PATTERN);
    expect(typeof body.capabilityExpiresAt).toBe("string");
    expect(new Date(body.capabilityExpiresAt as string).getTime()).toBeGreaterThan(NOW_MS);

    // The readiness block is the redacted allowlist, never the verifier result.
    const readiness = body.readiness as Record<string, unknown>;
    expect(Object.keys(readiness).sort()).toEqual(
      [...ALLOWLISTED_READINESS_FIELDS].sort(),
    );
    expect(readiness.decisionId).toMatch(UUID_PATTERN);
    expect(readiness.state).toBe("supported");
    expect(readiness.capturePermitted).toBe(true);
    expect(readiness.window).toEqual({
      durationMinutes: 10,
      settlementGraceMinutes: 5,
    });

    // Limits are exactly the committed LimitView field set.
    const limits = body.limits as Record<string, unknown>;
    expect(Object.keys(limits).sort()).toEqual([...ALLOWLISTED_LIMIT_FIELDS].sort());
    expect(limits).toEqual({
      elapsedSeconds: 0,
      durationSeconds: 600,
      trustedSpendDollars: "$0",
      spendCapDollars: "$3",
      inFlightAttributableDollars: "$0",
      warning: "none",
      cutoffReached: false,
    });

    // Exact session-bound recovery cookie attributes; value only in Set-Cookie.
    expect(setCookie).not.toBeNull();
    const cookieParts = (setCookie as string).split(";").map((part) => part.trim());
    const [cookiePair, ...attributes] = cookieParts;
    const cookieSeparator = cookiePair.indexOf("=");
    expect(cookiePair.slice(0, cookieSeparator)).toBe("recovery");
    const cookieValue = cookiePair.slice(cookieSeparator + 1);
    expect(cookieValue).toMatch(TOKEN_PATTERN);
    expect(attributes.sort()).toEqual(
      [
        "Secure",
        "HttpOnly",
        "SameSite=Strict",
        `Path=/api/sessions/${body.sessionId as string}`,
        "Max-Age=86400",
      ].sort(),
    );
    expect(JSON.stringify(body)).not.toContain(cookieValue);

    // Exactly the committed cascade of authorities was invoked, in order.
    expect(verifierSpy).toHaveBeenCalledTimes(1);
    const [verificationInput, verifiedAt, window] = verifierSpy.mock.calls[0];
    expect(verifiedAt).toBe(NOW_ISO);
    expect(window).toEqual({
      durationMinutes: 10,
      settlementGraceMinutes: SETTLEMENT_GRACE_MINUTES,
    });
    expect(verificationInput.providerFacts).toEqual(PROVIDER_FACT_RECORD);
    expect(verificationInput.trustedKeys).toEqual([]);
    expect(verificationInput.revocation).toEqual({ revokedAttestationIds: [] });

    expect(createSessionSpy).toHaveBeenCalledTimes(1);
    expect(createSessionSpy.mock.calls[0][0]).toEqual({
      bounds: { durationMinutes: 10, spendCapDollars: 3 },
    });

    expect(spendOptionsSpy).toHaveBeenCalledTimes(1);
    const spendOptions = spendOptionsSpy.mock.calls[0][0] as {
      sessionId: string;
      durationMinutes: number;
      spendCapDollars: number;
      startedAt: Date;
      tariffLookup: unknown;
    };
    expect(spendOptions.sessionId).toBe(body.sessionId);
    expect(spendOptions.durationMinutes).toBe(10);
    expect(spendOptions.spendCapDollars).toBe(3);
    expect(spendOptions.startedAt.getTime()).toBe(NOW_MS);
    expect(typeof spendOptions.tariffLookup).toBe("function");

    expect(issueInitialSpy).toHaveBeenCalledTimes(1);
    expect(issueInitialSpy.mock.calls[0][0]).toBe(body.sessionId);
    expect(issueInitialSpy.mock.calls[0][1]).toEqual({
      expiresAt: new Date(NOW_MS + 24 * 60 * 60 * 1000).toISOString(),
    });
    expect(issueCookieSpy).toHaveBeenCalledTimes(1);
    expect(issueCookieSpy.mock.calls[0][0]).toBe(body.sessionId);

    // The first capability is body-only: not in the cookie or a Location URL.
    expect(setCookie as string).not.toContain(body.capability as string);
    expect(response.headers.get("location")).toBeNull();
    expect(response.url).not.toContain(body.capability as string);
  });

  it.each([5, 10, 15] as const)(
    "invokes readiness for durationMinutes %i plus the five-minute settlement grace",
    async (durationMinutes) => {
      const response = await post({
        body: JSON.stringify(validBodyObject({ durationMinutes })),
      });
      const body = await readJson(response);

      expect(response.status).toBe(201);
      expect(verifierSpy.mock.calls[0][2]).toEqual({
        durationMinutes,
        settlementGraceMinutes: SETTLEMENT_GRACE_MINUTES,
      });
      expect(body.bounds).toEqual({ durationMinutes, spendCapDollars: 3 });
      expect((body.readiness as Record<string, unknown>).window).toEqual({
        durationMinutes,
        settlementGraceMinutes: SETTLEMENT_GRACE_MINUTES,
      });
      expect((body.limits as Record<string, unknown>).durationSeconds).toBe(
        durationMinutes * 60,
      );
    },
  );

  it.each([1, 2, 3, 4, 5] as const)(
    "reserves the exact selected dollar amount through C6 for spendCapDollars %i",
    async (spendCapDollars) => {
      const response = await post({
        body: JSON.stringify(validBodyObject({ spendCapDollars })),
      });
      const body = await readJson(response);

      expect(response.status).toBe(201);
      const spendOptions = spendOptionsSpy.mock.calls[0][0] as {
        spendCapDollars: number;
      };
      expect(spendOptions.spendCapDollars).toBe(spendCapDollars);
      const derived = spendLimitsSpy.mock.calls[0][0];
      expect(derived.reservationCents).toBe(spendCapDollars * 100);
      expect(derived.spendCapCents).toBe(spendCapDollars * 100);
      expect(derived.spendCapDollars).toBe(`$${spendCapDollars}`);
      expect((body.limits as Record<string, unknown>).spendCapDollars).toBe(
        `$${spendCapDollars}`,
      );
    },
  );

  it("copies C6's limit view verbatim instead of computing cents or dollar strings", async () => {
    spendLimitsOverride.current = fullLimitState({
      reservationCents: 500,
      spendCapCents: 500,
      spendCapDollars: "$5",
      durationSeconds: 900,
      trustedSpendDollars: "$1.25",
      inFlightAttributableDollars: "$0.50",
      warning: "spend",
    });

    const response = await post({
      body: JSON.stringify(
        validBodyObject({ durationMinutes: 15, spendCapDollars: 2 }),
      ),
    });
    const body = await readJson(response);

    expect(response.status).toBe(201);
    expect(body.limits).toEqual({
      elapsedSeconds: 0,
      durationSeconds: 900,
      trustedSpendDollars: "$1.25",
      spendCapDollars: "$5",
      inFlightAttributableDollars: "$0.50",
      warning: "spend",
      cutoffReached: false,
    });
  });

  it("accepts an application/json content type carrying parameters and omits presetId", async () => {
    const withoutPreset = validBodyObject();
    delete withoutPreset.presetId;
    const response = await post({
      contentType: "application/json; charset=utf-8",
      body: JSON.stringify(withoutPreset),
    });

    expect(response.status).toBe(201);
    expect(verifierSpy).toHaveBeenCalledTimes(1);
  });

  it("accepts a body of exactly 32,768 bytes", async () => {
    const response = await post({ body: paddedValidBody(32_768) });
    expect(response.status).toBe(201);
    expect(verifierSpy).toHaveBeenCalledTimes(1);
  });

  it("returns a distinct session id and first capability for each create", async () => {
    currentClientKey = "client-a";
    const first = await readJson(await post());
    currentClientKey = "client-b";
    const second = await readJson(await post());

    expect(first.sessionId).not.toBe(second.sessionId);
    expect(first.capability).not.toBe(second.capability);
    expect(createSessionSpy).toHaveBeenCalledTimes(2);
  });
});

describe("POST /api/sessions — malformed and oversized input", () => {
  const malformedCases: Array<{ label: string; spec: RequestSpec }> = [
    { label: "invalid JSON", spec: { body: "{not json" } },
    { label: "empty body", spec: { body: "" } },
    { label: "JSON null", spec: { body: "null" } },
    { label: "JSON array", spec: { body: "[]" } },
    { label: "JSON string scalar", spec: { body: '"session.v1"' } },
    { label: "JSON number scalar", spec: { body: "10" } },
    {
      label: "missing schema_version",
      spec: { body: JSON.stringify({ ...validBodyObject(), schema_version: undefined }) },
    },
    {
      label: "wrong schema_version",
      spec: { body: JSON.stringify(validBodyObject({ schema_version: "session.v2" })) },
    },
    {
      label: "unsupported duration 7",
      spec: { body: JSON.stringify(validBodyObject({ durationMinutes: 7 })) },
    },
    {
      label: "non-integer duration",
      spec: { body: JSON.stringify(validBodyObject({ durationMinutes: 5.5 })) },
    },
    {
      label: "string duration",
      spec: { body: JSON.stringify(validBodyObject({ durationMinutes: "10" })) },
    },
    {
      label: "unsupported spend cap 6",
      spec: { body: JSON.stringify(validBodyObject({ spendCapDollars: 6 })) },
    },
    {
      label: "negative spend cap",
      spec: { body: JSON.stringify(validBodyObject({ spendCapDollars: -1 })) },
    },
    {
      label: "string spend cap",
      spec: { body: JSON.stringify(validBodyObject({ spendCapDollars: "3" })) },
    },
    {
      label: "missing topic",
      spec: {
        body: (() => {
          const body = validBodyObject();
          delete body.topic;
          return JSON.stringify(body);
        })(),
      },
    },
    {
      label: "non-string topic",
      spec: { body: JSON.stringify(validBodyObject({ topic: 5 })) },
    },
    {
      label: "empty topic",
      spec: { body: JSON.stringify(validBodyObject({ topic: "   " })) },
    },
    {
      label: "non-string presetId",
      spec: { body: JSON.stringify(validBodyObject({ presetId: 7 })) },
    },
    {
      label: "empty presetId",
      spec: { body: JSON.stringify(validBodyObject({ presetId: "" })) },
    },
    {
      label: "missing sourceSelection",
      spec: {
        body: (() => {
          const body = validBodyObject();
          delete body.sourceSelection;
          return JSON.stringify(body);
        })(),
      },
    },
    {
      label: "non-object sourceSelection",
      spec: { body: JSON.stringify(validBodyObject({ sourceSelection: null })) },
    },
    {
      label: "sourceSelection extra key",
      spec: {
        body: JSON.stringify(
          validBodyObject({
            sourceSelection: { camera: true, screen: false, microphone: true },
          }),
        ),
      },
    },
    {
      label: "non-boolean sourceSelection field",
      spec: {
        body: JSON.stringify(
          validBodyObject({ sourceSelection: { camera: "yes", screen: false } }),
        ),
      },
    },
    {
      label: "unknown top-level field",
      spec: { body: JSON.stringify(validBodyObject({ extra: true })) },
    },
    { label: "missing content type", spec: { contentType: null } },
    { label: "text/plain content type", spec: { contentType: "text/plain" } },
    {
      label: "json-prefixed content type",
      spec: { contentType: "application/jsonx" },
    },
    {
      label: "body that is not valid UTF-8",
      spec: { body: new Uint8Array([0xff, 0xfe, 0x7b]) },
    },
    {
      label: "chunked body of 32,769 bytes",
      spec: { body: paddedValidBody(32_769) },
    },
    {
      label: "declared content-length over the 32,768-byte cap",
      spec: { body: VALID_BODY, headers: { "content-length": "32769" } },
    },
    {
      label: "non-numeric declared content-length",
      spec: { body: VALID_BODY, headers: { "content-length": "abc" } },
    },
  ];

  it.each(malformedCases)(
    "rejects $label with 400 MALFORMED_INPUT before any authority invocation",
    async ({ spec }) => {
      const response = await post(spec);

      expect(response.status).toBe(400);
      expect(response.headers.get("cache-control")).toBe("no-store");
      expect(response.headers.get("set-cookie")).toBeNull();
      expect(await response.json()).toEqual({
        error: { code: "MALFORMED_INPUT" },
      });
      expect(verifierSpy).not.toHaveBeenCalled();
      expect(createSessionSpy).not.toHaveBeenCalled();
      expect(spendOptionsSpy).not.toHaveBeenCalled();
      expect(spendLimitsSpy).not.toHaveBeenCalled();
      expect(issueInitialSpy).not.toHaveBeenCalled();
      expect(issueCookieSpy).not.toHaveBeenCalled();
    },
  );

  it("rejects an aborted body stream with 400 MALFORMED_INPUT before any authority invocation", async () => {
    const erroredBody = new ReadableStream<Uint8Array>({
      start(controller) {
        controller.enqueue(new TextEncoder().encode(VALID_BODY));
        controller.error(new Error("client aborted the request body"));
      },
    });
    const request = new Request(CREATE_URL, {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: erroredBody,
      duplex: "half",
    } as RequestInit);
    Object.defineProperty(request, "ip", { value: TEST_PEER });

    const response = await route.POST(request);

    expect(response.status).toBe(400);
    expect(await response.json()).toEqual({
      error: { code: "MALFORMED_INPUT" },
    });
    expect(verifierSpy).not.toHaveBeenCalled();
    expect(createSessionSpy).not.toHaveBeenCalled();
    expect(spendOptionsSpy).not.toHaveBeenCalled();
    expect(issueInitialSpy).not.toHaveBeenCalled();
    expect(issueCookieSpy).not.toHaveBeenCalled();
  });

  it("never echoes topic text or capability/cookie fields in a malformed error body", async () => {
    const response = await post({
      body: `{"schema_version":"session.v1","topic":"${TOPIC_SECRET}"`,
    });
    const body = await readJson(response);
    const serialized = JSON.stringify(body);

    expect(response.status).toBe(400);
    expect(body).toEqual({ error: { code: "MALFORMED_INPUT" } });
    expect(serialized).not.toContain(TOPIC_SECRET);
    expect(Object.keys(body)).toEqual(["error"]);
  });
});

describe("POST /api/sessions — readiness gate", () => {
  it("returns 409 READINESS_BLOCKED with a typed envelope and never a capability or cookie", async () => {
    const blockedReasons: ReadinessReason[] = ["EXPIRY_INSUFFICIENT", "REVOKED"];
    verifierSpy.mockReturnValue(
      decision({
        state: "blocked",
        capturePermitted: false,
        reasonCodes: blockedReasons,
      }),
    );

    const response = await post();
    const body = await readJson(response);
    const serialized = JSON.stringify(body);

    expect(response.status).toBe(409);
    expect(response.headers.get("cache-control")).toBe("no-store");
    expect(response.headers.get("set-cookie")).toBeNull();
    expect(body).toEqual({ error: { code: "READINESS_BLOCKED" } });
    expect(serialized).not.toContain("capability");
    expect(serialized).not.toContain(TOPIC_SECRET);
    expect(verifierSpy).toHaveBeenCalledTimes(1);
    expect(createSessionSpy).not.toHaveBeenCalled();
    expect(spendOptionsSpy).not.toHaveBeenCalled();
    expect(spendLimitsSpy).not.toHaveBeenCalled();
    expect(issueInitialSpy).not.toHaveBeenCalled();
    expect(issueCookieSpy).not.toHaveBeenCalled();
  });

  it("treats capturePermitted as opaque truth rather than recomputing from state", async () => {
    verifierSpy.mockReturnValue(
      decision({ state: "supported", capturePermitted: false }),
    );

    const response = await post();

    expect(response.status).toBe(409);
    expect(await response.json()).toEqual({
      error: { code: "READINESS_BLOCKED" },
    });
    expect(createSessionSpy).not.toHaveBeenCalled();
    expect(issueInitialSpy).not.toHaveBeenCalled();
    expect(issueCookieSpy).not.toHaveBeenCalled();
  });

  it("returns 500 READINESS_VERIFIER_FAILED without minting authority when the verifier throws", async () => {
    verifierSpy.mockImplementation(() => {
      throw new Error("verifier exploded");
    });

    const response = await post();
    const body = await readJson(response);

    expect(response.status).toBe(500);
    expect(body).toEqual({ error: { code: "READINESS_VERIFIER_FAILED" } });
    expect(JSON.stringify(body)).not.toContain("READINESS_BLOCKED");
    expect(createSessionSpy).not.toHaveBeenCalled();
    expect(spendOptionsSpy).not.toHaveBeenCalled();
    expect(issueInitialSpy).not.toHaveBeenCalled();
    expect(issueCookieSpy).not.toHaveBeenCalled();
  });

  it.each([
    { label: "null", value: null },
    { label: "a string", value: "supported" },
    { label: "an empty object", value: {} },
    {
      label: "an unknown state",
      value: { ...BASE_DECISION, state: "maybe" },
    },
    {
      label: "a non-boolean capturePermitted",
      value: { ...BASE_DECISION, capturePermitted: "true" },
    },
    {
      label: "a window different from the requested duration",
      value: {
        ...BASE_DECISION,
        window: { durationMinutes: 5, settlementGraceMinutes: 5 },
      },
    },
  ])(
    "returns 500 READINESS_VERIFIER_FAILED for a non-decision verifier result: $label",
    async ({ value }) => {
      verifierSpy.mockReturnValue(value);

      const response = await post();

      expect(response.status).toBe(500);
      expect(await response.json()).toEqual({
        error: { code: "READINESS_VERIFIER_FAILED" },
      });
      expect(createSessionSpy).not.toHaveBeenCalled();
      expect(spendOptionsSpy).not.toHaveBeenCalled();
      expect(issueInitialSpy).not.toHaveBeenCalled();
      expect(issueCookieSpy).not.toHaveBeenCalled();
    },
  );

  it("derives the verifier instant from the injected server clock, not client headers", async () => {
    const response = await post({
      headers: {
        date: "Thu, 01 Jan 1970 00:00:00 GMT",
        "x-request-time": "1999-01-01T00:00:00.000Z",
      },
    });

    expect(response.status).toBe(201);
    expect(verifierSpy.mock.calls[0][1]).toBe(NOW_ISO);

    currentNowMs = Date.UTC(2026, 11, 25, 12, 0, 17, 0);
    currentClientKey = "client-b";
    const second = await post();
    expect(second.status).toBe(201);
    expect(verifierSpy.mock.calls[1][1]).toBe("2026-12-25T12:00:17.000Z");
  });
});

describe("POST /api/sessions — create rate limiting (N-05)", () => {
  it("admits 6 creates per minute and rejects the 7th without invoking any authority", async () => {
    for (let index = 0; index < MAX_CREATES_PER_WINDOW; index += 1) {
      expect((await post()).status).toBe(201);
    }
    expect(verifierSpy).toHaveBeenCalledTimes(MAX_CREATES_PER_WINDOW);
    expect(createSessionSpy).toHaveBeenCalledTimes(MAX_CREATES_PER_WINDOW);

    const limited = await post();

    expect(limited.status).toBe(429);
    expect(limited.headers.get("cache-control")).toBe("no-store");
    expect(limited.headers.get("set-cookie")).toBeNull();
    expect(await limited.json()).toEqual({ error: { code: "RATE_LIMITED" } });
    expect(verifierSpy).toHaveBeenCalledTimes(MAX_CREATES_PER_WINDOW);
    expect(createSessionSpy).toHaveBeenCalledTimes(MAX_CREATES_PER_WINDOW);
    expect(spendOptionsSpy).toHaveBeenCalledTimes(MAX_CREATES_PER_WINDOW);
    expect(issueInitialSpy).toHaveBeenCalledTimes(MAX_CREATES_PER_WINDOW);
    expect(issueCookieSpy).toHaveBeenCalledTimes(MAX_CREATES_PER_WINDOW);
  });

  it("answers 429 before parsing for a limited caller", async () => {
    for (let index = 0; index < MAX_CREATES_PER_WINDOW; index += 1) {
      expect((await post()).status).toBe(201);
    }

    const limitedMalformed = await post({ body: "{not json" });

    expect(limitedMalformed.status).toBe(429);
    expect(await limitedMalformed.json()).toEqual({
      error: { code: "RATE_LIMITED" },
    });
    expect(verifierSpy).toHaveBeenCalledTimes(MAX_CREATES_PER_WINDOW);
  });

  it("keeps the window fixed until the injected clock passes the boundary, then restores admission", async () => {
    for (let index = 0; index < MAX_CREATES_PER_WINDOW; index += 1) {
      await post();
    }

    currentNowMs = NOW_MS + WINDOW_MS - 1;
    expect((await post()).status).toBe(429);
    expect(verifierSpy).toHaveBeenCalledTimes(MAX_CREATES_PER_WINDOW);

    currentNowMs = NOW_MS + WINDOW_MS;
    const afterWindow = await post();

    expect(afterWindow.status).toBe(201);
    expect(verifierSpy).toHaveBeenCalledTimes(MAX_CREATES_PER_WINDOW + 1);
  });

  it("honors the injected key resolver and keeps buckets per resolved key", async () => {
    for (let index = 0; index < MAX_CREATES_PER_WINDOW; index += 1) {
      const response = await post({ peer: `203.0.113.${100 + index}` });
      expect(response.status).toBe(201);
    }
    // A new socket peer does not escape the resolved-key bucket.
    const limited = await post({ peer: "203.0.113.200" });
    expect(limited.status).toBe(429);

    currentClientKey = "client-b";
    const otherClient = await post({ peer: "203.0.113.200" });
    expect(otherClient.status).toBe(201);
  });

  it("falls back to the socket peer when the resolver returns no deterministic key", async () => {
    setResolver(() => undefined);

    for (let index = 0; index < MAX_CREATES_PER_WINDOW; index += 1) {
      const response = await post({
        peer: TEST_PEER,
        headers: { "x-forwarded-for": `198.51.100.${index}` },
      });
      expect(response.status).toBe(201);
    }

    const limited = await post({
      peer: TEST_PEER,
      headers: { "x-forwarded-for": "198.51.100.200" },
    });
    expect(limited.status).toBe(429);
    expect(await limited.json()).toEqual({ error: { code: "RATE_LIMITED" } });

    const otherPeer = await post({
      peer: "203.0.113.11",
      headers: { "x-forwarded-for": "198.51.100.200" },
    });
    expect(otherPeer.status).toBe(201);
  });

  it("ignores untrusted X-Forwarded-For by default when no resolver is injected", async () => {
    setResolver(undefined);

    for (let index = 0; index < MAX_CREATES_PER_WINDOW; index += 1) {
      const response = await post({
        peer: TEST_PEER,
        headers: { "x-forwarded-for": `198.51.100.${index}` },
      });
      expect(response.status).toBe(201);
    }

    const spoofed = await post({
      peer: TEST_PEER,
      headers: { "x-forwarded-for": "198.51.100.250" },
    });
    expect(spoofed.status).toBe(429);
    expect(await spoofed.json()).toEqual({ error: { code: "RATE_LIMITED" } });

    const otherPeer = await post({
      peer: "203.0.113.12",
      headers: { "x-forwarded-for": "198.51.100.250" },
    });
    expect(otherPeer.status).toBe(201);
  });

  it("fails closed into one shared bucket when neither resolver nor socket peer yields a key", async () => {
    setResolver(() => null);

    for (let index = 0; index < MAX_CREATES_PER_WINDOW; index += 1) {
      const response = await post({
        peer: null,
        headers: { "x-forwarded-for": `192.0.2.${index}` },
      });
      expect(response.status).toBe(201);
    }

    const limited = await post({
      peer: null,
      headers: { "x-forwarded-for": "192.0.2.250" },
    });
    expect(limited.status).toBe(429);
    expect(await limited.json()).toEqual({ error: { code: "RATE_LIMITED" } });
    expect(verifierSpy).toHaveBeenCalledTimes(MAX_CREATES_PER_WINDOW);
  });

  it("keeps process-local state: a fresh module instance starts with an empty limiter", async () => {
    for (let index = 0; index < MAX_CREATES_PER_WINDOW; index += 1) {
      await post();
    }
    expect((await post()).status).toBe(429);

    vi.resetModules();
    const repositoryModule = await import("../lib/session/repository");
    const chainModule = await import("../lib/capability/chain");
    const recoveryModule = await import("../lib/capability/recovery");
    createSessionSpy = vi.spyOn(
      repositoryModule.SessionRepository.prototype,
      "createSession",
    );
    issueInitialSpy = vi.spyOn(
      chainModule.CapabilityChain.prototype,
      "issueInitial",
    );
    issueCookieSpy = vi.spyOn(
      recoveryModule.RecoveryAuthority.prototype,
      "issueCookie",
    );
    route = await import("../app/api/sessions/route");

    expect((await post()).status).toBe(201);
  });

  it("fails closed with RATE_LIMITED when the live-key cardinality bound is reached", async () => {
    for (let index = 0; index < 1_000; index += 1) {
      currentClientKey = `client-${index}`;
      const response = await post();
      expect(response.status).toBe(201);
    }
    expect(verifierSpy).toHaveBeenCalledTimes(1_000);

    currentClientKey = "client-over-bound";
    const unseenKey = await post();

    expect(unseenKey.status).toBe(429);
    expect(await unseenKey.json()).toEqual({ error: { code: "RATE_LIMITED" } });
    expect(verifierSpy).toHaveBeenCalledTimes(1_000);

    // An already-tracked key is still admitted inside its own budget.
    currentClientKey = "client-0";
    expect((await post()).status).toBe(201);
    expect(verifierSpy).toHaveBeenCalledTimes(1_001);
  });
});

describe("POST /api/sessions — redaction and side-channel hygiene", () => {
  it("drops verifier-supplied attestation, signature, authority and credential fields", async () => {
    const secrets = {
      attestationBody: { attestationId: "ATTESTATION_BODY_SECRET" },
      signature: { value: "SIGNATURE_SECRET" },
      providerAuthority: "PROVIDER_AUTHORITY_SECRET",
      apiKey: "API_KEY_SECRET",
      token: "TOKEN_SECRET",
      providerPosture: {
        summary: "redacted posture summary",
        authority: "NESTED_AUTHORITY_SECRET",
      },
    };
    verifierSpy.mockReturnValue(
      decision({ extra: secrets as Record<string, unknown> }),
    );

    const response = await post();
    const body = await readJson(response);
    const serialized = JSON.stringify(body);
    const keys = collectKeys(body);

    expect(response.status).toBe(201);
    expect(Object.keys(body.readiness as object).sort()).toEqual(
      [...ALLOWLISTED_READINESS_FIELDS].sort(),
    );
    expect((body.readiness as Record<string, unknown>).providerPosture).toEqual({
      summary: "redacted posture summary",
    });
    for (const forbiddenKey of [
      "attestationBody",
      "signature",
      "providerAuthority",
      "apiKey",
      "token",
      "authority",
    ]) {
      expect(keys.has(forbiddenKey)).toBe(false);
      expect(serialized).not.toContain(forbiddenKey);
    }
    for (const secret of [
      "ATTESTATION_BODY_SECRET",
      "SIGNATURE_SECRET",
      "PROVIDER_AUTHORITY_SECRET",
      "API_KEY_SECRET",
      "TOKEN_SECRET",
      "NESTED_AUTHORITY_SECRET",
    ]) {
      expect(serialized).not.toContain(secret);
    }
  });

  it("never logs or places capability, cookie, or topic text in logs, URLs, headers or body", async () => {
    const consoleSpies = [
      vi.spyOn(console, "log"),
      vi.spyOn(console, "info"),
      vi.spyOn(console, "warn"),
      vi.spyOn(console, "error"),
      vi.spyOn(console, "debug"),
      vi.spyOn(console, "trace"),
    ];
    const stdoutSpy = vi.spyOn(process.stdout, "write");
    const stderrSpy = vi.spyOn(process.stderr, "write");
    const fetchSpy = vi.spyOn(globalThis, "fetch");

    const response = await post();
    const body = await readJson(response);
    const setCookie = response.headers.get("set-cookie") as string;
    const cookieValue = setCookie.split(";")[0].split("=")[1];
    const capability = body.capability as string;
    const serialized = JSON.stringify(body);

    expect(response.status).toBe(201);
    expect(serialized).not.toContain(TOPIC_SECRET);
    expect(serialized).not.toContain(cookieValue);
    expect(setCookie).not.toContain(capability);
    expect(response.url).not.toContain(capability);
    expect(response.url).not.toContain(cookieValue);
    expect(response.url).not.toContain(TOPIC_SECRET);
    for (const headerValue of response.headers.values()) {
      expect(headerValue).not.toContain(capability);
      expect(headerValue).not.toContain(TOPIC_SECRET);
    }

    for (const spy of consoleSpies) expect(spy).not.toHaveBeenCalled();
    expect(stdoutSpy).not.toHaveBeenCalled();
    expect(stderrSpy).not.toHaveBeenCalled();
    expect(fetchSpy).not.toHaveBeenCalled();
  });

  it("never echoes the topic or any cookie value in a blocked error body", async () => {
    verifierSpy.mockReturnValue(
      decision({ state: "blocked", capturePermitted: false }),
    );

    const response = await post();
    const body = await readJson(response);
    const serialized = JSON.stringify(body);

    expect(response.status).toBe(409);
    expect(serialized).not.toContain(TOPIC_SECRET);
    expect(response.headers.get("set-cookie")).toBeNull();
    expect(response.url).not.toContain(TOPIC_SECRET);
  });
});
