import type { Clock } from "./clock";
import { systemClock } from "./clock";
import type { RandomSource } from "./randomSource";
import { systemRandomSource } from "./randomSource";
import { precheckCredential } from "./credential";
import { getOrCreateOperationRecord } from "./operations";
import { transitionInternal } from "./lifecycle";
import { getAuthorityState } from "./state";
import { idempotencyKeySchema, sessionIdSchema, type DenialReason, type FlushDenialReason, type OperationId, type SessionId } from "./schemas";

export type FlushAuthorizationResult =
  | { authorized: true; operationId: OperationId; bound: "first" | "retry" }
  | { authorized: false; reason: DenialReason | FlushDenialReason };

/**
 * `flush-complete` is an operation-bound capability, not a plain single-use
 * one (MAMBO-7528-02-01 "Implement `flush-complete` as an operation-bound
 * capability"). The first valid presentation of a validated capability +
 * idempotency key synchronously binds exactly one operation key and sets
 * that operation `in-progress` before this function returns -- there is no
 * `await` anywhere in this path, so no concurrent second presentation can
 * ever observe the pre-binding state (operator-stated MAMBO-7528-02
 * Functional Requirements 6 and 15).
 *
 * Every later presentation is resolved, in order:
 * 1. the bound operation already `succeeded` -> `operation-already-completed`,
 *    regardless of which key is presented;
 * 2. a different idempotency key than the one that bound the operation ->
 *    `conflicting-key`;
 * 3. same key, operation `in-progress` -> `operation-in-progress`
 *    (downstream work is never (re-)authorized);
 * 4. same key, operation `ambiguous` -> `ambiguous-operation`, permanently
 *    non-retryable through this seam (pending out-of-band reconciliation);
 * 5. same key, operation `retryable` (i.e. a known prior failure) -> the
 *    ONLY case that re-binds the operation to `in-progress` and authorizes
 *    another attempt.
 */
export function authorizeFlushComplete(
  sessionId: SessionId,
  token: unknown,
  idempotencyKey: unknown,
  opts?: { clock?: Clock; random?: RandomSource },
): FlushAuthorizationResult {
  const state = getAuthorityState();
  if (!state) return { authorized: false, reason: "singleton-unavailable" };
  const now = (opts?.clock ?? systemClock).nowMs();

  const pre = precheckCredential(state, sessionId, token, "flush-complete", now);
  if (!pre.ok) return { authorized: false, reason: pre.reason };

  const idemParsed = idempotencyKeySchema.safeParse(idempotencyKey);
  if (!idemParsed.success) return { authorized: false, reason: "invalid-idempotency-key" };

  const { session, record } = pre;
  const existing = session.flushOperation;

  if (!existing) {
    // The first (binding) presentation is the one case where
    // flush-complete's own drain-action lifecycle gate applies: it may
    // only ever bind while the session is actually `Flushing`. A later
    // presentation of an already-bound operation is resolved purely by
    // operation status below, even if the session has since legitimately
    // moved on (e.g. to `Evaluating` after a known success).
    if (session.lifecycle !== "Flushing") {
      return { authorized: false, reason: "lifecycle-not-permitted" };
    }
    const operationRecord = getOrCreateOperationRecord(session.sessionId, "flush-complete", idemParsed.data, opts);
    if (!operationRecord.ok) return { authorized: false, reason: operationRecord.reason };
    session.flushOperation = {
      operationId: operationRecord.operationId,
      boundIdempotencyKey: idemParsed.data,
      status: "in-progress",
      capabilityToken: record.token,
      createdAtMs: now,
      updatedAtMs: now,
    };
    return { authorized: true, operationId: operationRecord.operationId, bound: "first" };
  }

  // The operation is bound to a specific capability, not merely to a
  // session + action + idempotency key: once bound, only that exact
  // capability may drive it. A different (even otherwise fully valid,
  // unexpired, unconsumed) flush-complete capability for the same
  // session must never be allowed to observe or advance this operation's
  // status -- that would let a foreign credential ride an operation key
  // it never bound. Checked before any status-based resolution so a
  // mismatched capability learns nothing about the operation's state.
  if (record.token !== existing.capabilityToken) {
    return { authorized: false, reason: "invalid-credential" };
  }
  if (existing.status === "succeeded") {
    return { authorized: false, reason: "operation-already-completed" };
  }
  if (existing.boundIdempotencyKey !== idemParsed.data) {
    return { authorized: false, reason: "conflicting-key" };
  }
  if (existing.status === "in-progress") {
    return { authorized: false, reason: "operation-in-progress" };
  }
  if (existing.status === "ambiguous") {
    return { authorized: false, reason: "ambiguous-operation" };
  }
  // status === "retryable" && same key: the only path that re-authorizes.
  existing.status = "in-progress";
  existing.updatedAtMs = now;
  return { authorized: true, operationId: existing.operationId, bound: "retry" };
}

export type FlushCompletionOutcome = "success" | "failure" | "ambiguous";

export type FlushCompletionResult =
  | { ok: true; status: "succeeded"; transitionedTo: "Evaluating" }
  | { ok: true; status: "retryable" | "ambiguous" }
  | { ok: false; reason: DenialReason | FlushDenialReason };

/**
 * Settles a bound `flush-complete` operation with a known downstream
 * outcome. Only callable with the exact idempotency key that is currently
 * bound AND only while that operation is `in-progress` -- anything else
 * (no operation bound, key mismatch, or the operation already
 * succeeded/ambiguous/retryable) is rejected as `operation-not-in-progress`
 * rather than silently accepted, so a stray or duplicate completion call
 * can never corrupt a different presentation's in-flight attempt.
 *
 * Only `"success"` atomically completes the operation, consumes the bound
 * capability, and transitions `Flushing → Evaluating`
 * (MAMBO-7528-02-01 "Only known downstream success may atomically
 * complete the operation, consume the capability, and transition
 * `Flushing → Evaluating`"). `"failure"` makes the operation `retryable`
 * by (and only by) the original bound key. `"ambiguous"` is permanently
 * non-retryable through this seam.
 */
export function completeFlushOperation(
  sessionId: SessionId,
  idempotencyKey: unknown,
  outcome: FlushCompletionOutcome,
  opts?: { clock?: Clock },
): FlushCompletionResult {
  const state = getAuthorityState();
  if (!state) return { ok: false, reason: "singleton-unavailable" };
  const sessionParsed = sessionIdSchema.safeParse(sessionId);
  if (!sessionParsed.success) return { ok: false, reason: "unknown-session" };
  const session = state.sessions.get(sessionParsed.data);
  if (!session) return { ok: false, reason: "unknown-session" };

  const idemParsed = idempotencyKeySchema.safeParse(idempotencyKey);
  if (!idemParsed.success) return { ok: false, reason: "invalid-idempotency-key" };

  const op = session.flushOperation;
  if (!op || op.boundIdempotencyKey !== idemParsed.data || op.status !== "in-progress") {
    return { ok: false, reason: "operation-not-in-progress" };
  }

  const now = (opts?.clock ?? systemClock).nowMs();

  if (outcome === "success") {
    // All-or-nothing: the fallible step (the lifecycle transition) runs
    // FIRST. Only once it has actually succeeded do we mark the operation
    // succeeded and consume its capability -- never the reverse, which
    // would leave a partially-committed "succeeded" operation with a
    // consumed capability sitting behind a session that never actually
    // transitioned (MAMBO-7528-02-01 "Only known downstream success may
    // atomically complete the operation, consume the capability, and
    // transition Flushing → Evaluating"). This function is synchronous
    // end to end, so ordering alone is sufficient for atomicity -- no
    // lock or rollback is needed, only never mutating before the
    // transition is known to have succeeded.
    const transitioned = transitionInternal(state, session, "Evaluating", now);
    if (!transitioned.ok) return { ok: false, reason: transitioned.reason };
    op.status = "succeeded";
    op.updatedAtMs = now;
    const record = state.capabilitiesByToken.get(op.capabilityToken);
    if (record) record.consumed = true;
    return { ok: true, status: "succeeded", transitionedTo: "Evaluating" };
  }
  if (outcome === "failure") {
    op.status = "retryable";
    op.updatedAtMs = now;
    return { ok: true, status: "retryable" };
  }
  // outcome === "ambiguous"
  op.status = "ambiguous";
  op.updatedAtMs = now;
  return { ok: true, status: "ambiguous" };
}
