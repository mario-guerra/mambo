import "server-only";
import { randomUUID } from "node:crypto";
import { estimateCost, config } from "./config";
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
  createdAt: number;
  lifecycle: Lifecycle;
  evidence?: EvidenceEnvelope;
  usage: {
    bySequence: Map<number, UsageRecord>;
    lastConfirmedSequence: number;
    totals: Record<string, number>;
    costAvailable: boolean;
  };
  evaluation: EvaluationState;
  evaluationUsageAccounted: Set<string>;
};

const sessions = new Map<string, SessionRecord>();

export function createSession(): string {
  const id = randomUUID();
  sessions.set(id, {
    id,
    createdAt: Date.now(),
    lifecycle: "active",
    usage: { bySequence: new Map(), lastConfirmedSequence: -1, totals: {}, costAvailable: true },
    evaluation: { status: "none" },
    evaluationUsageAccounted: new Set(),
  });
  return id;
}

export const sessionExists = (id: string) => sessions.has(id);

function getOrThrow(id: string): SessionRecord {
  const session = sessions.get(id);
  if (!session) throw new Error("Unknown session");
  return session;
}

function hashEnvelope(envelope: EvidenceEnvelope): string {
  // Order-sensitive structural hash; exact replays hash identically, any
  // divergence (including reordering) is treated as a conflicting duplicate.
  return JSON.stringify(envelope);
}

export type EvidenceFlushResult =
  | { status: "finalized" }
  | { status: "replayed" }
  | { status: "conflict" }
  | { status: "not_active" };

/**
 * Atomically transitions an active session to finalized, persisting the
 * accepted server-owned evidence before returning. Exact replays of an
 * already-finalized envelope are acknowledged without replacing the stored
 * evidence. Non-exact post-finalization submissions are rejected.
 */
export function finalizeEvidence(sessionId: string, envelope: EvidenceEnvelope): EvidenceFlushResult {
  const session = getOrThrow(sessionId);
  if (session.lifecycle === "active") {
    session.evidence = envelope;
    session.lifecycle = "finalized";
    return { status: "finalized" };
  }
  // Already finalized: only an exact replay of the stored evidence is
  // acknowledged; anything else is a conflicting duplicate.
  if (session.evidence && hashEnvelope(session.evidence) === hashEnvelope(envelope)) {
    return { status: "replayed" };
  }
  return { status: "conflict" };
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
  return result;
}

export type EvaluationClaim =
  | { outcome: "claimed"; attemptId: string }
  | { outcome: "in_flight"; attemptId: string }
  | { outcome: "cached_success"; report: Report }
  | { outcome: "retry_allowed"; attemptId: string };

/**
 * Atomically claims an evaluation attempt, preventing duplicate concurrent
 * provider invocations for the same session. Concurrent duplicate callers
 * observe `in_flight`. A cached success is replayed without another provider
 * call. A settled failure permits exactly one new attempt when `retry` is
 * explicitly requested.
 */
export function claimEvaluation(sessionId: string, retry: boolean): EvaluationClaim {
  const session = getOrThrow(sessionId);
  const state = session.evaluation;
  if (state.status === "claimed") return { outcome: "in_flight", attemptId: state.attemptId };
  if (state.status === "succeeded") return { outcome: "cached_success", report: state.report };
  if (state.status === "failed" && !retry) return { outcome: "in_flight", attemptId: state.attemptId };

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
 * retries and replays never double-count.
 */
export function accountEvaluationUsage(sessionId: string, attemptId: string, dimensions: Record<string, number>): void {
  const session = getOrThrow(sessionId);
  if (session.evaluationUsageAccounted.has(attemptId)) return;
  session.evaluationUsageAccounted.add(attemptId);
  for (const [dimension, units] of Object.entries(dimensions)) {
    if (!(dimension in config.rates)) continue;
    session.usage.totals[dimension] = (session.usage.totals[dimension] ?? 0) + units;
  }
  if (session.usage.costAvailable && estimateCost(session.usage.totals) === null) {
    session.usage.costAvailable = false;
  }
}

/**
 * Marks a session's spend as permanently unpriceable when an authorized
 * evaluation provider invocation returns missing, null, or otherwise
 * unpriceable usage. Absent/null/unpriceable usage must never be treated as
 * zero cost; this forces the session fail-closed (future cutoff checks
 * report unavailable cost) exactly once per attempt.
 */
export function markEvaluationUsageUnpriceable(sessionId: string, attemptId: string): void {
  const session = getOrThrow(sessionId);
  if (session.evaluationUsageAccounted.has(attemptId)) return;
  session.evaluationUsageAccounted.add(attemptId);
  session.usage.costAvailable = false;
}
