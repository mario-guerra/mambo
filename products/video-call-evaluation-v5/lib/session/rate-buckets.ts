/**
 * Rehearsal v5 — per-session recovery and snapshot token buckets
 * (MAMBO-57569-03-F2).
 *
 * Recovery is limited to a token bucket of capacity 10 refilling 10 tokens per
 * 60 seconds; snapshot to a bucket of capacity 12 refilling 12 tokens per 60
 * seconds. Both buckets are keyed per session and driven only by the injected
 * server `Clock`, so refill is deterministic and never client-controlled.
 *
 * Credit is tracked in integer "credit units" where one token equals one
 * window of credit; a bucket refills at `capacity` credit units per
 * millisecond. No floating-point token arithmetic is used.
 */

import { RECOVERY_RATE_LIMIT, SNAPSHOT_RATE_LIMIT } from "../contracts";
import type { Clock, RateLimitPolicy, SessionId } from "../contracts";

function assertServerNow(now: unknown): asserts now is Date {
  if (!(now instanceof Date) || Number.isNaN(now.getTime())) {
    throw new TypeError("Rate bucket requires a valid server Date");
  }
}

function validatePolicy(policy: RateLimitPolicy): {
  capacity: number;
  windowMs: number;
} {
  if (typeof policy !== "object" || policy === null) {
    throw new TypeError("Rate limit policy must be an object");
  }
  const { maxRequests, windowSeconds } = policy;
  if (!Number.isSafeInteger(maxRequests) || maxRequests <= 0) {
    throw new RangeError("Rate limit maxRequests must be a positive integer");
  }
  if (!Number.isSafeInteger(windowSeconds) || windowSeconds <= 0) {
    throw new RangeError("Rate limit windowSeconds must be a positive integer");
  }
  return { capacity: maxRequests, windowMs: windowSeconds * 1000 };
}

/** Deterministic token bucket for one admission policy. */
export class TokenBucket {
  readonly #capacity: number;
  readonly #windowMs: bigint;
  readonly #capacityCredit: bigint;
  #credit: bigint;
  #lastRefillMs: number;

  constructor(policy: RateLimitPolicy, startServerNow: Date) {
    assertServerNow(startServerNow);
    const { capacity, windowMs } = validatePolicy(policy);
    this.#capacity = capacity;
    this.#windowMs = BigInt(windowMs);
    this.#capacityCredit = BigInt(capacity) * BigInt(windowMs);
    this.#credit = this.#capacityCredit;
    this.#lastRefillMs = startServerNow.getTime();
  }

  get capacity(): number {
    return this.#capacity;
  }

  /**
   * Consumes one token when available. A rejected attempt consumes nothing and
   * leaves the bucket otherwise untouched apart from refill.
   */
  tryConsume(serverNow: Date): boolean {
    assertServerNow(serverNow);
    const nowMs = serverNow.getTime();
    const elapsedMs = nowMs - this.#lastRefillMs;
    if (elapsedMs > 0) {
      // Refill at `capacity` credit units per millisecond, capped at capacity.
      const refilled = this.#credit + BigInt(elapsedMs) * BigInt(this.#capacity);
      this.#credit =
        refilled > this.#capacityCredit ? this.#capacityCredit : refilled;
      this.#lastRefillMs = nowMs;
    }
    if (this.#credit < this.#windowMs) {
      return false;
    }
    this.#credit -= this.#windowMs;
    return true;
  }
}

export interface RateBucketsOptions {
  readonly clock: Clock;
  readonly recoveryPolicy?: RateLimitPolicy;
  readonly snapshotPolicy?: RateLimitPolicy;
}

function assertSessionId(sessionId: unknown): asserts sessionId is SessionId {
  if (typeof sessionId !== "string" || sessionId.length === 0) {
    throw new TypeError("Rate bucket sessionId must be a non-empty string");
  }
}

/**
 * Per-session token buckets for the read-only session surfaces. Excess calls
 * are rejected by the caller without any lifecycle or capability-chain
 * mutation.
 */
export class RateBuckets {
  readonly #clock: Clock;
  readonly #recoveryPolicy: RateLimitPolicy;
  readonly #snapshotPolicy: RateLimitPolicy;
  readonly #recoveryBuckets = new Map<SessionId, TokenBucket>();
  readonly #snapshotBuckets = new Map<SessionId, TokenBucket>();

  constructor(options: RateBucketsOptions) {
    if (typeof options !== "object" || options === null) {
      throw new TypeError("RateBuckets options must be an object");
    }
    if (
      typeof options.clock !== "object" ||
      options.clock === null ||
      typeof options.clock.nowServer !== "function"
    ) {
      throw new TypeError("RateBuckets requires a Clock");
    }
    const recoveryPolicy = options.recoveryPolicy ?? RECOVERY_RATE_LIMIT;
    const snapshotPolicy = options.snapshotPolicy ?? SNAPSHOT_RATE_LIMIT;
    validatePolicy(recoveryPolicy);
    validatePolicy(snapshotPolicy);
    this.#clock = options.clock;
    this.#recoveryPolicy = recoveryPolicy;
    this.#snapshotPolicy = snapshotPolicy;
  }

  /** Attempts one recovery admission for `sessionId` at server time. */
  tryConsumeRecovery(sessionId: SessionId, serverNow?: Date): boolean {
    return this.#consume(
      this.#recoveryBuckets,
      this.#recoveryPolicy,
      sessionId,
      serverNow ?? this.#now(),
    );
  }

  /** Attempts one snapshot admission for `sessionId` at server time. */
  tryConsumeSnapshot(sessionId: SessionId, serverNow?: Date): boolean {
    return this.#consume(
      this.#snapshotBuckets,
      this.#snapshotPolicy,
      sessionId,
      serverNow ?? this.#now(),
    );
  }

  /** Discards bucket state for a removed session. */
  forgetSession(sessionId: SessionId): void {
    assertSessionId(sessionId);
    this.#recoveryBuckets.delete(sessionId);
    this.#snapshotBuckets.delete(sessionId);
  }

  get trackedSessionCount(): number {
    return new Set([
      ...this.#recoveryBuckets.keys(),
      ...this.#snapshotBuckets.keys(),
    ]).size;
  }

  #now(): Date {
    const now = this.#clock.nowServer();
    assertServerNow(now);
    return now;
  }

  #consume(
    buckets: Map<SessionId, TokenBucket>,
    policy: RateLimitPolicy,
    sessionId: SessionId,
    serverNow: Date,
  ): boolean {
    assertSessionId(sessionId);
    assertServerNow(serverNow);
    let bucket = buckets.get(sessionId);
    if (bucket === undefined) {
      bucket = new TokenBucket(policy, serverNow);
      buckets.set(sessionId, bucket);
    }
    return bucket.tryConsume(serverNow);
  }
}
