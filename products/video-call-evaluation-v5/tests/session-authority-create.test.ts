import { describe, expect, it, vi } from "vitest";

import {
  CENTS_PER_DOLLAR,
  READINESS_FUTURE_SKEW_LIMIT_SECONDS,
  SETTLEMENT_GRACE_SECONDS,
  SUPPORTED_DURATION_MINUTES,
  SUPPORTED_SPEND_CAP_DOLLARS,
} from "../lib/contracts";
import type {
  Clock,
  ReadinessDecision,
  ReadinessVerifyInput,
  SessionCreationRequest,
} from "../lib/contracts";
import {
  SessionCreate,
  type SessionCreateOptions,
} from "../lib/session/authority.create";
import {
  CookieAuthority,
  RECOVERY_COOKIE_NAME,
  SESSION_COOKIE_NAME,
} from "../lib/session/cookies";
import {
  SESSION_MAX_TTL_MS,
  SessionRepository,
} from "../lib/session/repository";

const NOW = new Date("2026-01-01T00:00:00.000Z");
const PROCESS_EPOCH = "epoch-fixture-create";

const VALID_REQUEST = {
  topic: "placeholder-topic",
  cameraSelected: true,
  screenSelected: false,
} satisfies Partial<SessionCreationRequest>;

function createClock(initial: Date): {
  clock: Clock;
  advance(ms: number): void;
  set(date: Date): void;
} {
  let current = initial;
  return {
    clock: { nowServer: () => new Date(current) },
    advance(ms: number) {
      current = new Date(current.getTime() + ms);
    },
    set(date: Date) {
      current = new Date(date.getTime());
    },
  };
}

function requiredWindowSeconds(durationMinutes: number): number {
  return durationMinutes * 60 + SETTLEMENT_GRACE_SECONDS;
}

function makeDecision(
  durationMinutes: number,
  now: Date,
  overrides: Partial<ReadinessDecision> = {},
): ReadinessDecision {
  const windowSeconds = requiredWindowSeconds(durationMinutes);
  return {
    capturePermitted: true,
    reason: "supported",
    checkedAtServer: now.toISOString(),
    validUntilServer: new Date(
      now.getTime() + windowSeconds * 1000,
    ).toISOString(),
    operatingWindowSeconds: windowSeconds,
    ...overrides,
  };
}

function createHarness(
  options: {
    verify?: (input: ReadinessVerifyInput) => ReadinessDecision;
    now?: Date;
    maxSessionTtlMs?: number;
    generateSessionId?: () => string;
  } = {},
) {
  const time = createClock(options.now ?? NOW);
  const repository = new SessionRepository({
    clock: time.clock,
    processEpoch: PROCESS_EPOCH,
    maxSessionTtlMs: options.maxSessionTtlMs,
  });
  const cookieAuthority = new CookieAuthority({
    processEpoch: repository.processEpoch,
  });
  const verify =
    options.verify ??
    ((input: ReadinessVerifyInput) =>
      makeDecision(input.durationMinutes, input.serverNow));
  const sessionCreate = new SessionCreate({
    repository,
    cookieAuthority,
    readinessVerifier: { verify },
    clock: time.clock,
    generateSessionId: options.generateSessionId,
  });
  return { time, repository, cookieAuthority, sessionCreate, verify };
}

describe("SessionCreate happy path", () => {
  it("applies defaults, reserves the exact cap, and stores hash-only server records", async () => {
    const harness = createHarness();
    const result = await harness.sessionCreate.create(VALID_REQUEST);

    expect(result.ok).toBe(true);
    if (!result.ok) {
      return;
    }
    const { response, record, sessionCookie, recoveryCookie } = result.data;

    expect(response.sessionId).toMatch(/^[A-Za-z0-9_-]{43}$/);
    expect(response.phase).toBe("active");
    expect(response.spendCapDollars).toBe(3);
    expect(response.bounds).toEqual({
      durationMinutes: 10,
      spendCapCents: 300,
      reservationCents: 300,
    });
    expect(response.sourceSelections).toEqual({
      microphone: true,
      camera: true,
      screen: false,
    });
    expect(response.authorizationGeneration).toBe(0);
    expect(response.capability).toMatch(/^[A-Za-z0-9_-]{43}$/);
    expect(Buffer.from(response.capability, "base64url")).toHaveLength(32);

    expect(harness.repository.sessionCount).toBe(1);
    expect(harness.repository.getSession(response.sessionId)).toBe(record);
    expect(record.bounds).toEqual(response.bounds);
    expect(record.phase).toBe("active");
    expect(record.authorizationGeneration).toBe(0);
    expect(record.reservationState).toBe("reserved");
    expect(record.settlementState).toBe("not_started");
    expect(record.warningReason).toBe("none");
    expect(record.limitState).toBe("none");
    expect(record.retryCount).toBe(0);
    expect(record.ledgerEntryIds).toEqual([]);
    expect(record.reportId).toBeNull();
    expect(record.createdAtServer).toBe(NOW.toISOString());
    expect(record.expiresAtServer).toBe(
      new Date(NOW.getTime() + SESSION_MAX_TTL_MS).toISOString(),
    );
    expect(
      Date.parse(record.expiresAtServer) - Date.parse(record.createdAtServer),
    ).toBeLessThanOrEqual(SESSION_MAX_TTL_MS);

    // The capability plaintext appears only in the response; server records
    // carry its SHA-256 hash and the recovery cookie hash.
    const capabilityHash =
      harness.repository.capabilityKernel.hash(response.capability);
    expect(record.capabilityChainHeadHash).toBe(capabilityHash);
    expect(record.capabilityChainHeadHash).not.toBe(response.capability);
    expect(record.recoveryCookieHash).toBe(recoveryCookie.hash);
    expect(record.recoveryCookieHash).not.toBe(recoveryCookie.value);
    expect(harness.repository.capabilityCount).toBe(1);
    const storedCapability = harness.repository.getCapability(capabilityHash);
    expect(storedCapability).not.toBeNull();
    expect(storedCapability?.capabilityHash).toBe(capabilityHash);
    expect(storedCapability?.sessionId).toBe(response.sessionId);
    expect(storedCapability?.consumed).toBe(false);
    expect(storedCapability?.revoked).toBe(false);

    const serializedServerState = JSON.stringify([record, storedCapability]);
    expect(serializedServerState).not.toContain(response.capability);
    expect(serializedServerState).not.toContain(recoveryCookie.value);
    expect(serializedServerState).not.toContain(sessionCookie.value);
    expect(JSON.stringify(storedCapability)).not.toContain(response.capability);

    // Both cookies are distinct, secure, path-scoped, and bounded by expiry.
    expect(sessionCookie.name).toBe(SESSION_COOKIE_NAME);
    expect(recoveryCookie.name).toBe(RECOVERY_COOKIE_NAME);
    expect(sessionCookie.value).not.toBe(recoveryCookie.value);
    for (const cookie of [sessionCookie, recoveryCookie]) {
      expect(cookie.setCookieHeader).toContain("Secure");
      expect(cookie.setCookieHeader).toContain("HttpOnly");
      expect(cookie.setCookieHeader).toContain("SameSite=Strict");
      expect(cookie.setCookieHeader).toContain("Path=/api/sessions");
      expect(cookie.setCookieHeader).toContain("Max-Age=86400");
      expect(cookie.maxAgeSeconds).toBe(86400);
    }

    // The session resolves through both hashed cookie indexes.
    const parsedSession = harness.cookieAuthority.parse(
      "session",
      sessionCookie.value,
    );
    const parsedRecovery = harness.cookieAuthority.parse(
      "recovery",
      recoveryCookie.value,
    );
    expect(parsedSession).not.toBeNull();
    expect(parsedRecovery).not.toBeNull();
    if (parsedSession && parsedRecovery) {
      expect(harness.repository.resolveCookie(parsedSession)).toEqual({
        ok: true,
        record,
      });
      expect(harness.repository.resolveCookie(parsedRecovery)).toEqual({
        ok: true,
        record,
      });
    }
  });

  it("accepts an explicit preset and explicit undefined defaults", async () => {
    const harness = createHarness();
    const result = await harness.sessionCreate.create({
      topic: "placeholder-topic",
      preset: "placeholder-preset",
      durationMinutes: undefined,
      spendCapDollars: undefined,
      cameraSelected: false,
      screenSelected: true,
    });
    expect(result.ok).toBe(true);
    if (result.ok) {
      expect(result.data.response.bounds.durationMinutes).toBe(10);
      expect(result.data.response.spendCapDollars).toBe(3);
      expect(result.data.response.sourceSelections).toEqual({
        microphone: true,
        camera: false,
        screen: true,
      });
    }
  });

  it("re-verifies fresh readiness with the selected duration and server time", async () => {
    const verify = vi.fn((input: ReadinessVerifyInput) =>
      makeDecision(input.durationMinutes, input.serverNow),
    );
    const explicit = createHarness({ verify });
    const explicitResult = await explicit.sessionCreate.create({
      ...VALID_REQUEST,
      durationMinutes: 5,
    });
    expect(explicitResult.ok).toBe(true);
    expect(verify).toHaveBeenCalledTimes(1);
    expect(verify).toHaveBeenCalledWith({
      durationMinutes: 5,
      serverNow: NOW,
    });

    const defaultVerify = vi.fn((input: ReadinessVerifyInput) =>
      makeDecision(input.durationMinutes, input.serverNow),
    );
    const defaults = createHarness({ verify: defaultVerify });
    const defaultResult = await defaults.sessionCreate.create(VALID_REQUEST);
    expect(defaultResult.ok).toBe(true);
    expect(defaultVerify).toHaveBeenCalledWith({
      durationMinutes: 10,
      serverNow: NOW,
    });
  });
});

describe("SessionCreate bounds and caps", () => {
  it("accepts exactly the supported durations", async () => {
    for (const durationMinutes of SUPPORTED_DURATION_MINUTES) {
      const harness = createHarness();
      const result = await harness.sessionCreate.create({
        ...VALID_REQUEST,
        durationMinutes,
      });
      expect(result.ok, `duration ${durationMinutes}`).toBe(true);
      if (result.ok) {
        expect(result.data.response.bounds.durationMinutes).toBe(
          durationMinutes,
        );
        expect(result.data.response.bounds.spendCapCents).toBe(300);
        expect(result.data.response.bounds.reservationCents).toBe(300);
      }
    }
  });

  it("reserves exactly each whole-dollar spend cap in integer cents", async () => {
    for (const spendCapDollars of SUPPORTED_SPEND_CAP_DOLLARS) {
      const harness = createHarness();
      const result = await harness.sessionCreate.create({
        ...VALID_REQUEST,
        spendCapDollars,
      });
      expect(result.ok, `cap ${spendCapDollars}`).toBe(true);
      if (result.ok) {
        const expectedCents = spendCapDollars * CENTS_PER_DOLLAR;
        expect(Number.isInteger(expectedCents)).toBe(true);
        expect(result.data.response.spendCapDollars).toBe(spendCapDollars);
        expect(result.data.response.bounds).toEqual({
          durationMinutes: 10,
          spendCapCents: expectedCents,
          reservationCents: expectedCents,
        });
        expect(result.data.record.reservationState).toBe("reserved");
      }
    }
  });

  it("bounds the session expiry by the configured repository ceiling", async () => {
    const harness = createHarness({ maxSessionTtlMs: 60 * 60 * 1000 });
    const result = await harness.sessionCreate.create(VALID_REQUEST);
    expect(result.ok).toBe(true);
    if (result.ok) {
      expect(result.data.record.expiresAtServer).toBe(
        new Date(NOW.getTime() + 60 * 60 * 1000).toISOString(),
      );
      expect(result.data.sessionCookie.maxAgeSeconds).toBe(3600);
      expect(result.data.recoveryCookie.maxAgeSeconds).toBe(3600);
    }
  });
});

describe("SessionCreate readiness re-verification", () => {
  async function expectBlocked(
    verify: (input: ReadinessVerifyInput) => ReadinessDecision,
  ): Promise<void> {
    const harness = createHarness({ verify });
    const result = await harness.sessionCreate.create(VALID_REQUEST);
    expect(result).toMatchObject({
      ok: false,
      error: {
        code: "readiness_blocked",
        retryable: false,
        nextActions: ["recheck_readiness"],
      },
    });
    expect(harness.repository.sessionCount).toBe(0);
    expect(harness.repository.capabilityCount).toBe(0);
  }

  it("rejects a blocked readiness decision", async () => {
    await expectBlocked(() =>
      makeDecision(10, NOW, {
        capturePermitted: false,
        reason: "attestation_too_old",
        validUntilServer: NOW.toISOString(),
        operatingWindowSeconds: 0,
      }),
    );
  });

  it("rejects a decision whose reason is not supported", async () => {
    await expectBlocked(() =>
      makeDecision(10, NOW, { reason: "binding_mismatch" }),
    );
  });

  it("rejects a decision with insufficient remaining freshness", async () => {
    const windowMs = requiredWindowSeconds(10) * 1000;
    await expectBlocked(() =>
      makeDecision(10, NOW, {
        validUntilServer: new Date(NOW.getTime() + windowMs - 1).toISOString(),
      }),
    );
  });

  it("rejects a decision with an insufficient operating window", async () => {
    await expectBlocked(() =>
      makeDecision(10, NOW, {
        operatingWindowSeconds: requiredWindowSeconds(10) - 1,
      }),
    );
  });

  it("rejects a stale decision whose remaining freshness no longer covers duration plus grace", async () => {
    const staleCheckedAt = new Date(NOW.getTime() - 10_000);
    await expectBlocked(() =>
      makeDecision(10, NOW, {
        checkedAtServer: staleCheckedAt.toISOString(),
        validUntilServer: new Date(
          staleCheckedAt.getTime() + requiredWindowSeconds(10) * 1000,
        ).toISOString(),
      }),
    );
  });

  it("rejects a decision issued too far in the future", async () => {
    const futureCheckedAt = new Date(
      NOW.getTime() + (READINESS_FUTURE_SKEW_LIMIT_SECONDS * 1000 + 1),
    );
    await expectBlocked(() =>
      makeDecision(10, NOW, {
        checkedAtServer: futureCheckedAt.toISOString(),
        validUntilServer: new Date(
          futureCheckedAt.getTime() + requiredWindowSeconds(10) * 1000,
        ).toISOString(),
      }),
    );
  });

  it("rejects malformed readiness decisions", async () => {
    await expectBlocked(() => null as unknown as ReadinessDecision);
    await expectBlocked(() => ({}) as ReadinessDecision);
    await expectBlocked(() =>
      makeDecision(10, NOW, { checkedAtServer: "not-a-date" }),
    );
    await expectBlocked(() =>
      makeDecision(10, NOW, { validUntilServer: "not-a-date" }),
    );
    await expectBlocked(() =>
      makeDecision(10, NOW, { operatingWindowSeconds: Number.NaN }),
    );
  });

  it("accepts the exact freshness and future-skew boundaries", async () => {
    const exactWindowMs = requiredWindowSeconds(10) * 1000;
    const exact = createHarness({
      verify: () =>
        makeDecision(10, NOW, {
          validUntilServer: new Date(NOW.getTime() + exactWindowMs).toISOString(),
        }),
    });
    expect((await exact.sessionCreate.create(VALID_REQUEST)).ok).toBe(true);

    const skewLimit = createHarness({
      verify: () => {
        const checkedAt = new Date(
          NOW.getTime() + READINESS_FUTURE_SKEW_LIMIT_SECONDS * 1000,
        );
        return makeDecision(10, NOW, {
          checkedAtServer: checkedAt.toISOString(),
          validUntilServer: new Date(
            checkedAt.getTime() + exactWindowMs,
          ).toISOString(),
        });
      },
    });
    expect((await skewLimit.sessionCreate.create(VALID_REQUEST)).ok).toBe(true);
  });

  it("fails closed with internal_error when the readiness verifier throws", async () => {
    const harness = createHarness({
      verify: () => {
        throw new Error("verifier exploded");
      },
    });
    const result = await harness.sessionCreate.create(VALID_REQUEST);
    expect(result).toMatchObject({
      ok: false,
      error: {
        code: "internal_error",
        retryable: true,
        nextActions: ["recheck_readiness"],
      },
    });
    expect(harness.repository.sessionCount).toBe(0);
    expect(harness.repository.capabilityCount).toBe(0);
  });
});

describe("SessionCreate request validation", () => {
  it("rejects malformed request shapes without readiness checks or mutations", async () => {
    const verify = vi.fn((input: ReadinessVerifyInput) =>
      makeDecision(input.durationMinutes, input.serverNow),
    );
    const harness = createHarness({ verify });
    const invalidInputs: unknown[] = [
      null,
      undefined,
      "not-an-object",
      42,
      [],
      {},
      { topic: "placeholder-topic", cameraSelected: true },
      { topic: "placeholder-topic", screenSelected: false },
      { topic: "", cameraSelected: true, screenSelected: false },
      { topic: "   ", cameraSelected: true, screenSelected: false },
      { topic: 42, cameraSelected: true, screenSelected: false },
      {
        topic: "placeholder-topic",
        preset: 42,
        cameraSelected: true,
        screenSelected: false,
      },
      {
        topic: "placeholder-topic",
        preset: "",
        cameraSelected: true,
        screenSelected: false,
      },
      {
        topic: "placeholder-topic",
        preset: "   ",
        cameraSelected: true,
        screenSelected: false,
      },
      {
        topic: "placeholder-topic",
        durationMinutes: 0,
        cameraSelected: true,
        screenSelected: false,
      },
      {
        topic: "placeholder-topic",
        durationMinutes: 6,
        cameraSelected: true,
        screenSelected: false,
      },
      {
        topic: "placeholder-topic",
        durationMinutes: 20,
        cameraSelected: true,
        screenSelected: false,
      },
      {
        topic: "placeholder-topic",
        durationMinutes: "10",
        cameraSelected: true,
        screenSelected: false,
      },
      {
        topic: "placeholder-topic",
        durationMinutes: null,
        cameraSelected: true,
        screenSelected: false,
      },
      {
        topic: "placeholder-topic",
        durationMinutes: 10.5,
        cameraSelected: true,
        screenSelected: false,
      },
      {
        topic: "placeholder-topic",
        spendCapDollars: 0,
        cameraSelected: true,
        screenSelected: false,
      },
      {
        topic: "placeholder-topic",
        spendCapDollars: 6,
        cameraSelected: true,
        screenSelected: false,
      },
      {
        topic: "placeholder-topic",
        spendCapDollars: 1.5,
        cameraSelected: true,
        screenSelected: false,
      },
      {
        topic: "placeholder-topic",
        spendCapDollars: "3",
        cameraSelected: true,
        screenSelected: false,
      },
      {
        topic: "placeholder-topic",
        spendCapDollars: null,
        cameraSelected: true,
        screenSelected: false,
      },
      {
        topic: "placeholder-topic",
        cameraSelected: "true",
        screenSelected: false,
      },
      {
        topic: "placeholder-topic",
        cameraSelected: true,
        screenSelected: 0,
      },
      {
        topic: "placeholder-topic",
        cameraSelected: true,
        screenSelected: false,
        microphoneSelected: true,
      },
    ];

    for (const input of invalidInputs) {
      const result = await harness.sessionCreate.create(input);
      expect(result, JSON.stringify(input)).toMatchObject({
        ok: false,
        error: {
          code: "malformed_request",
          retryable: false,
          nextActions: ["return_to_setup"],
        },
      });
    }
    expect(verify).not.toHaveBeenCalled();
    expect(harness.repository.sessionCount).toBe(0);
    expect(harness.repository.capabilityCount).toBe(0);
  });
});

describe("SessionCreate dependencies and failure atomicity", () => {
  it("requires a matching process epoch and all injected seams", () => {
    const time = createClock(NOW);
    const repository = new SessionRepository({
      clock: time.clock,
      processEpoch: PROCESS_EPOCH,
    });
    const matchingCookies = new CookieAuthority({
      processEpoch: repository.processEpoch,
    });
    const mismatchedCookies = new CookieAuthority({
      processEpoch: "epoch-fixture-other",
    });
    const readinessVerifier = {
      verify: (input: ReadinessVerifyInput) =>
        makeDecision(input.durationMinutes, input.serverNow),
    };

    expect(
      () =>
        new SessionCreate({
          repository,
          cookieAuthority: mismatchedCookies,
          readinessVerifier,
          clock: time.clock,
        }),
    ).toThrow(RangeError);

    expect(
      () => new SessionCreate(null as unknown as SessionCreateOptions),
    ).toThrow(TypeError);
    expect(
      () =>
        new SessionCreate({
          cookieAuthority: matchingCookies,
          readinessVerifier,
          clock: time.clock,
        } as unknown as SessionCreateOptions),
    ).toThrow(TypeError);
    expect(
      () =>
        new SessionCreate({
          repository,
          readinessVerifier,
          clock: time.clock,
        } as unknown as SessionCreateOptions),
    ).toThrow(TypeError);
    expect(
      () =>
        new SessionCreate({
          repository,
          cookieAuthority: matchingCookies,
          clock: time.clock,
        } as unknown as SessionCreateOptions),
    ).toThrow(TypeError);
    expect(
      () =>
        new SessionCreate({
          repository,
          cookieAuthority: matchingCookies,
          readinessVerifier,
        } as unknown as SessionCreateOptions),
    ).toThrow(TypeError);
  });

  it("uses the injected session-id generator and fails closed without disturbing an existing session", async () => {
    const harness = createHarness({
      generateSessionId: () => "session-fixture-fixed",
    });
    const first = await harness.sessionCreate.create(VALID_REQUEST);
    expect(first.ok).toBe(true);
    if (!first.ok) {
      return;
    }
    expect(first.data.response.sessionId).toBe("session-fixture-fixed");

    const second = await harness.sessionCreate.create(VALID_REQUEST);
    expect(second).toMatchObject({
      ok: false,
      error: { code: "internal_error", retryable: true },
    });
    expect(harness.repository.sessionCount).toBe(1);
    expect(harness.repository.capabilityCount).toBe(1);
    expect(harness.repository.getSession("session-fixture-fixed")).toBe(
      first.data.record,
    );
    expect(first.data.record.capabilityChainHeadHash).toBe(
      harness.repository.capabilityKernel.hash(first.data.response.capability),
    );
  });

  it("rejects an invalid generated session id without creating records", async () => {
    const harness = createHarness({ generateSessionId: () => "" });
    const result = await harness.sessionCreate.create(VALID_REQUEST);
    expect(result).toMatchObject({
      ok: false,
      error: { code: "internal_error", retryable: true },
    });
    expect(harness.repository.sessionCount).toBe(0);
    expect(harness.repository.capabilityCount).toBe(0);
  });
});
