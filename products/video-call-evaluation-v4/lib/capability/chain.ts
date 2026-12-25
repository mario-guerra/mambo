/**
 * Capability chain — component C5 (MAMBO-4752-06-CHAIN).
 *
 * In-memory capability authority for one session's lifecycle mutations:
 * - one opaque 256-bit capability head per session, returned raw exactly once
 *   at issuance and held raw in memory only for head verification + recovery;
 * - every retired capability (consumed, superseded, revoked) is retained only
 *   as its SHA-256 hex digest, never as raw material;
 * - consume validates the submitted head, applies the injected session
 *   mutation, marks the old head consumed, and issues exactly one successor
 *   inside one per-session critical section;
 * - failure precedence is deterministic: malformed, cross-session, consumed,
 *   revoked, superseded, expired, then session-not-found.
 *
 * `supersedeHead` is the server-transition hook equivalent to the C5
 * architecture contract's `rotateForServerTransition(sessionId)`: it retires
 * the current head as superseded and issues a fresh head without marking the
 * retired value consumed, so a server-driven cutoff/invalidation never
 * dead-ends the nominal post-settlement path (spec R-04 / INV-08).
 *
 * Committed repository integration provenance (read from the live tree at
 * implementation time; no other product file was modified):
 * - products/video-call-evaluation-v4/package.json: private Next.js 16.5.3
 *   product, Node >=20.9.0, scripts `test = vitest run` and
 *   `lint = eslint . --max-warnings=0 && tsc --noEmit`.
 * - products/video-call-evaluation-v4/tsconfig.json: `strict: true`,
 *   `moduleResolution: "bundler"`, includes every TypeScript file under the
 *   product root.
 * - products/video-call-evaluation-v4/vitest.config.ts: node environment;
 *   `include` already collects tests under `tests/` and `lib/`, so
 *   `lib/capability/chain.test.ts` runs through the registered `pnpm run test`
 *   seam with no harness edit.
 * - products/video-call-evaluation-v4/lib/contracts/index.ts: the shared
 *   `ErrorCode` union already defines `CAPABILITY_MALFORMED`,
 *   `CAPABILITY_CONSUMED`, `CAPABILITY_EXPIRED`, `CAPABILITY_REVOKED`,
 *   `CAPABILITY_CROSS_SESSION`, `CAPABILITY_SUPERSEDED`,
 *   `SESSION_NOT_FOUND`, and `MALFORMED_INPUT`; this module derives its typed
 *   capability error union from that source of truth.
 * - products/video-call-evaluation-v4/lib/session/{lifecycle,repository}.ts
 *   (MAMBO-4752-05): the live predecessor seam exposes `SessionRecord`
 *   (`phase`, `processEpoch`, `expiresAt`; deliberately no capability head),
 *   `SessionRepository.transition` returning `TransitionOutcome`, and the
 *   strict ISO-8601 parser `parseSessionInstantMs`. It is compatible with C5
 *   because the capability head is a separate memory-only chain entity keyed
 *   by session id; this module composes with it without inventing session
 *   fields and does not modify any session file.
 * - .lockedfiles protects `contracts/schemas/*`, `contracts/tests/*`,
 *   `docs/policies/*`, `docs/architecture/adr/*`,
 *   `docs/architecture/reference-architecture.md`, `docs/critiques/*`,
 *   `docs/tickets/phase-1/*`, `.agent/workflows/*`, `.github/workflows/*`,
 *   `infra/plane-b/*`, `.lockedfiles`, `.gitignore`, and `AGENTS.md`. This
 *   change creates only `lib/capability/chain.ts` and
 *   `lib/capability/chain.test.ts`, matching none of those globs.
 */

import { createHash, randomBytes, timingSafeEqual } from "node:crypto";

import type { ErrorCode } from "../contracts";
import {
  DEFAULT_SESSION_TTL_MS,
  parseSessionInstantMs,
} from "../session/lifecycle";

/** Length of an unpadded 256-bit base64url capability token in characters. */
export const CAPABILITY_TOKEN_LENGTH = 43;

/** Default capability lifetime; bounded by the session lifetime at issuance. */
export const DEFAULT_CAPABILITY_TTL_MS = DEFAULT_SESSION_TTL_MS;

const CAPABILITY_TOKEN_PATTERN = /^[A-Za-z0-9_-]{43}$/;
const MAX_TOKEN_GENERATION_ATTEMPTS = 8;

/** Typed capability failure codes from the shared spec error taxonomy. */
export type CapabilityErrorCode = Extract<
  ErrorCode,
  | "CAPABILITY_MALFORMED"
  | "CAPABILITY_CONSUMED"
  | "CAPABILITY_EXPIRED"
  | "CAPABILITY_REVOKED"
  | "CAPABILITY_CROSS_SESSION"
  | "CAPABILITY_SUPERSEDED"
  | "SESSION_NOT_FOUND"
  | "MALFORMED_INPUT"
>;

/**
 * Session-scoped context handed to the injected mutation callback. It carries
 * no raw capability value, hash, or recovery material.
 */
export type MutationContext = {
  readonly sessionId: string;
  /** Chain epoch before the successor is committed. */
  readonly chainEpoch: number;
  /** Injected server instant for the consume critical section. */
  readonly now: string;
  readonly capabilityExpiresAt: string;
};

/** Result reported by the injected session mutation callback. */
export type MutationResult =
  | { readonly ok: true }
  | { readonly ok: false; readonly error: ErrorCode };

/**
 * Session-scoped mutation callback contract. It never sees raw capability
 * material. The callback runs inside the session's critical section and must
 * not re-enter {@link CapabilityChain} for the same session.
 */
export type MutationCallback = (
  context: MutationContext,
) => MutationResult | Promise<MutationResult>;

export type ConsumeSuccess = {
  readonly ok: true;
  readonly sessionId: string;
  readonly successor: string;
  readonly successorExpiresAt: string;
  readonly chainEpoch: number;
};

export type ConsumeFailure = {
  readonly ok: false;
  readonly error: ErrorCode;
};

export type ConsumeResult = ConsumeSuccess | ConsumeFailure;

export type IssueInitialResult =
  | {
      readonly ok: true;
      readonly sessionId: string;
      readonly capability: string;
      readonly capabilityExpiresAt: string;
      readonly chainEpoch: number;
    }
  | { readonly ok: false; readonly error: CapabilityErrorCode };

export type SupersedeHeadResult =
  | {
      readonly ok: true;
      readonly sessionId: string;
      readonly headCapability: string;
      readonly capabilityExpiresAt: string;
      readonly chainEpoch: number;
    }
  | { readonly ok: false; readonly error: CapabilityErrorCode };

export type RevokeSessionResult =
  | {
      readonly ok: true;
      readonly sessionId: string;
      readonly chainEpoch: number;
    }
  | { readonly ok: false; readonly error: CapabilityErrorCode };

export type RecoveryHeadResult =
  | {
      readonly ok: true;
      readonly sessionId: string;
      /** Usable head, or null when revoked or expired. */
      readonly headCapability: string | null;
      readonly chainEpoch: number;
      readonly expiresAt: string;
    }
  | { readonly ok: false; readonly error: CapabilityErrorCode };

export type CapabilityChainOptions = {
  /** Injected server clock returning a strict ISO-8601 UTC instant. */
  readonly now?: () => string;
  /** Capability lifetime in milliseconds; defaults to 24 hours. */
  readonly capabilityTtlMs?: number;
  /** Injected opaque token generator; defaults to 32 random bytes. */
  readonly generateCapability?: () => string;
};

export type IssueInitialOptions = {
  /** Optional fixed expiry (for example the session's `expiresAt`). */
  readonly expiresAt?: string;
};

type TokenStatus = "active" | "consumed" | "superseded" | "revoked";

type TokenRecord = {
  readonly sessionId: string;
  status: TokenStatus;
  readonly expiresAtMs: number;
};

type ChainSessionState = {
  readonly sessionId: string;
  readonly expiresAtMs: number;
  readonly expiresAt: string;
  headHash: string | null;
  /** Raw head is held only while usable; cleared on retirement. */
  headCapability: string | null;
  chainEpoch: number;
  revoked: boolean;
};

type UnknownRecord = Record<string, unknown>;

function isUnknownRecord(value: unknown): value is UnknownRecord {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

function isNonEmptyString(value: unknown): value is string {
  return typeof value === "string" && value.trim().length > 0;
}

function sha256Hex(value: string): string {
  return createHash("sha256").update(value, "utf8").digest("hex");
}

function hashesEqual(left: string, right: string): boolean {
  const leftBytes = Buffer.from(left, "utf8");
  const rightBytes = Buffer.from(right, "utf8");
  return (
    leftBytes.length === rightBytes.length &&
    timingSafeEqual(leftBytes, rightBytes)
  );
}

function defaultGenerateCapability(): string {
  return randomBytes(32).toString("base64url");
}

/**
 * Per-session in-memory capability authority. All state is process-local; no
 * raw media, logging, persistence, or URL construction occurs here.
 *
 * Provided seams: `issueInitial`, `consume`, `supersedeHead`,
 * `revokeSession`, `readHeadForRecovery` (plus the typed
 * `CapabilityErrorCode`, `MutationContext`, `MutationResult`,
 * `ConsumeResult`, and `MutationCallback` contracts).
 */
export class CapabilityChain {
  private readonly sessions = new Map<string, ChainSessionState>();
  private readonly tokens = new Map<string, TokenRecord>();
  private readonly reservedHashes = new Set<string>();
  private readonly locks = new Map<string, Promise<void>>();
  private readonly now: () => string;
  private readonly capabilityTtlMs: number;
  private readonly generateCapability: () => string;

  constructor(options: CapabilityChainOptions = {}) {
    const settings: unknown = options;
    if (!isUnknownRecord(settings)) {
      throw new TypeError("CapabilityChain options must be an object");
    }

    const now = settings.now ?? (() => new Date().toISOString());
    if (typeof now !== "function") {
      throw new TypeError("CapabilityChain option `now` must be a function");
    }
    const generateCapability =
      settings.generateCapability ?? defaultGenerateCapability;
    if (typeof generateCapability !== "function") {
      throw new TypeError(
        "CapabilityChain option `generateCapability` must be a function",
      );
    }
    const capabilityTtlMs =
      settings.capabilityTtlMs ?? DEFAULT_CAPABILITY_TTL_MS;
    if (
      typeof capabilityTtlMs !== "number" ||
      !Number.isInteger(capabilityTtlMs) ||
      capabilityTtlMs <= 0
    ) {
      throw new RangeError(
        "CapabilityChain option `capabilityTtlMs` must be a positive integer",
      );
    }

    this.now = now as () => string;
    this.generateCapability = generateCapability as () => string;
    this.capabilityTtlMs = capabilityTtlMs;
  }

  /**
   * Create the first memory-only head capability for `sessionId` and return
   * the raw value exactly once. A session id may be initialized only once.
   */
  issueInitial(
    sessionId: string,
    options: IssueInitialOptions = {},
  ): IssueInitialResult {
    if (!isNonEmptyString(sessionId)) {
      return { ok: false, error: "MALFORMED_INPUT" };
    }
    const optionsValue: unknown = options;
    if (!isUnknownRecord(optionsValue)) {
      return { ok: false, error: "MALFORMED_INPUT" };
    }

    const now = this.readNow();
    if (now === null) {
      return { ok: false, error: "MALFORMED_INPUT" };
    }

    let expiresAtMs: number;
    let expiresAt: string;
    if (optionsValue.expiresAt === undefined) {
      expiresAtMs = now.ms + this.capabilityTtlMs;
      if (!Number.isFinite(expiresAtMs)) {
        return { ok: false, error: "MALFORMED_INPUT" };
      }
      expiresAt = new Date(expiresAtMs).toISOString();
    } else {
      const parsed = parseSessionInstantMs(optionsValue.expiresAt);
      if (parsed === null || parsed <= now.ms) {
        return { ok: false, error: "MALFORMED_INPUT" };
      }
      expiresAtMs = parsed;
      expiresAt = optionsValue.expiresAt as string;
    }

    if (this.sessions.has(sessionId)) {
      return { ok: false, error: "MALFORMED_INPUT" };
    }

    const generated = this.generateUniqueToken();
    if (generated === null) {
      return { ok: false, error: "MALFORMED_INPUT" };
    }

    const session: ChainSessionState = {
      sessionId,
      expiresAtMs,
      expiresAt,
      headHash: generated.hash,
      headCapability: generated.capability,
      chainEpoch: 0,
      revoked: false,
    };
    this.sessions.set(sessionId, session);
    this.tokens.set(generated.hash, {
      sessionId,
      status: "active",
      expiresAtMs,
    });

    return {
      ok: true,
      sessionId,
      capability: generated.capability,
      capabilityExpiresAt: expiresAt,
      chainEpoch: session.chainEpoch,
    };
  }

  /**
   * Validate, mutate, consume, and issue exactly one successor inside the
   * per-session critical section. Failures never mutate session state or issue
   * a successor. Mutation failure (`ok: false`) returns the callback's typed
   * error; a thrown mutation failure rejects after leaving state unchanged.
   */
  async consume(
    sessionId: string,
    capability: string,
    mutate: MutationCallback,
  ): Promise<ConsumeResult> {
    if (typeof capability !== "string" || !CAPABILITY_TOKEN_PATTERN.test(capability)) {
      return { ok: false, error: "CAPABILITY_MALFORMED" };
    }
    if (!isNonEmptyString(sessionId)) {
      return { ok: false, error: "MALFORMED_INPUT" };
    }
    if (typeof mutate !== "function") {
      return { ok: false, error: "MALFORMED_INPUT" };
    }
    return this.withSessionLock(sessionId, () =>
      this.consumeLocked(sessionId, capability, mutate),
    );
  }

  /**
   * Server-transition hook: retire the current head as superseded (not
   * consumed) and issue a fresh head for the same session.
   */
  async supersedeHead(sessionId: string): Promise<SupersedeHeadResult> {
    if (!isNonEmptyString(sessionId)) {
      return { ok: false, error: "MALFORMED_INPUT" };
    }
    return this.withSessionLock(sessionId, () =>
      this.supersedeHeadLocked(sessionId),
    );
  }

  /**
   * Terminal retirement: mark the current head revoked and clear usable head
   * state. Idempotent once revoked; no successor is ever issued.
   */
  async revokeSession(sessionId: string): Promise<RevokeSessionResult> {
    if (!isNonEmptyString(sessionId)) {
      return { ok: false, error: "MALFORMED_INPUT" };
    }
    return this.withSessionLock(sessionId, () =>
      this.revokeSessionLocked(sessionId),
    );
  }

  /**
   * Read-only, lock-serialized snapshot of the current usable head. Never
   * consumes, reissues, mutates, or extends expiry.
   */
  async readHeadForRecovery(sessionId: string): Promise<RecoveryHeadResult> {
    if (!isNonEmptyString(sessionId)) {
      return { ok: false, error: "MALFORMED_INPUT" };
    }
    return this.withSessionLock(sessionId, () =>
      this.readHeadForRecoveryLocked(sessionId),
    );
  }

  private async consumeLocked(
    sessionId: string,
    capability: string,
    mutate: MutationCallback,
  ): Promise<ConsumeResult> {
    const now = this.readNow();
    if (now === null) {
      return { ok: false, error: "MALFORMED_INPUT" };
    }

    const capabilityHash = sha256Hex(capability);
    const tokenRecord = this.tokens.get(capabilityHash);

    // Deterministic failure precedence:
    // malformed (already checked) -> cross-session -> consumed -> revoked ->
    // superseded -> expired -> session-not-found.
    if (
      tokenRecord !== undefined &&
      tokenRecord.sessionId !== sessionId
    ) {
      return { ok: false, error: "CAPABILITY_CROSS_SESSION" };
    }
    if (tokenRecord?.status === "consumed") {
      return { ok: false, error: "CAPABILITY_CONSUMED" };
    }
    if (tokenRecord?.status === "revoked") {
      return { ok: false, error: "CAPABILITY_REVOKED" };
    }
    if (tokenRecord?.status === "superseded") {
      return { ok: false, error: "CAPABILITY_SUPERSEDED" };
    }
    if (tokenRecord !== undefined && now.ms >= tokenRecord.expiresAtMs) {
      return { ok: false, error: "CAPABILITY_EXPIRED" };
    }

    const session = this.sessions.get(sessionId);
    if (session === undefined) {
      return { ok: false, error: "SESSION_NOT_FOUND" };
    }
    if (tokenRecord === undefined) {
      return { ok: false, error: "CAPABILITY_MALFORMED" };
    }
    if (session.revoked) {
      return { ok: false, error: "CAPABILITY_REVOKED" };
    }
    if (now.ms >= session.expiresAtMs) {
      return { ok: false, error: "CAPABILITY_EXPIRED" };
    }
    if (
      session.headHash === null ||
      !hashesEqual(capabilityHash, session.headHash)
    ) {
      return { ok: false, error: "CAPABILITY_MALFORMED" };
    }
    if (session.headCapability === null) {
      return { ok: false, error: "CAPABILITY_REVOKED" };
    }

    // Generate the candidate successor before mutation so it can be discarded
    // intact on any mutation failure. Reserve its hash globally until commit so
    // an injected generator can never reuse a token across sessions.
    const candidate = this.generateUniqueToken();
    if (candidate === null) {
      return { ok: false, error: "MALFORMED_INPUT" };
    }
    this.reservedHashes.add(candidate.hash);

    try {
      const context: MutationContext = {
        sessionId,
        chainEpoch: session.chainEpoch,
        now: now.value,
        capabilityExpiresAt: session.expiresAt,
      };

      let mutationOutcome: unknown;
      try {
        mutationOutcome = await mutate(context);
      } catch (error) {
        // The candidate successor is discarded when this callback exits; no
        // state was committed, so rethrow the mutation failure unchanged.
        throw error;
      }

      if (
        !isUnknownRecord(mutationOutcome) ||
        typeof mutationOutcome.ok !== "boolean"
      ) {
        return { ok: false, error: "MALFORMED_INPUT" };
      }
      if (!mutationOutcome.ok) {
        if (!isNonEmptyString(mutationOutcome.error)) {
          return { ok: false, error: "MALFORMED_INPUT" };
        }
        return { ok: false, error: mutationOutcome.error as ErrorCode };
      }

      const previousRecord = this.tokens.get(capabilityHash);
      if (previousRecord === undefined) {
        return { ok: false, error: "MALFORMED_INPUT" };
      }
      previousRecord.status = "consumed";
      session.headHash = candidate.hash;
      session.headCapability = candidate.capability;
      session.chainEpoch += 1;
      this.tokens.set(candidate.hash, {
        sessionId,
        status: "active",
        expiresAtMs: session.expiresAtMs,
      });

      return {
        ok: true,
        sessionId,
        successor: candidate.capability,
        successorExpiresAt: session.expiresAt,
        chainEpoch: session.chainEpoch,
      };
    } finally {
      this.reservedHashes.delete(candidate.hash);
    }
  }

  private supersedeHeadLocked(sessionId: string): SupersedeHeadResult {
    const now = this.readNow();
    if (now === null) {
      return { ok: false, error: "MALFORMED_INPUT" };
    }

    const session = this.sessions.get(sessionId);
    if (session === undefined) {
      return { ok: false, error: "SESSION_NOT_FOUND" };
    }
    if (session.revoked) {
      return { ok: false, error: "CAPABILITY_REVOKED" };
    }
    if (now.ms >= session.expiresAtMs) {
      return { ok: false, error: "CAPABILITY_EXPIRED" };
    }
    if (session.headHash === null || session.headCapability === null) {
      return { ok: false, error: "CAPABILITY_REVOKED" };
    }

    const candidate = this.generateUniqueToken();
    if (candidate === null) {
      return { ok: false, error: "MALFORMED_INPUT" };
    }

    const previousRecord = this.tokens.get(session.headHash);
    if (previousRecord === undefined) {
      return { ok: false, error: "MALFORMED_INPUT" };
    }

    previousRecord.status = "superseded";
    session.headHash = candidate.hash;
    session.headCapability = candidate.capability;
    session.chainEpoch += 1;
    this.tokens.set(candidate.hash, {
      sessionId,
      status: "active",
      expiresAtMs: session.expiresAtMs,
    });

    return {
      ok: true,
      sessionId,
      headCapability: candidate.capability,
      capabilityExpiresAt: session.expiresAt,
      chainEpoch: session.chainEpoch,
    };
  }

  private revokeSessionLocked(sessionId: string): RevokeSessionResult {
    const session = this.sessions.get(sessionId);
    if (session === undefined) {
      return { ok: false, error: "SESSION_NOT_FOUND" };
    }
    if (session.revoked) {
      return { ok: true, sessionId, chainEpoch: session.chainEpoch };
    }

    if (session.headHash !== null) {
      const headRecord = this.tokens.get(session.headHash);
      if (headRecord !== undefined) {
        headRecord.status = "revoked";
      }
    }
    session.headHash = null;
    session.headCapability = null;
    session.revoked = true;
    session.chainEpoch += 1;

    return { ok: true, sessionId, chainEpoch: session.chainEpoch };
  }

  private readHeadForRecoveryLocked(sessionId: string): RecoveryHeadResult {
    const now = this.readNow();
    if (now === null) {
      return { ok: false, error: "MALFORMED_INPUT" };
    }

    const session = this.sessions.get(sessionId);
    if (session === undefined) {
      return { ok: false, error: "SESSION_NOT_FOUND" };
    }

    const usable =
      !session.revoked &&
      session.headCapability !== null &&
      now.ms < session.expiresAtMs;

    return {
      ok: true,
      sessionId,
      headCapability: usable ? session.headCapability : null,
      chainEpoch: session.chainEpoch,
      expiresAt: session.expiresAt,
    };
  }

  private readNow(): { value: string; ms: number } | null {
    let value: unknown;
    try {
      value = this.now();
    } catch {
      return null;
    }
    if (typeof value !== "string") return null;
    const ms = parseSessionInstantMs(value);
    if (ms === null) return null;
    return { value, ms };
  }

  private generateUniqueToken(): { capability: string; hash: string } | null {
    for (let attempt = 0; attempt < MAX_TOKEN_GENERATION_ATTEMPTS; attempt += 1) {
      let candidate: unknown;
      try {
        candidate = this.generateCapability();
      } catch {
        return null;
      }
      if (typeof candidate !== "string" || !CAPABILITY_TOKEN_PATTERN.test(candidate)) {
        continue;
      }
      const hash = sha256Hex(candidate);
      if (this.tokens.has(hash) || this.reservedHashes.has(hash)) {
        continue;
      }
      return { capability: candidate, hash };
    }
    return null;
  }

  /**
   * Standard per-key promise-chain mutex: operations for one session run in
   * invocation order, one at a time, while other sessions proceed independently.
   */
  private withSessionLock<T>(
    sessionId: string,
    task: () => Promise<T> | T,
  ): Promise<T> {
    const previous = this.locks.get(sessionId) ?? Promise.resolve();
    let release!: () => void;
    const gate = new Promise<void>((resolve) => {
      release = resolve;
    });
    const queued = previous.then(() => gate);
    this.locks.set(sessionId, queued);

    return previous.then(async () => {
      try {
        return await task();
      } finally {
        release();
        if (this.locks.get(sessionId) === queued) {
          this.locks.delete(sessionId);
        }
      }
    });
  }
}
