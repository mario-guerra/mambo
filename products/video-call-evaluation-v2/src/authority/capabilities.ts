import type { Clock } from "./clock";
import { systemClock } from "./clock";
import type { RandomSource } from "./randomSource";
import { systemRandomSource } from "./randomSource";
import { precheckCredential } from "./credential";
import { getAuthorityState } from "./state";
import type { CapabilityRecordInternal } from "./state";
import {
  CHARGEABLE_ACTION_LIFECYCLE,
  DEFAULT_CAPABILITY_LIFETIME_MS,
  DRAIN_ACTIONS,
  MAX_CAPABILITY_LIFETIME_MS,
  assertValidGenerated,
  capabilityTokenSchema,
  expiresAtMsSchema,
  isTerminalLifecycleState,
  sessionIdSchema,
  type CapabilityAction,
  type CapabilityToken,
  type DenialReason,
  type SessionId,
} from "./schemas";

export type IssueCapabilityResult =
  | { ok: true; token: CapabilityToken; expiresAtMs: number }
  | { ok: false; reason: DenialReason };

/**
 * Mints exactly one capability record for `action`, scoped to `sessionId`,
 * using the approved server-side cryptographic random source
 * (`src/authority/randomSource.ts`). Expiry is `now + requested lifetime`,
 * hard-capped at `sessionStartMs + MAX_CAPABILITY_LIFETIME_MS` (operator-
 * stated MAMBO-7528-02 Functional Requirement 4) -- a caller can never
 * request a longer-lived capability than the 900-second-from-session-start
 * ceiling permits, and a session already past that ceiling fails closed
 * (`expired`) instead of silently issuing an already-expired capability.
 *
 * Issuance itself is lifecycle-gated identically to authorization: drain
 * actions only in `Flushing`; each chargeable action only in its required
 * lifecycle state (`primary-mint`/`fallback-mint` in `Authorized`,
 * `evaluation` in `Evaluating`). `fallback-mint` additionally requires
 * recorded, server-owned fallback eligibility evidence
 * (src/authority/fallback.ts) -- never issuable from any client claim.
 */
export function issueCapability(
  sessionId: SessionId,
  action: CapabilityAction,
  opts?: { clock?: Clock; random?: RandomSource; expiresInMs?: number },
): IssueCapabilityResult {
  const state = getAuthorityState();
  if (!state) return { ok: false, reason: "singleton-unavailable" };
  const sessionParsed = sessionIdSchema.safeParse(sessionId);
  if (!sessionParsed.success) return { ok: false, reason: "unknown-session" };
  const session = state.sessions.get(sessionParsed.data);
  if (!session) return { ok: false, reason: "unknown-session" };
  if (isTerminalLifecycleState(session.lifecycle)) return { ok: false, reason: "session-terminal" };

  if (DRAIN_ACTIONS.has(action) && session.lifecycle !== "Flushing") {
    return { ok: false, reason: "lifecycle-not-permitted" };
  }
  const requiredLifecycle = CHARGEABLE_ACTION_LIFECYCLE.get(action);
  if (requiredLifecycle && session.lifecycle !== requiredLifecycle) {
    return { ok: false, reason: "lifecycle-not-permitted" };
  }
  if (action === "fallback-mint") {
    const evidence = session.fallbackEvidence;
    if (!evidence.qualifyingPrimaryMint5xx && !evidence.qualifyingSdpNegotiationFailure) {
      return { ok: false, reason: "fallback-ineligible" };
    }
  }

  const clock = opts?.clock ?? systemClock;
  const random = opts?.random ?? systemRandomSource;
  const now = clock.nowMs();
  const requestedLifetimeMs = opts?.expiresInMs ?? DEFAULT_CAPABILITY_LIFETIME_MS;
  const expiresAtMs = Math.min(now + requestedLifetimeMs, session.sessionStartMs + MAX_CAPABILITY_LIFETIME_MS);
  if (expiresAtMs <= now) return { ok: false, reason: "expired" };
  const validatedExpiresAtMs = assertValidGenerated(expiresAtMsSchema, expiresAtMs, "computed capability expiry");

  const token = assertValidGenerated(capabilityTokenSchema, random.capabilityToken(), "generated capability token");
  const record: CapabilityRecordInternal = {
    token,
    sessionId: session.sessionId,
    action,
    issuedAtMs: now,
    expiresAtMs: validatedExpiresAtMs,
    consumed: false,
    source: "production",
  };
  state.capabilitiesByToken.set(token, record);
  session.capabilitiesByToken.set(token, record);
  const indexSet = session.capabilityIndexByAction.get(action) ?? new Set<CapabilityToken>();
  indexSet.add(token);
  session.capabilityIndexByAction.set(action, indexSet);

  return { ok: true, token, expiresAtMs: validatedExpiresAtMs };
}

export type AuthorizationResult = { authorized: true } | { authorized: false; reason: DenialReason };

/**
 * Synchronous, single-use compare-and-consume authorization for every
 * action except `flush-complete` (which has its own operation-bound state
 * machine, src/authority/flush.ts). Capability lookup, every validation
 * check, and the `consumed = true` mutation all happen in this one
 * synchronous call -- there is no `await` anywhere in the path, so no
 * second concurrent presentation of the same token can ever observe the
 * pre-consumption state (MAMBO-7528-02-01 "no asynchronous boundary
 * between capability lookup, validation, and state mutation").
 */
export function authorize(sessionId: SessionId, token: unknown, action: CapabilityAction, opts?: { clock?: Clock }): AuthorizationResult {
  const state = getAuthorityState();
  if (!state) return { authorized: false, reason: "singleton-unavailable" };
  const now = (opts?.clock ?? systemClock).nowMs();
  const pre = precheckCredential(state, sessionId, token, action, now);
  if (!pre.ok) return { authorized: false, reason: pre.reason };
  pre.record.consumed = true;
  return { authorized: true };
}

export const authorizePrimaryMint = (sessionId: SessionId, token: unknown, opts?: { clock?: Clock }) => authorize(sessionId, token, "primary-mint", opts);
export const authorizeFallbackMint = (sessionId: SessionId, token: unknown, opts?: { clock?: Clock }) => authorize(sessionId, token, "fallback-mint", opts);
export const authorizeEvaluation = (sessionId: SessionId, token: unknown, opts?: { clock?: Clock }) => authorize(sessionId, token, "evaluation", opts);
export const authorizeRecordUsage = (sessionId: SessionId, token: unknown, opts?: { clock?: Clock }) => authorize(sessionId, token, "record-usage", opts);
export const authorizeRecordEvidence = (sessionId: SessionId, token: unknown, opts?: { clock?: Clock }) => authorize(sessionId, token, "record-evidence", opts);
export const authorizeSettleOutstandingReservation = (sessionId: SessionId, token: unknown, opts?: { clock?: Clock }) =>
  authorize(sessionId, token, "settle-outstanding-reservation", opts);
export const authorizeReleaseOutstandingReservation = (sessionId: SessionId, token: unknown, opts?: { clock?: Clock }) =>
  authorize(sessionId, token, "release-outstanding-reservation", opts);

export type ActiveCapabilityActionsResult = { ok: true; actions: CapabilityAction[] } | { ok: false; reason: DenialReason };

/**
 * Capability-redacted diagnostic: which actions currently have at least
 * one outstanding (unconsumed) capability for a session. Never exposes a
 * token. Used to observe capability-index cleanup after terminal
 * invalidation without ever touching a raw credential: terminal
 * invalidation (src/authority/lifecycle.ts `invalidateAllCapabilities`)
 * deletes every token from both `session.capabilityIndexByAction` and the
 * `capabilitiesByToken` indexes, so this always returns an empty list for
 * a terminal session regardless of what was outstanding beforehand.
 */
export function getActiveCapabilityActions(sessionId: SessionId): ActiveCapabilityActionsResult {
  const state = getAuthorityState();
  if (!state) return { ok: false, reason: "singleton-unavailable" };
  const sessionParsed = sessionIdSchema.safeParse(sessionId);
  if (!sessionParsed.success) return { ok: false, reason: "unknown-session" };
  const session = state.sessions.get(sessionParsed.data);
  if (!session) return { ok: false, reason: "unknown-session" };
  const actions: CapabilityAction[] = [];
  for (const [action, tokens] of session.capabilityIndexByAction) {
    for (const token of tokens) {
      const record = state.capabilitiesByToken.get(token);
      if (record && !record.consumed) {
        actions.push(action);
        break;
      }
    }
  }
  return { ok: true, actions };
}
