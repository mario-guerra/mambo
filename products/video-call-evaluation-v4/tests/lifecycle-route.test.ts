/**
 * MAMBO-4752-08-LIFECYCLE — atomic lifecycle mutation route suite.
 *
 * Verified seams consumed by `app/api/sessions/[id]/lifecycle/route.ts`:
 * - `lib/contracts/index.ts:77-101` `LifecycleAction`,
 *   `LifecycleMutationRequest`, `LifecycleMutationResponse`; `:248-277`
 *   committed `ErrorCode` vocabulary (no shared HTTP mapping).
 * - `lib/session/lifecycle.ts:275` authoritative transition table and
 *   `:385` pure transition fold; `lib/session/repository.ts:263`
 *   `SessionRepository.transition` / `:237` `getSession` / `:146`
 *   `simulateProcessLoss`.
 * - `lib/capability/chain.ts:283` `issueInitial`, `:357` `consume`, `:380`
 *   `supersedeHead`, `:393` `revokeSession`, `:406` `readHeadForRecovery`.
 * - `lib/spend/authority.ts:337` `SpendAuthority`; `:519` `deriveLimits`.
 * - `lib/session/runtime.ts` shared process-local C4/C5 authorities used by
 *   both `POST /api/sessions` and the lifecycle route; its server clock honors
 *   the route-local `globalThis.__MAMBO_4752_LIFECYCLE_TEST_SEAMS__` hook.
 * - `vitest.config.ts:19` already collects `tests/**`, so this suite runs
 *   through the registered `pnpm run test` command with no harness edit.
 *
 * Determinism and honesty: C4, C5, and C6 run for real; only the C2 readiness
 * verifier is faked for the cross-route integration case. No network,
 * credentials, provider transport, or browser hardware is touched.
 */

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { MockInstance } from "vitest";

import type { LifecycleAction } from "../lib/contracts";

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
const LIFECYCLE_LIMIT_PER_WINDOW = 30;
const RATE_LIMIT_MAX_LIVE_KEYS = 1_000;
const HOOK_KEY = "__MAMBO_4752_LIFECYCLE_TEST_SEAMS__";
const CREATE_HOOK_KEY = "__MAMBO_4752_CREATE_SESSION_TEST_SEAMS__";
const TOKEN_PATTERN = /^[A-Za-z0-9_-]{43}$/;
const UNKNOWN_WELL_FORMED_CAPABILITY = "A".repeat(43);

const ALLOWED_RESPONSE_FIELDS = [
  "allowedNextActions",
  "limits",
  "phase",
  "schema_version",
  "settlementState",
  "successor",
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
type LifecycleRouteModule =
  typeof import("../app/api/sessions/[id]/lifecycle/route");
type CreateRouteModule = typeof import("../app/api/sessions/route");
type ChainModule = typeof import("../lib/capability/chain");
type RepositoryModule = typeof import("../lib/session/repository");

let runtimeModule: RuntimeModule;
let chainModule: ChainModule;
let repositoryModule: RepositoryModule;
let route: LifecycleRouteModule;
let consumeSpy: MockInstance;
let transitionSpy: MockInstance;

let currentNowMs = NOW_MS;
let seamState: {
  nowMs: () => number;
  resolveSessionKey?: (sessionId: string, request: Request) => unknown;
};

function installSeams(): void {
  seamState = { nowMs: () => currentNowMs };
  (globalThis as Record<string, unknown>)[HOOK_KEY] = seamState;
}

function setResolver(
  resolver: ((sessionId: string, request: Request) => unknown) | undefined,
): void {
  if (resolver === undefined) {
    delete seamState.resolveSessionKey;
  } else {
    seamState.resolveSessionKey = resolver;
  }
}

function setNow(nextMs: number): void {
  currentNowMs = nextMs;
}

type SeededSession = {
  readonly sessionId: string;
  readonly capability: string;
  readonly expiresAt: string;
};

async function seedSession(
  options: {
    readonly durationMinutes?: 5 | 10 | 15;
    readonly spendCapDollars?: 1 | 2 | 3 | 4 | 5;
    readonly sessionExpiresAt?: string;
    readonly capabilityExpiresAt?: string;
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
      expiresAt: options.capabilityExpiresAt ?? created.session.expiresAt,
    },
  );
  if (!issued.ok) throw new Error(`seed issue failed: ${issued.error}`);
  return {
    sessionId: created.session.sessionId,
    capability: issued.capability,
    expiresAt: issued.capabilityExpiresAt,
  };
}

function currentSession(sessionId: string) {
  const result = runtimeModule.sessionRepository.getSession(sessionId);
  if (!result.ok) throw new Error(`expected session, got ${result.error}`);
  return result.session;
}

function mutationBody(
  capability: string,
  action: LifecycleAction = "start",
  overrides: Record<string, unknown> = {},
): Record<string, unknown> {
  return {
    schema_version: "session.v1",
    capability,
    action,
    ...overrides,
  };
}

type PostSpec = {
  readonly contentType?: string | null;
  readonly headers?: Record<string, string>;
  readonly query?: string;
  readonly plainParams?: boolean;
};

async function post(
  sessionId: string,
  body: BodyInit | null,
  spec: PostSpec = {},
): Promise<Response> {
  const {
    contentType = "application/json",
    headers = {},
    query = "",
    plainParams = false,
  } = spec;
  const allHeaders: Record<string, string> = { ...headers };
  if (contentType !== null) allHeaders["content-type"] = contentType;
  const url = `https://rehearsal.test/api/sessions/${encodeURIComponent(sessionId)}/lifecycle${query}`;
  const request = new Request(url, {
    method: "POST",
    headers: allHeaders,
    body,
  });
  const context: { params: Promise<{ id: string }> | { id: string } } = plainParams
    ? { params: { id: sessionId } }
    : { params: Promise.resolve({ id: sessionId }) };
  return route.POST(request, context);
}

async function postJson(
  sessionId: string,
  body: Record<string, unknown>,
  spec: PostSpec = {},
): Promise<Response> {
  return post(sessionId, JSON.stringify(body), spec);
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

function paddedJson(capability: string, size: number): string {
  const base = JSON.stringify(mutationBody(capability, "start"));
  return base + " ".repeat(size - Buffer.byteLength(base, "utf8"));
}

async function requireTransition(sessionId: string, action: string): Promise<void> {
  const outcome = runtimeModule.sessionRepository.transition(
    sessionId,
    action as Parameters<typeof runtimeModule.sessionRepository.transition>[1],
  );
  if (!outcome.ok) {
    throw new Error(`setup transition ${action} failed: ${outcome.error}`);
  }
}

beforeEach(async () => {
  vi.restoreAllMocks();
  currentNowMs = NOW_MS;
  installSeams();
  setResolver(undefined);
  delete (globalThis as Record<string, unknown>)[CREATE_HOOK_KEY];

  vi.resetModules();
  runtimeModule = await import("../lib/session/runtime");
  chainModule = await import("../lib/capability/chain");
  repositoryModule = await import("../lib/session/repository");
  consumeSpy = vi.spyOn(chainModule.CapabilityChain.prototype, "consume");
  transitionSpy = vi.spyOn(
    repositoryModule.SessionRepository.prototype,
    "transition",
  );
  route = await import("../app/api/sessions/[id]/lifecycle/route");
});

afterEach(() => {
  delete (globalThis as Record<string, unknown>)[HOOK_KEY];
  delete (globalThis as Record<string, unknown>)[CREATE_HOOK_KEY];
  vi.useRealTimers();
});

describe("POST /api/sessions/[id]/lifecycle — accepted mutations", () => {
  it("routes start, end, request_evaluation and retry_evaluation through C4/C5 and returns the committed response", async () => {
    const seeded = await seedSession();

    // start -> active (with a strict source report).
    const startResponse = await postJson(
      seeded.sessionId,
      mutationBody(seeded.capability, "start", {
        sourceReport: {
          microphone: "active",
          camera: "active",
          screen: "not_requested",
        },
      }),
    );
    const startBody = await readJson(startResponse);
    expect(startResponse.status).toBe(200);
    expect(startResponse.headers.get("cache-control")).toBe("no-store");
    expect(Object.keys(startBody).sort()).toEqual(
      [...ALLOWED_RESPONSE_FIELDS].sort(),
    );
    expect(startBody.schema_version).toBe("session.v1");
    expect(startBody.phase).toBe("active");
    expect(startBody.successor).toMatch(TOKEN_PATTERN);
    expect(startBody.successor).not.toBe(seeded.capability);
    expect(startBody.settlementState).toBe("none");
    expect(startBody.allowedNextActions).toEqual(["end"]);
    expect(Object.keys(startBody.limits as object).sort()).toEqual(
      [...ALLOWED_LIMIT_FIELDS].sort(),
    );
    expect(startBody.limits).toEqual({
      elapsedSeconds: 0,
      durationSeconds: 600,
      trustedSpendDollars: "$0",
      spendCapDollars: "$3",
      inFlightAttributableDollars: "$0",
      warning: "none",
      cutoffReached: false,
    });
    expect(JSON.stringify(startBody)).not.toContain(seeded.capability);
    expect(currentSession(seeded.sessionId).phase).toBe("active");
    expect(transitionSpy).toHaveBeenCalledWith(seeded.sessionId, "start");
    const headAfterStart = await runtimeModule.capabilityChain.readHeadForRecovery(
      seeded.sessionId,
    );
    expect(headAfterStart.ok).toBe(true);
    if (!headAfterStart.ok) throw new Error("expected recovery head");
    expect(headAfterStart.headCapability).toBe(startBody.successor);
    expect(headAfterStart.chainEpoch).toBe(1);

    // end -> ending.
    const endResponse = await postJson(
      seeded.sessionId,
      mutationBody(startBody.successor as string, "end"),
    );
    const endBody = await readJson(endResponse);
    expect(endResponse.status).toBe(200);
    expect(endBody.phase).toBe("ending");
    expect(endBody.successor).toMatch(TOKEN_PATTERN);
    expect(endBody.successor).not.toBe(startBody.successor);
    expect(endBody.settlementState).toBe("none");
    expect(endBody.allowedNextActions).toEqual([]);
    expect(currentSession(seeded.sessionId).phase).toBe("ending");

    // Server-owned settlement transitions (C4 authority, not this route).
    await requireTransition(seeded.sessionId, "provider_stop_confirmed");
    await requireTransition(seeded.sessionId, "settle");

    // request_evaluation -> evaluating, transition/validation only.
    const requestEvalResponse = await postJson(
      seeded.sessionId,
      mutationBody(endBody.successor as string, "request_evaluation"),
    );
    const requestEvalBody = await readJson(requestEvalResponse);
    expect(requestEvalResponse.status).toBe(200);
    expect(requestEvalBody.phase).toBe("evaluating");
    expect(requestEvalBody.settlementState).toBe("settled");
    expect(requestEvalBody.allowedNextActions).toEqual([]);
    expect(requestEvalBody.successor).toMatch(TOKEN_PATTERN);
    expect(currentSession(seeded.sessionId)).toMatchObject({
      phase: "evaluating",
      settlementState: "settled",
      retryCount: 0,
    });
    expect(transitionSpy).toHaveBeenCalledWith(
      seeded.sessionId,
      "request_evaluation",
    );

    // C4 evaluation failure (server-owned) then participant retry_evaluation.
    await requireTransition(seeded.sessionId, "evaluation_failed");
    const retryResponse = await postJson(
      seeded.sessionId,
      mutationBody(requestEvalBody.successor as string, "retry_evaluation"),
    );
    const retryBody = await readJson(retryResponse);
    expect(retryResponse.status).toBe(200);
    expect(retryBody.phase).toBe("evaluating");
    expect(retryBody.settlementState).toBe("settled");
    expect(retryBody.allowedNextActions).toEqual([]);
    expect(retryBody.successor).toMatch(TOKEN_PATTERN);
    expect(retryBody.successor).not.toBe(requestEvalBody.successor);
    expect(currentSession(seeded.sessionId)).toMatchObject({
      phase: "evaluating",
      settlementState: "settled",
      retryCount: 1,
    });
    expect(transitionSpy).toHaveBeenCalledWith(
      seeded.sessionId,
      "retry_evaluation",
    );
    expect(
      transitionSpy.mock.calls.map(([, action]) => action),
    ).toEqual([
      "start",
      "end",
      "provider_stop_confirmed",
      "settle",
      "request_evaluation",
      "evaluation_failed",
      "retry_evaluation",
    ]);
  });

  it("accepts request_evaluation from a released session and returns evaluating", async () => {
    const seeded = await seedSession();
    await requireTransition(seeded.sessionId, "start");
    await requireTransition(seeded.sessionId, "end");
    await requireTransition(seeded.sessionId, "provider_stop_confirmed");
    await requireTransition(seeded.sessionId, "release");

    const response = await postJson(
      seeded.sessionId,
      mutationBody(seeded.capability, "request_evaluation"),
    );
    const body = await readJson(response);

    expect(response.status).toBe(200);
    expect(body.phase).toBe("evaluating");
    expect(body.settlementState).toBe("released");
    expect(body.successor).toMatch(TOKEN_PATTERN);
    expect(body.allowedNextActions).toEqual([]);
  });

  it("accepts a minimal sourceReport and plain (awaited) params object", async () => {
    const seeded = await seedSession();
    const response = await postJson(
      seeded.sessionId,
      mutationBody(seeded.capability, "start", {
        sourceReport: { microphone: "active" },
      }),
      { plainParams: true },
    );

    expect(response.status).toBe(200);
    expect((await readJson(response)).phase).toBe("active");
  });

  it.each([
    { durationMinutes: 5, spendCapDollars: 1 },
    { durationMinutes: 10, spendCapDollars: 3 },
    { durationMinutes: 15, spendCapDollars: 5 },
  ] as const)(
    "derives lifecycle limits through C6 for durationMinutes $durationMinutes and spendCapDollars $spendCapDollars",
    async ({ durationMinutes, spendCapDollars }) => {
      const seeded = await seedSession({ durationMinutes, spendCapDollars });
      const response = await postJson(
        seeded.sessionId,
        mutationBody(seeded.capability, "start"),
      );
      const body = await readJson(response);

      expect(response.status).toBe(200);
      expect(body.limits).toEqual({
        elapsedSeconds: 0,
        durationSeconds: durationMinutes * 60,
        trustedSpendDollars: "$0",
        spendCapDollars: `$${spendCapDollars}`,
        inFlightAttributableDollars: "$0",
        warning: "none",
        cutoffReached: false,
      });
    },
  );

  it("derives elapsed time, warning and cutoff from the injected server clock", async () => {
    const seeded = await seedSession();
    setNow(NOW_MS + 500_000); // 500 s of 600 s => >= 80% time warning.
    const startResponse = await postJson(
      seeded.sessionId,
      mutationBody(seeded.capability, "start"),
    );
    const startBody = await readJson(startResponse);

    expect(startResponse.status).toBe(200);
    expect(startBody.limits).toEqual({
      elapsedSeconds: 500,
      durationSeconds: 600,
      trustedSpendDollars: "$0",
      spendCapDollars: "$3",
      inFlightAttributableDollars: "$0",
      warning: "time",
      cutoffReached: false,
    });

    setNow(NOW_MS + 600_000); // exact duration => cutoff reached.
    const endResponse = await postJson(
      seeded.sessionId,
      mutationBody(startBody.successor as string, "end"),
    );
    const endBody = await readJson(endResponse);

    expect(endResponse.status).toBe(200);
    expect(endBody.limits).toMatchObject({
      elapsedSeconds: 600,
      durationSeconds: 600,
      warning: "time",
      cutoffReached: true,
    });
  });
});

describe("POST /api/sessions/[id]/lifecycle — rejected mutations and typed envelopes", () => {
  it("rejects a consumed capability replay as 409 CAPABILITY_CONSUMED without reissuing a successor", async () => {
    const seeded = await seedSession();
    const first = await postJson(
      seeded.sessionId,
      mutationBody(seeded.capability, "start"),
    );
    const firstBody = await readJson(first);
    expect(first.status).toBe(200);
    const headBefore = await runtimeModule.capabilityChain.readHeadForRecovery(
      seeded.sessionId,
    );
    if (!headBefore.ok) throw new Error("expected recovery head");

    const replay = await postJson(
      seeded.sessionId,
      mutationBody(seeded.capability, "start"),
    );
    const replayBody = await readJson(replay);

    expect(replay.status).toBe(409);
    expect(replay.headers.get("cache-control")).toBe("no-store");
    expect(replayBody).toEqual({ error: { code: "CAPABILITY_CONSUMED" } });
    expect(Object.keys(replayBody)).toEqual(["error"]);
    expect(JSON.stringify(replayBody)).not.toContain("successor");
    expect(JSON.stringify(replayBody)).not.toContain(seeded.capability);

    const headAfter = await runtimeModule.capabilityChain.readHeadForRecovery(
      seeded.sessionId,
    );
    if (!headAfter.ok) throw new Error("expected recovery head");
    expect(headAfter.headCapability).toBe(firstBody.successor);
    expect(headAfter.chainEpoch).toBe(headBefore.chainEpoch);
    expect(currentSession(seeded.sessionId).phase).toBe("active");

    // The original successor remains usable; the replay neither consumed nor
    // replaced it.
    const end = await postJson(
      seeded.sessionId,
      mutationBody(firstBody.successor as string, "end"),
    );
    expect(end.status).toBe(200);
  });

  it("rejects a superseded capability as 409 CAPABILITY_SUPERSEDED and leaves the rotated head intact", async () => {
    const seeded = await seedSession();
    const rotated = await runtimeModule.capabilityChain.supersedeHead(
      seeded.sessionId,
    );
    if (!rotated.ok) throw new Error(`supersede failed: ${rotated.error}`);

    const response = await postJson(
      seeded.sessionId,
      mutationBody(seeded.capability, "start"),
    );
    const body = await readJson(response);

    expect(response.status).toBe(409);
    expect(body).toEqual({ error: { code: "CAPABILITY_SUPERSEDED" } });
    expect(JSON.stringify(body)).not.toContain("successor");
    expect(currentSession(seeded.sessionId).phase).toBe("admitted");

    const next = await postJson(
      seeded.sessionId,
      mutationBody(rotated.headCapability, "start"),
    );
    expect(next.status).toBe(200);
    expect((await readJson(next)).phase).toBe("active");
  });

  it("rejects a revoked capability as 403 CAPABILITY_REVOKED", async () => {
    const seeded = await seedSession();
    const revoked = await runtimeModule.capabilityChain.revokeSession(
      seeded.sessionId,
    );
    if (!revoked.ok) throw new Error(`revoke failed: ${revoked.error}`);

    const response = await postJson(
      seeded.sessionId,
      mutationBody(seeded.capability, "start"),
    );
    const body = await readJson(response);

    expect(response.status).toBe(403);
    expect(body).toEqual({ error: { code: "CAPABILITY_REVOKED" } });
    expect(JSON.stringify(body)).not.toContain("successor");
    expect(currentSession(seeded.sessionId).phase).toBe("admitted");
  });

  it("rejects cross-session capability use as 403 CAPABILITY_CROSS_SESSION without touching either session", async () => {
    const sessionA = await seedSession();
    const sessionB = await seedSession();

    const response = await postJson(
      sessionB.sessionId,
      mutationBody(sessionA.capability, "start"),
    );
    const body = await readJson(response);

    expect(response.status).toBe(403);
    expect(body).toEqual({ error: { code: "CAPABILITY_CROSS_SESSION" } });
    expect(JSON.stringify(body)).not.toContain(sessionA.capability);
    expect(currentSession(sessionA.sessionId).phase).toBe("admitted");
    expect(currentSession(sessionB.sessionId).phase).toBe("admitted");

    const headB = await runtimeModule.capabilityChain.readHeadForRecovery(
      sessionB.sessionId,
    );
    if (!headB.ok) throw new Error("expected recovery head");
    expect(headB.chainEpoch).toBe(0);

    const own = await postJson(
      sessionB.sessionId,
      mutationBody(sessionB.capability, "start"),
    );
    expect(own.status).toBe(200);
  });

  it("ranks cross-session failure ahead of a consumed token from another session", async () => {
    const sessionA = await seedSession();
    const sessionB = await seedSession();
    const started = await postJson(
      sessionA.sessionId,
      mutationBody(sessionA.capability, "start"),
    );
    expect(started.status).toBe(200);

    const response = await postJson(
      sessionB.sessionId,
      mutationBody(sessionA.capability, "start"),
    );

    expect(response.status).toBe(403);
    expect(await response.json()).toEqual({
      error: { code: "CAPABILITY_CROSS_SESSION" },
    });
  });

  it("rejects an expired capability at the exact expiry boundary as 410 CAPABILITY_EXPIRED", async () => {
    const seeded = await seedSession();
    const expiresAtMs = Date.parse(seeded.expiresAt);

    setNow(expiresAtMs - 1);
    const beforeExpiry = await postJson(
      seeded.sessionId,
      mutationBody(seeded.capability, "start"),
    );
    expect(beforeExpiry.status).toBe(200);
    const successor = (await readJson(beforeExpiry)).successor as string;
    await requireTransition(seeded.sessionId, "end");

    setNow(expiresAtMs);
    const expired = await postJson(
      seeded.sessionId,
      mutationBody(successor, "end"),
    );
    const body = await readJson(expired);

    expect(expired.status).toBe(410);
    expect(body).toEqual({ error: { code: "CAPABILITY_EXPIRED" } });
    expect(JSON.stringify(body)).not.toContain("successor");
  });

  it("maps an expired session (repository expiry) to 410 SESSION_EXPIRED", async () => {
    const sessionExpiresAt = new Date(NOW_MS + 1_000).toISOString();
    const capabilityExpiresAt = new Date(NOW_MS + 60 * 60 * 1000).toISOString();
    const seeded = await seedSession({
      sessionExpiresAt,
      capabilityExpiresAt,
    });
    setNow(NOW_MS + 2_000);

    const response = await postJson(
      seeded.sessionId,
      mutationBody(seeded.capability, "start"),
    );

    expect(response.status).toBe(410);
    expect(await response.json()).toEqual({
      error: { code: "SESSION_EXPIRED" },
    });
  });

  it("maps a lost session after process loss to 410 SESSION_LOST", async () => {
    const seeded = await seedSession();
    const epoch = runtimeModule.sessionRepository.simulateProcessLoss();
    expect(epoch).toBe(1);

    const response = await postJson(
      seeded.sessionId,
      mutationBody(seeded.capability, "start"),
    );
    const body = await readJson(response);

    expect(response.status).toBe(410);
    expect(body).toEqual({ error: { code: "SESSION_LOST" } });
    expect(JSON.stringify(body)).not.toContain("successor");
    const head = await runtimeModule.capabilityChain.readHeadForRecovery(
      seeded.sessionId,
    );
    if (!head.ok) throw new Error("expected recovery head");
    expect(head.chainEpoch).toBe(0);
  });

  it("maps an unknown session with a well-formed unknown capability to 404 SESSION_NOT_FOUND", async () => {
    const response = await postJson(
      "unknown-session-id",
      mutationBody(UNKNOWN_WELL_FORMED_CAPABILITY, "start"),
    );
    const body = await readJson(response);

    expect(response.status).toBe(404);
    expect(body).toEqual({ error: { code: "SESSION_NOT_FOUND" } });
    expect(JSON.stringify(body)).not.toContain("successor");
  });

  it("rejects an illegal transition as 409 ILLEGAL_TRANSITION without consuming the capability", async () => {
    const seeded = await seedSession();

    const response = await postJson(
      seeded.sessionId,
      mutationBody(seeded.capability, "request_evaluation"),
    );
    const body = await readJson(response);

    expect(response.status).toBe(409);
    expect(body).toEqual({ error: { code: "ILLEGAL_TRANSITION" } });
    expect(JSON.stringify(body)).not.toContain("successor");
    expect(currentSession(seeded.sessionId).phase).toBe("admitted");

    const head = await runtimeModule.capabilityChain.readHeadForRecovery(
      seeded.sessionId,
    );
    if (!head.ok) throw new Error("expected recovery head");
    expect(head.headCapability).toBe(seeded.capability);
    expect(head.chainEpoch).toBe(0);

    // The unconsumed capability still drives a legal transition.
    const start = await postJson(
      seeded.sessionId,
      mutationBody(seeded.capability, "start"),
    );
    expect(start.status).toBe(200);
  });

  it("rejects retry_evaluation after the two-retry ceiling as 409 EVALUATION_RETRY_EXHAUSTED", async () => {
    const seeded = await seedSession();
    const started = await postJson(
      seeded.sessionId,
      mutationBody(seeded.capability, "start"),
    );
    expect(started.status).toBe(200);
    const cap1 = (await readJson(started)).successor as string;
    const ended = await postJson(
      seeded.sessionId,
      mutationBody(cap1, "end"),
    );
    expect(ended.status).toBe(200);
    const cap2 = (await readJson(ended)).successor as string;
    await requireTransition(seeded.sessionId, "provider_stop_confirmed");
    await requireTransition(seeded.sessionId, "settle");
    const requested = await postJson(
      seeded.sessionId,
      mutationBody(cap2, "request_evaluation"),
    );
    expect(requested.status).toBe(200);
    const cap3 = (await readJson(requested)).successor as string;

    await requireTransition(seeded.sessionId, "evaluation_failed");
    const firstRetry = await postJson(
      seeded.sessionId,
      mutationBody(cap3, "retry_evaluation"),
    );
    expect(firstRetry.status).toBe(200);
    const cap4 = (await readJson(firstRetry)).successor as string;

    await requireTransition(seeded.sessionId, "evaluation_failed");
    const exhausted = await postJson(
      seeded.sessionId,
      mutationBody(cap4, "retry_evaluation"),
    );
    const body = await readJson(exhausted);

    expect(exhausted.status).toBe(409);
    expect(body).toEqual({ error: { code: "EVALUATION_RETRY_EXHAUSTED" } });
    expect(currentSession(seeded.sessionId)).toMatchObject({
      phase: "evaluation_failed",
      retryCount: 2,
    });
    const head = await runtimeModule.capabilityChain.readHeadForRecovery(
      seeded.sessionId,
    );
    if (!head.ok) throw new Error("expected recovery head");
    expect(head.headCapability).toBe(cap4);
  });

  it.each(["", "short", "not a valid capability token", `${"A".repeat(43)}=`])(
    "rejects malformed capability %s as 400 CAPABILITY_MALFORMED without consuming anything",
    async (capability) => {
      const seeded = await seedSession();
      const response = await postJson(
        seeded.sessionId,
        mutationBody(capability, "start"),
      );
      const body = await readJson(response);

      expect(response.status).toBe(400);
      expect(body).toEqual({ error: { code: "CAPABILITY_MALFORMED" } });
      expect(JSON.stringify(body)).not.toContain("successor");
      expect(currentSession(seeded.sessionId).phase).toBe("admitted");
    },
  );

  it("rejects a well-formed unknown capability on a known session as 400 CAPABILITY_MALFORMED", async () => {
    const seeded = await seedSession();
    const response = await postJson(
      seeded.sessionId,
      mutationBody(UNKNOWN_WELL_FORMED_CAPABILITY, "start"),
    );

    expect(response.status).toBe(400);
    expect(await response.json()).toEqual({
      error: { code: "CAPABILITY_MALFORMED" },
    });
    expect(currentSession(seeded.sessionId).phase).toBe("admitted");
  });

  it("serializes competing mutations of the same capability: one 200, one 409 CAPABILITY_CONSUMED, one successor", async () => {
    const seeded = await seedSession();
    const body = JSON.stringify(mutationBody(seeded.capability, "start"));

    type PostResult = { response: Response; body: Record<string, unknown> };
    const call = async (): Promise<PostResult> => {
      const request = new Request(
        `https://rehearsal.test/api/sessions/${seeded.sessionId}/lifecycle`,
        { method: "POST", headers: { "content-type": "application/json" }, body },
      );
      const response = await route.POST(request, {
        params: Promise.resolve({ id: seeded.sessionId }),
      });
      return { response, body: await readJson(response) };
    };
    const results = await Promise.all([call(), call()]);

    const statuses = results.map((result) => result.response.status).sort();
    expect(statuses).toEqual([200, 409]);
    const winner = results.find((result) => result.response.status === 200);
    const loser = results.find((result) => result.response.status === 409);
    if (winner === undefined || loser === undefined) throw new Error("missing result");
    expect(winner.body.phase).toBe("active");
    expect(winner.body.successor).toMatch(TOKEN_PATTERN);
    expect(loser.body).toEqual({ error: { code: "CAPABILITY_CONSUMED" } });
    expect(loser.body).not.toHaveProperty("successor");
    expect(currentSession(seeded.sessionId).phase).toBe("active");
    const head = await runtimeModule.capabilityChain.readHeadForRecovery(
      seeded.sessionId,
    );
    if (!head.ok) throw new Error("expected recovery head");
    expect(head.headCapability).toBe(winner.body.successor);
    expect(head.chainEpoch).toBe(1);
  });
});

describe("POST /api/sessions/[id]/lifecycle — malformed input", () => {
  const malformedBodies: Array<{ label: string; body: string }> = [
    { label: "invalid JSON", body: "{not json" },
    { label: "empty body", body: "" },
    { label: "JSON null", body: "null" },
    { label: "JSON array", body: "[]" },
    { label: "JSON scalar", body: '"session.v1"' },
    {
      label: "missing schema_version",
      body: JSON.stringify({
        capability: "A".repeat(43),
        action: "start",
      }),
    },
    {
      label: "wrong schema_version",
      body: JSON.stringify(mutationBody("A".repeat(43), "start", { schema_version: "session.v2" })),
    },
    {
      label: "missing capability",
      body: JSON.stringify({ schema_version: "session.v1", action: "start" }),
    },
    {
      label: "non-string capability",
      body: JSON.stringify(mutationBody("A".repeat(43), "start", { capability: 123 })),
    },
    {
      label: "missing action",
      body: JSON.stringify({ schema_version: "session.v1", capability: "A".repeat(43) }),
    },
    {
      label: "unknown action",
      body: JSON.stringify(mutationBody("A".repeat(43), "start", { action: "cutoff" })),
    },
    {
      label: "non-string action",
      body: JSON.stringify(mutationBody("A".repeat(43), "start", { action: 1 })),
    },
    {
      label: "unknown top-level key",
      body: JSON.stringify(mutationBody("A".repeat(43), "start", { extra: true })),
    },
    {
      label: "non-object sourceReport",
      body: JSON.stringify(mutationBody("A".repeat(43), "start", { sourceReport: null })),
    },
    {
      label: "sourceReport without microphone",
      body: JSON.stringify(mutationBody("A".repeat(43), "start", { sourceReport: { camera: "active" } })),
    },
    {
      label: "sourceReport invalid microphone state",
      body: JSON.stringify(mutationBody("A".repeat(43), "start", { sourceReport: { microphone: "on" } })),
    },
    {
      label: "sourceReport invalid camera state",
      body: JSON.stringify(mutationBody("A".repeat(43), "start", { sourceReport: { microphone: "active", camera: "on" } })),
    },
    {
      label: "sourceReport unknown key",
      body: JSON.stringify(mutationBody("A".repeat(43), "start", { sourceReport: { microphone: "active", extra: "active" } })),
    },
  ];

  it.each(malformedBodies)(
    "rejects $label with 400 MALFORMED_INPUT before any authority invocation",
    async ({ body }) => {
      const seeded = await seedSession();
      const response = await post(seeded.sessionId, body);

      expect(response.status).toBe(400);
      expect(response.headers.get("cache-control")).toBe("no-store");
      expect(await response.json()).toEqual({
        error: { code: "MALFORMED_INPUT" },
      });
      expect(consumeSpy).not.toHaveBeenCalled();
      expect(transitionSpy).not.toHaveBeenCalled();
      expect(currentSession(seeded.sessionId).phase).toBe("admitted");
    },
  );

  it.each([
    { label: "missing content type", contentType: null },
    { label: "text/plain content type", contentType: "text/plain" },
    { label: "json-prefixed content type", contentType: "application/jsonx" },
  ])(
    "rejects $label with 400 MALFORMED_INPUT before any authority invocation",
    async ({ contentType }) => {
      const seeded = await seedSession();
      const response = await post(
        seeded.sessionId,
        JSON.stringify(mutationBody(seeded.capability, "start")),
        { contentType },
      );

      expect(response.status).toBe(400);
      expect(await response.json()).toEqual({
        error: { code: "MALFORMED_INPUT" },
      });
      expect(consumeSpy).not.toHaveBeenCalled();
    },
  );

  it("accepts an application/json content type with parameters", async () => {
    const seeded = await seedSession();
    const response = await post(
      seeded.sessionId,
      JSON.stringify(mutationBody(seeded.capability, "start")),
      { contentType: "application/json; charset=utf-8" },
    );

    expect(response.status).toBe(200);
  });

  it("accepts a body of exactly 32,768 bytes", async () => {
    const seeded = await seedSession();
    const response = await post(
      seeded.sessionId,
      paddedJson(seeded.capability, 32_768),
    );

    expect(response.status).toBe(200);
  });

  const oversizedBodyCases: Array<{
    label: string;
    body: () => string;
    headers: Record<string, string>;
  }> = [
    { label: "chunked body of 32,769 bytes", body: () => paddedJson("A".repeat(43), 32_769), headers: {} },
    {
      label: "declared content-length over the cap",
      body: () => JSON.stringify(mutationBody("A".repeat(43), "start")),
      headers: { "content-length": "32769" },
    },
    {
      label: "non-numeric declared content-length",
      body: () => JSON.stringify(mutationBody("A".repeat(43), "start")),
      headers: { "content-length": "abc" },
    },
  ];
  it.each(oversizedBodyCases)(
    "rejects $label with 400 MALFORMED_INPUT before any authority invocation",
    async ({ body, headers }) => {
      const seeded = await seedSession();
      const response = await post(seeded.sessionId, body(), { headers });

      expect(response.status).toBe(400);
      expect(await response.json()).toEqual({
        error: { code: "MALFORMED_INPUT" },
      });
      expect(consumeSpy).not.toHaveBeenCalled();
    },
  );

  it("rejects a body that is not valid UTF-8 with 400 MALFORMED_INPUT", async () => {
    const seeded = await seedSession();
    const response = await post(
      seeded.sessionId,
      new Uint8Array([0xff, 0xfe, 0x7b]),
    );

    expect(response.status).toBe(400);
    expect(await response.json()).toEqual({
      error: { code: "MALFORMED_INPUT" },
    });
    expect(consumeSpy).not.toHaveBeenCalled();
  });

  it("rejects an aborted body stream with 400 MALFORMED_INPUT", async () => {
    const seeded = await seedSession();
    const erroredBody = new ReadableStream<Uint8Array>({
      start(controller) {
        controller.enqueue(
          new TextEncoder().encode(
            JSON.stringify(mutationBody(seeded.capability, "start")),
          ),
        );
        controller.error(new Error("client aborted the request body"));
      },
    });
    const request = new Request(
      `https://rehearsal.test/api/sessions/${seeded.sessionId}/lifecycle`,
      {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: erroredBody,
        duplex: "half",
      } as RequestInit,
    );

    const response = await route.POST(request, {
      params: Promise.resolve({ id: seeded.sessionId }),
    });

    expect(response.status).toBe(400);
    expect(await response.json()).toEqual({
      error: { code: "MALFORMED_INPUT" },
    });
    expect(consumeSpy).not.toHaveBeenCalled();
  });

  const invalidSessionIds: Array<{ label: string; id: unknown }> = [
    { label: "missing id", id: undefined },
    { label: "empty id", id: "" },
    { label: "whitespace id", id: "   " },
    { label: "id with space", id: "session id" },
    { label: "id with slash", id: "a/b" },
    { label: "id with traversal", id: ".." },
    { label: "oversized id", id: "a".repeat(129) },
    { label: "non-string id", id: 42 },
  ];

  it.each(invalidSessionIds)(
    "rejects $label with 400 MALFORMED_INPUT before the limiter or any authority",
    async ({ id }) => {
      const request = new Request(
        "https://rehearsal.test/api/sessions/invalid/lifecycle",
        {
          method: "POST",
          headers: { "content-type": "application/json" },
          body: JSON.stringify(mutationBody("A".repeat(43), "start")),
        },
      );
      const response = await route.POST(request, {
        params: Promise.resolve({ id }),
      } as unknown as Parameters<typeof route.POST>[1]);

      expect(response.status).toBe(400);
      expect(await response.json()).toEqual({
        error: { code: "MALFORMED_INPUT" },
      });
      expect(consumeSpy).not.toHaveBeenCalled();
      expect(transitionSpy).not.toHaveBeenCalled();
    },
  );

  it("rejects a rejected params promise with 400 MALFORMED_INPUT", async () => {
    const request = new Request(
      "https://rehearsal.test/api/sessions/invalid/lifecycle",
      {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify(mutationBody("A".repeat(43), "start")),
      },
    );
    const response = await route.POST(request, {
      params: Promise.reject(new Error("bad params")),
    });

    expect(response.status).toBe(400);
    expect(await response.json()).toEqual({
      error: { code: "MALFORMED_INPUT" },
    });
    expect(consumeSpy).not.toHaveBeenCalled();
  });
});

describe("POST /api/sessions/[id]/lifecycle — lifecycle rate limiting (N-05)", () => {
  it("admits 30 requests per session per minute, rejects the 31st with 429 without invoking C4/C5, and restores admission after the fixed window", async () => {
    const seeded = await seedSession();
    const start = await postJson(
      seeded.sessionId,
      mutationBody(seeded.capability, "start"),
    );
    expect(start.status).toBe(200);
    const successor = (await readJson(start)).successor as string;
    expect(consumeSpy).toHaveBeenCalledTimes(1);

    for (let index = 1; index < LIFECYCLE_LIMIT_PER_WINDOW; index += 1) {
      const replay = await postJson(
        seeded.sessionId,
        mutationBody(seeded.capability, "start"),
      );
      expect(replay.status).toBe(409);
    }
    expect(consumeSpy).toHaveBeenCalledTimes(LIFECYCLE_LIMIT_PER_WINDOW);

    const limited = await postJson(
      seeded.sessionId,
      mutationBody(successor, "end"),
    );

    expect(limited.status).toBe(429);
    expect(limited.headers.get("cache-control")).toBe("no-store");
    expect(await limited.json()).toEqual({
      error: { code: "RATE_LIMITED" },
    });
    expect(consumeSpy).toHaveBeenCalledTimes(LIFECYCLE_LIMIT_PER_WINDOW);
    expect(transitionSpy).toHaveBeenCalledTimes(1);
    expect(currentSession(seeded.sessionId).phase).toBe("active");

    setNow(NOW_MS + WINDOW_MS - 1);
    expect(
      (
        await postJson(
          seeded.sessionId,
          mutationBody(successor, "end"),
        )
      ).status,
    ).toBe(429);

    setNow(NOW_MS + WINDOW_MS);
    const afterWindow = await postJson(
      seeded.sessionId,
      mutationBody(successor, "end"),
    );

    expect(afterWindow.status).toBe(200);
    expect((await readJson(afterWindow)).phase).toBe("ending");
    expect(consumeSpy).toHaveBeenCalledTimes(LIFECYCLE_LIMIT_PER_WINDOW + 1);
  });

  it("answers 429 before parsing the body for a limited caller", async () => {
    const seeded = await seedSession();
    for (let index = 0; index < LIFECYCLE_LIMIT_PER_WINDOW; index += 1) {
      const response = await post(seeded.sessionId, "{not json");
      expect(response.status).toBe(400);
    }

    const limitedMalformed = await post(seeded.sessionId, "{not json");

    expect(limitedMalformed.status).toBe(429);
    expect(await limitedMalformed.json()).toEqual({
      error: { code: "RATE_LIMITED" },
    });
    expect(consumeSpy).not.toHaveBeenCalled();
  });

  it("keeps per-session buckets isolated without cross-session bleed", async () => {
    const sessionA = await seedSession();
    const sessionB = await seedSession();
    for (let index = 0; index < LIFECYCLE_LIMIT_PER_WINDOW; index += 1) {
      const response = await post(sessionA.sessionId, "{not json");
      expect(response.status).toBe(400);
    }

    expect(
      (
        await postJson(
          sessionA.sessionId,
          mutationBody(sessionA.capability, "start"),
        )
      ).status,
    ).toBe(429);

    const otherSession = await postJson(
      sessionB.sessionId,
      mutationBody(sessionB.capability, "start"),
    );
    expect(otherSession.status).toBe(200);
    expect((await readJson(otherSession)).phase).toBe("active");

    setNow(NOW_MS + WINDOW_MS);
    const restored = await postJson(
      sessionA.sessionId,
      mutationBody(sessionA.capability, "start"),
    );
    expect(restored.status).toBe(200);
  });

  it("ignores untrusted X-Forwarded-For and other client headers for lifecycle bucket selection", async () => {
    const seeded = await seedSession();
    for (let index = 0; index < LIFECYCLE_LIMIT_PER_WINDOW; index += 1) {
      const response = await post(seeded.sessionId, "{not json", {
        headers: { "x-forwarded-for": `198.51.100.${index}` },
      });
      expect(response.status).toBe(400);
    }

    const spoofed = await postJson(
      seeded.sessionId,
      mutationBody(seeded.capability, "start"),
      { headers: { "x-forwarded-for": "198.51.100.250" } },
    );

    expect(spoofed.status).toBe(429);
    expect(await spoofed.json()).toEqual({
      error: { code: "RATE_LIMITED" },
    });
  });

  it("honors an injected deterministic key resolver and falls back to the session id when it yields no key", async () => {
    const sessionA = await seedSession();
    const sessionB = await seedSession();
    setResolver(() => "shared-deterministic-key");
    for (let index = 0; index < LIFECYCLE_LIMIT_PER_WINDOW; index += 1) {
      const response = await post(sessionA.sessionId, "{not json");
      expect(response.status).toBe(400);
    }
    const sharedLimited = await postJson(
      sessionB.sessionId,
      mutationBody(sessionB.capability, "start"),
    );
    expect(sharedLimited.status).toBe(429);

    // A resolver that fails or yields no key falls closed to the validated
    // session id, restoring per-session isolation without bypassing the limiter.
    setResolver(() => {
      throw new Error("resolver unavailable");
    });
    setNow(NOW_MS + WINDOW_MS);
    for (let index = 0; index < LIFECYCLE_LIMIT_PER_WINDOW; index += 1) {
      const response = await post(sessionA.sessionId, "{not json");
      expect(response.status).toBe(400);
    }
    expect(
      (
        await postJson(
          sessionA.sessionId,
          mutationBody(sessionA.capability, "start"),
        )
      ).status,
    ).toBe(429);
    const isolated = await postJson(
      sessionB.sessionId,
      mutationBody(sessionB.capability, "start"),
    );
    expect(isolated.status).toBe(200);
  });

  it("fails closed with 429 when the live-key cardinality bound is reached", async () => {
    const seeded = await seedSession();
    let counter = 0;
    setResolver(() => `key-${counter++}`);
    for (let index = 0; index < RATE_LIMIT_MAX_LIVE_KEYS; index += 1) {
      const response = await post(seeded.sessionId, "{not json");
      expect(response.status).toBe(400);
    }

    const unseenKey = await post(seeded.sessionId, "{not json");
    expect(unseenKey.status).toBe(429);
    expect(await unseenKey.json()).toEqual({
      error: { code: "RATE_LIMITED" },
    });

    // An already-tracked key is still admitted inside its own budget.
    setResolver(() => "key-0");
    const tracked = await post(seeded.sessionId, "{not json");
    expect(tracked.status).toBe(400);
  });

  it("keeps process-local rate-limit state: a fresh module instance starts with an empty limiter", async () => {
    const seeded = await seedSession();
    for (let index = 0; index < LIFECYCLE_LIMIT_PER_WINDOW; index += 1) {
      expect((await post(seeded.sessionId, "{not json")).status).toBe(400);
    }
    expect((await post(seeded.sessionId, "{not json")).status).toBe(429);

    vi.resetModules();
    runtimeModule = await import("../lib/session/runtime");
    route = await import("../app/api/sessions/[id]/lifecycle/route");
    const freshSession = await seedSession();
    const response = await postJson(
      freshSession.sessionId,
      mutationBody(freshSession.capability, "start"),
    );

    expect(response.status).toBe(200);
  });
});

describe("POST /api/sessions/[id]/lifecycle — capability hygiene and redaction", () => {
  it("never reads the capability from the query string, headers, or cookie", async () => {
    const seeded = await seedSession();
    const response = await post(
      seeded.sessionId,
      JSON.stringify({ schema_version: "session.v1", action: "start" }),
      {
        query: `?capability=${encodeURIComponent(seeded.capability)}`,
        headers: {
          "x-capability": seeded.capability,
          cookie: `capability=${seeded.capability}`,
        },
      },
    );

    expect(response.status).toBe(400);
    expect(await response.json()).toEqual({
      error: { code: "MALFORMED_INPUT" },
    });
    expect(consumeSpy).not.toHaveBeenCalled();
    const head = await runtimeModule.capabilityChain.readHeadForRecovery(
      seeded.sessionId,
    );
    if (!head.ok) throw new Error("expected recovery head");
    expect(head.headCapability).toBe(seeded.capability);
    expect(head.chainEpoch).toBe(0);

    // The capability remains usable only from the JSON body.
    const accepted = await postJson(
      seeded.sessionId,
      mutationBody(seeded.capability, "start"),
    );
    expect(accepted.status).toBe(200);
  });

  it("never echoes capability values in logs, error bodies, headers, or URLs and calls no logger", async () => {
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
    const seeded = await seedSession();

    const accepted = await postJson(
      seeded.sessionId,
      mutationBody(seeded.capability, "start"),
    );
    const acceptedBody = await readJson(accepted);
    const successor = acceptedBody.successor as string;
    expect(accepted.status).toBe(200);
    expect(accepted.url).not.toContain(seeded.capability);
    expect(accepted.url).not.toContain(successor);
    for (const headerValue of accepted.headers.values()) {
      expect(headerValue).not.toContain(seeded.capability);
      expect(headerValue).not.toContain(successor);
    }
    expect(JSON.stringify(acceptedBody)).not.toContain(seeded.capability);

    const rejected = await postJson(
      seeded.sessionId,
      mutationBody(seeded.capability, "start"),
    );
    const rejectedBody = await readJson(rejected);
    expect(rejected.status).toBe(409);
    expect(rejectedBody).toEqual({ error: { code: "CAPABILITY_CONSUMED" } });
    expect(JSON.stringify(rejectedBody)).not.toContain(seeded.capability);
    expect(JSON.stringify(rejectedBody)).not.toContain(successor);
    expect(collectKeys(rejectedBody)).toEqual(new Set(["error", "code"]));
    for (const headerValue of rejected.headers.values()) {
      expect(headerValue).not.toContain(seeded.capability);
      expect(headerValue).not.toContain(successor);
    }

    for (const spy of consoleSpies) expect(spy).not.toHaveBeenCalled();
    expect(stdoutSpy).not.toHaveBeenCalled();
    expect(stderrSpy).not.toHaveBeenCalled();
    expect(fetchSpy).not.toHaveBeenCalled();
  });

  it("ignores a query-string capability when a different body capability is submitted", async () => {
    const seeded = await seedSession();
    const queryCapability = "B".repeat(43);
    const response = await postJson(
      seeded.sessionId,
      mutationBody(seeded.capability, "start"),
      { query: `?capability=${queryCapability}` },
    );
    const body = await readJson(response);

    expect(response.status).toBe(200);
    expect(body.successor).not.toBe(queryCapability);
    const serialized = JSON.stringify(body);
    expect(serialized).not.toContain(queryCapability);
    expect(serialized).not.toContain(seeded.capability);
  });

  it("returns no successor field in any rejected mutation envelope", async () => {
    const seeded = await seedSession();
    const revoked = await runtimeModule.capabilityChain.revokeSession(
      seeded.sessionId,
    );
    if (!revoked.ok) throw new Error(`revoke failed: ${revoked.error}`);

    const response = await postJson(
      seeded.sessionId,
      mutationBody(seeded.capability, "start"),
    );
    const body = await readJson(response);

    expect(response.status).toBe(403);
    expect(body).toEqual({ error: { code: "CAPABILITY_REVOKED" } });
    expect(JSON.stringify(body)).not.toContain("successor");
    expect(JSON.stringify(body)).not.toContain(seeded.capability);
  });
});

describe("POST /api/sessions/[id]/lifecycle — cross-route shared authority", () => {
  it("mutates a session created by POST /api/sessions with the first capability it issued", async () => {
    (globalThis as Record<string, unknown>)[CREATE_HOOK_KEY] = {
      nowMs: () => currentNowMs,
      resolveClientKey: () => "integration-client",
    };
    const createRoute: CreateRouteModule = await import(
      "../app/api/sessions/route"
    );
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
    expect(typeof created.sessionId).toBe("string");
    expect(typeof created.capability).toBe("string");

    const start = await postJson(
      created.sessionId as string,
      mutationBody(created.capability as string, "start"),
    );
    const startBody = await readJson(start);
    expect(start.status).toBe(200);
    expect(startBody.phase).toBe("active");
    expect(startBody.successor).toMatch(TOKEN_PATTERN);

    const end = await postJson(
      created.sessionId as string,
      mutationBody(startBody.successor as string, "end"),
    );
    const endBody = await readJson(end);
    expect(end.status).toBe(200);
    expect(endBody.phase).toBe("ending");
    expect(currentSession(created.sessionId as string).phase).toBe("ending");
  });
});

