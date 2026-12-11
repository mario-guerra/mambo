import { z } from "zod";
import { isTerminalLifecycleState, sessionIdSchema, type DenialReason, type SessionId } from "./schemas";
import { getAuthorityState } from "./state";

export type RecordResult = { ok: true } | { ok: false; reason: DenialReason };

const httpStatusSchema = z.number().int().min(100).max(599);

/**
 * Records a server-observed primary-mint HTTP outcome. Called ONLY from
 * server-side mint logic after the server itself has made the primary-mint
 * provider call and observed its real HTTP status -- the signature accepts
 * nothing but that integer status, so there is no field through which a
 * browser-reported negotiation failure, event error, timeout, transport
 * change, client failure, request field, or query parameter could ever
 * reach fallback eligibility (MAMBO-7528-02-01 "Reject browser-reported
 * negotiation failures ... as fallback evidence"). A qualifying 5xx is the
 * only status that sets eligibility; 2xx/3xx/4xx never do.
 */
export function recordPrimaryMintOutcome(sessionId: SessionId, httpStatus: number): RecordResult {
  const state = getAuthorityState();
  if (!state) return { ok: false, reason: "singleton-unavailable" };
  const sessionParsed = sessionIdSchema.safeParse(sessionId);
  if (!sessionParsed.success) return { ok: false, reason: "unknown-session" };
  const session = state.sessions.get(sessionParsed.data);
  if (!session) return { ok: false, reason: "unknown-session" };
  if (isTerminalLifecycleState(session.lifecycle)) return { ok: false, reason: "session-terminal" };
  const statusParsed = httpStatusSchema.safeParse(httpStatus);
  if (!statusParsed.success) return { ok: false, reason: "invalid-outcome" };
  if (statusParsed.data >= 500 && statusParsed.data <= 599) {
    session.fallbackEvidence.qualifyingPrimaryMint5xx = true;
  }
  return { ok: true };
}

/**
 * Records the ratified server-owned SDP-negotiation failure evidence.
 * Deliberately takes NO payload beyond the session id: the only thing this
 * function can ever express is "the server itself attempted and observed
 * an SDP negotiation failure for this session" -- there is no parameter
 * through which a client-supplied reason, code, or message could be
 * smuggled in as fallback evidence.
 */
export function recordServerObservedSdpNegotiationFailure(sessionId: SessionId): RecordResult {
  const state = getAuthorityState();
  if (!state) return { ok: false, reason: "singleton-unavailable" };
  const sessionParsed = sessionIdSchema.safeParse(sessionId);
  if (!sessionParsed.success) return { ok: false, reason: "unknown-session" };
  const session = state.sessions.get(sessionParsed.data);
  if (!session) return { ok: false, reason: "unknown-session" };
  if (isTerminalLifecycleState(session.lifecycle)) return { ok: false, reason: "session-terminal" };
  session.fallbackEvidence.qualifyingSdpNegotiationFailure = true;
  return { ok: true };
}

export type FallbackEligibilityResult = { ok: true; eligible: boolean } | { ok: false; reason: DenialReason };

export function isFallbackEligible(sessionId: SessionId): FallbackEligibilityResult {
  const state = getAuthorityState();
  if (!state) return { ok: false, reason: "singleton-unavailable" };
  const sessionParsed = sessionIdSchema.safeParse(sessionId);
  if (!sessionParsed.success) return { ok: false, reason: "unknown-session" };
  const session = state.sessions.get(sessionParsed.data);
  if (!session) return { ok: false, reason: "unknown-session" };
  const evidence = session.fallbackEvidence;
  return { ok: true, eligible: evidence.qualifyingPrimaryMint5xx || evidence.qualifyingSdpNegotiationFailure };
}
