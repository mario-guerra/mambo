import type { Clock } from "./clock";
import { systemClock } from "./clock";
import type { RandomSource } from "./randomSource";
import { systemRandomSource } from "./randomSource";
import { getAuthorityState } from "./state";
import { assertValidGenerated, idempotencyKeySchema, operationIdSchema, sessionIdSchema, type CapabilityAction, type DenialReason, type OperationId, type SessionId } from "./schemas";

export type OperationRecordResult = { ok: true; operationId: OperationId; created: boolean } | { ok: false; reason: DenialReason };

/**
 * Stable operation records keyed by session, action, and a validated
 * route-supplied idempotency key (MAMBO-7528-02-01 "Implement stable
 * operation records keyed by session, action, and validated route-supplied
 * idempotency key"): the same `(sessionId, action, idempotencyKey)` triple
 * always resolves to the same `operationId`, created on first presentation
 * and returned unchanged on every subsequent one.
 */
export function getOrCreateOperationRecord(
  sessionId: SessionId,
  action: CapabilityAction,
  idempotencyKey: unknown,
  opts?: { clock?: Clock; random?: RandomSource },
): OperationRecordResult {
  const state = getAuthorityState();
  if (!state) return { ok: false, reason: "singleton-unavailable" };
  const sessionParsed = sessionIdSchema.safeParse(sessionId);
  if (!sessionParsed.success) return { ok: false, reason: "unknown-session" };
  const session = state.sessions.get(sessionParsed.data);
  if (!session) return { ok: false, reason: "unknown-session" };
  const idemParsed = idempotencyKeySchema.safeParse(idempotencyKey);
  if (!idemParsed.success) return { ok: false, reason: "invalid-idempotency-key" };

  const key = `${action}:${idemParsed.data}`;
  const existing = session.operations.get(key);
  if (existing) return { ok: true, operationId: existing.operationId, created: false };

  const random = opts?.random ?? systemRandomSource;
  const now = (opts?.clock ?? systemClock).nowMs();
  const operationId = assertValidGenerated(operationIdSchema, random.operationId(), "generated operation id");
  session.operations.set(key, { operationId, sessionId: session.sessionId, action, idempotencyKey: idemParsed.data, createdAtMs: now });
  return { ok: true, operationId, created: true };
}
