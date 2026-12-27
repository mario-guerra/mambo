/**
 * Rehearsal v5 — structural authority port consumed by the relay lane
 * (MAMBO-57569-03-F3).
 *
 * `SessionAuthorityService` from F2 structurally satisfies this port. The
 * relay lane consumes only authority lookup, relay-envelope gating (phase,
 * generation, selection, and readiness recheck), connection-state reporting,
 * and the server-authoritative `cutoff`/revocation transitions that revoke
 * relay authority and trigger safe end.
 */

import type {
  AuthorizationGeneration,
  ConnectionState,
  RelayEnvelope,
  SessionId,
  SessionState,
  SystemTransitionRequest,
} from "../contracts";
import type { RelayEnvelopeDecision } from "../session";

export interface RelayAuthorityPort {
  acceptRelayEnvelope(
    sessionId: SessionId,
    authorizationGeneration: AuthorizationGeneration,
    envelope: RelayEnvelope,
  ): RelayEnvelopeDecision;
  readSessionProjection(sessionId: SessionId): SessionState | null;
  reportConnectionState(
    sessionId: SessionId,
    connectionState: ConnectionState,
  ): boolean;
  systemTransition(
    sessionId: SessionId,
    transition: SystemTransitionRequest,
  ): Promise<SessionState>;
}
