/**
 * MAMBO-4752-08-RECOVERYSNAPSHOT — read-only recovery and snapshot route suite.
 *
 * Verified seams consumed by `app/api/sessions/[id]/recovery/route.ts` and
 * `app/api/sessions/[id]/snapshot/route.ts`:
 * - `lib/contracts/index.ts:143-168` `RecoveryView` / `SessionSnapshot`;
 *   `:248-277` committed `ErrorCode` vocabulary.
 * - `lib/capability/recovery.ts` `RecoveryAuthority.issueCookie`,
 *   `verifyRecoveryCookie`, `revokeCookie`; cookie name `recovery`.
 * - `lib/capability/chain.ts` `CapabilityChain.readHeadForRecovery`
 *   (non-consuming) and `consume`.
 * - `lib/session/repository.ts` `SessionRepository.getSession` /
 *   `simulateProcessLoss` / `transition`.
 * - `lib/session/runtime.ts` shared process-local C4/C5/recovery authorities
 *   and the route-local clock seam.
 * - `vitest.config.ts` already collects `tests/**`, so this suite runs through
 *   the registered `pnpm run test` command with no harness edit.
 *
 * Determinism and honesty: C4, C5, C6 and the recovery authority run for real;
 * only the C2 readiness verifier is faked for the cross-route create case.
 * No network, credentials, provider transport, or browser hardware is touched.
 */

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { MockInstance } from "vitest";

vi.mock("../lib/readiness/evaluateReadiness", async (importOriginal) => {
  const actual =
    await importOriginal<typeof import("../lib/readiness/evaluateReadiness")>();
  return {
    ...actual,
    evaluateReadiness: (
      ...args: Parameters<typeof actual.evaluateReadiness>
    ): ReturnType<typeof actual.evaluateReadiness> => {
      const [, now, window] = args;
      const nowMs = Date.parse(now);
      return {
        schema_version: "readiness.v1",
        state: "supported",
        capturePermitted: true,
        reasonCodes: ["READINESS_SUPPORTED"],
        evaluatedAt: now,
        validUntil: new Date(nowMs + 60 * 60 * 1000).toISOString(),
        window: {
          durationMinutes: window.durationMinutes,
          settlementGraceMinutes: window.settlementGraceMinutes,
        },
        binding: {
          org: "org_rehearsal",
          project: "project_4752",
          model: "gpt-realtime",
          transportContract: "server-owned-websocket.v1",
        },
        providerPosture: { summary: "integration readiness posture" },
        policyVersion: "provider-facts.v1",
      };
    },
  };
});

const NOW_MS = Date.UTC(2026, 11, 25, 12, 0, 0, 0);
const WINDOW_MS = 60_000;
const RECOVERY_LIMIT_PER_WINDOW = 10;
const SNAPSHOT_LIMIT_PER_WINDOW = 12;
const RATE_LIMIT_MAX_LIVE_KEYS = 1_000;
const RECOVERY_HOOK_KEY = "__MAMBO_4752_RECOVERY_TEST_SEAMS__";
const SNAPSHOT_HOOK_KEY = "__MAMBO_4752_SNAPSHOT_TEST_SEAMS__";
const CREATE_HOOK_KEY = "__MAMBO_4752_CREATE_SESSION_TEST_SEAMS__";
const TOPIC_SECRET = "PRIVATE_RECOVERY_SNAPSHOT_TOPIC";
const TOKEN_PATTERN = /^[A-Za-z0-9_-]{43}$/;

const ALLOWED_RECOVERY_FIELDS = [
  "allowedNextActions",
  "bounds",
  "chainEpoch",
  "expiresAt",
  "headCapability",
  "limits",
  "phase",
  "readinessState",
  "retryCount",
  "schema_version",
  "settlementState",
];

const ALLOWED_SNAPSHOT_FIELDS = [
  "allowedNextActions",
  "bounds",
  "chainEpoch",
  "expiresAt",
  "limits",
  "phase",
  "readinessState",
  "retryCount",
  "schema_version",
  "settlementState",
];

const ALLOWED_LIMIT_FIELDS = [
  "cutoffReached",
  "durationSeconds",
  "elapsedSeconds",
  "inFlightAttributableDollars",
  "spendCapDollars",
  "trustedSpendDollars",
  "warning",
];

type RuntimeModule = typeof import("../lib/session/runtime");
type ChainModule = typeof import("../lib/capability/chain");
type RecoveryRouteModule = typeof import("../app/api/sessions/[id]/recovery/route");
type SnapshotRouteModule = typeof import("../app/api/sessions/[id]/snapshot/route");
type CreateRouteModule = typeof import("../app/api/sessions/route");

let runtimeModule: RuntimeModule;
let chainModule: ChainModule;
let recoveryRoute: RecoveryRouteModule;
let snapshotRoute: SnapshotRouteModule;
let createRoute: CreateRouteModule;
let readHeadSpy: MockInstance;
let consumeSpy: MockInstance;

let currentNowMs = NOW_MS;

type Resolver = (sessionId: string, request: Request) => unknown;

let recoverySeams: {
  nowMs: () => number;
  resolveSessionKey?: Resolver;
};
let snapshotSeams: {
  nowMs: () => number;
  resolveSessionKey?: Resolver;
};

function installSeams(): void {
  recoverySeams = { nowMs: () => currentNowMs };
  snapshotSeams = { nowMs: () => currentNowMs };
  (globalThis as Record<string, unknown>)[RECOVERY_HOOK_KEY] = recoverySeams;
  (globalThis as Record<string, unknown>)[SNAPSHOT_HOOK_KEY] = snapshotSeams;
}

function setRecoveryResolver(resolver: Resolver | undefined): void {
  if (resolver === undefined) delete recoverySeams.resolveSessionKey;
  else recoverySeams.resolveSessionKey = resolver;
}

function setSnapshotResolver(resolver: Resolver | undefined): void {
  if (resolver === undefined) delete snapshotSeams.resolveSessionKey;
  else snapshotSeams.resolveSessionKey = resolver;
}

function setNow(nextMs: number): void {
  currentNowMs = nextMs;
}

function cookieHeader(value: string): string {
  return `recovery=${value}`;
}

type SeededSession = {
  readonly sessionId: string;
  readonly capability: string;
  readonly cookieValue: string;
  readonly expiresAt: string;
};

async function seedSession(
  options: {
    readonly durationMinutes?: 5 | 10 | 15;
    readonly spendCapDollars?: 1 | 2 | 3 | 4 | 5;
    readonly sessionExpiresAt?: string;
    readonly chainExpiresAt?: string;
  } = {},
): Promise<SeededSession> {
  const created = runtimeModule.sessionRepository.createSession({
    bounds: {
      durationMinutes: options.durationMinutes ?? 10,
      spendCapDollars: options.spendCapDollars ?? 3,
    },
    ...(options.sessionExpiresAt === undefined
      ? {}
      : { expiresAt: options.sessionExpiresAt }),
  });
  if (!created.ok) throw new Error(`seed create failed: ${created.error}`);
  const issued = runtimeModule.capabilityChain.issueInitial(
    created.session.sessionId,
    {
      expiresAt: options.chainExpiresAt ?? created.session.expiresAt,
    },
  );
  if (!issued.ok) throw new Error(`seed issue failed: ${issued.error}`);
  const cookie = await runtimeModule.recoveryAuthority.issueCookie(
    created.session.sessionId,
  );
  if (!cookie.ok) throw new Error(`seed cookie failed: ${cookie.error}`);
  return {
    sessionId: created.session.sessionId,
    capability: issued.capability,
    cookieValue: cookie.value,
    expiresAt: created.session.expiresAt,
  };
}

type CallOptions = {
  readonly cookie?: string | null;
  readonly headers?: Record<string, string>;
  readonly body?: string;
  readonly query?: string;
};

async function callRecovery(
  sessionId: string,
  options: CallOptions = {},
): Promise<Response> {
  const headers = new Headers(options.headers ?? {});
  if (options.cookie !== undefined && options.cookie !== null) {
    headers.set("cookie", options.cookie);
  }
  if (options.body !== undefined && !headers.has("content-type")) {
    headers.set("content-type", "application/json");
  }
  const url =
    `https://rehearsal.test/api/sessions/${encodeURIComponent(sessionId)}/recovery` +
    (options.query ?? "");
  const request = new Request(url, {
    method: "POST",
    headers,
    ...(options.body === undefined ? {} : { body: options.body }),
  });
  return recoveryRoute.POST(request, {
    params: Promise.resolve({ id: sessionId }),
  });
}

async function callSnapshot(
  sessionId: string,
  options: CallOptions = {},
): Promise<Response> {
  const headers = new Headers(options.headers ?? {});
  if (options.cookie !== undefined && options.cookie !== null) {
    headers.set("cookie", options.cookie);
  }
  const url =
    `https://rehearsal.test/api/sessions/${encodeURIComponent(sessionId)}/snapshot` +
    (options.query ?? "");
  const request = new Request(url, { method: "GET", headers });
  return snapshotRoute.GET(request, {
    params: Promise.resolve({ id: sessionId }),
  });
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

beforeEach(async () => {
  vi.restoreAllMocks();
  currentNowMs = NOW_MS;
  installSeams();
  delete (globalThis as Record<string, unknown>)[CREATE_HOOK_KEY];

  vi.resetModules();
  runtimeModule = await import("../lib/session/runtime");
  chainModule = await import("../lib/capability/chain");
  recoveryRoute = await import("../app/api/sessions/[id]/recovery/route");
  snapshotRoute = await import("../app/api/sessions/[id]/snapshot/route");
  createRoute = await import("../app/api/sessions/route");
  readHeadSpy = vi.spyOn(
    chainModule.CapabilityChain.prototype,
    "readHeadForRecovery",
  );
  consumeSpy = vi.spyOn(chainModule.CapabilityChain.prototype, "consume");
});

afterEach(() => {
  delete (globalThis as Record<string, unknown>)[RECOVERY_HOOK_KEY];
  delete (globalThis as Record<string, unknown>)[SNAPSHOT_HOOK_KEY];
  delete (globalThis as Record<string, unknown>)[CREATE_HOOK_KEY];
  vi.useRealTimers();
});

describe("POST /api/sessions/[id]/recovery — read-only recovery view", () => {
  it("returns 200 with the committed RecoveryView including headCapability and never mutates chain state", async () => {
    const seeded = await seedSession();
    const before = await runtimeModule.capabilityChain.readHeadForRecovery(
      seeded.sessionId,
    );
    readHeadSpy.mockClear();

    const response = await callRecovery(seeded.sessionId, {
      cookie: `theme=dark; ${cookieHeader(seeded.cookieValue)}; locale=en`,
    });
    const body = await readJson(response);

    expect(response.status).toBe(200);
    expect(response.headers.get("cache-control")).toBe("no-store");
    expect(response.headers.get("set-cookie")).toBeNull();
    expect(Object.keys(body).sort()).toEqual(
      [...ALLOWED_RECOVERY_FIELDS].sort(),
    );
    expect(body.schema_version).toBe("session.v1");
    expect(body.phase).toBe("admitted");
    expect(body.headCapability).toBe(seeded.capability);
    expect(body.chainEpoch).toBe(0);
    expect(body.bounds).toEqual({ durationMinutes: 10, spendCapDollars: 3 });
    expect(Object.keys(body.limits as object).sort()).toEqual(
      [...ALLOWED_LIMIT_FIELDS].sort(),
    );
    expect(body.limits).toEqual({
      elapsedSeconds: 0,
      durationSeconds: 600,
      trustedSpendDollars: "$0",
      spendCapDollars: "$3",
      inFlightAttributableDollars: "$0",
      warning: "none",
      cutoffReached: false,
    });
    expect(body.settlementState).toBe("none");
    expect(body.readinessState).toBe("supported");
    expect(body.retryCount).toBe(0);
    expect(body.expiresAt).toBe(seeded.expiresAt);
    expect(body.allowedNextActions).toEqual(["start", "end"]);

    expect(readHeadSpy).toHaveBeenCalledWith(seeded.sessionId);
    expect(consumeSpy).not.toHaveBeenCalled();

    const after = await runtimeModule.capabilityChain.readHeadForRecovery(
      seeded.sessionId,
    );
    expect(after).toEqual(before);
  });

  it("is idempotent across repeated reads and never consumes or rotates the head capability", async () => {
    const seeded = await seedSession();

    const firstResponse = await callRecovery(seeded.sessionId, {
      cookie: cookieHeader(seeded.cookieValue),
    });
    const first = await readJson(firstResponse);
    const secondResponse = await callRecovery(seeded.sessionId, {
      cookie: cookieHeader(seeded.cookieValue),
    });
    const second = await readJson(secondResponse);

    expect(firstResponse.status).toBe(200);
    expect(secondResponse.status).toBe(200);
    expect(second).toEqual(first);
    expect(second.headCapability).toBe(seeded.capability);
    expect(second.chainEpoch).toBe(0);
    expect(consumeSpy).not.toHaveBeenCalled();

    // The recovered head is still usable exactly once: if recovery had
    // consumed it, this consume would fail with CAPABILITY_CONSUMED.
    const consumed = await runtimeModule.capabilityChain.consume(
      seeded.sessionId,
      seeded.capability,
      () => ({ ok: true }),
    );
    expect(consumed.ok).toBe(true);
    if (!consumed.ok) throw new Error("expected consume success");

    const afterRotation = await readJson(
      await callRecovery(seeded.sessionId, {
        cookie: cookieHeader(seeded.cookieValue),
      }),
    );
    expect(afterRotation.headCapability).toBe(consumed.successor);
    expect(afterRotation.chainEpoch).toBe(1);
  });

  it("reports headCapability null on terminal unsettled and expired phases", async () => {
    const unsettled = await seedSession();
    for (const action of ["end", "provider_stop_confirmed", "unsettle"]) {
      const outcome = runtimeModule.sessionRepository.transition(
        unsettled.sessionId,
        action as Parameters<
          typeof runtimeModule.sessionRepository.transition
        >[1],
      );
      if (!outcome.ok) throw new Error(`transition ${action} failed`);
    }

    const unsettledBody = await readJson(
      await callRecovery(unsettled.sessionId, {
        cookie: cookieHeader(unsettled.cookieValue),
      }),
    );
    expect(unsettledBody.phase).toBe("unsettled");
    expect(unsettledBody.headCapability).toBeNull();
    expect(unsettledBody.allowedNextActions).toEqual([]);

    const expired = await seedSession();
    const expire = runtimeModule.sessionRepository.transition(
      expired.sessionId,
      "expire",
    );
    if (!expire.ok) throw new Error("expire transition failed");

    const expiredBody = await readJson(
      await callRecovery(expired.sessionId, {
        cookie: cookieHeader(expired.cookieValue),
      }),
    );
    expect(expiredBody.phase).toBe("expired");
    expect(expiredBody.headCapability).toBeNull();
    expect(expiredBody.allowedNextActions).toEqual([]);
  });

  it("rejects malformed recovery input but never treats a submitted capability as a fallback", async () => {
    const seeded = await seedSession();
    const response = await callRecovery(seeded.sessionId, {
      cookie: cookieHeader(seeded.cookieValue),
      body: JSON.stringify({ capability: seeded.capability }),
    });
    const body = await readJson(response);

    expect(response.status).toBe(400);
    expect(body).toEqual({ error: { code: "MALFORMED_INPUT" } });
    expect(JSON.stringify(body)).not.toContain(seeded.capability);
    expect(consumeSpy).not.toHaveBeenCalled();

    // The head was not consumed or rotated by the malformed capability input.
    const head = await runtimeModule.capabilityChain.readHeadForRecovery(
      seeded.sessionId,
    );
    if (!head.ok) throw new Error("expected head");
    expect(head.headCapability).toBe(seeded.capability);

    const malformedJson = await callRecovery(seeded.sessionId, {
      cookie: cookieHeader(seeded.cookieValue),
      body: "{not json",
    });
    expect(malformedJson.status).toBe(400);
    expect(await malformedJson.json()).toEqual({
      error: { code: "MALFORMED_INPUT" },
    });

    const oversized = await callRecovery(seeded.sessionId, {
      cookie: cookieHeader(seeded.cookieValue),
      body: JSON.stringify({ padding: "x".repeat(40_000) }),
    });
    expect(oversized.status).toBe(400);
    expect(await oversized.json()).toEqual({
      error: { code: "MALFORMED_INPUT" },
    });
  });
});

describe("GET /api/sessions/[id]/snapshot — head capability omitted", () => {
  it("returns 200 with the committed SessionSnapshot whose headCapability property is absent", async () => {
    const seeded = await seedSession();
    const response = await callSnapshot(seeded.sessionId, {
      cookie: `other=value; ${cookieHeader(seeded.cookieValue)}`,
    });
    const body = await readJson(response);

    expect(response.status).toBe(200);
    expect(response.headers.get("cache-control")).toBe("no-store");
    expect(response.headers.get("set-cookie")).toBeNull();
    expect(Object.keys(body).sort()).toEqual(
      [...ALLOWED_SNAPSHOT_FIELDS].sort(),
    );
    expect(Object.prototype.hasOwnProperty.call(body, "headCapability")).toBe(
      false,
    );
    expect(collectKeys(body).has("headCapability")).toBe(false);
    const serialized = JSON.stringify(body);
    expect(serialized).not.toContain("headCapability");
    expect(serialized).not.toContain(seeded.capability);
    expect(body.schema_version).toBe("session.v1");
    expect(body.phase).toBe("admitted");
    expect(body.chainEpoch).toBe(0);
    expect(body.bounds).toEqual({ durationMinutes: 10, spendCapDollars: 3 });
    expect(body.limits).toEqual({
      elapsedSeconds: 0,
      durationSeconds: 600,
      trustedSpendDollars: "$0",
      spendCapDollars: "$3",
      inFlightAttributableDollars: "$0",
      warning: "none",
      cutoffReached: false,
    });
    expect(body.settlementState).toBe("none");
    expect(body.readinessState).toBe("supported");
    expect(body.retryCount).toBe(0);
    expect(body.expiresAt).toBe(seeded.expiresAt);
    expect(body.allowedNextActions).toEqual(["start", "end"]);
    expect(readHeadSpy).toHaveBeenCalledWith(seeded.sessionId);
    expect(consumeSpy).not.toHaveBeenCalled();

    const second = await readJson(
      await callSnapshot(seeded.sessionId, {
        cookie: cookieHeader(seeded.cookieValue),
      }),
    );
    expect(second).toEqual(body);
  });

  it("keeps omitting headCapability after a chain rotation and never consumes the head", async () => {
    const seeded = await seedSession();
    const consumed = await runtimeModule.capabilityChain.consume(
      seeded.sessionId,
      seeded.capability,
      () => ({ ok: true }),
    );
    if (!consumed.ok) throw new Error("expected consume success");

    const response = await callSnapshot(seeded.sessionId, {
      cookie: cookieHeader(seeded.cookieValue),
    });
    const body = await readJson(response);

    expect(response.status).toBe(200);
    expect(Object.prototype.hasOwnProperty.call(body, "headCapability")).toBe(
      false,
    );
    expect(JSON.stringify(body)).not.toContain(consumed.successor);
    expect(body.chainEpoch).toBe(1);
    expect(body.phase).toBe("admitted");
    expect(consumeSpy).toHaveBeenCalledTimes(1);

    // A snapshot read is non-consuming: the rotated head still works.
    const rec = await runtimeModule.capabilityChain.readHeadForRecovery(
      seeded.sessionId,
    );
    if (!rec.ok) throw new Error("expected head");
    expect(rec.headCapability).toBe(consumed.successor);
  });

  it("ignores a query-string capability and returns no capability material", async () => {
    const seeded = await seedSession();
    const queryCapability = "B".repeat(43);
    const response = await callSnapshot(seeded.sessionId, {
      cookie: cookieHeader(seeded.cookieValue),
      query: `?capability=${queryCapability}`,
    });
    const body = await readJson(response);

    expect(response.status).toBe(200);
    expect(JSON.stringify(body)).not.toContain(queryCapability);
    expect(JSON.stringify(body)).not.toContain(seeded.capability);
  });
});

describe("read-only cookie authentication failures", () => {
  it("returns 401 RECOVERY_AUTH_INVALID for a missing cookie on both endpoints with no extra body content", async () => {
    const seeded = await seedSession();

    const recovery = await callRecovery(seeded.sessionId);
    const recoveryBody = await readJson(recovery);
    expect(recovery.status).toBe(401);
    expect(recovery.headers.get("cache-control")).toBe("no-store");
    expect(recovery.headers.get("set-cookie")).toBeNull();
    expect(recoveryBody).toEqual({
      error: { code: "RECOVERY_AUTH_INVALID" },
    });

    const snapshot = await callSnapshot(seeded.sessionId);
    const snapshotBody = await readJson(snapshot);
    expect(snapshot.status).toBe(401);
    expect(snapshot.headers.get("cache-control")).toBe("no-store");
    expect(snapshot.headers.get("set-cookie")).toBeNull();
    expect(snapshotBody).toEqual({
      error: { code: "RECOVERY_AUTH_INVALID" },
    });
  });

  it("returns 401 for malformed, wrong, duplicate, and cross-session cookies on both endpoints", async () => {
    const sessionA = await seedSession();
    const sessionB = await seedSession();
    const wrongWellFormed = "C".repeat(43);

    const invalidCookieHeaders = [
      "recovery=",
      "recovery=short",
      cookieHeader(wrongWellFormed),
      `recovery=${sessionA.cookieValue}; recovery=${wrongWellFormed}`,
      cookieHeader(sessionB.cookieValue),
      "not-a-cookie-pair",
    ];

    for (const cookie of invalidCookieHeaders) {
      const recovery = await callRecovery(sessionA.sessionId, { cookie });
      expect(recovery.status).toBe(401);
      expect(await recovery.json()).toEqual({
        error: { code: "RECOVERY_AUTH_INVALID" },
      });
    }

    // Snapshot has its own fresh 12/min bucket; these six are within budget.
    for (const cookie of invalidCookieHeaders) {
      const snapshot = await callSnapshot(sessionA.sessionId, { cookie });
      expect(snapshot.status).toBe(401);
      expect(await snapshot.json()).toEqual({
        error: { code: "RECOVERY_AUTH_INVALID" },
      });
    }

    // The wrong/cross-session cookie values are never echoed.
    const echoed = await callRecovery(sessionA.sessionId, {
      cookie: cookieHeader(sessionB.cookieValue),
    });
    const echoedText = JSON.stringify(await readJson(echoed));
    expect(echoedText).not.toContain(sessionB.cookieValue);
    expect(echoedText).not.toContain(sessionA.capability);
  });

  it("rejects a revoked recovery cookie", async () => {
    const seeded = await seedSession();
    const revoked = runtimeModule.recoveryAuthority.revokeCookie(
      seeded.sessionId,
    );
    if (!revoked.ok) throw new Error("expected revoke success");

    const recovery = await callRecovery(seeded.sessionId, {
      cookie: cookieHeader(seeded.cookieValue),
    });
    expect(recovery.status).toBe(401);
    expect(await recovery.json()).toEqual({
      error: { code: "RECOVERY_AUTH_INVALID" },
    });
  });

  it("rejects malformed session ids with 400 MALFORMED_INPUT", async () => {
    const badIds: Array<string | undefined> = [
      undefined,
      "",
      ".",
      "..",
      "has space",
      "a/b",
      "x".repeat(129),
    ];

    for (const id of badIds) {
      const recovery = await recoveryRoute.POST(
        new Request("https://rehearsal.test/api/sessions/bad/recovery", {
          method: "POST",
          headers: { cookie: cookieHeader("C".repeat(43)) },
        }),
        { params: Promise.resolve({ id }) },
      );
      expect(recovery.status).toBe(400);
      expect(await recovery.json()).toEqual({
        error: { code: "MALFORMED_INPUT" },
      });

      const snapshot = await snapshotRoute.GET(
        new Request("https://rehearsal.test/api/sessions/bad/snapshot", {
          method: "GET",
          headers: { cookie: cookieHeader("C".repeat(43)) },
        }),
        { params: Promise.resolve({ id }) },
      );
      expect(snapshot.status).toBe(400);
      expect(await snapshot.json()).toEqual({
        error: { code: "MALFORMED_INPUT" },
      });
    }

    const rejectingParams = await recoveryRoute.POST(
      new Request("https://rehearsal.test/api/sessions/bad/recovery", {
        method: "POST",
      }),
      { params: Promise.reject(new Error("params unavailable")) },
    );
    expect(rejectingParams.status).toBe(400);
    expect(await rejectingParams.json()).toEqual({
      error: { code: "MALFORMED_INPUT" },
    });
  });
});

describe("session authority error mapping", () => {
  it("returns 404 SESSION_NOT_FOUND for an unknown session with a valid session-bound cookie", async () => {
    const sessionId = "chain-only-session";
    const issued = runtimeModule.capabilityChain.issueInitial(sessionId, {
      expiresAt: new Date(NOW_MS + 60 * 60 * 1000).toISOString(),
    });
    if (!issued.ok) throw new Error("expected chain seed");
    const cookie = await runtimeModule.recoveryAuthority.issueCookie(sessionId);
    if (!cookie.ok) throw new Error("expected cookie seed");

    const recovery = await callRecovery(sessionId, {
      cookie: cookieHeader(cookie.value),
    });
    expect(recovery.status).toBe(404);
    expect(await recovery.json()).toEqual({
      error: { code: "SESSION_NOT_FOUND" },
    });

    const snapshot = await callSnapshot(sessionId, {
      cookie: cookieHeader(cookie.value),
    });
    expect(snapshot.status).toBe(404);
    expect(await snapshot.json()).toEqual({
      error: { code: "SESSION_NOT_FOUND" },
    });
  });

  it("returns 410 SESSION_LOST after process loss on both endpoints", async () => {
    const seeded = await seedSession();
    const epoch = runtimeModule.sessionRepository.simulateProcessLoss();
    expect(epoch).toBe(1);

    const recovery = await callRecovery(seeded.sessionId, {
      cookie: cookieHeader(seeded.cookieValue),
    });
    expect(recovery.status).toBe(410);
    expect(await recovery.json()).toEqual({
      error: { code: "SESSION_LOST" },
    });

    const snapshot = await callSnapshot(seeded.sessionId, {
      cookie: cookieHeader(seeded.cookieValue),
    });
    expect(snapshot.status).toBe(410);
    expect(await snapshot.json()).toEqual({
      error: { code: "SESSION_LOST" },
    });
  });

  it("returns 410 SESSION_EXPIRED when the session expires while the recovery cookie is still valid", async () => {
    const seeded = await seedSession({
      sessionExpiresAt: new Date(NOW_MS + 1_000).toISOString(),
      chainExpiresAt: new Date(NOW_MS + 60_000).toISOString(),
    });
    setNow(NOW_MS + 2_000);

    const recovery = await callRecovery(seeded.sessionId, {
      cookie: cookieHeader(seeded.cookieValue),
    });
    expect(recovery.status).toBe(410);
    expect(await recovery.json()).toEqual({
      error: { code: "SESSION_EXPIRED" },
    });

    const snapshot = await callSnapshot(seeded.sessionId, {
      cookie: cookieHeader(seeded.cookieValue),
    });
    expect(snapshot.status).toBe(410);
    expect(await snapshot.json()).toEqual({
      error: { code: "SESSION_EXPIRED" },
    });
  });
});

describe("rate limiting", () => {
  it("keeps separate route-local fixed-window buckets at 10/min recovery and 12/min snapshot", async () => {
    const seeded = await seedSession();
    const cookie = cookieHeader(seeded.cookieValue);

    for (let index = 0; index < RECOVERY_LIMIT_PER_WINDOW; index += 1) {
      expect((await callRecovery(seeded.sessionId, { cookie })).status).toBe(200);
    }
    const recoveryLimited = await callRecovery(seeded.sessionId, { cookie });
    expect(recoveryLimited.status).toBe(429);
    expect(await recoveryLimited.json()).toEqual({
      error: { code: "RECOVERY_RATE_LIMITED" },
    });

    // Exhausting recovery did not consume snapshot's distinct bucket.
    for (let index = 0; index < SNAPSHOT_LIMIT_PER_WINDOW; index += 1) {
      expect((await callSnapshot(seeded.sessionId, { cookie })).status).toBe(200);
    }
    const snapshotLimited = await callSnapshot(seeded.sessionId, { cookie });
    expect(snapshotLimited.status).toBe(429);
    expect(await snapshotLimited.json()).toEqual({
      error: { code: "RECOVERY_RATE_LIMITED" },
    });

    // Advancing the injected clock past the fixed window restores admission.
    setNow(NOW_MS + WINDOW_MS);
    expect((await callRecovery(seeded.sessionId, { cookie })).status).toBe(200);
    expect((await callSnapshot(seeded.sessionId, { cookie })).status).toBe(200);
  });

  it("counts auth failures against the route-local bucket and applies the limiter before auth", async () => {
    const seeded = await seedSession();
    for (let index = 0; index < RECOVERY_LIMIT_PER_WINDOW; index += 1) {
      const response = await callRecovery(seeded.sessionId);
      expect(response.status).toBe(401);
      expect(await response.json()).toEqual({
        error: { code: "RECOVERY_AUTH_INVALID" },
      });
    }
    const recoveryLimited = await callRecovery(seeded.sessionId);
    expect(recoveryLimited.status).toBe(429);
    expect(await recoveryLimited.json()).toEqual({
      error: { code: "RECOVERY_RATE_LIMITED" },
    });

    for (let index = 0; index < SNAPSHOT_LIMIT_PER_WINDOW; index += 1) {
      const response = await callSnapshot(seeded.sessionId);
      expect(response.status).toBe(401);
      expect(await response.json()).toEqual({
        error: { code: "RECOVERY_AUTH_INVALID" },
      });
    }
    const snapshotLimited = await callSnapshot(seeded.sessionId);
    expect(snapshotLimited.status).toBe(429);
    expect(await snapshotLimited.json()).toEqual({
      error: { code: "RECOVERY_RATE_LIMITED" },
    });
  });

  it("isolates per-session buckets and ignores client-controlled headers such as X-Forwarded-For", async () => {
    const sessionA = await seedSession();
    const sessionB = await seedSession();
    const cookie = cookieHeader(sessionA.cookieValue);

    for (let index = 0; index < RECOVERY_LIMIT_PER_WINDOW; index += 1) {
      const response = await callRecovery(sessionA.sessionId, {
        cookie,
        headers: { "x-forwarded-for": `198.51.100.${index}` },
      });
      expect(response.status).toBe(200);
    }
    const spoofed = await callRecovery(sessionA.sessionId, {
      cookie,
      headers: { "x-forwarded-for": "198.51.100.250" },
    });
    expect(spoofed.status).toBe(429);

    const otherSession = await callRecovery(sessionB.sessionId, {
      cookie: cookieHeader(sessionB.cookieValue),
    });
    expect(otherSession.status).toBe(200);
  });

  it("honors an injected deterministic key resolver and falls back to the session id", async () => {
    const sessionA = await seedSession();
    const sessionB = await seedSession();
    setRecoveryResolver(() => "shared-deterministic-key");

    for (let index = 0; index < RECOVERY_LIMIT_PER_WINDOW; index += 1) {
      expect((await callRecovery(sessionA.sessionId)).status).toBe(401);
    }
    const sharedLimited = await callRecovery(sessionB.sessionId);
    expect(sharedLimited.status).toBe(429);
    expect(await sharedLimited.json()).toEqual({
      error: { code: "RECOVERY_RATE_LIMITED" },
    });

    setRecoveryResolver(() => {
      throw new Error("resolver unavailable");
    });
    setNow(NOW_MS + WINDOW_MS);
    for (let index = 0; index < RECOVERY_LIMIT_PER_WINDOW; index += 1) {
      expect((await callRecovery(sessionA.sessionId)).status).toBe(401);
    }
    expect((await callRecovery(sessionA.sessionId)).status).toBe(429);
    // Fallback keys on the validated session id, so session B is isolated.
    expect((await callRecovery(sessionB.sessionId)).status).toBe(401);
  });

  it("applies the snapshot key resolver to snapshot's own bucket", async () => {
    const sessionA = await seedSession();
    const sessionB = await seedSession();
    setSnapshotResolver(() => "shared-snapshot-key");

    for (let index = 0; index < SNAPSHOT_LIMIT_PER_WINDOW; index += 1) {
      expect((await callSnapshot(sessionA.sessionId)).status).toBe(401);
    }
    const limited = await callSnapshot(sessionB.sessionId);
    expect(limited.status).toBe(429);
    expect(await limited.json()).toEqual({
      error: { code: "RECOVERY_RATE_LIMITED" },
    });

    // Recovery's own resolver/bucket is untouched by snapshot's exhaustion.
    expect(
      (
        await callRecovery(sessionA.sessionId, {
          cookie: cookieHeader(sessionA.cookieValue),
        })
      ).status,
    ).toBe(200);
  });

  it("fails closed with 429 when the live-key cardinality bound is reached", async () => {
    const seeded = await seedSession();
    let counter = 0;
    setRecoveryResolver(() => `key-${counter++}`);
    for (let index = 0; index < RATE_LIMIT_MAX_LIVE_KEYS; index += 1) {
      expect((await callRecovery(seeded.sessionId)).status).toBe(401);
    }
    const unseen = await callRecovery(seeded.sessionId);
    expect(unseen.status).toBe(429);
    expect(await unseen.json()).toEqual({
      error: { code: "RECOVERY_RATE_LIMITED" },
    });

    setRecoveryResolver(() => "key-0");
    expect((await callRecovery(seeded.sessionId)).status).toBe(401);
  });

  it("keeps process-local rate-limit state: a fresh module instance starts with an empty limiter", async () => {
    const seeded = await seedSession();
    for (let index = 0; index < RECOVERY_LIMIT_PER_WINDOW; index += 1) {
      expect((await callRecovery(seeded.sessionId)).status).toBe(401);
    }
    expect((await callRecovery(seeded.sessionId)).status).toBe(429);

    vi.resetModules();
    runtimeModule = await import("../lib/session/runtime");
    chainModule = await import("../lib/capability/chain");
      recoveryRoute = await import("../app/api/sessions/[id]/recovery/route");
    snapshotRoute = await import("../app/api/sessions/[id]/snapshot/route");
    readHeadSpy = vi.spyOn(
      chainModule.CapabilityChain.prototype,
      "readHeadForRecovery",
    );
    consumeSpy = vi.spyOn(chainModule.CapabilityChain.prototype, "consume");
    const fresh = await seedSession();
    expect(
      (
        await callRecovery(fresh.sessionId, {
          cookie: cookieHeader(fresh.cookieValue),
        })
      ).status,
    ).toBe(200);
  });
});

describe("redaction and side-channel hygiene", () => {
  it("never leaks capability values, recovery cookie values, or topic text in error responses or logs", async () => {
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

    (globalThis as Record<string, unknown>)[CREATE_HOOK_KEY] = {
      nowMs: () => currentNowMs,
      resolveClientKey: () => "recovery-snapshot-client",
    };
    const createResponse = await createRoute.POST(
      new Request("https://rehearsal.test/api/sessions", {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({
          schema_version: "session.v1",
          durationMinutes: 10,
          spendCapDollars: 3,
          topic: TOPIC_SECRET,
          sourceSelection: { camera: true, screen: false },
        }),
      }),
    );
    const created = await readJson(createResponse);
    expect(createResponse.status).toBe(201);
    const sessionId = created.sessionId as string;
    const capability = created.capability as string;
    const setCookie = createResponse.headers.get("set-cookie") as string;
    const cookieValue = setCookie.split(";")[0].slice("recovery=".length);
    expect(cookieValue).toMatch(TOKEN_PATTERN);

    const validRecovery = await callRecovery(sessionId, {
      cookie: cookieHeader(cookieValue),
    });
    const recoveryBody = await readJson(validRecovery);
    expect(validRecovery.status).toBe(200);
    expect(recoveryBody.headCapability).toBe(capability);
    expect(JSON.stringify(recoveryBody)).not.toContain(cookieValue);
    expect(JSON.stringify(recoveryBody)).not.toContain(TOPIC_SECRET);
    for (const headerValue of validRecovery.headers.values()) {
      expect(headerValue).not.toContain(cookieValue);
      expect(headerValue).not.toContain(capability);
      expect(headerValue).not.toContain(TOPIC_SECRET);
    }

    const validSnapshot = await callSnapshot(sessionId, {
      cookie: cookieHeader(cookieValue),
    });
    const snapshotText = JSON.stringify(await readJson(validSnapshot));
    expect(validSnapshot.status).toBe(200);
    expect(snapshotText).not.toContain(capability);
    expect(snapshotText).not.toContain(cookieValue);
    expect(snapshotText).not.toContain(TOPIC_SECRET);

    const invalidRecovery = await callRecovery(sessionId, {
      cookie: cookieHeader("D".repeat(43)),
    });
    const invalidRecoveryText = JSON.stringify(await readJson(invalidRecovery));
    expect(invalidRecovery.status).toBe(401);
    expect(invalidRecoveryText).not.toContain(capability);
    expect(invalidRecoveryText).not.toContain(cookieValue);
    expect(invalidRecoveryText).not.toContain(TOPIC_SECRET);
    for (const headerValue of invalidRecovery.headers.values()) {
      expect(headerValue).not.toContain(capability);
      expect(headerValue).not.toContain(cookieValue);
      expect(headerValue).not.toContain(TOPIC_SECRET);
    }

    const invalidSnapshot = await callSnapshot(sessionId, {
      cookie: cookieHeader("E".repeat(43)),
    });
    const invalidSnapshotText = JSON.stringify(await readJson(invalidSnapshot));
    expect(invalidSnapshot.status).toBe(401);
    expect(invalidSnapshotText).not.toContain(capability);
    expect(invalidSnapshotText).not.toContain(cookieValue);
    expect(invalidSnapshotText).not.toContain(TOPIC_SECRET);

    for (const spy of consoleSpies) expect(spy).not.toHaveBeenCalled();
    expect(stdoutSpy).not.toHaveBeenCalled();
    expect(stderrSpy).not.toHaveBeenCalled();
    expect(fetchSpy).not.toHaveBeenCalled();
  });
});

describe("cross-route shared recovery authority", () => {
  it("reads a session created by POST /api/sessions with the recovery cookie it issued", async () => {
    (globalThis as Record<string, unknown>)[CREATE_HOOK_KEY] = {
      nowMs: () => currentNowMs,
      resolveClientKey: () => "integration-client",
    };
    const createResponse = await createRoute.POST(
      new Request("https://rehearsal.test/api/sessions", {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({
          schema_version: "session.v1",
          durationMinutes: 10,
          spendCapDollars: 3,
          topic: "integration rehearsal topic",
          sourceSelection: { camera: true, screen: false },
        }),
      }),
    );
    const created = await readJson(createResponse);
    expect(createResponse.status).toBe(201);
    const sessionId = created.sessionId as string;
    const capability = created.capability as string;
    const setCookie = createResponse.headers.get("set-cookie") as string;
    const cookieValue = setCookie.split(";")[0].slice("recovery=".length);

    const recovery = await callRecovery(sessionId, {
      cookie: cookieHeader(cookieValue),
    });
    const recoveryBody = await readJson(recovery);
    expect(recovery.status).toBe(200);
    expect(recoveryBody.phase).toBe("admitted");
    expect(recoveryBody.headCapability).toBe(capability);
    expect(recoveryBody.bounds).toEqual({
      durationMinutes: 10,
      spendCapDollars: 3,
    });
    expect(recoveryBody.allowedNextActions).toEqual(["start", "end"]);

    const snapshot = await callSnapshot(sessionId, {
      cookie: cookieHeader(cookieValue),
    });
    const snapshotBody = await readJson(snapshot);
    expect(snapshot.status).toBe(200);
    expect(Object.prototype.hasOwnProperty.call(snapshotBody, "headCapability")).toBe(
      false,
    );
    expect(JSON.stringify(snapshotBody)).not.toContain(capability);
  });
});
