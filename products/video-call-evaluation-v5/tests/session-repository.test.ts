import { createHash } from "node:crypto";
import { describe, expect, it } from "vitest";

import type { Clock, SessionRecord } from "../lib/contracts";
import { CookieAuthority } from "../lib/session/cookies";
import {
  SESSION_MAX_TTL_MS,
  SessionRepository,
  type SessionRepositoryOptions,
} from "../lib/session/repository";

const NOW = new Date("2026-01-01T00:00:00.000Z");
const EXPIRES_AT = new Date(NOW.getTime() + 60 * 60 * 1000);
const PROCESS_EPOCH = "epoch-fixture-a";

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

function hashHex(value: string): string {
  return createHash("sha256").update(value, "utf8").digest("hex");
}

function makeRecord(overrides: Partial<SessionRecord> = {}): SessionRecord {
  return {
    sessionId: "session-fixture-1",
    recoveryCookieHash: hashHex("recovery-cookie-1"),
    capabilityChainHeadHash: hashHex("capability-hash-1"),
    capabilityChainHeadIssuedAtServer: NOW.toISOString(),
    phase: "active",
    bounds: {
      durationMinutes: 10,
      spendCapCents: 300,
      reservationCents: 300,
    },
    sourceSelections: { microphone: true, camera: true, screen: false },
    authorizationGeneration: 0,
    warningReason: "none",
    limitState: "none",
    reservationState: "reserved",
    settlementState: "not_started",
    ledgerEntryIds: [],
    retryCount: 0,
    reportId: null,
    createdAtServer: NOW.toISOString(),
    expiresAtServer: EXPIRES_AT.toISOString(),
    ...overrides,
  };
}

function setup(options: Partial<SessionRepositoryOptions> = {}) {
  const time = createClock(NOW);
  const repository = new SessionRepository({
    clock: time.clock,
    processEpoch: PROCESS_EPOCH,
    ...options,
  });
  const cookies = new CookieAuthority({
    processEpoch: repository.processEpoch,
  });
  const sessionCookie = cookies.mintSessionCookie(EXPIRES_AT, NOW);
  const recoveryCookie = cookies.mintRecoveryCookie(EXPIRES_AT, NOW);
  const record = makeRecord({
    recoveryCookieHash: recoveryCookie.hash,
  });
  repository.createSession({
    record,
    sessionCookieHash: sessionCookie.hash,
  });
  return { time, repository, cookies, sessionCookie, recoveryCookie, record };
}

function setupWithCapability() {
  const base = setup();
  const kernel = base.repository.capabilityKernel;
  const initial = kernel.issue({
    sessionId: base.record.sessionId,
    issuedAtServer: NOW,
    expiresAtServer: EXPIRES_AT,
  });
  base.record.capabilityChainHeadHash = initial.record.capabilityHash;
  base.repository.storeCapability(initial.record);
  return { ...base, kernel, initial };
}

describe("SessionRepository construction", () => {
  it("carries an opaque per-process epoch and defaults to a 24-hour ceiling", () => {
    const clock = createClock(NOW);
    const first = new SessionRepository({ clock: clock.clock });
    const second = new SessionRepository({ clock: clock.clock });

    expect(first.processEpoch).toMatch(/^[A-Za-z0-9_-]{1,64}$/);
    expect(first.processEpoch).not.toBe(second.processEpoch);
    expect(first.maxSessionTtlMs).toBe(SESSION_MAX_TTL_MS);
    expect(SESSION_MAX_TTL_MS).toBe(24 * 60 * 60 * 1000);

    const injected = new SessionRepository({
      clock: clock.clock,
      processEpoch: "epoch-fixture-b",
      maxSessionTtlMs: 60_000,
    });
    expect(injected.processEpoch).toBe("epoch-fixture-b");
    expect(injected.maxSessionTtlMs).toBe(60_000);
  });

  it("rejects malformed options", () => {
    const clock = createClock(NOW);
    expect(
      () => new SessionRepository(null as unknown as SessionRepositoryOptions),
    ).toThrow(TypeError);
    expect(() => new SessionRepository({} as SessionRepositoryOptions)).toThrow(
      TypeError,
    );
    expect(
      () =>
        new SessionRepository({
          clock: { nowServer: "nope" } as unknown as Clock,
        }),
    ).toThrow(TypeError);
    for (const badEpoch of ["", "has.dot", "has space", "a".repeat(65), 5]) {
      expect(
        () =>
          new SessionRepository({
            clock: clock.clock,
            processEpoch: badEpoch as unknown as string,
          }),
      ).toThrow(TypeError);
    }
    for (const badTtl of [0, -1, 1.5, SESSION_MAX_TTL_MS + 1, Number.NaN]) {
      expect(
        () =>
          new SessionRepository({
            clock: clock.clock,
            maxSessionTtlMs: badTtl,
          }),
      ).toThrow(RangeError);
    }
  });
});

describe("SessionRepository storage and lookup", () => {
  it("stores sessions keyed by sessionId and indexes both cookie hashes", () => {
    const { repository, record, sessionCookie, recoveryCookie } = setup();

    expect(repository.sessionCount).toBe(1);
    expect(repository.hasSession(record.sessionId)).toBe(true);
    expect(repository.getSession(record.sessionId)).toBe(record);
    expect(repository.resolveSession(record.sessionId)).toEqual({
      ok: true,
      record,
    });

    expect(repository.lookupByCookieHash(sessionCookie.hash)).toBe(record);
    expect(repository.lookupByCookieHash(recoveryCookie.hash)).toBe(record);
    expect(repository.getSessionBySessionCookieHash(sessionCookie.hash)).toBe(
      record,
    );
    expect(repository.getSessionByRecoveryCookieHash(recoveryCookie.hash)).toBe(
      record,
    );
    expect(
      repository.getSessionBySessionCookieHash(recoveryCookie.hash),
    ).toBeNull();
    expect(
      repository.getSessionByRecoveryCookieHash(sessionCookie.hash),
    ).toBeNull();
    expect(repository.lookupByCookieHash("not-a-hash")).toBeNull();
    expect(repository.lookupByCookieHash(hashHex("unknown-cookie"))).toBeNull();
    expect(repository.getSession("session-missing")).toBeNull();
    expect(repository.resolveSession("session-missing")).toEqual({
      ok: false,
      code: "session_not_found",
    });
  });

  it("rejects duplicate ids, duplicate cookie hashes, and malformed records", () => {
    const { repository, sessionCookie, recoveryCookie } = setup();

    expect(() =>
      repository.createSession({
        record: makeRecord({ recoveryCookieHash: hashHex("other-recovery") }),
        sessionCookieHash: hashHex("other-session"),
      }),
    ).toThrow(/already exists/);

    expect(() =>
      repository.createSession({
        record: makeRecord({
          sessionId: "session-fixture-2",
          recoveryCookieHash: hashHex("other-recovery"),
        }),
        sessionCookieHash: sessionCookie.hash,
      }),
    ).toThrow(/already bound/);

    expect(() =>
      repository.createSession({
        record: makeRecord({
          sessionId: "session-fixture-3",
          recoveryCookieHash: recoveryCookie.hash,
        }),
        sessionCookieHash: hashHex("other-session"),
      }),
    ).toThrow(/already bound/);

    expect(() =>
      repository.createSession({
        record: makeRecord({
          sessionId: "session-fixture-4",
          recoveryCookieHash: sessionCookie.hash,
        }),
        sessionCookieHash: sessionCookie.hash,
      }),
    ).toThrow(/distinct/);

    expect(() =>
      repository.createSession({
        record: makeRecord({ sessionId: "session-fixture-5" }),
        sessionCookieHash: "not-a-hash",
      }),
    ).toThrow(TypeError);

    expect(() =>
      repository.createSession({
        record: makeRecord({
          sessionId: "session-fixture-6",
          recoveryCookieHash: "not-a-hash",
        }),
        sessionCookieHash: hashHex("fresh-session-cookie"),
      }),
    ).toThrow(TypeError);

    expect(repository.sessionCount).toBe(1);
  });

  it("enforces the absolute 24-hour expiry ceiling at creation", () => {
    const clock = createClock(NOW);
    const repository = new SessionRepository({
      clock: clock.clock,
      processEpoch: PROCESS_EPOCH,
    });

    const exact = makeRecord({
      sessionId: "session-exact",
      recoveryCookieHash: hashHex("recovery-exact"),
      expiresAtServer: new Date(NOW.getTime() + SESSION_MAX_TTL_MS).toISOString(),
    });
    expect(
      repository.createSession({
        record: exact,
        sessionCookieHash: hashHex("session-exact"),
      }),
    ).toBe(exact);

    expect(() =>
      repository.createSession({
        record: makeRecord({
          sessionId: "session-too-long",
          recoveryCookieHash: hashHex("recovery-too-long"),
          expiresAtServer: new Date(
            NOW.getTime() + SESSION_MAX_TTL_MS + 1,
          ).toISOString(),
        }),
        sessionCookieHash: hashHex("session-too-long"),
      }),
    ).toThrow(RangeError);

    expect(() =>
      repository.createSession({
        record: makeRecord({
          sessionId: "session-zero",
          recoveryCookieHash: hashHex("recovery-zero"),
          expiresAtServer: NOW.toISOString(),
        }),
        sessionCookieHash: hashHex("session-zero"),
      }),
    ).toThrow(RangeError);

    expect(() =>
      repository.createSession({
        record: makeRecord({
          sessionId: "session-bad-time",
          recoveryCookieHash: hashHex("recovery-bad-time"),
          expiresAtServer: "not-a-date",
        }),
        sessionCookieHash: hashHex("session-bad-time"),
      }),
    ).toThrow(RangeError);
  });

  it("expires sessions at their absolute expiry and deletes them on request", () => {
    const { repository, record, time, sessionCookie } = setup();

    time.set(new Date(EXPIRES_AT.getTime() - 1));
    expect(repository.getSession(record.sessionId)).toBe(record);
    expect(repository.resolveSession(record.sessionId)).toEqual({
      ok: true,
      record,
    });

    time.set(EXPIRES_AT);
    expect(repository.getSession(record.sessionId)).toBeNull();
    expect(repository.resolveSession(record.sessionId)).toEqual({
      ok: false,
      code: "session_expired",
    });
    expect(repository.lookupByCookieHash(sessionCookie.hash)).toBeNull();

    expect(repository.deleteSession(record.sessionId)).toBe(true);
    expect(repository.deleteSession(record.sessionId)).toBe(false);
    expect(repository.sessionCount).toBe(0);
    expect(repository.hasSession(record.sessionId)).toBe(false);
    expect(repository.lookupByCookieHash(sessionCookie.hash)).toBeNull();
  });
});

describe("SessionRepository cookie resolution and process loss", () => {
  it("resolves a cookie from the current process epoch to its session", () => {
    const { repository, cookies, sessionCookie, recoveryCookie, record } =
      setup();
    const parsedSession = cookies.parse("session", sessionCookie.value);
    const parsedRecovery = cookies.parse("recovery", recoveryCookie.value);

    expect(parsedSession).not.toBeNull();
    expect(parsedRecovery).not.toBeNull();
    if (parsedSession && parsedRecovery) {
      expect(repository.resolveCookie(parsedSession)).toEqual({
        ok: true,
        record,
      });
      expect(repository.resolveCookie(parsedRecovery)).toEqual({
        ok: true,
        record,
      });
    }
  });

  it("yields process_loss for a cookie from a different process epoch and fabricates no continuity", () => {
    const first = setup();
    const secondTime = createClock(NOW);
    const second = new SessionRepository({
      clock: secondTime.clock,
      processEpoch: "epoch-fixture-b",
    });
    const secondCookies = new CookieAuthority({
      processEpoch: second.processEpoch,
    });

    const parsed = first.cookies.parse(
      "session",
      first.sessionCookie.value,
    );
    expect(parsed).not.toBeNull();
    if (parsed) {
      expect(second.resolveCookie(parsed)).toEqual({
        ok: false,
        code: "process_loss",
      });
    }
    expect(second.sessionCount).toBe(0);
    expect(second.getSession(first.record.sessionId)).toBeNull();
    expect(second.resolveSession(first.record.sessionId)).toEqual({
      ok: false,
      code: "session_not_found",
    });

    // The expiry response keeps Max-Age=0 and identical attributes, so the
    // stale browser cookie is cleared instead of implying continuity.
    const expired = secondCookies.expireAll();
    expect(expired.session).toBe(
      "rehearsal_session=; Max-Age=0; Secure; HttpOnly; SameSite=Strict; Path=/api/sessions",
    );
    expect(expired.recovery).toBe(
      "rehearsal_recovery=; Max-Age=0; Secure; HttpOnly; SameSite=Strict; Path=/api/sessions",
    );
  });

  it("returns session_not_found for an unknown cookie in the same process epoch", () => {
    const { repository, cookies } = setup();
    const unknown = cookies.mintSessionCookie(EXPIRES_AT, NOW);
    const parsed = cookies.parse("session", unknown.value);
    expect(parsed).not.toBeNull();
    if (parsed) {
      expect(repository.resolveCookie(parsed)).toEqual({
        ok: false,
        code: "session_not_found",
      });
    }
    expect(
      repository.resolveCookie(
        null as unknown as NonNullable<ReturnType<typeof cookies.parse>>,
      ),
    ).toEqual({ ok: false, code: "session_not_found" });
  });
});

describe("SessionRepository capability storage and consumption", () => {
  it("stores hash-only capability records and rejects duplicates or malformed records", () => {
    const { repository, kernel } = setupWithCapability();
    const issued = kernel.issue({
      sessionId: "session-fixture-1",
      issuedAtServer: NOW,
      expiresAtServer: EXPIRES_AT,
    });

    expect(repository.capabilityCount).toBe(1);
    expect(repository.getCapability(issued.record.capabilityHash)).toBeNull();

    repository.storeCapability(issued.record);
    expect(repository.getCapability(issued.record.capabilityHash)).toBe(
      issued.record,
    );
    expect(repository.capabilityCount).toBe(2);
    expect(() => repository.storeCapability(issued.record)).toThrow(
      /already exists/,
    );
    expect(() =>
      repository.storeCapability({
        ...issued.record,
        capabilityHash: "not-a-hash",
      }),
    ).toThrow(TypeError);
    expect(() =>
      repository.storeCapability({ ...issued.record, sessionId: "" }),
    ).toThrow(TypeError);
    expect(() =>
      repository.storeCapability(null as unknown as typeof issued.record),
    ).toThrow(TypeError);
  });

  it("consumes one capability and issues exactly one distinct successor in the same session", () => {
    const { repository, kernel, initial, record } = setupWithCapability();
    const serverNow = new Date(NOW.getTime() + 1000);

    const result = repository.consumeCapability({
      sessionId: record.sessionId,
      capability: initial.capability,
      serverNow,
    });

    expect(result.ok).toBe(true);
    if (!result.ok) {
      return;
    }
    const successor = result.successor;
    expect(successor.capability).not.toBe(initial.capability);
    expect(successor.capability).toHaveLength(43);
    expect(successor.record.capabilityHash).toBe(
      kernel.hash(successor.capability),
    );
    expect(successor.record.capabilityHash).not.toBe(
      initial.record.capabilityHash,
    );
    expect(successor.record.sessionId).toBe(record.sessionId);
    expect(successor.record.consumed).toBe(false);
    expect(successor.record.issuedAtServer).toBe(serverNow.toISOString());
    expect(successor.record.expiresAtServer).toBe(EXPIRES_AT.toISOString());

    expect(repository.getCapability(initial.record.capabilityHash)).toEqual({
      ...initial.record,
      consumed: true,
    });
    expect(
      repository.getCapability(successor.record.capabilityHash),
    ).toBe(successor.record);
    expect(repository.capabilityCount).toBe(2);
    expect(record.capabilityChainHeadHash).toBe(
      successor.record.capabilityHash,
    );
    expect(record.capabilityChainHeadIssuedAtServer).toBe(
      serverNow.toISOString(),
    );

    // Only hashes are stored; neither plaintext capability appears in any
    // server-side record.
    const stored = JSON.stringify([
      record,
      repository.getCapability(initial.record.capabilityHash),
      repository.getCapability(successor.record.capabilityHash),
    ]);
    expect(stored).not.toContain(initial.capability);
    expect(stored).not.toContain(successor.capability);

    // The successor is the single next link in the chain.
    const second = repository.consumeCapability({
      sessionId: record.sessionId,
      capability: successor.capability,
      serverNow: new Date(NOW.getTime() + 2000),
    });
    expect(second.ok).toBe(true);
    if (second.ok) {
      expect(second.successor.record.capabilityHash).not.toBe(
        successor.record.capabilityHash,
      );
      expect(repository.capabilityCount).toBe(3);
      expect(record.capabilityChainHeadHash).toBe(
        second.successor.record.capabilityHash,
      );
    }
  });

  it("fails closed with invalid_capability and no mutation for every rejected class", () => {
    const { repository, kernel, initial, record } = setupWithCapability();
    const chainHeadBefore = record.capabilityChainHeadHash;
    const issuedAtBefore = record.capabilityChainHeadIssuedAtServer;
    const recordBefore = JSON.stringify(record);
    const capabilityBefore = JSON.stringify(initial.record);

    const unknownValue = kernel.generateValue();
    const otherSessionRecord = makeRecord({
      sessionId: "session-fixture-2",
      recoveryCookieHash: hashHex("recovery-cookie-2"),
    });
    repository.createSession({
      record: otherSessionRecord,
      sessionCookieHash: hashHex("session-cookie-2"),
    });

    const cases: Array<{
      name: string;
      capability: string;
      sessionId: string;
      serverNow: Date;
      reason: string;
    }> = [
      {
        name: "malformed capability",
        capability: "short",
        sessionId: record.sessionId,
        serverNow: NOW,
        reason: "malformed",
      },
      {
        name: "unknown capability",
        capability: unknownValue,
        sessionId: record.sessionId,
        serverNow: NOW,
        reason: "unknown",
      },
      {
        name: "expired capability",
        capability: initial.capability,
        sessionId: record.sessionId,
        serverNow: EXPIRES_AT,
        reason: "expired",
      },
      {
        name: "cross-session capability",
        capability: initial.capability,
        sessionId: otherSessionRecord.sessionId,
        serverNow: NOW,
        reason: "cross_session",
      },
    ];

    for (const testCase of cases) {
      const result = repository.consumeCapability({
        sessionId: testCase.sessionId,
        capability: testCase.capability,
        serverNow: testCase.serverNow,
      });
      expect(result, testCase.name).toEqual({
        ok: false,
        code: "invalid_capability",
        reason: testCase.reason,
      });
    }

    // A revoked capability fails closed too.
    expect(repository.revokeCapability(initial.record.capabilityHash)).toBe(
      true,
    );
    const revoked = repository.consumeCapability({
      sessionId: record.sessionId,
      capability: initial.capability,
      serverNow: NOW,
    });
    expect(revoked).toEqual({
      ok: false,
      code: "invalid_capability",
      reason: "revoked",
    });
    expect(repository.revokeCapability(hashHex("missing"))).toBe(false);

    // Restore the unrevoked record for the duplicate check.
    initial.record.revoked = false;
    expect(repository.capabilityCount).toBe(1);
    expect(record.capabilityChainHeadHash).toBe(chainHeadBefore);
    expect(record.capabilityChainHeadIssuedAtServer).toBe(issuedAtBefore);
    expect(JSON.stringify(initial.record)).toBe(capabilityBefore);
    expect(JSON.stringify(record)).toBe(recordBefore);
    expect(otherSessionRecord.capabilityChainHeadHash).toBe(
      makeRecord().capabilityChainHeadHash,
    );
  });

  it("fails closed when a capability is replayed after consumption", () => {
    const { repository, initial, record } = setupWithCapability();
    const first = repository.consumeCapability({
      sessionId: record.sessionId,
      capability: initial.capability,
      serverNow: NOW,
    });
    expect(first.ok).toBe(true);
    if (!first.ok) {
      return;
    }
    const chainHeadAfterFirst = record.capabilityChainHeadHash;
    const countAfterFirst = repository.capabilityCount;

    const replay = repository.consumeCapability({
      sessionId: record.sessionId,
      capability: initial.capability,
      serverNow: new Date(NOW.getTime() + 1000),
    });
    expect(replay).toEqual({
      ok: false,
      code: "invalid_capability",
      reason: "duplicate",
    });
    expect(record.capabilityChainHeadHash).toBe(chainHeadAfterFirst);
    expect(repository.capabilityCount).toBe(countAfterFirst);
    expect(
      repository.getCapability(first.successor.record.capabilityHash)?.consumed,
    ).toBe(false);
  });

  it("fails closed when the session is expired even if the capability is unexpired", () => {
    const { repository, kernel, record, time } = setupWithCapability();
    const longCapability = kernel.issue({
      sessionId: record.sessionId,
      issuedAtServer: NOW,
      expiresAtServer: new Date(NOW.getTime() + 2 * 60 * 60 * 1000),
    });
    repository.storeCapability(longCapability.record);
    const chainHeadBefore = record.capabilityChainHeadHash;
    const countBefore = repository.capabilityCount;

    time.set(new Date(EXPIRES_AT.getTime() + 1000));
    const result = repository.consumeCapability({
      sessionId: record.sessionId,
      capability: longCapability.capability,
      serverNow: new Date(EXPIRES_AT.getTime() + 1000),
    });
    expect(result).toEqual({
      ok: false,
      code: "invalid_capability",
      reason: "expired",
    });
    expect(record.capabilityChainHeadHash).toBe(chainHeadBefore);
    expect(repository.capabilityCount).toBe(countBefore);
    expect(longCapability.record.consumed).toBe(false);
  });

  it("rejects malformed consumption requests without mutating state", () => {
    const { repository, initial, record } = setupWithCapability();
    const chainHeadBefore = record.capabilityChainHeadHash;

    const requests = [
      null,
      { sessionId: "", capability: initial.capability, serverNow: NOW },
      { sessionId: record.sessionId, capability: "short", serverNow: NOW },
      {
        sessionId: record.sessionId,
        capability: initial.capability,
        serverNow: new Date("not-a-date"),
      },
    ];
    for (const request of requests) {
      const result = repository.consumeCapability(
        request as unknown as Parameters<
          SessionRepository["consumeCapability"]
        >[0],
      );
      expect(result).toEqual({
        ok: false,
        code: "invalid_capability",
        reason: "malformed",
      });
    }
    expect(record.capabilityChainHeadHash).toBe(chainHeadBefore);
    expect(initial.record.consumed).toBe(false);
    expect(repository.capabilityCount).toBe(1);
  });
});
