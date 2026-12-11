import type { Clock } from "./clock";
import { systemClock } from "./clock";
import { getAuthorityState } from "./state";
import type { AuthorityGlobalState, SessionRecord } from "./state";
import {
  isTerminalLifecycleState,
  lifecycleStateSchema,
  PERMITTED_TRANSITIONS,
  sessionIdSchema,
  type DenialReason,
  type LifecycleState,
  type SessionId,
} from "./schemas";

export type TransitionResult =
  | { ok: true; from: LifecycleState; to: LifecycleState }
  | { ok: false; reason: DenialReason };

export type GetLifecycleResult = { ok: true; lifecycle: LifecycleState } | { ok: false; reason: DenialReason };

/**
 * The single engine for every lifecycle transition in the product,
 * including the atomic `Flushing → Evaluating` transition driven by
 * `completeFlushOperation` (src/authority/flush.ts). Enforces terminal
 * dominance: once a session is `Results` or `TerminalFailure`, no further
 * transition is ever permitted, and entering either terminal state
 * immediately invalidates every capability issued for the session.
 */
export function transitionInternal(state: AuthorityGlobalState, session: SessionRecord, to: LifecycleState, nowMs: number): TransitionResult {
  if (isTerminalLifecycleState(session.lifecycle)) {
    return { ok: false, reason: "session-terminal" };
  }
  const permitted = PERMITTED_TRANSITIONS.get(session.lifecycle) ?? new Set<LifecycleState>();
  if (!permitted.has(to)) {
    return { ok: false, reason: "transition-not-permitted" };
  }
  const from = session.lifecycle;
  session.lifecycle = to;
  if (isTerminalLifecycleState(to)) {
    invalidateAllCapabilities(state, session, nowMs);
  }
  return { ok: true, from, to };
}

/**
 * Terminal invalidation (MAMBO-7528-02-01 "Implement terminal invalidation
 * that immediately invalidates all associated capabilities and removes
 * their capability-index entries"): every capability record the session
 * ever issued is deleted from BOTH lookup indexes that could otherwise
 * still resolve it -- the global cross-session `state.capabilitiesByToken`
 * index and the per-session `session.capabilitiesByToken` index -- as well
 * as the per-action `session.capabilityIndexByAction` index, so no index
 * anywhere in the authority can still produce a token the terminal state
 * has invalidated. Any later presentation of one of those tokens is still
 * truthfully denied as `session-terminal` (distinct from an ordinary
 * single-use `consumed` denial) because `precheckCredential`
 * (src/authority/credential.ts) determines terminal denial from the
 * session's own `lifecycle` field, never from the capability record --
 * so removing the record entirely cannot weaken that guarantee.
 */
function invalidateAllCapabilities(state: AuthorityGlobalState, session: SessionRecord, nowMs: number): void {
  for (const token of session.capabilitiesByToken.keys()) {
    state.capabilitiesByToken.delete(token);
  }
  session.capabilitiesByToken.clear();
  session.capabilityIndexByAction.clear();
  // A drain operation caught mid-flight by a terminal transition (e.g. the
  // evaluation side independently fails the session while a flush-complete
  // retry is still in-progress) must never be silently dropped: its
  // outcome becomes unknown from here on, which is exactly `ambiguous`.
  if (session.flushOperation && session.flushOperation.status === "in-progress") {
    session.flushOperation.status = "ambiguous";
    session.flushOperation.updatedAtMs = nowMs;
  }
}

export function transition(sessionId: SessionId, to: LifecycleState, opts?: { clock?: Clock }): TransitionResult {
  const state = getAuthorityState();
  if (!state) return { ok: false, reason: "singleton-unavailable" };
  const sessionParsed = sessionIdSchema.safeParse(sessionId);
  if (!sessionParsed.success) return { ok: false, reason: "unknown-session" };
  const session = state.sessions.get(sessionParsed.data);
  if (!session) return { ok: false, reason: "unknown-session" };
  const toParsed = lifecycleStateSchema.safeParse(to);
  if (!toParsed.success) return { ok: false, reason: "invalid-transition" };
  const nowMs = (opts?.clock ?? systemClock).nowMs();
  return transitionInternal(state, session, toParsed.data, nowMs);
}

export function getLifecycle(sessionId: SessionId): GetLifecycleResult {
  const state = getAuthorityState();
  if (!state) return { ok: false, reason: "singleton-unavailable" };
  const sessionParsed = sessionIdSchema.safeParse(sessionId);
  if (!sessionParsed.success) return { ok: false, reason: "unknown-session" };
  const session = state.sessions.get(sessionParsed.data);
  if (!session) return { ok: false, reason: "unknown-session" };
  return { ok: true, lifecycle: session.lifecycle };
}
