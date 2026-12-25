import { createHash } from "node:crypto";

import { describe, expect, it, vi } from "vitest";

import type { ErrorCode } from "../contracts";
import {
  CAPABILITY_TOKEN_LENGTH,
  CapabilityChain,
  DEFAULT_CAPABILITY_TTL_MS,
  type CapabilityChainOptions,
  type CapabilityErrorCode,
  type ConsumeResult,
  type MutationCallback,
  type MutationContext,
  type MutationResult,
} from "./chain";

const NOW = "2026-12-25T00:00:00.000Z";
const ONE_MINUTE_LATER = "2026-12-25T00:01:00.000Z";
const ONE_MINUTE_BEFORE_EXPIRY = "2026-12-25T23:59:00.000Z";
const AT_EXPIRY = "2026-12-26T00:00:00.000Z";
const BASE64URL_43 = /^[A-Za-z0-9_-]{43}$/;
const UNKNOWN_WELL_FORMED_TOKEN = "z".repeat(CAPABILITY_TOKEN_LENGTH);

type OkResult = { readonly ok: true };
type ErrResult = { readonly ok: false; readonly error: string };

function requireOk<T extends OkResult | ErrResult>(
  result: T,
): Extract<T, OkResult> {
  if (!result.ok) {
    throw new Error(`expected ok result, got ${result.error}`);
  }
  return result as Extract<T, OkResult>;
}

function sha256Hex(value: string): string {
  return createHash("sha256").update(value, "utf8").digest("hex");
}

function createClock(start = NOW) {
  let current = start;
  return {
    now: () => current,
    set: (next: string) => {
      current = next;
    },
  };
}

function createHarness(options: Partial<CapabilityChainOptions> = {}) {
  const clock = createClock();
  const chain = new CapabilityChain({ now: clock.now, ...options });
  return { chain, clock };
}

function createSequentialGenerator() {
  const generated: string[] = [];
  const generateCapability = (): string => {
    const token = Buffer.alloc(32, generated.length + 1).toString("base64url");
    generated.push(token);
    return token;
  };
  return { generateCapability, generated };
}

function createDeferred<T>() {
  let resolve!: (value: T | PromiseLike<T>) => void;
  let reject!: (reason?: unknown) => void;
  const promise = new Promise<T>((res, rej) => {
    resolve = res;
    reject = rej;
  });
  return { promise, resolve, reject };
}

function okMutation(): MutationResult {
  return { ok: true };
}

type InspectableChain = {
  readonly tokens: ReadonlyMap<
    string,
    {
      readonly sessionId: string;
      readonly status: string;
      readonly expiresAtMs: number;
    }
  >;
  readonly sessions: ReadonlyMap<
    string,
    {
      readonly headCapability: string | null;
      readonly headHash: string | null;
    }
  >;
};

function inspect(chain: CapabilityChain): InspectableChain {
  return chain as unknown as InspectableChain;
}

describe("capability chain issuance", () => {
  it("issues exactly one opaque 43-character base64url head capability per call", () => {
    const { chain } = createHarness();
    const issued = new Set<string>();
    const expectedExpiry = new Date(
      Date.parse(NOW) + DEFAULT_CAPABILITY_TTL_MS,
    ).toISOString();

    for (let index = 0; index < 25; index += 1) {
      const sessionId = `session-${index}`;
      const result = chain.issueInitial(sessionId);
      const issuedResult = requireOk(result);

      expect(issuedResult.sessionId).toBe(sessionId);
      expect(issuedResult.capability).toMatch(BASE64URL_43);
      expect(issuedResult.capability).toHaveLength(CAPABILITY_TOKEN_LENGTH);
      expect(Buffer.from(issuedResult.capability, "base64url")).toHaveLength(32);
      expect(issuedResult.capabilityExpiresAt).toBe(expectedExpiry);
      expect(issuedResult.chainEpoch).toBe(0);
      expect(issued.has(issuedResult.capability)).toBe(false);
      issued.add(issuedResult.capability);
    }

    expect(issued.size).toBe(25);
  });

  it("returns the raw head exactly once and rejects duplicate initial issuance", async () => {
    const { chain } = createHarness();
    const first = requireOk(chain.issueInitial("session-1"));

    const duplicate = chain.issueInitial("session-1");
    expect(duplicate).toEqual({ ok: false, error: "MALFORMED_INPUT" });

    const recovery = requireOk(await chain.readHeadForRecovery("session-1"));
    expect(recovery.headCapability).toBe(first.capability);
    expect(recovery.chainEpoch).toBe(0);
  });

  it("never reuses a token value when an injected generator collides", async () => {
    const fixedToken = Buffer.alloc(32, 7).toString("base64url");
    const chain = new CapabilityChain({
      now: createClock().now,
      generateCapability: () => fixedToken,
    });

    const first = requireOk(chain.issueInitial("session-1"));
    expect(first.capability).toBe(fixedToken);

    expect(chain.issueInitial("session-2")).toEqual({
      ok: false,
      error: "MALFORMED_INPUT",
    });
    expect(await chain.readHeadForRecovery("session-2")).toEqual({
      ok: false,
      error: "SESSION_NOT_FOUND",
    });

    const secondToken = Buffer.alloc(32, 8).toString("base64url");
    const queue = [fixedToken, fixedToken, secondToken];
    let queueIndex = 0;
    const collidingChain = new CapabilityChain({
      now: createClock().now,
      generateCapability: () => queue[Math.min(queueIndex++, queue.length - 1)],
    });
    const initial = requireOk(collidingChain.issueInitial("session-1"));
    expect(initial.capability).toBe(fixedToken);

    let mutationCalls = 0;
    const consumed = requireOk(
      await collidingChain.consume("session-1", fixedToken, () => {
        mutationCalls += 1;
        return okMutation();
      }),
    );
    expect(mutationCalls).toBe(1);
    expect(consumed.successor).toBe(secondToken);
    expect(consumed.successor).not.toBe(fixedToken);
  });

  it("rejects malformed or throwing token generators fail-closed", async () => {
    const shortChain = new CapabilityChain({
      now: createClock().now,
      generateCapability: () => "too-short",
    });
    expect(shortChain.issueInitial("session-1")).toEqual({
      ok: false,
      error: "MALFORMED_INPUT",
    });
    expect(await shortChain.readHeadForRecovery("session-1")).toEqual({
      ok: false,
      error: "SESSION_NOT_FOUND",
    });

    const throwingChain = new CapabilityChain({
      now: createClock().now,
      generateCapability: () => {
        throw new Error("generator failed");
      },
    });
    expect(throwingChain.issueInitial("session-1")).toEqual({
      ok: false,
      error: "MALFORMED_INPUT",
    });
  });

  it("uses an injected expiry and rejects malformed or non-future expiry", async () => {
    const { chain, clock } = createHarness();

    const fixed = requireOk(
      chain.issueInitial("session-1", { expiresAt: ONE_MINUTE_BEFORE_EXPIRY }),
    );
    expect(fixed.capabilityExpiresAt).toBe(ONE_MINUTE_BEFORE_EXPIRY);

    clock.set(ONE_MINUTE_LATER);
    expect(chain.issueInitial("session-2", { expiresAt: NOW })).toEqual({
      ok: false,
      error: "MALFORMED_INPUT",
    });
    expect(chain.issueInitial("session-3", { expiresAt: "not-a-date" })).toEqual(
      { ok: false, error: "MALFORMED_INPUT" },
    );
    expect(
      chain.issueInitial("session-4", { expiresAt: "2026-02-30T00:00:00.000Z" }),
    ).toEqual({ ok: false, error: "MALFORMED_INPUT" });
    expect(await chain.readHeadForRecovery("session-2")).toEqual({
      ok: false,
      error: "SESSION_NOT_FOUND",
    });

    const consumed = requireOk(
      await chain.consume("session-1", fixed.capability, okMutation),
    );
    expect(consumed.successorExpiresAt).toBe(ONE_MINUTE_BEFORE_EXPIRY);
  });

  it("validates constructor options", () => {
    expect(
      () => new CapabilityChain(null as unknown as CapabilityChainOptions),
    ).toThrow(TypeError);
    expect(
      () =>
        new CapabilityChain({
          now: "not-a-function" as unknown as () => string,
        }),
    ).toThrow(TypeError);
    expect(
      () =>
        new CapabilityChain({
          generateCapability: "not-a-function" as unknown as () => string,
        }),
    ).toThrow(TypeError);
    expect(() => new CapabilityChain({ capabilityTtlMs: 0 })).toThrow(
      RangeError,
    );
    expect(() => new CapabilityChain({ capabilityTtlMs: 1.5 })).toThrow(
      RangeError,
    );
    expect(() => new CapabilityChain({ capabilityTtlMs: -10 })).toThrow(
      RangeError,
    );
  });

  it("rejects malformed session ids on issuance", () => {
    const { chain } = createHarness();
    expect(chain.issueInitial("")).toEqual({
      ok: false,
      error: "MALFORMED_INPUT",
    });
    expect(chain.issueInitial("   ")).toEqual({
      ok: false,
      error: "MALFORMED_INPUT",
    });
    expect(chain.issueInitial(undefined as unknown as string)).toEqual({
      ok: false,
      error: "MALFORMED_INPUT",
    });
  });
});

describe("capability consume", () => {
  it("applies one mutation, consumes the head, and issues exactly one successor", async () => {
    const { chain, clock } = createHarness();
    const initial = requireOk(chain.issueInitial("session-1"));
    const observedContexts: MutationContext[] = [];
    let mutationCalls = 0;

    clock.set(ONE_MINUTE_LATER);
    const result: ConsumeResult = await chain.consume(
      "session-1",
      initial.capability,
      (context) => {
        mutationCalls += 1;
        observedContexts.push(context);
        return okMutation();
      },
    );
    const consumed = requireOk(result);

    expect(mutationCalls).toBe(1);
    expect(observedContexts).toHaveLength(1);
    const context = observedContexts[0];
    expect(context).toEqual({
      sessionId: "session-1",
      chainEpoch: 0,
      now: ONE_MINUTE_LATER,
      capabilityExpiresAt: initial.capabilityExpiresAt,
    });
    expect(Object.keys(context).sort()).toEqual([
      "capabilityExpiresAt",
      "chainEpoch",
      "now",
      "sessionId",
    ]);
    expect(JSON.stringify(context)).not.toContain(initial.capability);

    expect(consumed.sessionId).toBe("session-1");
    expect(consumed.successor).toMatch(BASE64URL_43);
    expect(consumed.successor).toHaveLength(CAPABILITY_TOKEN_LENGTH);
    expect(consumed.successor).not.toBe(initial.capability);
    expect(consumed.successorExpiresAt).toBe(initial.capabilityExpiresAt);
    expect(consumed.chainEpoch).toBe(1);

    const recovery = requireOk(await chain.readHeadForRecovery("session-1"));
    expect(recovery.headCapability).toBe(consumed.successor);
    expect(recovery.chainEpoch).toBe(1);
    expect(recovery.expiresAt).toBe(initial.capabilityExpiresAt);

    let replayMutationCalls = 0;
    const replay = await chain.consume("session-1", initial.capability, () => {
      replayMutationCalls += 1;
      return okMutation();
    });
    expect(replay).toEqual({ ok: false, error: "CAPABILITY_CONSUMED" });
    expect(replayMutationCalls).toBe(0);

    const second = requireOk(
      await chain.consume("session-1", consumed.successor, okMutation),
    );
    expect(second.successor).not.toBe(consumed.successor);
    expect(second.chainEpoch).toBe(2);
  });

  it("supports an asynchronous mutation callback", async () => {
    const { chain } = createHarness();
    const initial = requireOk(chain.issueInitial("session-1"));
    const callback: MutationCallback = async () => {
      await Promise.resolve();
      return okMutation();
    };

    const result = requireOk(
      await chain.consume("session-1", initial.capability, callback),
    );
    expect(result.chainEpoch).toBe(1);
    expect(result.successor).toMatch(BASE64URL_43);
  });

  it("rejects malformed capabilities before touching state or mutation", async () => {
    const { chain } = createHarness();
    const initial = requireOk(chain.issueInitial("session-1"));
    let mutationCalls = 0;
    const mutations: MutationCallback = () => {
      mutationCalls += 1;
      return okMutation();
    };
    const malformedValues: unknown[] = [
      "",
      "short",
      "x".repeat(42),
      "x".repeat(44),
      `${"A".repeat(42)}=`,
      `${"A".repeat(42)}+`,
      `${"A".repeat(42)} `,
      "not a valid capability token",
      null,
      123,
      undefined,
    ];
    const expected: CapabilityErrorCode = "CAPABILITY_MALFORMED";

    for (const malformed of malformedValues) {
      const result = await chain.consume(
        "session-1",
        malformed as string,
        mutations,
      );
      expect(result).toEqual({ ok: false, error: expected });
    }

    expect(mutationCalls).toBe(0);
    const recovery = requireOk(await chain.readHeadForRecovery("session-1"));
    expect(recovery.headCapability).toBe(initial.capability);
    expect(recovery.chainEpoch).toBe(0);

    expect(
      await chain.consume(
        "session-1",
        UNKNOWN_WELL_FORMED_TOKEN,
        mutations,
      ),
    ).toEqual({ ok: false, error: "CAPABILITY_MALFORMED" });
    expect(mutationCalls).toBe(0);
  });

  it("rejects malformed session ids and missing mutation callbacks fail-closed", async () => {
    const { chain } = createHarness();
    const initial = requireOk(chain.issueInitial("session-1"));
    let mutationCalls = 0;
    const mutations: MutationCallback = () => {
      mutationCalls += 1;
      return okMutation();
    };

    expect(await chain.consume("", initial.capability, mutations)).toEqual({
      ok: false,
      error: "MALFORMED_INPUT",
    });
    expect(await chain.consume("   ", initial.capability, mutations)).toEqual({
      ok: false,
      error: "MALFORMED_INPUT",
    });
    expect(
      await chain.consume(
        undefined as unknown as string,
        initial.capability,
        mutations,
      ),
    ).toEqual({ ok: false, error: "MALFORMED_INPUT" });
    expect(
      await chain.consume(
        "session-1",
        initial.capability,
        undefined as unknown as MutationCallback,
      ),
    ).toEqual({ ok: false, error: "MALFORMED_INPUT" });
    expect(
      await chain.consume("", "malformed", mutations),
    ).toEqual({ ok: false, error: "CAPABILITY_MALFORMED" });

    expect(mutationCalls).toBe(0);
    const recovery = requireOk(await chain.readHeadForRecovery("session-1"));
    expect(recovery.headCapability).toBe(initial.capability);
    expect(recovery.chainEpoch).toBe(0);
  });

  it("rejects cross-session use and ranks it ahead of later failures", async () => {
    const { chain, clock } = createHarness();
    const session1 = requireOk(chain.issueInitial("session-1"));
    const session2 = requireOk(chain.issueInitial("session-2"));
    const session3 = requireOk(chain.issueInitial("session-3"));
    let mutationCalls = 0;
    const mutations: MutationCallback = () => {
      mutationCalls += 1;
      return okMutation();
    };

    // Active token from another session.
    expect(
      await chain.consume("session-2", session1.capability, mutations),
    ).toEqual({ ok: false, error: "CAPABILITY_CROSS_SESSION" });

    // Consumed token from another session.
    requireOk(
      await chain.consume("session-1", session1.capability, mutations),
    );
    mutationCalls = 0;
    expect(
      await chain.consume("session-2", session1.capability, mutations),
    ).toEqual({ ok: false, error: "CAPABILITY_CROSS_SESSION" });

    // Superseded token from another session.
    const superseded = requireOk(await chain.supersedeHead("session-3"));
    mutationCalls = 0;
    expect(
      await chain.consume("session-2", session3.capability, mutations),
    ).toEqual({ ok: false, error: "CAPABILITY_CROSS_SESSION" });

    // Revoked token from another session.
    requireOk(await chain.revokeSession("session-3"));
    expect(
      await chain.consume("session-2", superseded.headCapability, mutations),
    ).toEqual({ ok: false, error: "CAPABILITY_CROSS_SESSION" });

    // Expired active token from another session.
    const session4 = requireOk(chain.issueInitial("session-4"));
    clock.set(AT_EXPIRY);
    expect(
      await chain.consume("session-2", session4.capability, mutations),
    ).toEqual({ ok: false, error: "CAPABILITY_CROSS_SESSION" });

    expect(mutationCalls).toBe(0);
    expect(session2.capability).not.toBe(session1.capability);
  });

  it("ranks consumed, revoked, and superseded ahead of expiry", async () => {
    const { chain, clock } = createHarness();
    let mutationCalls = 0;
    const mutations: MutationCallback = () => {
      mutationCalls += 1;
      return okMutation();
    };

    // Consumed outranks expired.
    const consumedSession = requireOk(chain.issueInitial("consumed"));
    const successor = requireOk(
      await chain.consume("consumed", consumedSession.capability, mutations),
    );
    clock.set(AT_EXPIRY);
    expect(
      await chain.consume("consumed", consumedSession.capability, mutations),
    ).toEqual({ ok: false, error: "CAPABILITY_CONSUMED" });
    expect(
      await chain.consume("consumed", successor.successor, mutations),
    ).toEqual({ ok: false, error: "CAPABILITY_EXPIRED" });

    // Revoked outranks expired.
    clock.set(NOW);
    const revokedSession = requireOk(chain.issueInitial("revoked"));
    requireOk(await chain.revokeSession("revoked"));
    clock.set(AT_EXPIRY);
    expect(
      await chain.consume("revoked", revokedSession.capability, mutations),
    ).toEqual({ ok: false, error: "CAPABILITY_REVOKED" });

    // Superseded outranks expired.
    clock.set(NOW);
    const supersededSession = requireOk(chain.issueInitial("superseded"));
    const rotated = requireOk(await chain.supersedeHead("superseded"));
    clock.set(AT_EXPIRY);
    expect(
      await chain.consume("superseded", supersededSession.capability, mutations),
    ).toEqual({ ok: false, error: "CAPABILITY_SUPERSEDED" });
    expect(
      await chain.consume("superseded", rotated.headCapability, mutations),
    ).toEqual({ ok: false, error: "CAPABILITY_EXPIRED" });

    expect(mutationCalls).toBe(1);
  });

  it("ranks consumed and superseded ahead of revocation after terminal revoke", async () => {
    const { chain } = createHarness();
    let mutationCalls = 0;
    const mutations: MutationCallback = () => {
      mutationCalls += 1;
      return okMutation();
    };

    const consumedSession = requireOk(chain.issueInitial("consumed"));
    const successor = requireOk(
      await chain.consume("consumed", consumedSession.capability, mutations),
    );
    requireOk(await chain.revokeSession("consumed"));
    expect(
      await chain.consume("consumed", consumedSession.capability, mutations),
    ).toEqual({ ok: false, error: "CAPABILITY_CONSUMED" });
    expect(
      await chain.consume("consumed", successor.successor, mutations),
    ).toEqual({ ok: false, error: "CAPABILITY_REVOKED" });

    const supersededSession = requireOk(chain.issueInitial("superseded"));
    const rotated = requireOk(await chain.supersedeHead("superseded"));
    requireOk(await chain.revokeSession("superseded"));
    expect(
      await chain.consume("superseded", supersededSession.capability, mutations),
    ).toEqual({ ok: false, error: "CAPABILITY_SUPERSEDED" });
    expect(
      await chain.consume("superseded", rotated.headCapability, mutations),
    ).toEqual({ ok: false, error: "CAPABILITY_REVOKED" });

    expect(mutationCalls).toBe(1);
  });

  it("fails closed at the exact expiry boundary without mutation", async () => {
    const { chain, clock } = createHarness();
    const justBefore = requireOk(chain.issueInitial("session-1"));
    const atBoundary = requireOk(chain.issueInitial("session-2"));
    let mutationCalls = 0;
    const mutations: MutationCallback = () => {
      mutationCalls += 1;
      return okMutation();
    };

    clock.set(ONE_MINUTE_BEFORE_EXPIRY);
    requireOk(
      await chain.consume("session-1", justBefore.capability, mutations),
    );
    expect(mutationCalls).toBe(1);

    clock.set(AT_EXPIRY);
    expect(
      await chain.consume("session-2", atBoundary.capability, mutations),
    ).toEqual({ ok: false, error: "CAPABILITY_EXPIRED" });
    expect(mutationCalls).toBe(1);

    const recovery = requireOk(await chain.readHeadForRecovery("session-2"));
    expect(recovery.headCapability).toBeNull();
    expect(recovery.chainEpoch).toBe(0);
  });

  it("returns SESSION_NOT_FOUND only after capability classification", async () => {
    const { chain } = createHarness();
    const existing = requireOk(chain.issueInitial("session-1"));
    let mutationCalls = 0;
    const mutations: MutationCallback = () => {
      mutationCalls += 1;
      return okMutation();
    };

    expect(
      await chain.consume("ghost", UNKNOWN_WELL_FORMED_TOKEN, mutations),
    ).toEqual({ ok: false, error: "SESSION_NOT_FOUND" });
    expect(await chain.consume("ghost", "malformed", mutations)).toEqual({
      ok: false,
      error: "CAPABILITY_MALFORMED",
    });
    expect(
      await chain.consume("ghost", existing.capability, mutations),
    ).toEqual({ ok: false, error: "CAPABILITY_CROSS_SESSION" });

    requireOk(
      await chain.consume("session-1", existing.capability, mutations),
    );
    mutationCalls = 0;
    expect(
      await chain.consume("ghost", existing.capability, mutations),
    ).toEqual({ ok: false, error: "CAPABILITY_CROSS_SESSION" });
    expect(mutationCalls).toBe(0);
  });

  it("treats an invalid injected clock as MALFORMED_INPUT without mutation", async () => {
    let mutationCalls = 0;
    const chain = new CapabilityChain({ now: () => "not-a-timestamp" });
    const mutations: MutationCallback = () => {
      mutationCalls += 1;
      return okMutation();
    };

    expect(
      await chain.consume(
        "session-1",
        UNKNOWN_WELL_FORMED_TOKEN,
        mutations,
      ),
    ).toEqual({ ok: false, error: "MALFORMED_INPUT" });
    expect(mutationCalls).toBe(0);
    expect(await chain.readHeadForRecovery("session-1")).toEqual({
      ok: false,
      error: "MALFORMED_INPUT",
    });
  });
});

describe("capability server-transition supersession", () => {
  it("supersedes the head without marking the old value consumed", async () => {
    const { chain, clock } = createHarness();
    const initial = requireOk(chain.issueInitial("session-1"));
    clock.set(ONE_MINUTE_LATER);

    const superseded = requireOk(await chain.supersedeHead("session-1"));
    expect(superseded.headCapability).toMatch(BASE64URL_43);
    expect(superseded.headCapability).not.toBe(initial.capability);
    expect(superseded.capabilityExpiresAt).toBe(initial.capabilityExpiresAt);
    expect(superseded.chainEpoch).toBe(1);

    const recovery = requireOk(await chain.readHeadForRecovery("session-1"));
    expect(recovery.headCapability).toBe(superseded.headCapability);
    expect(recovery.chainEpoch).toBe(1);

    let mutationCalls = 0;
    const mutations: MutationCallback = () => {
      mutationCalls += 1;
      return okMutation();
    };
    const oldUse = await chain.consume(
      "session-1",
      initial.capability,
      mutations,
    );
    expect(oldUse).toEqual({ ok: false, error: "CAPABILITY_SUPERSEDED" });
    expect(oldUse).not.toEqual({ ok: false, error: "CAPABILITY_CONSUMED" });
    expect(mutationCalls).toBe(0);

    const accepted = requireOk(
      await chain.consume("session-1", superseded.headCapability, mutations),
    );
    expect(mutationCalls).toBe(1);
    expect(accepted.chainEpoch).toBe(2);
    expect(
      await chain.consume("session-1", superseded.headCapability, mutations),
    ).toEqual({ ok: false, error: "CAPABILITY_CONSUMED" });
  });

  it("retires every prior head across repeated supersessions", async () => {
    const { chain } = createHarness();
    const first = requireOk(chain.issueInitial("session-1"));
    const second = requireOk(await chain.supersedeHead("session-1"));
    const third = requireOk(await chain.supersedeHead("session-1"));
    let mutationCalls = 0;
    const mutations: MutationCallback = () => {
      mutationCalls += 1;
      return okMutation();
    };

    expect(third.chainEpoch).toBe(2);
    expect(
      await chain.consume("session-1", first.capability, mutations),
    ).toEqual({ ok: false, error: "CAPABILITY_SUPERSEDED" });
    expect(
      await chain.consume("session-1", second.headCapability, mutations),
    ).toEqual({ ok: false, error: "CAPABILITY_SUPERSEDED" });
    const accepted = requireOk(
      await chain.consume("session-1", third.headCapability, mutations),
    );
    expect(accepted.chainEpoch).toBe(3);
    expect(mutationCalls).toBe(1);
  });

  it("fails closed for unknown, revoked, expired, and malformed session ids", async () => {
    const { chain, clock } = createHarness();
    requireOk(chain.issueInitial("revoked"));
    requireOk(await chain.revokeSession("revoked"));
    requireOk(chain.issueInitial("expired"));

    expect(await chain.supersedeHead("ghost")).toEqual({
      ok: false,
      error: "SESSION_NOT_FOUND",
    });
    expect(await chain.supersedeHead("")).toEqual({
      ok: false,
      error: "MALFORMED_INPUT",
    });
    expect(await chain.supersedeHead("revoked")).toEqual({
      ok: false,
      error: "CAPABILITY_REVOKED",
    });

    clock.set(AT_EXPIRY);
    expect(await chain.supersedeHead("expired")).toEqual({
      ok: false,
      error: "CAPABILITY_EXPIRED",
    });
    const recovery = requireOk(await chain.readHeadForRecovery("expired"));
    expect(recovery.headCapability).toBeNull();
    expect(recovery.chainEpoch).toBe(0);
  });
});

describe("capability revocation", () => {
  it("revokes the head and clears usable head state without issuing a successor", async () => {
    const { chain } = createHarness();
    const initial = requireOk(chain.issueInitial("session-1"));

    const revoked = requireOk(await chain.revokeSession("session-1"));
    expect(revoked.chainEpoch).toBe(1);

    const recovery = requireOk(await chain.readHeadForRecovery("session-1"));
    expect(recovery.headCapability).toBeNull();
    expect(recovery.chainEpoch).toBe(1);
    expect(recovery.expiresAt).toBe(initial.capabilityExpiresAt);

    let mutationCalls = 0;
    const mutations: MutationCallback = () => {
      mutationCalls += 1;
      return okMutation();
    };
    expect(
      await chain.consume("session-1", initial.capability, mutations),
    ).toEqual({ ok: false, error: "CAPABILITY_REVOKED" });
    expect(await chain.supersedeHead("session-1")).toEqual({
      ok: false,
      error: "CAPABILITY_REVOKED",
    });
    expect(mutationCalls).toBe(0);

    const repeated = requireOk(await chain.revokeSession("session-1"));
    expect(repeated.chainEpoch).toBe(1);
    expect(inspect(chain).tokens.size).toBe(1);
  });

  it("rejects unknown and malformed session ids", async () => {
    const { chain } = createHarness();
    expect(await chain.revokeSession("ghost")).toEqual({
      ok: false,
      error: "SESSION_NOT_FOUND",
    });
    expect(await chain.revokeSession("")).toEqual({
      ok: false,
      error: "MALFORMED_INPUT",
    });
  });
});

describe("capability mutation failure handling", () => {
  it("leaves state unchanged when mutation returns ok false and propagates its error", async () => {
    const { chain } = createHarness();
    const initial = requireOk(chain.issueInitial("session-1"));
    const error: ErrorCode = "ILLEGAL_TRANSITION";

    const failed = await chain.consume("session-1", initial.capability, () => ({
      ok: false,
      error,
    }));
    expect(failed).toEqual({ ok: false, error: "ILLEGAL_TRANSITION" });

    const recovery = requireOk(await chain.readHeadForRecovery("session-1"));
    expect(recovery.headCapability).toBe(initial.capability);
    expect(recovery.chainEpoch).toBe(0);

    let mutationCalls = 0;
    const accepted = requireOk(
      await chain.consume("session-1", initial.capability, () => {
        mutationCalls += 1;
        return okMutation();
      }),
    );
    expect(mutationCalls).toBe(1);
    expect(accepted.chainEpoch).toBe(1);
  });

  it("leaves state unchanged when mutation throws synchronously or rejects", async () => {
    const { chain } = createHarness();
    const initial = requireOk(chain.issueInitial("session-1"));

    await expect(
      chain.consume("session-1", initial.capability, () => {
        throw new Error("mutation exploded");
      }),
    ).rejects.toThrow("mutation exploded");

    const recoveryAfterThrow = requireOk(
      await chain.readHeadForRecovery("session-1"),
    );
    expect(recoveryAfterThrow.headCapability).toBe(initial.capability);
    expect(recoveryAfterThrow.chainEpoch).toBe(0);

    await expect(
      chain.consume("session-1", initial.capability, async () => {
        throw new Error("async mutation exploded");
      }),
    ).rejects.toThrow("async mutation exploded");

    const recoveryAfterReject = requireOk(
      await chain.readHeadForRecovery("session-1"),
    );
    expect(recoveryAfterReject.headCapability).toBe(initial.capability);
    expect(recoveryAfterReject.chainEpoch).toBe(0);

    const accepted = requireOk(
      await chain.consume("session-1", initial.capability, okMutation),
    );
    expect(accepted.chainEpoch).toBe(1);
  });

  it("generates then discards the candidate successor on failure", async () => {
    const generator = createSequentialGenerator();
    const chain = new CapabilityChain({
      now: createClock().now,
      generateCapability: generator.generateCapability,
    });
    const initial = requireOk(chain.issueInitial("session-1"));
    expect(generator.generated).toHaveLength(1);
    const initialToken = initial.capability;

    await expect(
      chain.consume("session-1", initialToken, () => {
        throw new Error("boom");
      }),
    ).rejects.toThrow("boom");

    // One extra token was generated before mutation and then discarded.
    expect(generator.generated).toHaveLength(2);
    const discarded = generator.generated[1];
    expect(discarded).not.toBe(initialToken);

    const recovery = requireOk(await chain.readHeadForRecovery("session-1"));
    expect(recovery.headCapability).toBe(initialToken);
    expect(recovery.chainEpoch).toBe(0);

    const failed = await chain.consume("session-1", initialToken, () => ({
      ok: false,
      error: "ILLEGAL_TRANSITION",
    }));
    expect(failed).toEqual({ ok: false, error: "ILLEGAL_TRANSITION" });
    expect(generator.generated).toHaveLength(3);

    const accepted = requireOk(
      await chain.consume("session-1", initialToken, okMutation),
    );
    expect(generator.generated).toHaveLength(4);
    expect(accepted.successor).toBe(generator.generated[3]);
    expect(accepted.successor).not.toBe(discarded);
    expect(accepted.chainEpoch).toBe(1);

    // Neither discarded candidate was ever registered or usable.
    expect(await chain.consume("session-1", discarded, okMutation)).toEqual({
      ok: false,
      error: "CAPABILITY_MALFORMED",
    });
    expect(
      await chain.consume("session-1", generator.generated[2], okMutation),
    ).toEqual({ ok: false, error: "CAPABILITY_MALFORMED" });
  });

  it("fails closed without state change when a mutation returns a malformed result", async () => {
    const { chain } = createHarness();
    const initial = requireOk(chain.issueInitial("session-1"));

    const malformedResults: unknown[] = [
      null,
      undefined,
      "ok",
      { ok: "yes" },
      { ok: false, error: "" },
    ];
    for (const malformed of malformedResults) {
      const result = await chain.consume(
        "session-1",
        initial.capability,
        (() => malformed) as unknown as MutationCallback,
      );
      expect(result).toEqual({ ok: false, error: "MALFORMED_INPUT" });
    }

    const recovery = requireOk(await chain.readHeadForRecovery("session-1"));
    expect(recovery.headCapability).toBe(initial.capability);
    expect(recovery.chainEpoch).toBe(0);

    const accepted = requireOk(
      await chain.consume("session-1", initial.capability, okMutation),
    );
    expect(accepted.chainEpoch).toBe(1);
  });
});

describe("capability recovery head snapshot", () => {
  it("is read-only, non-consuming, and non-reissuing", async () => {
    const { chain } = createHarness();
    const initial = requireOk(chain.issueInitial("session-1"));

    const snapshots = await Promise.all([
      chain.readHeadForRecovery("session-1"),
      chain.readHeadForRecovery("session-1"),
      chain.readHeadForRecovery("session-1"),
    ]);
    for (const snapshot of snapshots) {
      const okSnapshot = requireOk(snapshot);
      expect(okSnapshot.headCapability).toBe(initial.capability);
      expect(okSnapshot.chainEpoch).toBe(0);
      expect(okSnapshot.expiresAt).toBe(initial.capabilityExpiresAt);
    }

    let mutationCalls = 0;
    const consumed = requireOk(
      await chain.consume("session-1", initial.capability, () => {
        mutationCalls += 1;
        return okMutation();
      }),
    );
    expect(mutationCalls).toBe(1);

    const afterConsume = requireOk(
      await chain.readHeadForRecovery("session-1"),
    );
    expect(afterConsume.headCapability).toBe(consumed.successor);
    expect(afterConsume.chainEpoch).toBe(1);

    const second = requireOk(
      await chain.consume("session-1", consumed.successor, okMutation),
    );
    expect(second.chainEpoch).toBe(2);
  });

  it("returns a null head when the session is revoked or the cap expired", async () => {
    const { chain, clock } = createHarness();
    const active = requireOk(chain.issueInitial("active"));
    const expiring = requireOk(chain.issueInitial("expiring"));
    const revoked = requireOk(chain.issueInitial("revoked"));
    requireOk(await chain.revokeSession("revoked"));

    const revokedSnapshot = requireOk(
      await chain.readHeadForRecovery("revoked"),
    );
    expect(revokedSnapshot.headCapability).toBeNull();
    expect(revokedSnapshot.chainEpoch).toBe(1);
    expect(revokedSnapshot.expiresAt).toBe(revoked.capabilityExpiresAt);

    clock.set(AT_EXPIRY);
    const expiredSnapshot = requireOk(
      await chain.readHeadForRecovery("expiring"),
    );
    expect(expiredSnapshot.headCapability).toBeNull();
    expect(expiredSnapshot.chainEpoch).toBe(0);
    expect(expiredSnapshot.expiresAt).toBe(expiring.capabilityExpiresAt);

    const activeSnapshot = requireOk(await chain.readHeadForRecovery("active"));
    expect(activeSnapshot.headCapability).toBeNull();
    expect(activeSnapshot.expiresAt).toBe(active.capabilityExpiresAt);
  });

  it("rejects unknown and malformed session ids", async () => {
    const { chain } = createHarness();
    expect(await chain.readHeadForRecovery("ghost")).toEqual({
      ok: false,
      error: "SESSION_NOT_FOUND",
    });
    expect(await chain.readHeadForRecovery("   ")).toEqual({
      ok: false,
      error: "MALFORMED_INPUT",
    });
  });
});

describe("capability concurrency", () => {
  it("lets exactly one of two concurrent duplicate consumes win with one mutation", async () => {
    const { chain } = createHarness();
    const initial = requireOk(chain.issueInitial("session-1"));
    const gate = createDeferred<MutationResult>();
    const started = createDeferred<void>();
    let winnerMutationCalls = 0;
    let loserMutationCalls = 0;

    const first = chain.consume("session-1", initial.capability, async () => {
      winnerMutationCalls += 1;
      started.resolve();
      return gate.promise;
    });
    const second = chain.consume("session-1", initial.capability, () => {
      loserMutationCalls += 1;
      return okMutation();
    });

    await started.promise;
    let secondSettled = false;
    void second.then(() => {
      secondSettled = true;
    });
    await Promise.resolve();
    expect(secondSettled).toBe(false);
    expect(winnerMutationCalls).toBe(1);

    gate.resolve({ ok: true });
    const [firstResult, secondResult] = await Promise.all([first, second]);
    const winner = requireOk(firstResult);
    expect(winner.chainEpoch).toBe(1);
    expect(secondResult).toEqual({ ok: false, error: "CAPABILITY_CONSUMED" });
    expect(winnerMutationCalls).toBe(1);
    expect(loserMutationCalls).toBe(0);

    const recovery = requireOk(await chain.readHeadForRecovery("session-1"));
    expect(recovery.headCapability).toBe(winner.successor);
    expect(recovery.chainEpoch).toBe(1);
  });

  it("serializes a supersede invoked before a consume as the single winner", async () => {
    const { chain } = createHarness();
    const initial = requireOk(chain.issueInitial("session-1"));
    let mutationCalls = 0;

    const supersede = chain.supersedeHead("session-1");
    const consume = chain.consume("session-1", initial.capability, () => {
      mutationCalls += 1;
      return okMutation();
    });
    const [superseded, consumed] = await Promise.all([supersede, consume]);
    const rotated = requireOk(superseded);

    expect(consumed).toEqual({ ok: false, error: "CAPABILITY_SUPERSEDED" });
    expect(mutationCalls).toBe(0);
    const recovery = requireOk(await chain.readHeadForRecovery("session-1"));
    expect(recovery.headCapability).toBe(rotated.headCapability);
    expect(recovery.chainEpoch).toBe(1);
  });

  it("serializes an in-flight consume ahead of a queued supersede", async () => {
    const { chain } = createHarness();
    const initial = requireOk(chain.issueInitial("session-1"));
    const gate = createDeferred<MutationResult>();
    const started = createDeferred<void>();
    let mutationCalls = 0;

    const consume = chain.consume("session-1", initial.capability, async () => {
      mutationCalls += 1;
      started.resolve();
      return gate.promise;
    });
    await started.promise;

    const supersede = chain.supersedeHead("session-1");
    let supersedeSettled = false;
    void supersede.then(() => {
      supersedeSettled = true;
    });
    await Promise.resolve();
    expect(supersedeSettled).toBe(false);

    gate.resolve({ ok: true });
    const [consumed, superseded] = await Promise.all([consume, supersede]);
    const accepted = requireOk(consumed);
    const rotated = requireOk(superseded);

    expect(mutationCalls).toBe(1);
    expect(accepted.chainEpoch).toBe(1);
    expect(rotated.chainEpoch).toBe(2);
    expect(rotated.headCapability).not.toBe(accepted.successor);

    const recovery = requireOk(await chain.readHeadForRecovery("session-1"));
    expect(recovery.headCapability).toBe(rotated.headCapability);
    expect(recovery.chainEpoch).toBe(2);

    expect(
      await chain.consume("session-1", initial.capability, okMutation),
    ).toEqual({ ok: false, error: "CAPABILITY_CONSUMED" });
    expect(
      await chain.consume("session-1", accepted.successor, okMutation),
    ).toEqual({ ok: false, error: "CAPABILITY_SUPERSEDED" });
    const final = requireOk(
      await chain.consume("session-1", rotated.headCapability, okMutation),
    );
    expect(final.chainEpoch).toBe(3);
  });

  it("serializes a revoke invoked before a consume as the single winner", async () => {
    const { chain } = createHarness();
    const initial = requireOk(chain.issueInitial("session-1"));
    let mutationCalls = 0;

    const revoke = chain.revokeSession("session-1");
    const consume = chain.consume("session-1", initial.capability, () => {
      mutationCalls += 1;
      return okMutation();
    });
    const [revoked, consumed] = await Promise.all([revoke, consume]);
    expect(revoked.ok).toBe(true);
    expect(consumed).toEqual({ ok: false, error: "CAPABILITY_REVOKED" });
    expect(mutationCalls).toBe(0);

    const recovery = requireOk(await chain.readHeadForRecovery("session-1"));
    expect(recovery.headCapability).toBeNull();
    expect(recovery.chainEpoch).toBe(1);
  });

  it("serializes an in-flight consume ahead of a queued revoke", async () => {
    const { chain } = createHarness();
    const initial = requireOk(chain.issueInitial("session-1"));
    const gate = createDeferred<MutationResult>();
    const started = createDeferred<void>();

    const consume = chain.consume("session-1", initial.capability, async () => {
      started.resolve();
      return gate.promise;
    });
    await started.promise;
    const revoke = chain.revokeSession("session-1");

    let revokeSettled = false;
    void revoke.then(() => {
      revokeSettled = true;
    });
    await Promise.resolve();
    expect(revokeSettled).toBe(false);

    gate.resolve({ ok: true });
    const [consumed, revoked] = await Promise.all([consume, revoke]);
    const accepted = requireOk(consumed);
    expect(requireOk(revoked).chainEpoch).toBe(2);

    const recovery = requireOk(await chain.readHeadForRecovery("session-1"));
    expect(recovery.headCapability).toBeNull();
    expect(recovery.chainEpoch).toBe(2);

    expect(
      await chain.consume("session-1", initial.capability, okMutation),
    ).toEqual({ ok: false, error: "CAPABILITY_CONSUMED" });
    expect(
      await chain.consume("session-1", accepted.successor, okMutation),
    ).toEqual({ ok: false, error: "CAPABILITY_REVOKED" });
  });

  it("serializes recovery behind an in-flight consume without consuming the successor", async () => {
    const { chain } = createHarness();
    const initial = requireOk(chain.issueInitial("session-1"));
    const gate = createDeferred<MutationResult>();
    const started = createDeferred<void>();

    const consume = chain.consume("session-1", initial.capability, async () => {
      started.resolve();
      return gate.promise;
    });
    await started.promise;

    const recovery = chain.readHeadForRecovery("session-1");
    let recoverySettled = false;
    void recovery.then(() => {
      recoverySettled = true;
    });
    await Promise.resolve();
    expect(recoverySettled).toBe(false);

    gate.resolve({ ok: true });
    const [consumed, recovered] = await Promise.all([consume, recovery]);
    const accepted = requireOk(consumed);
    const snapshot = requireOk(recovered);
    expect(snapshot.headCapability).toBe(accepted.successor);
    expect(snapshot.chainEpoch).toBe(1);

    const next = requireOk(
      await chain.consume("session-1", accepted.successor, okMutation),
    );
    expect(next.chainEpoch).toBe(2);
  });
});

describe("capability storage and output hygiene", () => {
  it("retains only SHA-256 hashes for consumed, superseded, and revoked capabilities", async () => {
    const generator = createSequentialGenerator();
    const chain = new CapabilityChain({
      now: createClock().now,
      generateCapability: generator.generateCapability,
    });

    const initial = requireOk(chain.issueInitial("session-1"));
    const consumedToken = requireOk(
      await chain.consume("session-1", initial.capability, okMutation),
    ).successor;
    const supersededToken = requireOk(
      await chain.consume("session-1", consumedToken, okMutation),
    ).successor;
    const supersedeHead = requireOk(await chain.supersedeHead("session-1"));
    const revokedToken = supersedeHead.headCapability;
    requireOk(await chain.revokeSession("session-1"));

    const rawTokens = [
      initial.capability,
      consumedToken,
      supersededToken,
      revokedToken,
    ];
    expect(new Set(rawTokens).size).toBe(4);
    expect(generator.generated).toEqual(rawTokens);

    const internal = inspect(chain);
    expect(internal.tokens.size).toBe(4);
    for (const raw of rawTokens) {
      expect(internal.tokens.has(raw)).toBe(false);
      expect(internal.tokens.has(sha256Hex(raw))).toBe(true);
    }
    expect(internal.tokens.get(sha256Hex(initial.capability))?.status).toBe(
      "consumed",
    );
    expect(internal.tokens.get(sha256Hex(consumedToken))?.status).toBe(
      "consumed",
    );
    expect(internal.tokens.get(sha256Hex(supersededToken))?.status).toBe(
      "superseded",
    );
    expect(internal.tokens.get(sha256Hex(revokedToken))?.status).toBe(
      "revoked",
    );

    const serializedRecords = JSON.stringify([...internal.tokens.entries()]);
    for (const raw of rawTokens) {
      expect(serializedRecords).not.toContain(raw);
    }
    const sessionState = internal.sessions.get("session-1");
    expect(sessionState?.headCapability).toBeNull();
    expect(sessionState?.headHash).toBeNull();
  });

  it("keeps error results free of raw capability material", async () => {
    const { chain } = createHarness();
    const session = requireOk(chain.issueInitial("session-1"));
    const other = requireOk(chain.issueInitial("session-2"));

    const results = [
      await chain.consume("session-1", "malformed-secret", okMutation),
      await chain.consume("session-1", UNKNOWN_WELL_FORMED_TOKEN, okMutation),
      await chain.consume("session-2", session.capability, okMutation),
      await chain.consume("session-1", session.capability, okMutation),
      await chain.consume("session-1", session.capability, okMutation),
    ];
    for (const result of results) {
      const serialized = JSON.stringify(result);
      expect(serialized).not.toContain("malformed-secret");
      expect(serialized).not.toContain(session.capability);
      expect(serialized).not.toContain(other.capability);
    }
  });

  it("never writes capability material to console output during lifecycle operations", async () => {
    const spies = [
      vi.spyOn(console, "log").mockImplementation(() => undefined),
      vi.spyOn(console, "info").mockImplementation(() => undefined),
      vi.spyOn(console, "warn").mockImplementation(() => undefined),
      vi.spyOn(console, "error").mockImplementation(() => undefined),
      vi.spyOn(console, "debug").mockImplementation(() => undefined),
    ];
    try {
      const { chain } = createHarness();
      const initial = requireOk(chain.issueInitial("session-1"));
      const consumed = requireOk(
        await chain.consume("session-1", initial.capability, okMutation),
      );
      requireOk(await chain.readHeadForRecovery("session-1"));
      const superseded = requireOk(await chain.supersedeHead("session-1"));
      await chain.consume("session-1", consumed.successor, okMutation);
      requireOk(await chain.revokeSession("session-1"));
      await chain.consume("session-1", superseded.headCapability, okMutation);

      for (const spy of spies) {
        expect(spy).not.toHaveBeenCalled();
      }
    } finally {
      for (const spy of spies) {
        spy.mockRestore();
      }
    }
  });
});
