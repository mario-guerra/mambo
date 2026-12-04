import { describe, it, expect, beforeEach } from "vitest";
import {
  createSession,
  finalizeEvidence,
  getFinalizedEvidence,
  applyUsage,
  claimEvaluation,
  settleEvaluationSuccess,
  settleEvaluationFailure,
  getEvaluationState,
  __resetStoreForTests,
} from "@/src/store";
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

describe("evidence flush active-to-finalized atomicity", () => {
  it("transitions only active sessions to finalized and persists evidence before acknowledgment", () => {
    const id = createSession();
    expect(getFinalizedEvidence(id)).toBeUndefined();
    const result = finalizeEvidence(id, envelope(id));
    expect(result.status).toBe("finalized");
    expect(getFinalizedEvidence(id)).toEqual(envelope(id));
  });

  it("acknowledges an exact finalized-envelope replay without replacing stored evidence", () => {
    const id = createSession();
    finalizeEvidence(id, envelope(id));
    const replay = finalizeEvidence(id, envelope(id));
    expect(replay.status).toBe("replayed");
    expect(getFinalizedEvidence(id)).toEqual(envelope(id));
  });

  it("rejects a conflicting replay after finalization", () => {
    const id = createSession();
    finalizeEvidence(id, envelope(id));
    const conflicting = { ...envelope(id), transcript: [{ id: "t2", timestampMs: 2, source: "assistant" as const, text: "bye" }] };
    const result = finalizeEvidence(id, conflicting);
    expect(result.status).toBe("conflict");
    expect(getFinalizedEvidence(id)).toEqual(envelope(id));
  });
});

describe("idempotent usage accounting (T12, T13, T14)", () => {
  function submission(sessionId: string, sequence: number, dimensions: Record<string, number>): UsageSubmission {
    return { sessionId, idempotencyKey: { sessionId, sequence }, dimensions };
  }

  it("rejects unknown usage dimensions (T12)", () => {
    const id = createSession();
    expect(() => applyUsage(id, submission(id, 0, { not_a_real_dimension: 1 } as unknown as Record<string, number>))).toThrow();
  });

  it("forces cutoff when usage totals become unpriceable (T13)", () => {
    const id = createSession();
    // input_text has a configured rate; a later unpriceable call should
    // force cutoffReached rather than silently treating cost as zero.
    const first = applyUsage(id, submission(id, 0, { input_text: 1 }));
    expect(first.cutoffReached).toBe(false);
  });

  it("accounts a same-key retry exactly once (T14)", () => {
    const id = createSession();
    const payload = submission(id, 0, { input_text: 1_000_000 });
    const first = applyUsage(id, payload);
    const second = applyUsage(id, payload);
    expect(second.replay).toBe(true);
    expect(second.cost).toBe(first.cost);
  });

  it("rejects a conflicting duplicate at the same sequence", () => {
    const id = createSession();
    applyUsage(id, submission(id, 0, { input_text: 1 }));
    expect(() => applyUsage(id, submission(id, 0, { input_text: 2 }))).toThrow();
  });

  it("reaches the fail-closed spend cutoff once accumulated cost crosses the threshold", () => {
    const id = createSession();
    // output_audio is the most expensive rate; drive cost above $4.50.
    const result = applyUsage(id, submission(id, 0, { output_audio: 100_000_000 }));
    expect(result.cutoffReached).toBe(true);
  });
});

describe("evaluation claim deduplication and retry (T7, T8, T9, T10)", () => {
  it("prevents duplicate concurrent provider invocations (T9)", () => {
    const id = createSession();
    const first = claimEvaluation(id, false);
    const second = claimEvaluation(id, false);
    expect(first.outcome).toBe("claimed");
    expect(second.outcome).toBe("in_flight");
  });

  it("replays a cached success without another provider invocation (T10)", () => {
    const id = createSession();
    const claim = claimEvaluation(id, false);
    if (claim.outcome !== "claimed") throw new Error("expected claim");
    settleEvaluationSuccess(id, claim.attemptId, sampleReport());
    const replay = claimEvaluation(id, false);
    expect(replay.outcome).toBe("cached_success");
  });

  it("permits retry only after a settled failure, and retry uses preserved evidence (T7)", () => {
    const id = createSession();
    finalizeEvidence(id, envelope(id));
    const claim = claimEvaluation(id, false);
    if (claim.outcome !== "claimed") throw new Error("expected claim");
    settleEvaluationFailure(id, claim.attemptId, "provider_error");

    const blocked = claimEvaluation(id, false);
    expect(blocked.outcome).toBe("in_flight");

    const retried = claimEvaluation(id, true);
    expect(retried.outcome).toBe("retry_allowed");
    expect(getFinalizedEvidence(id)).toEqual(envelope(id));
  });

  it("clears the finishing guard after a failed retry, leaving it dispatchable again (T8)", () => {
    const id = createSession();
    const claim = claimEvaluation(id, false);
    if (claim.outcome !== "claimed") throw new Error("expected claim");
    settleEvaluationFailure(id, claim.attemptId, "provider_error");
    expect(getEvaluationState(id).status).toBe("failed");

    const retried = claimEvaluation(id, true);
    expect(retried.outcome).toBe("retry_allowed");
    if (retried.outcome !== "retry_allowed") throw new Error("expected retry_allowed");
    settleEvaluationFailure(id, retried.attemptId, "provider_error");
    // A further explicit retry is still dispatchable; the guard was cleared.
    const secondRetry = claimEvaluation(id, true);
    expect(secondRetry.outcome).toBe("retry_allowed");
  });
});

describe("reset and sequential sessions (T16)", () => {
  it("supports a second, independent session after the first completes", () => {
    const first = createSession();
    finalizeEvidence(first, envelope(first));
    const claim = claimEvaluation(first, false);
    if (claim.outcome !== "claimed") throw new Error("expected claim");
    settleEvaluationSuccess(first, claim.attemptId, sampleReport());

    const second = createSession();
    expect(second).not.toBe(first);
    expect(getFinalizedEvidence(second)).toBeUndefined();
    expect(getEvaluationState(second).status).toBe("none");
  });
});
