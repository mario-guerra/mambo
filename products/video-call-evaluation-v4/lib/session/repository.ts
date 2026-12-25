/**
 * Process-local session repository — component C4 (MAMBO-4752-05-01).
 *
 * The repository is the in-memory authority for active sessions: one
 * process-local `Map<sessionId, SessionRecord>` with no external database,
 * persistence layer, or HTTP surface. Every record is frozen; transitions
 * replace the map entry only when the lifecycle machine accepts the action.
 *
 * Failure modes are typed and fail closed:
 * - unknown session id  -> `SESSION_NOT_FOUND`
 * - stale process epoch -> `SESSION_LOST` (process loss increments the epoch)
 * - elapsed `expiresAt` -> `SESSION_EXPIRED`
 * - illegal edge or terminal phase -> `ILLEGAL_TRANSITION`
 * - exhausted retry -> `EVALUATION_RETRY_EXHAUSTED`
 * - malformed input -> `MALFORMED_INPUT`
 */

import { randomUUID } from "node:crypto";

import type { ErrorCode } from "../contracts";
import { applyTransition } from "./lifecycle";
import type {
  CreateSessionInput,
  LifecycleAction,
  RepositoryOptions,
  SessionRecord,
  SessionResult,
  TransitionOutcome,
} from "./lifecycle";
import {
  DEFAULT_MAX_EVALUATION_RETRIES,
  DEFAULT_PROCESS_EPOCH,
  DEFAULT_SESSION_TTL_MS,
  isTerminalPhase,
  parseSessionInstantMs,
  readSessionBounds,
} from "./lifecycle";

export type {
  CreateSessionInput,
  LifecycleAction,
  RepositoryOptions,
  SessionBounds,
  SessionRecord,
  SessionResult,
  StopReason,
  TransitionContext,
  TransitionOutcome,
  TransitionRule,
} from "./lifecycle";
export {
  applyTransition,
  canRetryEvaluation,
  DEFAULT_MAX_EVALUATION_RETRIES,
  DEFAULT_PROCESS_EPOCH,
  DEFAULT_SESSION_TTL_MS,
  isTerminalPhase,
  LIFECYCLE_TRANSITION_TABLE,
  parseSessionInstantMs,
  readSessionBounds,
} from "./lifecycle";

type UnknownRecord = Record<string, unknown>;

function isUnknownRecord(value: unknown): value is UnknownRecord {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

export class SessionRepository {
  private readonly sessions = new Map<string, SessionRecord>();
  private readonly now: () => string;
  private readonly maxEvaluationRetries: number;
  private readonly sessionTtlMs: number;
  private readonly generateSessionId: () => string;
  private processEpoch: number;

  constructor(options: RepositoryOptions = {}) {
    const settings: unknown = options;
    if (!isUnknownRecord(settings)) {
      throw new TypeError("SessionRepository options must be an object");
    }

    const now = settings.now ?? (() => new Date().toISOString());
    if (typeof now !== "function") {
      throw new TypeError("SessionRepository option `now` must be a function");
    }
    const generateSessionId =
      settings.generateSessionId ?? (() => randomUUID());
    if (typeof generateSessionId !== "function") {
      throw new TypeError(
        "SessionRepository option `generateSessionId` must be a function",
      );
    }

    const processEpoch = settings.processEpoch ?? DEFAULT_PROCESS_EPOCH;
    if (
      typeof processEpoch !== "number" ||
      !Number.isInteger(processEpoch) ||
      processEpoch < 0
    ) {
      throw new RangeError(
        "SessionRepository option `processEpoch` must be a non-negative integer",
      );
    }

    const maxEvaluationRetries =
      settings.maxEvaluationRetries ?? DEFAULT_MAX_EVALUATION_RETRIES;
    if (
      typeof maxEvaluationRetries !== "number" ||
      !Number.isInteger(maxEvaluationRetries) ||
      maxEvaluationRetries < 0
    ) {
      throw new RangeError(
        "SessionRepository option `maxEvaluationRetries` must be a non-negative integer",
      );
    }

    const sessionTtlMs = settings.sessionTtlMs ?? DEFAULT_SESSION_TTL_MS;
    if (
      typeof sessionTtlMs !== "number" ||
      !Number.isInteger(sessionTtlMs) ||
      sessionTtlMs <= 0
    ) {
      throw new RangeError(
        "SessionRepository option `sessionTtlMs` must be a positive integer",
      );
    }

    this.now = now as () => string;
    this.generateSessionId = generateSessionId as () => string;
    this.processEpoch = processEpoch;
    this.maxEvaluationRetries = maxEvaluationRetries;
    this.sessionTtlMs = sessionTtlMs;
  }

  /** Current process identity; increments on simulated process loss. */
  currentProcessEpoch(): number {
    return this.processEpoch;
  }

  /**
   * Simulate process loss by advancing the process epoch. Existing records
   * retain their old epoch (so they fail closed with `SESSION_LOST`) and no
   * continuity is fabricated for them.
   */
  simulateProcessLoss(): number {
    this.processEpoch += 1;
    return this.processEpoch;
  }

  /**
   * Admit a new session. Initializes the record to `admitted` with a fresh
   * authorization generation, no relay authority, no settlement, zero retries,
   * the current process epoch, and an exact integer-cent reservation of
   * `spendCapDollars * 100`.
   */
  createSession(input: CreateSessionInput): SessionResult {
    const reject = (error: ErrorCode): SessionResult => ({
      ok: false,
      error,
    });

    const inputValue: unknown = input;
    if (!isUnknownRecord(inputValue)) return reject("MALFORMED_INPUT");

    const bounds = readSessionBounds(inputValue.bounds);
    if (bounds === null) return reject("MALFORMED_INPUT");

    const nowValue = this.now();
    const createdAtMs = parseSessionInstantMs(nowValue);
    if (createdAtMs === null) return reject("MALFORMED_INPUT");

    let sessionId: string;
    if (inputValue.sessionId === undefined) {
      let generated: unknown;
      try {
        generated = this.generateSessionId();
      } catch {
        return reject("MALFORMED_INPUT");
      }
      if (typeof generated !== "string" || generated.trim().length === 0) {
        return reject("MALFORMED_INPUT");
      }
      sessionId = generated;
    } else {
      if (
        typeof inputValue.sessionId !== "string" ||
        inputValue.sessionId.trim().length === 0
      ) {
        return reject("MALFORMED_INPUT");
      }
      sessionId = inputValue.sessionId;
    }

    if (this.sessions.has(sessionId)) return reject("MALFORMED_INPUT");

    let expiresAt: string;
    if (inputValue.expiresAt === undefined) {
      const expiresAtMs = createdAtMs + this.sessionTtlMs;
      if (!Number.isFinite(expiresAtMs)) return reject("MALFORMED_INPUT");
      expiresAt = new Date(expiresAtMs).toISOString();
    } else {
      const expiresAtMs = parseSessionInstantMs(inputValue.expiresAt);
      if (expiresAtMs === null || expiresAtMs <= createdAtMs) {
        return reject("MALFORMED_INPUT");
      }
      expiresAt = inputValue.expiresAt as string;
    }

    const record: SessionRecord = Object.freeze({
      sessionId,
      phase: "admitted",
      bounds,
      reservationCents: bounds.spendCapDollars * 100,
      authorizationGeneration: 1,
      relayAuthorized: false,
      captureStopped: false,
      relayStopped: false,
      settlementState: "none",
      retryCount: 0,
      stopReason: null,
      stoppedAt: null,
      processEpoch: this.processEpoch,
      createdAt: nowValue,
      expiresAt,
    });

    this.sessions.set(sessionId, record);
    return { ok: true, session: record };
  }

  /**
   * Read one session record without consuming or mutating anything. A record
   * from an older process epoch fails closed with `SESSION_LOST`; a record
   * whose `expiresAt` has elapsed fails closed with `SESSION_EXPIRED`.
   */
  getSession(sessionId: string): SessionResult {
    const existing = this.sessions.get(sessionId);
    if (existing === undefined) {
      return { ok: false, error: "SESSION_NOT_FOUND" };
    }
    if (existing.processEpoch !== this.processEpoch) {
      return { ok: false, error: "SESSION_LOST" };
    }

    const nowMs = parseSessionInstantMs(this.now());
    if (nowMs === null) return { ok: false, error: "MALFORMED_INPUT" };
    if (!isTerminalPhase(existing.phase)) {
      const expiresAtMs = parseSessionInstantMs(existing.expiresAt);
      if (expiresAtMs === null) return { ok: false, error: "MALFORMED_INPUT" };
      if (nowMs >= expiresAtMs) {
        return { ok: false, error: "SESSION_EXPIRED" };
      }
    }
    return { ok: true, session: existing };
  }

  /**
   * Apply one lifecycle action to a stored session. The stored record is
   * replaced only on an accepted transition; every rejection leaves the map
   * entry untouched.
   */
  transition(
    sessionId: string,
    action: LifecycleAction,
  ): TransitionOutcome {
    const existing = this.sessions.get(sessionId);
    if (existing === undefined) {
      return {
        ok: false,
        action,
        error: "SESSION_NOT_FOUND",
        session: null,
      };
    }
    if (existing.processEpoch !== this.processEpoch) {
      return {
        ok: false,
        action,
        error: "SESSION_LOST",
        session: existing,
      };
    }

    const outcome = applyTransition(existing, action, {
      now: this.now(),
      maxEvaluationRetries: this.maxEvaluationRetries,
    });
    if (outcome.ok) {
      this.sessions.set(sessionId, outcome.session);
    }
    return outcome;
  }
}
