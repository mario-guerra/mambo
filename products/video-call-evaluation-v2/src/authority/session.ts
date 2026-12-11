import type { Clock } from "./clock";
import { systemClock } from "./clock";
import type { RandomSource } from "./randomSource";
import { systemRandomSource } from "./randomSource";
import { getAuthorityState } from "./state";
import type { SessionRecord } from "./state";
import { assertValidGenerated, sessionIdSchema, type DenialReason, type SessionId } from "./schemas";

export type CreateSessionResult = { ok: true; sessionId: SessionId } | { ok: false; reason: DenialReason };

/**
 * Creates a brand-new session in the `Prepared` lifecycle state. The
 * session's creation instant is frozen as `sessionStartMs`, the anchor
 * every later-issued capability's expiry is capped against (operator-
 * stated MAMBO-7528-02 Functional Requirement 4: no later than session
 * start + 900 seconds).
 */
export function createSession(opts?: { clock?: Clock; random?: RandomSource }): CreateSessionResult {
  const state = getAuthorityState();
  if (!state) return { ok: false, reason: "singleton-unavailable" };
  const clock = opts?.clock ?? systemClock;
  const random = opts?.random ?? systemRandomSource;
  const sessionId = assertValidGenerated(sessionIdSchema, random.sessionId(), "generated session id");
  const now = clock.nowMs();
  const session: SessionRecord = {
    sessionId,
    lifecycle: "Prepared",
    sessionStartMs: now,
    capabilitiesByToken: new Map(),
    capabilityIndexByAction: new Map(),
    operations: new Map(),
    flushOperation: undefined,
    fallbackEvidence: { qualifyingPrimaryMint5xx: false, qualifyingSdpNegotiationFailure: false },
  };
  state.sessions.set(sessionId, session);
  return { ok: true, sessionId };
}
