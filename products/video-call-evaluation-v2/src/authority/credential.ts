import { isTerminalLifecycleState, capabilityTokenSchema, sessionIdSchema, CHARGEABLE_ACTION_LIFECYCLE, DRAIN_ACTIONS } from "./schemas";
import type { CapabilityAction, DenialReason, SessionId } from "./schemas";
import type { AuthorityGlobalState, CapabilityRecordInternal, SessionRecord } from "./state";

export type CredentialPrecheckResult =
  | { ok: true; session: SessionRecord; record: CapabilityRecordInternal }
  | { ok: false; reason: DenialReason };

/**
 * The single shared credential-validation gate every authorization path
 * (chargeable single-use actions, drain actions, flush-complete) runs
 * through before doing anything else. Entirely synchronous: there is no
 * `await` anywhere between capability lookup, validation, and the
 * caller's subsequent state mutation (MAMBO-7528-02-01 "Implement
 * synchronous validation and compare-and-consume behavior with no
 * asynchronous boundary").
 *
 * Checks run in a fixed, deliberate order so every denial reason stays
 * exactly and independently testable:
 * 1. malformed/missing/unknown session id or token -> `invalid-credential`
 *    (the one deliberately collapsed category).
 * 2. token bound to a *different* session -> `cross-session`.
 * 3. session already terminal -> `session-terminal`. Determined from the
 *    presented session's own `lifecycle` field, never from the capability
 *    record, so this check holds even after terminal invalidation has
 *    deleted the record from every capability index
 *    (src/authority/lifecycle.ts `invalidateAllCapabilities`) -- a
 *    terminal-invalidated token can never fall through to the
 *    `invalid-credential` category just because its record is gone.
 * 4. token's action does not match the action being authorized ->
 *    `action-mismatch`.
 * 5. token already single-use-consumed -> `consumed`.
 * 6. token's expiry has passed -> `expired`.
 * 7. the action is not permitted in the session's current lifecycle state
 *    (drain actions only in `Flushing`; each chargeable action only in
 *    its required state) -> `lifecycle-not-permitted`.
 */
export function precheckCredential(
  state: AuthorityGlobalState,
  sessionId: SessionId,
  token: unknown,
  expectedAction: CapabilityAction,
  nowMs: number,
): CredentialPrecheckResult {
  const sessionParsed = sessionIdSchema.safeParse(sessionId);
  const tokenParsed = capabilityTokenSchema.safeParse(token);
  if (!sessionParsed.success || !tokenParsed.success) {
    return { ok: false, reason: "invalid-credential" };
  }
  const record = state.capabilitiesByToken.get(tokenParsed.data);
  if (record && record.sessionId !== sessionParsed.data) {
    return { ok: false, reason: "cross-session" };
  }
  const session = state.sessions.get(sessionParsed.data);
  if (session && isTerminalLifecycleState(session.lifecycle)) {
    return { ok: false, reason: "session-terminal" };
  }
  if (!record || !session) {
    return { ok: false, reason: "invalid-credential" };
  }
  if (record.action !== expectedAction) {
    return { ok: false, reason: "action-mismatch" };
  }
  // `flush-complete` is operation-bound, not plain single-use: its own
  // state machine (src/authority/flush.ts) owns what a post-completion
  // presentation reports (`operation-already-completed`), using the
  // richer `flushOperation.status`, not this generic single-use
  // `consumed` flag (which the completion path still sets, for terminal
  // invalidation and diagnostics purposes).
  if (record.consumed && expectedAction !== "flush-complete") {
    return { ok: false, reason: "consumed" };
  }
  if (record.expiresAtMs <= nowMs) {
    return { ok: false, reason: "expired" };
  }
  // `flush-complete`'s lifecycle gating ("permit drain actions only in
  // Flushing") is enforced by `authorizeFlushComplete` itself, ONLY for
  // the first (binding) presentation: a later presentation of a
  // completed/ambiguous/retryable-but-not-yet-retried operation must
  // still resolve through the flush FSM's own status even though the
  // session has, by then, legitimately moved on to `Evaluating` (on
  // known success) -- see src/authority/flush.ts.
  if (expectedAction !== "flush-complete") {
    if (DRAIN_ACTIONS.has(expectedAction) && session.lifecycle !== "Flushing") {
      return { ok: false, reason: "lifecycle-not-permitted" };
    }
    const requiredLifecycle = CHARGEABLE_ACTION_LIFECYCLE.get(expectedAction);
    if (requiredLifecycle && session.lifecycle !== requiredLifecycle) {
      return { ok: false, reason: "lifecycle-not-permitted" };
    }
  }
  return { ok: true, session, record };
}
