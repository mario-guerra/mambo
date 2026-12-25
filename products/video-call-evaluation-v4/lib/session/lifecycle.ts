/**
 * Session lifecycle machine — component C4 (MAMBO-4752-05-01).
 *
 * `LIFECYCLE_TRANSITION_TABLE` is the authoritative phase transition table
 * derived from the architecture specification's C4 state transition table
 * (`docs/tickets/01a2a98d-6aac-7612-868b-8798da0bc650/spec.md:338-358`).
 * `applyTransition` is a pure, deterministic fold over one `SessionRecord`:
 * it never mutates its input, returns the original record unchanged on every
 * rejection, and returns a new frozen record on every accepted transition.
 *
 * No operator binding clarification was committed for this product before
 * this take, so the architecture specification governs and the resolution is
 * recorded in `docs/reports/MAMBO-4752-05-verified-facts.md`:
 * - `stopReason` is derived from the revoking `LifecycleAction` literal and
 *   the first reason/timestamp is preserved for the session's lifetime.
 * - the expiry field is `expiresAt` (ISO-8601 UTC instant), matching the
 *   shared `RecoveryView`/`SessionSnapshot` contracts.
 * - the capability-chain head stays owned by C5 as a separate in-memory
 *   entity; no capability-head field is added to `SessionRecord`.
 *
 * The session `LifecycleAction` union is a superset of the shared contract's
 * participant actions (`lib/contracts/index.ts:77-81`): it adds the server
 * triggers named by the C4 transition table plus the terminal `expire` and
 * `process_loss` triggers.
 */

import type {
  ErrorCode,
  LifecycleAction as ContractLifecycleAction,
  Phase,
  SettlementState,
} from "../contracts";

/** Default participant retry ceiling for evaluation (`retryCount < 2`). */
export const DEFAULT_MAX_EVALUATION_RETRIES = 2;

/** Default session expiry horizon: 24 hours from admission. */
export const DEFAULT_SESSION_TTL_MS = 24 * 60 * 60 * 1000;

/** Default initial process epoch for a freshly started process. */
export const DEFAULT_PROCESS_EPOCH = 0;

export type SessionBounds = {
  readonly durationMinutes: 5 | 10 | 15;
  readonly spendCapDollars: 1 | 2 | 3 | 4 | 5;
};

/** Participant actions plus the server and terminal triggers of the C4 table. */
export type LifecycleAction =
  | ContractLifecycleAction
  | "cutoff"
  | "readiness_invalidated"
  | "session_authority_loss"
  | "terminal_relay_failure"
  | "provider_stop_confirmed"
  | "settle"
  | "release"
  | "unsettle"
  | "evaluation_succeeded"
  | "evaluation_failed"
  | "expire"
  | "process_loss";

/** First authority-revocation reason recorded on a session. */
export type StopReason =
  | "end"
  | "cutoff"
  | "readiness_invalidated"
  | "session_authority_loss"
  | "terminal_relay_failure"
  | "unsettle"
  | "expire"
  | "process_loss";

export type SessionRecord = {
  readonly sessionId: string;
  readonly phase: Phase;
  readonly bounds: SessionBounds;
  readonly reservationCents: number;
  readonly authorizationGeneration: number;
  readonly relayAuthorized: boolean;
  readonly captureStopped: boolean;
  readonly relayStopped: boolean;
  readonly settlementState: SettlementState;
  readonly retryCount: number;
  readonly stopReason: StopReason | null;
  readonly stoppedAt: string | null;
  readonly processEpoch: number;
  readonly createdAt: string;
  readonly expiresAt: string;
};

export type SessionResult =
  | { readonly ok: true; readonly session: SessionRecord }
  | { readonly ok: false; readonly error: ErrorCode };

export type CreateSessionInput = {
  readonly bounds: SessionBounds;
  readonly sessionId?: string;
  readonly expiresAt?: string;
};

export type RepositoryOptions = {
  /** Injected server clock returning an ISO-8601 UTC instant. */
  readonly now?: () => string;
  /** Initial process epoch; defaults to 0. */
  readonly processEpoch?: number;
  /** Maximum evaluation retries; defaults to 2. */
  readonly maxEvaluationRetries?: number;
  /** Default expiry horizon in milliseconds; defaults to 24 hours. */
  readonly sessionTtlMs?: number;
  /** Injected opaque session-id generator; defaults to `randomUUID`. */
  readonly generateSessionId?: () => string;
};

export type TransitionRule = {
  readonly from: Phase;
  readonly action: LifecycleAction;
  readonly to: Phase;
  /** When true, capture and relay stop and relay authorization is revoked. */
  readonly revokesAuthority: boolean;
  /** Stop reason recorded when this is the first authority-revoking edge. */
  readonly stopReason: StopReason | null;
  /** Explicit relay-authorization value, or null to preserve the prior value. */
  readonly relayAuthorized: boolean | null;
  /** When true, `authorizationGeneration` increments by one. */
  readonly incrementsGeneration: boolean;
  /** Explicit settlement state, or null to preserve the prior state. */
  readonly settlementState: SettlementState | null;
  /** When true, entering the target phase increments `retryCount`. */
  readonly incrementsRetryCount: boolean;
  /** When true, the edge is legal only while the retry predicate holds. */
  readonly requiresRetryAvailable: boolean;
};

export type TransitionContext = {
  /** Injected server instant for `stoppedAt`. */
  readonly now: string;
  /** Maximum evaluation retries; defaults to 2. */
  readonly maxEvaluationRetries?: number;
};

export type TransitionOutcome =
  | {
      readonly ok: true;
      readonly action: LifecycleAction;
      readonly fromPhase: Phase;
      readonly toPhase: Phase;
      readonly session: SessionRecord;
      readonly authorityRevoked: boolean;
      readonly generationIncremented: boolean;
    }
  | {
      readonly ok: false;
      readonly action: LifecycleAction;
      readonly error: ErrorCode;
      readonly session: SessionRecord | null;
    };

const ISO_INSTANT_PATTERN =
  /^(\d{4})-(\d{2})-(\d{2})T(\d{2}):(\d{2}):(\d{2})(?:\.(\d{1,3}))?Z$/;

type UnknownRecord = Record<string, unknown>;

function isUnknownRecord(value: unknown): value is UnknownRecord {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

/**
 * Parse a strict ISO-8601 UTC instant without reading an ambient clock.
 * Calendar components are round-tripped through `Date.UTC` so out-of-range
 * dates (for example `2026-02-30T00:00:00Z`) are rejected rather than
 * normalized by the runtime.
 */
export function parseSessionInstantMs(value: unknown): number | null {
  if (typeof value !== "string") return null;
  const match = ISO_INSTANT_PATTERN.exec(value);
  if (match === null) return null;
  const year = Number(match[1]);
  const month = Number(match[2]);
  const day = Number(match[3]);
  const hour = Number(match[4]);
  const minute = Number(match[5]);
  const second = Number(match[6]);
  const millis = match[7] === undefined ? 0 : Number(match[7].padEnd(3, "0"));
  if (year < 1000) return null;
  const ms = Date.UTC(year, month - 1, day, hour, minute, second, millis);
  if (!Number.isFinite(ms)) return null;
  const date = new Date(ms);
  if (
    date.getUTCFullYear() !== year ||
    date.getUTCMonth() !== month - 1 ||
    date.getUTCDate() !== day ||
    date.getUTCHours() !== hour ||
    date.getUTCMinutes() !== minute ||
    date.getUTCSeconds() !== second ||
    date.getUTCMilliseconds() !== millis
  ) {
    return null;
  }
  return ms;
}

/** Validate and copy the admission bounds; returns null on malformed input. */
export function readSessionBounds(value: unknown): SessionBounds | null {
  if (!isUnknownRecord(value)) return null;
  const { durationMinutes, spendCapDollars } = value;
  if (durationMinutes !== 5 && durationMinutes !== 10 && durationMinutes !== 15) {
    return null;
  }
  if (
    spendCapDollars !== 1 &&
    spendCapDollars !== 2 &&
    spendCapDollars !== 3 &&
    spendCapDollars !== 4 &&
    spendCapDollars !== 5
  ) {
    return null;
  }
  return Object.freeze({ durationMinutes, spendCapDollars });
}

/** Terminal phases reject every transition with `ILLEGAL_TRANSITION`. */
export function isTerminalPhase(phase: Phase): boolean {
  return phase === "expired" || phase === "lost";
}

type RuleEffects = {
  readonly revokesAuthority?: boolean;
  readonly stopReason?: StopReason;
  readonly relayAuthorized?: boolean;
  readonly incrementsGeneration?: boolean;
  readonly settlementState?: SettlementState;
  readonly incrementsRetryCount?: boolean;
  readonly requiresRetryAvailable?: boolean;
};

function rule(
  from: Phase,
  action: LifecycleAction,
  to: Phase,
  effects: RuleEffects = {},
): TransitionRule {
  return Object.freeze({
    from,
    action,
    to,
    revokesAuthority: effects.revokesAuthority ?? false,
    stopReason: effects.stopReason ?? null,
    relayAuthorized: effects.relayAuthorized ?? null,
    incrementsGeneration: effects.incrementsGeneration ?? false,
    settlementState: effects.settlementState ?? null,
    incrementsRetryCount: effects.incrementsRetryCount ?? false,
    requiresRetryAvailable: effects.requiresRetryAvailable ?? false,
  });
}

const NON_TERMINAL_PHASES: readonly Phase[] = Object.freeze([
  "admitted",
  "active",
  "ending",
  "settling",
  "settled",
  "released",
  "unsettled",
  "evaluating",
  "evaluation_failed",
  "report_ready",
]);

/**
 * Authoritative C4 transition table. Terminal phases `expired` and `lost`
 * intentionally have no rows: every transition from them is rejected.
 */
export const LIFECYCLE_TRANSITION_TABLE: readonly TransitionRule[] =
  Object.freeze([
    rule("admitted", "start", "active", {
      relayAuthorized: true,
      incrementsGeneration: true,
    }),
    rule("admitted", "end", "ending", {
      revokesAuthority: true,
      stopReason: "end",
      relayAuthorized: false,
    }),
    rule("active", "end", "ending", {
      revokesAuthority: true,
      stopReason: "end",
      relayAuthorized: false,
    }),
    rule("active", "cutoff", "ending", {
      revokesAuthority: true,
      stopReason: "cutoff",
      relayAuthorized: false,
    }),
    rule("active", "readiness_invalidated", "ending", {
      revokesAuthority: true,
      stopReason: "readiness_invalidated",
      relayAuthorized: false,
    }),
    rule("active", "session_authority_loss", "ending", {
      revokesAuthority: true,
      stopReason: "session_authority_loss",
      relayAuthorized: false,
    }),
    rule("active", "terminal_relay_failure", "ending", {
      revokesAuthority: true,
      stopReason: "terminal_relay_failure",
      relayAuthorized: false,
    }),
    rule("ending", "provider_stop_confirmed", "settling", {
      settlementState: "pending",
    }),
    rule("settling", "settle", "settled", {
      settlementState: "settled",
    }),
    rule("settling", "release", "released", {
      settlementState: "released",
    }),
    rule("settling", "unsettle", "unsettled", {
      revokesAuthority: true,
      stopReason: "unsettle",
      relayAuthorized: false,
      settlementState: "blocked_unsettled",
    }),
    rule("settled", "request_evaluation", "evaluating"),
    rule("released", "request_evaluation", "evaluating"),
    rule("evaluating", "evaluation_succeeded", "report_ready"),
    rule("evaluating", "evaluation_failed", "evaluation_failed", {
      incrementsRetryCount: true,
    }),
    rule("evaluation_failed", "retry_evaluation", "evaluating", {
      requiresRetryAvailable: true,
    }),
    ...NON_TERMINAL_PHASES.flatMap((phase): TransitionRule[] => [
      rule(phase, "expire", "expired", {
        revokesAuthority: true,
        stopReason: "expire",
        relayAuthorized: false,
      }),
      rule(phase, "process_loss", "lost", {
        revokesAuthority: true,
        stopReason: "process_loss",
        relayAuthorized: false,
      }),
    ]),
  ]);

const RULE_INDEX: ReadonlyMap<string, TransitionRule> = new Map(
  LIFECYCLE_TRANSITION_TABLE.map((entry) => [
    `${entry.from}:${entry.action}`,
    entry,
  ]),
);

function findRule(
  phase: Phase,
  action: LifecycleAction,
): TransitionRule | undefined {
  return RULE_INDEX.get(`${phase}:${action}`);
}

/**
 * Retry predicate: `retry_evaluation` is legal only in `evaluation_failed`
 * while `retryCount < maxEvaluationRetries`.
 */
export function canRetryEvaluation(
  session: SessionRecord,
  maxEvaluationRetries: number = DEFAULT_MAX_EVALUATION_RETRIES,
): boolean {
  return (
    session.phase === "evaluation_failed" &&
    session.retryCount < maxEvaluationRetries
  );
}

/**
 * Apply one lifecycle action to one session record.
 *
 * Pure: the input record is never mutated. Rejections return the unchanged
 * record with a typed `ErrorCode`; accepted transitions return a new frozen
 * record with authority revocation, generation increment, settlement, and
 * retry-count effects applied from the authoritative table.
 */
export function applyTransition(
  session: SessionRecord,
  action: LifecycleAction,
  context: TransitionContext,
): TransitionOutcome {
  const reject = (error: ErrorCode): TransitionOutcome => ({
    ok: false,
    action,
    error,
    session,
  });

  const contextValue: unknown = context;
  if (!isUnknownRecord(contextValue)) return reject("MALFORMED_INPUT");
  const nowMs = parseSessionInstantMs(contextValue.now);
  if (nowMs === null) return reject("MALFORMED_INPUT");
  const now = contextValue.now as string;

  const rawMaxRetries = contextValue.maxEvaluationRetries;
  const maxEvaluationRetries =
    rawMaxRetries === undefined
      ? DEFAULT_MAX_EVALUATION_RETRIES
      : rawMaxRetries;
  if (
    typeof maxEvaluationRetries !== "number" ||
    !Number.isInteger(maxEvaluationRetries) ||
    maxEvaluationRetries < 0
  ) {
    return reject("MALFORMED_INPUT");
  }

  if (isTerminalPhase(session.phase)) return reject("ILLEGAL_TRANSITION");

  const expiresAtMs = parseSessionInstantMs(session.expiresAt);
  if (expiresAtMs === null) return reject("MALFORMED_INPUT");
  if (
    action !== "expire" &&
    action !== "process_loss" &&
    nowMs >= expiresAtMs
  ) {
    return reject("SESSION_EXPIRED");
  }

  const matched = findRule(session.phase, action);
  if (matched === undefined) return reject("ILLEGAL_TRANSITION");

  if (
    matched.requiresRetryAvailable &&
    !canRetryEvaluation(session, maxEvaluationRetries)
  ) {
    return reject("EVALUATION_RETRY_EXHAUSTED");
  }

  const revoking = matched.revokesAuthority;
  const stopReason: StopReason | null = revoking
    ? (session.stopReason ?? matched.stopReason ?? (action as StopReason))
    : session.stopReason;
  const stoppedAt = revoking ? (session.stoppedAt ?? now) : session.stoppedAt;

  const nextSession: SessionRecord = Object.freeze({
    ...session,
    phase: matched.to,
    relayAuthorized: matched.relayAuthorized ?? session.relayAuthorized,
    captureStopped: revoking ? true : session.captureStopped,
    relayStopped: revoking ? true : session.relayStopped,
    settlementState: matched.settlementState ?? session.settlementState,
    retryCount: matched.incrementsRetryCount
      ? session.retryCount + 1
      : session.retryCount,
    authorizationGeneration: matched.incrementsGeneration
      ? session.authorizationGeneration + 1
      : session.authorizationGeneration,
    stopReason,
    stoppedAt,
  });

  return {
    ok: true,
    action,
    fromPhase: session.phase,
    toPhase: matched.to,
    session: nextSession,
    authorityRevoked: revoking,
    generationIncremented: matched.incrementsGeneration,
  };
}
