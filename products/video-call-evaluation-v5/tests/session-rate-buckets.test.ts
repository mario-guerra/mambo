import { describe, expect, it } from "vitest";

import { RECOVERY_RATE_LIMIT, SNAPSHOT_RATE_LIMIT } from "../lib/contracts";
import { RateBuckets, TokenBucket } from "../lib/session/rate-buckets";
import { isSessionAuthorityError } from "../lib/session/errors";
import { NOW, createClock, createHarness, createSession } from "./support/session-authority-harness";

describe("TokenBucket policy arithmetic", () => {
  it("admits the recovery capacity of 10 requests then rejects the excess", () => {
    const time = createClock(NOW);
    const bucket = new TokenBucket(RECOVERY_RATE_LIMIT, time.clock.nowServer());

    for (let attempt = 0; attempt < 10; attempt += 1) {
      expect(bucket.tryConsume(time.clock.nowServer())).toBe(true);
    }
    expect(bucket.tryConsume(time.clock.nowServer())).toBe(false);
  });

  it("refills the recovery bucket at 10 tokens per 60 seconds", () => {
    const time = createClock(NOW);
    const bucket = new TokenBucket(RECOVERY_RATE_LIMIT, time.clock.nowServer());
    for (let attempt = 0; attempt < 10; attempt += 1) {
      bucket.tryConsume(time.clock.nowServer());
    }

    // 10 tokens / 60 s = one token every 6 s.
    time.advance(5_999);
    expect(bucket.tryConsume(time.clock.nowServer())).toBe(false);
    time.advance(1);
    expect(bucket.tryConsume(time.clock.nowServer())).toBe(true);
    expect(bucket.tryConsume(time.clock.nowServer())).toBe(false);

    // A full window later the bucket has refilled to capacity: exactly ten
    // admissions are available again, and the eleventh is rejected.
    time.advance(60_000);
    for (let attempt = 0; attempt < 10; attempt += 1) {
      expect(bucket.tryConsume(time.clock.nowServer())).toBe(true);
    }
    expect(bucket.tryConsume(time.clock.nowServer())).toBe(false);
  });

  it("admits the snapshot capacity of 12 requests then rejects the excess", () => {
    const time = createClock(NOW);
    const bucket = new TokenBucket(SNAPSHOT_RATE_LIMIT, time.clock.nowServer());

    for (let attempt = 0; attempt < 12; attempt += 1) {
      expect(bucket.tryConsume(time.clock.nowServer())).toBe(true);
    }
    expect(bucket.tryConsume(time.clock.nowServer())).toBe(false);
  });

  it("refills the snapshot bucket at 12 tokens per 60 seconds", () => {
    const time = createClock(NOW);
    const bucket = new TokenBucket(SNAPSHOT_RATE_LIMIT, time.clock.nowServer());
    for (let attempt = 0; attempt < 12; attempt += 1) {
      bucket.tryConsume(time.clock.nowServer());
    }

    // 12 tokens / 60 s = one token every 5 s.
    time.advance(4_999);
    expect(bucket.tryConsume(time.clock.nowServer())).toBe(false);
    time.advance(1);
    expect(bucket.tryConsume(time.clock.nowServer())).toBe(true);
  });

  it("never exceeds capacity when idle and never gains tokens when the clock moves backwards", () => {
    const time = createClock(NOW);
    const bucket = new TokenBucket(RECOVERY_RATE_LIMIT, time.clock.nowServer());
    time.advance(3_600_000);
    for (let attempt = 0; attempt < 10; attempt += 1) {
      expect(bucket.tryConsume(time.clock.nowServer())).toBe(true);
    }
    expect(bucket.tryConsume(time.clock.nowServer())).toBe(false);

    time.set(new Date(NOW.getTime() - 60_000));
    expect(bucket.tryConsume(time.clock.nowServer())).toBe(false);
  });

  it("rejects invalid policies and invalid server times", () => {
    expect(() => new TokenBucket({ maxRequests: 0, windowSeconds: 60 }, NOW)).toThrow(
      RangeError,
    );
    expect(() => new TokenBucket({ maxRequests: 10, windowSeconds: 0 }, NOW)).toThrow(
      RangeError,
    );
    expect(
      () => new TokenBucket(RECOVERY_RATE_LIMIT, new Date(Number.NaN)),
    ).toThrow(TypeError);
    const bucket = new TokenBucket(RECOVERY_RATE_LIMIT, NOW);
    expect(() => bucket.tryConsume("not-a-date" as never)).toThrow(TypeError);
  });
});

describe("RateBuckets per-session isolation", () => {
  it("tracks recovery and snapshot buckets independently per session", () => {
    const time = createClock(NOW);
    const buckets = new RateBuckets({ clock: time.clock });

    for (let attempt = 0; attempt < 10; attempt += 1) {
      expect(buckets.tryConsumeRecovery("session-a", time.clock.nowServer())).toBe(
        true,
      );
    }
    expect(buckets.tryConsumeRecovery("session-a", time.clock.nowServer())).toBe(
      false,
    );
    expect(buckets.tryConsumeRecovery("session-b", time.clock.nowServer())).toBe(
      true,
    );
    expect(buckets.tryConsumeSnapshot("session-a", time.clock.nowServer())).toBe(
      true,
    );
    expect(buckets.trackedSessionCount).toBe(2);

    buckets.forgetSession("session-a");
    expect(buckets.trackedSessionCount).toBe(1);
    expect(buckets.tryConsumeRecovery("session-a", time.clock.nowServer())).toBe(
      true,
    );
  });

  it("uses the injected clock when no explicit server time is supplied", () => {
    const time = createClock(NOW);
    const buckets = new RateBuckets({ clock: time.clock });
    for (let attempt = 0; attempt < 12; attempt += 1) {
      expect(buckets.tryConsumeSnapshot("session-a")).toBe(true);
    }
    expect(buckets.tryConsumeSnapshot("session-a")).toBe(false);
    time.advance(5_000);
    expect(buckets.tryConsumeSnapshot("session-a")).toBe(true);
  });
});

describe("Authority rate-limited reads mutate nothing", () => {
  it("rejects excess recovery with recovery_rate_limited and no chain mutation", async () => {
    const harness = createHarness();
    const { sessionId, recoveryCookie, record } = await createSession(harness);
    const chainHeadBefore = record.capabilityChainHeadHash;
    const capabilityCountBefore = harness.repository.capabilityCount;
    const expiresAtBefore = record.expiresAtServer;

    for (let attempt = 0; attempt < 10; attempt += 1) {
      const response = await harness.authority.recover(sessionId, recoveryCookie);
      expect(response.capabilityChainHead).toBe(chainHeadBefore);
    }

    await expect(
      harness.authority.recover(sessionId, recoveryCookie),
    ).rejects.toSatisfy((error: unknown) =>
      isSessionAuthorityError(error) && error.code === "recovery_rate_limited",
    );

    expect(record.capabilityChainHeadHash).toBe(chainHeadBefore);
    expect(harness.repository.capabilityCount).toBe(capabilityCountBefore);
    expect(record.phase).toBe("created");
    expect(record.expiresAtServer).toBe(expiresAtBefore);

    // A rejected recovery attempt still consumed no capability and no
    // lifecycle state; one refill window later recovery succeeds again.
    harness.time.advance(6_000);
    await expect(
      harness.authority.recover(sessionId, recoveryCookie),
    ).resolves.toMatchObject({ phase: "created" });
  });

  it("rejects excess snapshot with snapshot_rate_limited and no state change", async () => {
    const harness = createHarness();
    const { sessionId, sessionCookie, record } = await createSession(harness);
    const generationBefore = record.authorizationGeneration;
    const chainHeadBefore = record.capabilityChainHeadHash;

    for (let attempt = 0; attempt < 12; attempt += 1) {
      const snapshot = await harness.authority.snapshot(sessionId, sessionCookie);
      expect(snapshot.phase).toBe("created");
    }

    await expect(
      harness.authority.snapshot(sessionId, sessionCookie),
    ).rejects.toSatisfy((error: unknown) =>
      isSessionAuthorityError(error) && error.code === "snapshot_rate_limited",
    );

    expect(record.phase).toBe("created");
    expect(record.authorizationGeneration).toBe(generationBefore);
    expect(record.capabilityChainHeadHash).toBe(chainHeadBefore);
    expect(record.warningReason).toBe("none");
    expect(record.limitState).toBe("none");

    harness.time.advance(5_000);
    await expect(
      harness.authority.snapshot(sessionId, sessionCookie),
    ).resolves.toMatchObject({ phase: "created" });
  });
});
