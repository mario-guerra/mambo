import "server-only";
import { randomUUID } from "node:crypto";
import { estimateCost, config } from "./config";
import { boundTranscriptForEvaluation } from "./evidence";
import type { EvidenceEnvelope, UsageSubmission, Report } from "./schemas";

/**
 * In-memory, process-local session store. No session data is ever persisted
 * to disk or an external database; this is bounded evidence only, matching
 * MAMBO-10-02-01's "preserve bounded evidence only" requirement.
 */

type Lifecycle = "active" | "finalized";

type UsageRecord = { payloadHash: string; result: UsageResult };

export type UsageResult = { accepted: boolean; replay: boolean; cost: number | null; cutoffReached: boolean };

type EvaluationState =
  | { status: "none" }
  | { status: "claimed"; attemptId: string }
  | { status: "succeeded"; attemptId: string; report: Report }
  | { status: "failed"; attemptId: string; reason: string };

type SessionRecord = {
  id: string;
  /** Server-issued, unguessable capability required on every mutating request. */
  capability: string;
  createdAt: number;
  lifecycle: Lifecycle;
  evidence?: EvidenceEnvelope;
  evidenceLastSequence: number;
  /** Operation identity of the currently reserved Realtime connection, if any. */
  activeConnectionReservationId?: string;
  usage: {
    bySequence: Map<number, UsageRecord>;
    lastConfirmedSequence: number;
    totals: Record<string, number>;
    costAvailable: boolean;
  };
  /** operationId -> reserved USD amount, for admission accounting only (never summed into totals). */
  reservations: Map<string, number>;
  evaluation: EvaluationState;
  evaluationUsageAccounted: Set<string>;
};

/**
 * The session store MUST be a process-wide singleton. Next.js compiles each
 * API route into its own module graph (always in `next dev`, and without
 * guarantee in production builds), so a plain module-level `Map` would give
 * every route handler a private, empty copy: a session minted by the
 * session route would be "unknown" to the usage and evidence routes, and
 * the client's fail-closed accounting would pause the session immediately.
 * Anchoring the map on `globalThis` makes every module instance share the
 * one per-process store. Test isolation is unaffected: suites exercise one
 * module graph and reset state through the store's own API.
 */
const globalScope = globalThis as { __videoCallEvaluationSessions?: Map<string, SessionRecord> };
const sessions: Map<string, SessionRecord> = (globalScope.__videoCallEvaluationSessions ??= new Map());

export type CreatedSession = { sessionId: string; capability: string };

export function createSession(): CreatedSession {
  const id = randomUUID();
  const capability = randomUUID();
  sessions.set(id, {
    id,
    capability,
    createdAt: Date.now(),
    lifecycle: "active",
    evidenceLastSequence: -1,
    usage: { bySequence: new Map(), lastConfirmedSequence: -1, totals: {}, costAvailable: true },
    reservations: new Map(),
    evaluation: { status: "none" },
    evaluationUsageAccounted: new Set(),
  });
  return { sessionId: id, capability };
}

export const sessionExists = (id: string) => sessions.has(id);

/**
 * Authenticates a session-mutating request: the capability must be present
 * and match exactly the capability issued for that session. Never throws;
 * callers must check the result before performing any mutation so an
 * unauthorized or cross-session request never mutates retained state.
 */
export function capabilityMatches(sessionId: string, capability: unknown): boolean {
  const session = sessions.get(sessionId);
  return !!session && typeof capability === "string" && capability === session.capability;
}

function getOrThrow(id: string): SessionRecord {
  const session = sessions.get(id);
  if (!session) throw new Error("Unknown session");
  return session;
}

/** Clears all retained in-memory state for a session (Start New Session). */
export function deleteSession(sessionId: string): void {
  sessions.delete(sessionId);
}

function hashEnvelope(envelope: EvidenceEnvelope): string {
  // Order-sensitive structural hash; exact replays hash identically, any
  // divergence (including reordering) is treated as a conflicting duplicate.
  return JSON.stringify(envelope);
}

export type EvidenceFlushResult =
  | { status: "accepted"; finalized: boolean; sequence: number }
  | { status: "replayed"; sequence: number }
  | { status: "stale" }
  | { status: "conflict" }
  | { status: "oversized" }
  | { status: "not_active" };

/**
 * A later accepted envelope is only ever a strict *extension* of the
 * previously accepted one: every previously accepted transcript turn and
 * frame must reappear, unmodified, at the same index. This enforces
 * "append only accepted bounded evidence to server-held state" -- a higher
 * sequence number may add evidence, but may never rewrite or drop
 * evidence the server has already accepted.
 */
function isExtensionOf(prior: EvidenceEnvelope, next: EvidenceEnvelope): boolean {
  if (prior.transcript.length > next.transcript.length || prior.frames.length > next.frames.length) return false;
  for (let i = 0; i < prior.transcript.length; i++) {
    if (JSON.stringify(prior.transcript[i]) !== JSON.stringify(next.transcript[i])) return false;
  }
  for (let i = 0; i < prior.frames.length; i++) {
    if (JSON.stringify(prior.frames[i]) !== JSON.stringify(next.frames[i])) return false;
  }
  return true;
}

/**
 * Accepts one monotonically-sequenced, cumulative, authoritative evidence
 * snapshot for an active session (periodic mid-session submission, or the
 * final End Session submission). A sequence that is not strictly greater
 * than the last accepted sequence is rejected as stale/duplicate without
 * mutating retained evidence, except for an exact replay of the
 * already-accepted sequence/envelope pair, which is acknowledged without
 * re-mutating state. `final: true` atomically transitions the session to
 * `finalized`; once finalized, only an exact replay of the finalizing
 * envelope/sequence is acknowledged -- anything else is a conflict.
 *
 * Two additional authoritative bounds are enforced at ingestion (not only
 * at evaluation time): the retained aggregate transcript text must never
 * exceed the 6000 UTF-8 byte evaluation cap, and the envelope must be a
 * strict append-only extension of whatever evidence is already retained
 * (`conflict`) -- a higher sequence can never rewrite or drop previously
 * accepted evidence.
 *
 * The transcript byte cap is enforced by *bounding* (deterministically
 * truncating later turns on a Unicode code-point boundary via
 * `boundTranscriptForEvaluation`), never by rejecting the whole submission
 * outright: a real session's full transcript routinely exceeds 6000 bytes,
 * and End Session's final (`final: true`) submission must still be able to
 * finalize evidence for evaluation in that ordinary case. Because bounding
 * is a deterministic function of the turns already accepted (it keeps the
 * same earliest-turns prefix once the cap is reached), the retained bounded
 * transcript only ever grows by strict extension, never by a different
 * truncation point, as later (bounded-away) turns accumulate -- so
 * `isExtensionOf` still holds.
 */
export function submitEvidence(sessionId: string, sequence: number, envelope: EvidenceEnvelope, final: boolean): EvidenceFlushResult {
  const session = getOrThrow(sessionId);
  const bounded = boundTranscriptForEvaluation(envelope.transcript);
  if (!bounded.ok) return { status: "oversized" };
  const boundedEnvelope: EvidenceEnvelope = { ...envelope, transcript: bounded.turns };

  const isExactReplay =
    session.evidence !== undefined &&
    sequence === session.evidenceLastSequence &&
    hashEnvelope(session.evidence) === hashEnvelope(boundedEnvelope);

  if (session.lifecycle !== "active") {
    return isExactReplay ? { status: "replayed", sequence } : { status: "conflict" };
  }
  if (isExactReplay) return { status: "replayed", sequence };
  if (sequence <= session.evidenceLastSequence) return { status: "stale" };

  if (session.evidence !== undefined && !isExtensionOf(session.evidence, boundedEnvelope)) {
    return { status: "conflict" };
  }

  session.evidence = boundedEnvelope;
  session.evidenceLastSequence = sequence;
  if (final) {
    session.lifecycle = "finalized";
    // End Session is a terminal operation boundary for the Realtime
    // connection: the client's End Session sequencing drains and confirms
    // all usage *before* this finalizing flush, and a finalized session
    // never admits further live activity, so the connection can no longer
    // produce billable usage. Free the residual (unspent) connection
    // reservation here -- and only here or at the other explicit terminal
    // boundaries (reconnect supersession, Start New Session deletion) --
    // never mid-connection on individual usage events.
    if (session.activeConnectionReservationId) {
      session.reservations.delete(session.activeConnectionReservationId);
      session.activeConnectionReservationId = undefined;
    }
  }
  return { status: "accepted", finalized: final, sequence };
}

export function getFinalizedEvidence(sessionId: string): EvidenceEnvelope | undefined {
  const session = getOrThrow(sessionId);
  return session.lifecycle === "finalized" ? session.evidence : undefined;
}

/**
 * Deterministic session-ID + monotonic-sequence idempotent usage accounting.
 * - Exact replays (same sequence, identical payload) return the original
 *   result without re-accounting.
 * - Conflicting duplicates (same sequence, different payload) are rejected.
 * - New sequences account exactly once, atomically, against the session
 *   totals; unpriceable totals set a permanent fail-closed cutoff.
 *
 * Confirmed, priceable usage also settles *incrementally* against the
 * reservation matching the submission's `operationId` (the Realtime
 * connection that produced this usage): the submission's accounted cost is
 * deducted from the outstanding reserved amount (never below zero), moving
 * exactly that dollar amount from "reserved estimate" to "accounted total"
 * so the session's admission math never double-counts it. The reservation
 * itself is deliberately NOT released here: a live connection emits
 * multiple independent usage submissions (response + transcription) over
 * its lifetime, so its residual reserved exposure must be retained until
 * an explicit terminal operation boundary (End Session evidence
 * finalization, reconnect supersession, or Start New Session deletion --
 * see `releaseRealtimeConnection` / `submitEvidence` / `deleteSession`).
 * Unpriceable usage (`cost === null`) deliberately never settles anything
 * -- uncertain exposure is retained, never prematurely released.
 */
export function applyUsage(sessionId: string, submission: UsageSubmission): UsageResult {
  const session = getOrThrow(sessionId);
  const payloadHash = JSON.stringify(submission.dimensions);
  const sequence = submission.idempotencyKey.sequence;

  const existing = session.usage.bySequence.get(sequence);
  if (existing) {
    if (existing.payloadHash === payloadHash) {
      return { ...existing.result, replay: true };
    }
    throw Object.assign(new Error("Conflicting duplicate usage submission"), { code: "conflict" as const });
  }
  if (sequence <= session.usage.lastConfirmedSequence) {
    throw Object.assign(new Error("Non-monotonic usage sequence"), { code: "conflict" as const });
  }

  const costBefore = session.usage.costAvailable ? estimateCost(session.usage.totals) : null;

  for (const [dimension, units] of Object.entries(submission.dimensions)) {
    if (!(dimension in config.rates)) {
      throw Object.assign(new Error(`Unknown usage dimension: ${dimension}`), { code: "unknown_dimension" as const });
    }
    session.usage.totals[dimension] = (session.usage.totals[dimension] ?? 0) + units;
  }

  const cost = session.usage.costAvailable ? estimateCost(session.usage.totals) : null;
  if (cost === null) session.usage.costAvailable = false;
  const cutoffReached = cost === null || cost >= config.spendCutoffUsd;

  const result: UsageResult = { accepted: true, replay: false, cost, cutoffReached };
  session.usage.bySequence.set(sequence, { payloadHash, result });
  session.usage.lastConfirmedSequence = sequence;

  if (cost !== null) {
    const reserved = session.reservations.get(submission.operationId);
    if (reserved !== undefined) {
      // Incremental settlement: deduct exactly this submission's accounted
      // cost from the outstanding reservation (floored at zero), keeping
      // accounted-cost + outstanding-reservation from double-counting while
      // retaining the residual uncertain future exposure of the still-live
      // connection. The reservation entry itself survives until an explicit
      // terminal operation boundary.
      const settledNow = Math.max(0, cost - (costBefore ?? 0));
      session.reservations.set(submission.operationId, Math.max(0, Number((reserved - settledNow).toFixed(6))));
    }
  }

  return result;
}

/**
 * Marks a session's spend as permanently unpriceable when an authenticated
 * usage submission's priced quantities are missing, null, malformed,
 * negative, non-finite, or otherwise unpriceable (i.e. the submission
 * failed `usageDimensionsSchema` validation after the session was already
 * identified and authenticated). Absent/malformed usage must never be
 * treated as zero cost; this forces the session fail-closed (future cutoff
 * checks report unavailable cost) and deliberately never releases any
 * reservation -- uncertain exposure is retained, not freed.
 */
export function markUsageUnpriceable(sessionId: string): void {
  getOrThrow(sessionId).usage.costAvailable = false;
}

function accountedCost(session: SessionRecord): number | null {
  return session.usage.costAvailable ? estimateCost(session.usage.totals) : null;
}

function outstandingReservedUsd(session: SessionRecord): number {
  let total = 0;
  for (const amount of session.reservations.values()) total += amount;
  return total;
}

export type ReservationOutcome =
  | { admitted: true; operationId: string }
  | { admitted: false; reason: "cutoff_reached" | "reservation_bound_exceeded" };

/**
 * Admits one billable operation (keyed to `operationId`, e.g. an evaluation
 * attempt id or a Realtime connection id) only when accounted cost is below
 * the fail-closed cutoff and accounted cost plus every outstanding
 * reservation plus this candidate reservation does not exceed the
 * reservation ceiling. Never admits new work once cost has become
 * unpriceable (fail-closed cutoff): uncertain exposure is retained, never
 * treated as zero.
 */
export function reserveOperation(sessionId: string, operationId: string, amountUsd: number): ReservationOutcome {
  const session = getOrThrow(sessionId);
  const cost = accountedCost(session);
  if (cost === null || cost >= config.spendCutoffUsd) return { admitted: false, reason: "cutoff_reached" };
  const candidateTotal = cost + outstandingReservedUsd(session) + amountUsd;
  if (candidateTotal > config.reservationCeilingUsd) return { admitted: false, reason: "reservation_bound_exceeded" };
  session.reservations.set(operationId, amountUsd);
  return { admitted: true, operationId };
}

/**
 * Releases a reservation for a known zero-cost (or already independently
 * accounted) terminal outcome, e.g. a mint that never reached the provider,
 * or a Realtime connection that has fully closed. Never summed into
 * totals; this only frees the reservation's admission headroom.
 */
export function releaseReservation(sessionId: string, operationId: string): void {
  getOrThrow(sessionId).reservations.delete(operationId);
}

export function isCutoffReached(sessionId: string): boolean {
  const session = getOrThrow(sessionId);
  const cost = accountedCost(session);
  return cost === null || cost >= config.spendCutoffUsd;
}

/**
 * Reserves one Realtime connection operation (initial Start Session mint,
 * or one explicit reconnect mint) for a session. Any previously reserved
 * connection for this session is released first (a new connection always
 * supersedes the prior one -- the prior credential is never reused), so
 * only one connection reservation is ever outstanding per session.
 *
 * Reconnect supersession is a terminal operation boundary for the prior
 * connection: the client drains and confirms the prior connection's usage
 * queue before minting (see `realtimeController.reconnectProvider`), and
 * every confirmed submission has already settled incrementally against the
 * prior reservation in `applyUsage`. What remains here is only the
 * residual unspent conservative estimate for a now-terminated connection
 * whose confirmed cost is fully accounted -- safe to release.
 */
export function reserveRealtimeConnection(sessionId: string, amountUsd: number): ReservationOutcome {
  const session = getOrThrow(sessionId);
  if (session.activeConnectionReservationId) {
    session.reservations.delete(session.activeConnectionReservationId);
    session.activeConnectionReservationId = undefined;
  }
  const operationId = `realtime:${randomUUID()}`;
  const result = reserveOperation(sessionId, operationId, amountUsd);
  if (result.admitted) session.activeConnectionReservationId = operationId;
  return result;
}

/**
 * Releases the residual reservation of the currently reserved Realtime
 * connection, if any, once that connection has reached a terminal boundary
 * and can no longer produce billable usage (End Session evidence
 * finalization -- also applied automatically by `submitEvidence` with
 * `final: true` -- a failed mint that never reached the provider, or Start
 * New Session cleanup). Never called mid-connection on usage events.
 */
export function releaseRealtimeConnection(sessionId: string): void {
  const session = getOrThrow(sessionId);
  if (session.activeConnectionReservationId) {
    session.reservations.delete(session.activeConnectionReservationId);
    session.activeConnectionReservationId = undefined;
  }
}

export type EvaluationClaim =
  | { outcome: "claimed"; attemptId: string }
  | { outcome: "in_flight"; attemptId: string }
  | { outcome: "cached_success"; report: Report }
  | { outcome: "retry_allowed"; attemptId: string }
  | { outcome: "cutoff" };

/**
 * Atomically claims an evaluation attempt, preventing duplicate concurrent
 * provider invocations for the same session. Concurrent duplicate callers
 * observe `in_flight`. A cached success is replayed without another provider
 * call. A settled failure permits exactly one new attempt when `retry` is
 * explicitly requested -- unless the session has reached its fail-closed
 * spend cutoff, in which case every future attempt (first or retry) is
 * rejected outright.
 */
export function claimEvaluation(sessionId: string, retry: boolean): EvaluationClaim {
  const session = getOrThrow(sessionId);
  const state = session.evaluation;
  if (state.status === "claimed") return { outcome: "in_flight", attemptId: state.attemptId };
  if (state.status === "succeeded") return { outcome: "cached_success", report: state.report };
  if (state.status === "failed" && !retry) return { outcome: "in_flight", attemptId: state.attemptId };
  if (accountedCost(session) === null || (accountedCost(session) as number) >= config.spendCutoffUsd) {
    return { outcome: "cutoff" };
  }

  const attemptId = randomUUID();
  session.evaluation = { status: "claimed", attemptId };
  return state.status === "failed" ? { outcome: "retry_allowed", attemptId } : { outcome: "claimed", attemptId };
}

export function settleEvaluationSuccess(sessionId: string, attemptId: string, report: Report): void {
  const session = getOrThrow(sessionId);
  if (session.evaluation.status === "claimed" && session.evaluation.attemptId === attemptId) {
    session.evaluation = { status: "succeeded", attemptId, report };
  }
}

export function settleEvaluationFailure(sessionId: string, attemptId: string, reason: string): void {
  const session = getOrThrow(sessionId);
  if (session.evaluation.status === "claimed" && session.evaluation.attemptId === attemptId) {
    session.evaluation = { status: "failed", attemptId, reason };
  }
}

export function getEvaluationState(sessionId: string): EvaluationState {
  return getOrThrow(sessionId).evaluation;
}

/** Test-only / process-only reset hook; never exposed over a route. */
export function __resetStoreForTests(): void {
  sessions.clear();
}

/**
 * Accounts the priced usage of a single authorized evaluation provider
 * invocation exactly once, keyed by the evaluation attempt identity so
 * retries and replays never double-count, then atomically releases the
 * matching reservation (known settlement).
 */
export function accountEvaluationUsage(sessionId: string, attemptId: string, dimensions: Record<string, number>): void {
  const session = getOrThrow(sessionId);
  if (session.evaluationUsageAccounted.has(attemptId)) {
    session.reservations.delete(attemptId);
    return;
  }
  session.evaluationUsageAccounted.add(attemptId);
  for (const [dimension, units] of Object.entries(dimensions)) {
    if (!(dimension in config.rates)) continue;
    session.usage.totals[dimension] = (session.usage.totals[dimension] ?? 0) + units;
  }
  if (session.usage.costAvailable && estimateCost(session.usage.totals) === null) {
    session.usage.costAvailable = false;
  }
  session.reservations.delete(attemptId);
}

/**
 * Marks a session's spend as permanently unpriceable when an authorized
 * evaluation provider invocation returns missing, null, or otherwise
 * unpriceable usage. Absent/null/unpriceable usage must never be treated as
 * zero cost; this forces the session fail-closed (future cutoff checks
 * report unavailable cost) exactly once per attempt, and the matching
 * reservation is deliberately *not* released: uncertain exposure is
 * retained rather than prematurely freed.
 */
export function markEvaluationUsageUnpriceable(sessionId: string, attemptId: string): void {
  const session = getOrThrow(sessionId);
  if (session.evaluationUsageAccounted.has(attemptId)) return;
  session.evaluationUsageAccounted.add(attemptId);
  session.usage.costAvailable = false;
}
