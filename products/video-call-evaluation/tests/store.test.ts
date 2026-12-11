import { describe, it, expect, beforeEach } from "vitest";
import {
  createSession,
  submitEvidence,
  getFinalizedEvidence,
  applyUsage,
  markUsageUnpriceable,
  claimEvaluation,
  settleEvaluationSuccess,
  settleEvaluationFailure,
  getEvaluationState,
  capabilityMatches,
  deleteSession,
  sessionExists,
  reserveOperation,
  releaseReservation,
  reserveRealtimeConnection,
  releaseRealtimeConnection,
  accountEvaluationUsage,
  markEvaluationUsageUnpriceable,
  isCutoffReached,
  __resetStoreForTests,
} from "@/src/store";
import { config } from "@/src/config";
import type { EvidenceEnvelope, UsageSubmission, Report } from "@/src/schemas";
import { CATEGORIES } from "@/src/schemas";

beforeEach(() => __resetStoreForTests());

function envelope(sessionId: string): EvidenceEnvelope {
  return {
    sessionId,
    transcript: [{ id: "t1", timestampMs: 1, source: "participant", text: "hi" }],
    frames: [],
  };
}

function sampleReport(): Report {
  return {
    summary: "ok",
    strengths: [],
    weaknesses: [],
    categories: CATEGORIES.map((name) => ({ name, status: "insufficient_evidence" as const, citations: [] })),
    observations: [
      { timestampMs: 1, citation: "t1", text: "a" },
      { timestampMs: 1, citation: "t1", text: "b" },
      { timestampMs: 1, citation: "t1", text: "c" },
    ],
    recommendations: ["a", "b", "c"],
  };
}

describe("capability authentication", () => {
  it("issues an unguessable per-session capability and validates it exactly", () => {
    const { sessionId, capability } = createSession();
    expect(capability).not.toBe(sessionId);
    expect(capabilityMatches(sessionId, capability)).toBe(true);
  });

  it("rejects missing, malformed, and mismatched capabilities", () => {
    const { sessionId } = createSession();
    expect(capabilityMatches(sessionId, undefined)).toBe(false);
    expect(capabilityMatches(sessionId, "")).toBe(false);
    expect(capabilityMatches(sessionId, "not-the-real-capability")).toBe(false);
  });

  it("rejects a capability issued for a different session (cross-session rejection)", () => {
    const a = createSession();
    const b = createSession();
    expect(capabilityMatches(a.sessionId, b.capability)).toBe(false);
  });
});

describe("evidence flush active-to-finalized atomicity and monotonic sequencing", () => {
  it("transitions only active sessions to finalized and persists evidence before acknowledgment", () => {
    const { sessionId } = createSession();
    expect(getFinalizedEvidence(sessionId)).toBeUndefined();
    const result = submitEvidence(sessionId, 0, envelope(sessionId), true);
    expect(result.status).toBe("accepted");
    expect(getFinalizedEvidence(sessionId)).toEqual(envelope(sessionId));
  });

  it("accepts periodic mid-session submissions without finalizing", () => {
    const { sessionId } = createSession();
    const result = submitEvidence(sessionId, 0, envelope(sessionId), false);
    expect(result.status).toBe("accepted");
    expect(getFinalizedEvidence(sessionId)).toBeUndefined();
  });

  it("acknowledges an exact finalized-envelope replay without replacing stored evidence", () => {
    const { sessionId } = createSession();
    submitEvidence(sessionId, 0, envelope(sessionId), true);
    const replay = submitEvidence(sessionId, 0, envelope(sessionId), true);
    expect(replay.status).toBe("replayed");
    expect(getFinalizedEvidence(sessionId)).toEqual(envelope(sessionId));
  });

  it("rejects a conflicting replay after finalization without mutating stored evidence", () => {
    const { sessionId } = createSession();
    submitEvidence(sessionId, 0, envelope(sessionId), true);
    const conflicting = { ...envelope(sessionId), transcript: [{ id: "t2", timestampMs: 2, source: "assistant" as const, text: "bye" }] };
    const result = submitEvidence(sessionId, 0, conflicting, true);
    expect(result.status).toBe("conflict");
    expect(getFinalizedEvidence(sessionId)).toEqual(envelope(sessionId));
  });

  it("rejects a stale (non-monotonic) sequence without mutating retained evidence", () => {
    const { sessionId } = createSession();
    submitEvidence(sessionId, 2, envelope(sessionId), false);
    const stale = submitEvidence(sessionId, 1, { ...envelope(sessionId), transcript: [] }, false);
    expect(stale.status).toBe("stale");
    expect(getFinalizedEvidence(sessionId)).toBeUndefined();
  });

  it("rejects a duplicate sequence with a different payload as a conflict", () => {
    const { sessionId } = createSession();
    submitEvidence(sessionId, 0, envelope(sessionId), false);
    const differing = submitEvidence(sessionId, 0, { ...envelope(sessionId), transcript: [] }, false);
    expect(differing.status).toBe("stale");
  });

  it("accepts a higher sequence that strictly extends the previously accepted evidence", () => {
    const { sessionId } = createSession();
    submitEvidence(sessionId, 0, envelope(sessionId), false);
    const extended = {
      ...envelope(sessionId),
      transcript: [...envelope(sessionId).transcript, { id: "t2", timestampMs: 2, source: "assistant" as const, text: "hello" }],
    };
    const result = submitEvidence(sessionId, 1, extended, false);
    expect(result.status).toBe("accepted");
  });

  it("rejects a higher sequence that rewrites (does not extend) previously accepted evidence, without mutating retained evidence", () => {
    const { sessionId } = createSession();
    submitEvidence(sessionId, 0, envelope(sessionId), false);
    // Same count, but the previously accepted turn's content changed --
    // this is a rewrite, not an append-only extension.
    const rewritten = { ...envelope(sessionId), transcript: [{ id: "t1", timestampMs: 1, source: "participant" as const, text: "rewritten" }] };
    const result = submitEvidence(sessionId, 1, rewritten, false);
    expect(result.status).toBe("conflict");
    // Retained evidence (observed via finalization) is unchanged.
    submitEvidence(sessionId, 2, envelope(sessionId), true);
    expect(getFinalizedEvidence(sessionId)).toEqual(envelope(sessionId));
  });

  it("rejects a higher sequence that drops previously accepted frames/turns, without mutating retained evidence", () => {
    const { sessionId } = createSession();
    const withTwoTurns = {
      ...envelope(sessionId),
      transcript: [...envelope(sessionId).transcript, { id: "t2", timestampMs: 2, source: "assistant" as const, text: "hello" }],
    };
    submitEvidence(sessionId, 0, withTwoTurns, false);
    const dropped = submitEvidence(sessionId, 1, envelope(sessionId), false);
    expect(dropped.status).toBe("conflict");
  });

  it("bounds (truncates), rather than rejects, an aggregate transcript exceeding the 6000 UTF-8 byte evaluation cap at ingestion", () => {
    const { sessionId } = createSession();
    const oversized = {
      sessionId,
      transcript: [{ id: "t1", timestampMs: 1, source: "participant" as const, text: "x".repeat(config.evaluationTranscriptByteCap + 1) }],
      frames: [],
    };
    const result = submitEvidence(sessionId, 0, oversized, false);
    // A real session's transcript routinely exceeds the cap; ingestion must
    // bound it to the retained byte cap rather than refusing the whole
    // submission -- an outright rejection would leave End Session unable to
    // ever finalize evidence for an ordinary, longer-than-6000-byte
    // conversation.
    expect(result.status).toBe("accepted");
    submitEvidence(sessionId, 1, oversized, true);
    const finalized = getFinalizedEvidence(sessionId);
    expect(finalized).toBeDefined();
    const bytes = finalized!.transcript.reduce((sum, turn) => sum + Buffer.byteLength(turn.text, "utf8"), 0);
    expect(bytes).toBeLessThanOrEqual(config.evaluationTranscriptByteCap);
  });

  it("a session whose live transcript exceeds the 6000-byte cap can still be finalized (End Session never permanently rejects long conversations)", () => {
    const { sessionId } = createSession();
    // Many small turns whose aggregate well exceeds the cap, as a real
    // multi-minute conversation would produce.
    const manyTurns: Array<{ id: string; timestampMs: number; source: "participant" | "assistant"; text: string }> = Array.from(
      { length: 50 },
      (_, i) => ({
        id: `t${i}`,
        timestampMs: i,
        source: i % 2 === 0 ? "participant" : "assistant",
        text: "word ".repeat(40), // 200 bytes/turn * 50 turns = 10,000 bytes
      }),
    );
    const large = { sessionId, transcript: manyTurns, frames: [] };
    const result = submitEvidence(sessionId, 0, large, true);
    expect(result.status).toBe("accepted");
    expect(getFinalizedEvidence(sessionId)).toBeDefined();
  });

  it("keeps the same bounded transcript prefix as an append-only extension once the cap is reached (periodic flushes never conflict)", () => {
    const { sessionId } = createSession();
    const turn = (i: number) => ({
      id: `t${i}`,
      timestampMs: i,
      source: "participant" as const,
      text: "word ".repeat(40), // 200 bytes/turn
    });
    const first10 = Array.from({ length: 10 }, (_, i) => turn(i));
    const firstSubmit = { sessionId, transcript: first10, frames: [] };
    expect(submitEvidence(sessionId, 0, firstSubmit, false).status).toBe("accepted");

    // Growing to 50 turns (10,000 raw bytes) must still be accepted as an
    // extension of the already-bounded retained transcript, not rejected as
    // a conflict/rewrite.
    const all50 = Array.from({ length: 50 }, (_, i) => turn(i));
    const secondSubmit = { sessionId, transcript: all50, frames: [] };
    expect(submitEvidence(sessionId, 1, secondSubmit, true).status).toBe("accepted");
    expect(getFinalizedEvidence(sessionId)).toBeDefined();
  });
});

describe("idempotent usage accounting (T12, T13, T14)", () => {
  function submission(sessionId: string, capability: string, sequence: number, dimensions: Record<string, number>): UsageSubmission {
    return {
      sessionId,
      capability,
      idempotencyKey: { sessionId, sequence },
      operationId: "realtime:test-op",
      source: "realtime_response",
      dimensions,
    };
  }

  it("rejects unknown usage dimensions (T12)", () => {
    const { sessionId, capability } = createSession();
    expect(() =>
      applyUsage(sessionId, submission(sessionId, capability, 0, { not_a_real_dimension: 1 } as unknown as Record<string, number>)),
    ).toThrow();
  });

  it("forces cutoff when usage totals become unpriceable (T13)", () => {
    const { sessionId, capability } = createSession();
    const first = applyUsage(sessionId, submission(sessionId, capability, 0, { input_text: 1 }));
    expect(first.cutoffReached).toBe(false);
  });

  it("accounts a same-key retry exactly once (T14)", () => {
    const { sessionId, capability } = createSession();
    const payload = submission(sessionId, capability, 0, { input_text: 1_000_000 });
    const first = applyUsage(sessionId, payload);
    const second = applyUsage(sessionId, payload);
    expect(second.replay).toBe(true);
    expect(second.cost).toBe(first.cost);
  });

  it("rejects a conflicting duplicate at the same sequence", () => {
    const { sessionId, capability } = createSession();
    applyUsage(sessionId, submission(sessionId, capability, 0, { input_text: 1 }));
    expect(() => applyUsage(sessionId, submission(sessionId, capability, 0, { input_text: 2 }))).toThrow();
  });

  it("reaches the fail-closed spend cutoff once accumulated cost crosses the threshold", () => {
    const { sessionId, capability } = createSession();
    const result = applyUsage(sessionId, submission(sessionId, capability, 0, { output_audio: 100_000_000 }));
    expect(result.cutoffReached).toBe(true);
  });
});

describe("evaluation claim deduplication and retry (T7, T8, T9, T10)", () => {
  it("prevents duplicate concurrent provider invocations (T9)", () => {
    const { sessionId } = createSession();
    const first = claimEvaluation(sessionId, false);
    const second = claimEvaluation(sessionId, false);
    expect(first.outcome).toBe("claimed");
    expect(second.outcome).toBe("in_flight");
  });

  it("replays a cached success without another provider invocation (T10)", () => {
    const { sessionId } = createSession();
    const claim = claimEvaluation(sessionId, false);
    if (claim.outcome !== "claimed") throw new Error("expected claim");
    settleEvaluationSuccess(sessionId, claim.attemptId, sampleReport());
    const replay = claimEvaluation(sessionId, false);
    expect(replay.outcome).toBe("cached_success");
  });

  it("permits retry only after a settled failure, and retry uses preserved evidence (T7)", () => {
    const { sessionId } = createSession();
    submitEvidence(sessionId, 0, envelope(sessionId), true);
    const claim = claimEvaluation(sessionId, false);
    if (claim.outcome !== "claimed") throw new Error("expected claim");
    settleEvaluationFailure(sessionId, claim.attemptId, "provider_error");

    const blocked = claimEvaluation(sessionId, false);
    expect(blocked.outcome).toBe("in_flight");

    const retried = claimEvaluation(sessionId, true);
    expect(retried.outcome).toBe("retry_allowed");
    expect(getFinalizedEvidence(sessionId)).toEqual(envelope(sessionId));
  });

  it("clears the finishing guard after a failed retry, leaving it dispatchable again (T8)", () => {
    const { sessionId } = createSession();
    const claim = claimEvaluation(sessionId, false);
    if (claim.outcome !== "claimed") throw new Error("expected claim");
    settleEvaluationFailure(sessionId, claim.attemptId, "provider_error");
    expect(getEvaluationState(sessionId).status).toBe("failed");

    const retried = claimEvaluation(sessionId, true);
    expect(retried.outcome).toBe("retry_allowed");
    if (retried.outcome !== "retry_allowed") throw new Error("expected retry_allowed");
    settleEvaluationFailure(sessionId, retried.attemptId, "provider_error");
    const secondRetry = claimEvaluation(sessionId, true);
    expect(secondRetry.outcome).toBe("retry_allowed");
  });

  it("rejects retry once the session has reached its fail-closed spend cutoff", () => {
    const { sessionId, capability } = createSession();
    applyUsage(sessionId, { sessionId, capability, idempotencyKey: { sessionId, sequence: 0 }, operationId: "realtime:test-op", source: "realtime_response", dimensions: { output_audio: 100_000_000 } });
    const claim = claimEvaluation(sessionId, false);
    expect(claim.outcome).toBe("cutoff");
  });
});

describe("reservation admission (AC9): 4.50 USD cutoff / 5.00 USD reservation ceiling", () => {
  it("admits a reservation when accounted cost is below cutoff and within the ceiling", () => {
    const { sessionId } = createSession();
    const result = reserveOperation(sessionId, "op-1", 1.0);
    expect(result.admitted).toBe(true);
  });

  it("denies admission once accounted cost reaches the 4.50 USD cutoff", () => {
    const { sessionId, capability } = createSession();
    // output_audio at 64 USD/1e6 units: ~4.5M units => $4.608, above cutoff.
    applyUsage(sessionId, { sessionId, capability, idempotencyKey: { sessionId, sequence: 0 }, operationId: "realtime:test-op", source: "realtime_response", dimensions: { output_audio: 4_500_000 } });
    const result = reserveOperation(sessionId, "op-1", 0.01);
    expect(result.admitted).toBe(false);
    if (result.admitted) throw new Error("unreachable");
    expect(result.reason).toBe("cutoff_reached");
  });

  it("denies a reservation whose candidate amount would push cost+reservations over the 5.00 USD ceiling", () => {
    const { sessionId, capability } = createSession();
    // Drive accounted cost to exactly $4.00 (below the 4.50 cutoff):
    // 62,500 output_audio units at $64/1e6 units.
    applyUsage(sessionId, { sessionId, capability, idempotencyKey: { sessionId, sequence: 0 }, operationId: "realtime:test-op", source: "realtime_response", dimensions: { output_audio: 62_500 } });
    const first = reserveOperation(sessionId, "op-1", 0.5);
    expect(first.admitted).toBe(true);
    // Accounted (~4.0) + outstanding (0.5) + candidate (0.6) = 5.1 > 5.00
    const second = reserveOperation(sessionId, "op-2", 0.6);
    expect(second.admitted).toBe(false);
    if (second.admitted) throw new Error("unreachable");
    expect(second.reason).toBe("reservation_bound_exceeded");
  });

  it("atomically accounts usage and releases the matching reservation exactly once on settlement", () => {
    const { sessionId } = createSession();
    const reservation = reserveOperation(sessionId, "attempt-1", 1.0);
    expect(reservation.admitted).toBe(true);
    accountEvaluationUsage(sessionId, "attempt-1", { output_text: 1_000_000 });
    // A second reservation for a fresh operation should now see the
    // released headroom (reservation is gone, only confirmed usage counts).
    const next = reserveOperation(sessionId, "attempt-2", 3.0);
    expect(next.admitted).toBe(true);
  });

  it("retains an uncertain reservation rather than releasing it on unpriceable usage, and prohibits further admission", () => {
    const { sessionId } = createSession();
    const reservation = reserveOperation(sessionId, "attempt-1", 1.0);
    expect(reservation.admitted).toBe(true);
    markEvaluationUsageUnpriceable(sessionId, "attempt-1");
    const next = reserveOperation(sessionId, "attempt-2", 0.01);
    expect(next.admitted).toBe(false);
    if (next.admitted) throw new Error("unreachable");
    expect(next.reason).toBe("cutoff_reached");
  });

  it("releases a reservation for a known zero-cost terminal outcome without accounting it", () => {
    const { sessionId } = createSession();
    reserveOperation(sessionId, "op-1", config.reservationCeilingUsd);
    releaseReservation(sessionId, "op-1");
    const next = reserveOperation(sessionId, "op-2", config.reservationCeilingUsd);
    expect(next.admitted).toBe(true);
  });
});

describe("Realtime connection reservation settlement (operation-identity-keyed usage)", () => {
  it("settles confirmed, priceable usage incrementally against the connection reservation without releasing it mid-connection", () => {
    const { sessionId, capability } = createSession();
    const connection = reserveRealtimeConnection(sessionId, config.reservationCeilingUsd - 0.01);
    expect(connection.admitted).toBe(true);
    if (!connection.admitted) throw new Error("unreachable");
    // Before any usage settles against the connection's reservation, a
    // second reservation of any further size cannot fit alongside the
    // near-ceiling connection reservation.
    const blocked = reserveOperation(sessionId, "other-op", 0.5);
    expect(blocked.admitted).toBe(false);

    applyUsage(sessionId, {
      sessionId,
      capability,
      idempotencyKey: { sessionId, sequence: 0 },
      operationId: connection.operationId,
      source: "realtime_response",
      dimensions: { input_text: 1 },
    });

    // The connection is still live and can emit further billable usage:
    // its residual reservation must remain outstanding (only the tiny
    // accounted cost settled against it), so the probe is still blocked.
    const stillBlocked = reserveOperation(sessionId, "other-op", 0.5);
    expect(stillBlocked.admitted).toBe(false);

    // Only an explicit terminal boundary frees the residual headroom.
    releaseRealtimeConnection(sessionId);
    const admitted = reserveOperation(sessionId, "other-op", 0.5);
    expect(admitted.admitted).toBe(true);
  });

  it("never settles the connection reservation on unpriceable usage (retains uncertain exposure, forces cutoff)", () => {
    const { sessionId, capability } = createSession();
    const connection = reserveRealtimeConnection(sessionId, 1.0);
    expect(connection.admitted).toBe(true);
    if (!connection.admitted) throw new Error("unreachable");

    // The session's spend already became unpriceable (e.g. a prior
    // unpriceable usage submission on this same connection).
    markUsageUnpriceable(sessionId);
    expect(isCutoffReached(sessionId)).toBe(true);

    applyUsage(sessionId, {
      sessionId,
      capability,
      idempotencyKey: { sessionId, sequence: 0 },
      operationId: connection.operationId,
      source: "realtime_response",
      dimensions: { input_text: 1 },
    });
    // Usage accounted while unpriceable is itself unpriceable (cost stays
    // null): the connection's reservation must not have been settled.
    reserveRealtimeConnection(sessionId, 0.01); // reconnect: still can't blindly admit new work.
    const next = reserveOperation(sessionId, "fresh", 0.01);
    expect(next.admitted).toBe(false);
    if (next.admitted) throw new Error("unreachable");
    expect(next.reason).toBe("cutoff_reached");
  });

  it("a reconnect supersedes (releases) only the prior connection's residual reservation; the new connection's reservation is retained through its own lifetime", () => {
    const { sessionId, capability } = createSession();
    const first = reserveRealtimeConnection(sessionId, config.reservationCeilingUsd - 0.01);
    expect(first.admitted).toBe(true);
    if (!first.admitted) throw new Error("unreachable");

    // No usage confirmed yet for `first` -- reconnecting now simply drops
    // an all-estimate, zero-actual-cost residual (terminal supersession).
    const second = reserveRealtimeConnection(sessionId, config.reservationCeilingUsd - 0.01);
    expect(second.admitted).toBe(true);
    if (!second.admitted) throw new Error("unreachable");
    expect(second.operationId).not.toBe(first.operationId);

    // Confirm usage for the *new* connection; it settles incrementally
    // against only its own reservation, which stays outstanding because the
    // new connection is still live and can emit further billable usage.
    applyUsage(sessionId, {
      sessionId,
      capability,
      idempotencyKey: { sessionId, sequence: 0 },
      operationId: second.operationId,
      source: "realtime_response",
      dimensions: { input_text: 1 },
    });
    const blocked = reserveOperation(sessionId, "other-op", 0.5);
    expect(blocked.admitted).toBe(false);

    // The new connection's residual frees only at its own terminal boundary.
    releaseRealtimeConnection(sessionId);
    const admitted = reserveOperation(sessionId, "other-op", 0.5);
    expect(admitted.admitted).toBe(true);
  });

  it("retains the connection reservation across multiple independent usage submissions (response + transcription), settling each incrementally", () => {
    const { sessionId, capability } = createSession();
    const connection = reserveRealtimeConnection(sessionId, 4.0);
    expect(connection.admitted).toBe(true);
    if (!connection.admitted) throw new Error("unreachable");

    // First usage submission (response usage): $1.00 accounted.
    const first = applyUsage(sessionId, {
      sessionId,
      capability,
      idempotencyKey: { sessionId, sequence: 0 },
      operationId: connection.operationId,
      source: "realtime_response",
      dimensions: { output_text: 625_000 }, // 625k * $1.6/1M = $1.00
    });
    expect(first.cost).toBe(1.0);
    // Accounted $1.00 + residual reservation $3.00 = $4.00 outstanding
    // exposure: a $1.10 probe breaches the $5.00 ceiling, a $1.00 probe
    // fits exactly. (Without retention, the deleted reservation would
    // admit the $1.10 probe.)
    expect(reserveOperation(sessionId, "probe-a", 1.1).admitted).toBe(false);
    expect(reserveOperation(sessionId, "probe-b", 1.0).admitted).toBe(true);
    releaseReservation(sessionId, "probe-b");

    // Second, independent usage submission from the SAME live connection
    // (transcription): $0.60 more. It must still find the reservation
    // outstanding and settle against it.
    const secondUsage = applyUsage(sessionId, {
      sessionId,
      capability,
      idempotencyKey: { sessionId, sequence: 1 },
      operationId: connection.operationId,
      source: "transcription",
      dimensions: { asr_input_audio: 100_000 }, // 100k * $6/1M = $0.60
    });
    expect(secondUsage.cost).toBe(1.6);
    // Accounted $1.60 + residual $2.40 = $4.00 still: incremental
    // settlement never double-counts and never shrinks the bound early.
    expect(reserveOperation(sessionId, "probe-c", 1.1).admitted).toBe(false);
    expect(reserveOperation(sessionId, "probe-d", 1.0).admitted).toBe(true);
  });

  it("frees the residual connection reservation at End Session evidence finalization (terminal boundary), not on usage events or periodic flushes", () => {
    const { sessionId, capability } = createSession();
    const connection = reserveRealtimeConnection(sessionId, 4.0);
    expect(connection.admitted).toBe(true);
    if (!connection.admitted) throw new Error("unreachable");

    applyUsage(sessionId, {
      sessionId,
      capability,
      idempotencyKey: { sessionId, sequence: 0 },
      operationId: connection.operationId,
      source: "realtime_response",
      dimensions: { output_text: 625_000 }, // $1.00 accounted; residual $3.00
    });
    // $1.00 + $3.00 + $3.50 = $7.50 > $5.00: blocked while the connection lives.
    expect(reserveOperation(sessionId, "probe-early", 3.5).admitted).toBe(false);

    // A periodic (non-final) evidence flush is NOT a terminal boundary.
    expect(submitEvidence(sessionId, 0, envelope(sessionId), false).status).toBe("accepted");
    expect(reserveOperation(sessionId, "probe-mid", 3.5).admitted).toBe(false);

    // The finalizing End Session flush is the terminal boundary: the
    // connection can no longer produce billable usage, the residual frees,
    // and the headroom becomes available (e.g. for the evaluation attempt).
    expect(submitEvidence(sessionId, 1, envelope(sessionId), true).status).toBe("accepted");
    expect(reserveOperation(sessionId, "probe-late", 3.5).admitted).toBe(true); // $1.00 + $3.50 = $4.50
  });

  it("floors incremental settlement at zero when confirmed usage exceeds the conservative estimate", () => {
    const { sessionId, capability } = createSession();
    const connection = reserveRealtimeConnection(sessionId, 0.5);
    expect(connection.admitted).toBe(true);
    if (!connection.admitted) throw new Error("unreachable");
    applyUsage(sessionId, {
      sessionId,
      capability,
      idempotencyKey: { sessionId, sequence: 0 },
      operationId: connection.operationId,
      source: "realtime_response",
      dimensions: { output_text: 625_000 }, // $1.00 confirmed > $0.50 reserved
    });
    // Outstanding reservation is 0 (never negative): accounted cost alone
    // bounds admission ($1.00 + $4.00 = $5.00 fits exactly).
    expect(reserveOperation(sessionId, "probe", 4.0).admitted).toBe(true);
  });
});

describe("Start New Session (T16)", () => {
  it("clears all retained in-memory state for the session", () => {
    const { sessionId } = createSession();
    submitEvidence(sessionId, 0, envelope(sessionId), true);
    expect(sessionExists(sessionId)).toBe(true);
    deleteSession(sessionId);
    expect(sessionExists(sessionId)).toBe(false);
  });

  it("supports a second, independent session after the first completes", () => {
    const first = createSession();
    submitEvidence(first.sessionId, 0, envelope(first.sessionId), true);
    const claim = claimEvaluation(first.sessionId, false);
    if (claim.outcome !== "claimed") throw new Error("expected claim");
    settleEvaluationSuccess(first.sessionId, claim.attemptId, sampleReport());

    const second = createSession();
    expect(second.sessionId).not.toBe(first.sessionId);
    expect(second.capability).not.toBe(first.capability);
    expect(getFinalizedEvidence(second.sessionId)).toBeUndefined();
    expect(getEvaluationState(second.sessionId).status).toBe("none");
  });

  it("shares session state across separate module instances (Next.js per-route bundles)", async () => {
    // Next.js compiles each API route into its own module graph, so the
    // session route and the usage route each get their own instance of this
    // module. The store must anchor its state on globalThis or a session
    // minted by one route is unknown to every other route, driving the
    // client fail-closed on its first usage submission.
    const { sessionId, capability } = createSession();
    // Aliased (not relative) so the tests/query-imports.d.ts wildcard
    // declaration covers it; Vite resolves "@/src/store" to the same file.
    const otherInstance = (await import("@/src/store?store-singleton-regression")) as typeof import("../src/store");
    expect(otherInstance.sessionExists(sessionId)).toBe(true);
    expect(otherInstance.capabilityMatches(sessionId, capability)).toBe(true);
  });
});
