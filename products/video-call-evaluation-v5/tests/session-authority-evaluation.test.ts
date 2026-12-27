import { describe, expect, it } from "vitest";

import type {
  Evaluator,
  EvidenceRecord,
  ReportRecord,
  SessionRecord,
  SessionState,
} from "../lib/contracts";
import { isSessionAuthorityError } from "../lib/session/errors";
import {
  createHarness,
  createSession,
  makeUsageEvent,
} from "./support/session-authority-harness";

type Harness = ReturnType<typeof createHarness>;

function reportFor(sessionId: string, reportId = "report-fixture-1"): ReportRecord {
  return {
    reportId,
    sessionId,
    createdAtServer: "2026-03-02T09:10:00.000Z",
    expiresAtServer: "2026-03-03T09:10:00.000Z",
    strengths: [],
    opportunities: [],
    nextActions: [],
    limitations: ["No optional visual context was available."],
    fairnessBoundary: "Rehearsal feedback only.",
    rehearsalOnlyDisclaimer: "This is a rehearsal, not a hiring decision.",
  };
}

function evidenceFor(sessionId: string): EvidenceRecord {
  return {
    evidenceId: "evidence-fixture-1",
    sessionId,
    recordedAtServer: "2026-03-02T09:01:00.000Z",
    expiresAtServer: "2026-03-03T09:01:00.000Z",
    kind: "lifecycle_event",
    event: "session_started",
  };
}

interface EvaluatorSpy {
  evaluator: Evaluator;
  calls: Array<{ session: SessionRecord; evidence: EvidenceRecord[] }>;
}

function createEvaluatorSpy(
  behaviour:
    | { kind: "report"; report?: (sessionId: string) => ReportRecord }
    | { kind: "throw" },
): EvaluatorSpy {
  const calls: Array<{ session: SessionRecord; evidence: EvidenceRecord[] }> = [];
  const evaluator: Evaluator = {
    evaluate: async (session, evidence) => {
      calls.push({ session, evidence });
      if (behaviour.kind === "throw") {
        throw new Error("evaluator failed");
      }
      return behaviour.report === undefined
        ? reportFor(session.sessionId)
        : behaviour.report(session.sessionId);
    },
  };
  return { evaluator, calls };
}

async function settledSession(harness: Harness) {
  const created = await createSession(harness);
  await harness.authority.systemTransition(created.sessionId, {
    type: "usage",
    serverNow: harness.time.clock.nowServer(),
    usageEvent: makeUsageEvent(created.sessionId, { chargeUsd: 0.5 }),
  });
  const ended = await harness.authority.command(created.sessionId, {
    capability: created.capability,
    action: "end_session",
  });
  const finalized = harness.authority.finalizeSettlement(created.sessionId);
  expect(finalized.settlementState).toBe("settled");
  return {
    sessionId: created.sessionId,
    capability: ended.successorCapability,
    record: created.record,
  };
}

describe("evaluation authorization prerequisites", () => {
  it("refuses evaluation on an active session without consuming the capability", async () => {
    const harness = createHarness();
    const { sessionId, capability } = await createSession(harness);

    await expect(
      harness.authority.command(sessionId, {
        capability,
        action: "request_evaluation",
      }),
    ).rejects.toSatisfy(
      (error: unknown) =>
        isSessionAuthorityError(error) &&
        error.code === "evaluation_not_authorized",
    );
    expect(harness.repository.capabilityCount).toBe(1);
    expect(
      harness.repository.getCapability(
        harness.repository.capabilityKernel.hash(capability),
      )?.consumed,
    ).toBe(false);
  });

  it("refuses evaluation while the session is still settling", async () => {
    const harness = createHarness();
    const { sessionId, capability } = await createSession(harness);
    await harness.authority.systemTransition(sessionId, {
      type: "usage",
      serverNow: harness.time.clock.nowServer(),
      usageEvent: makeUsageEvent(sessionId, { chargeUsd: 0.5 }),
    });
    const ended = await harness.authority.command(sessionId, {
      capability,
      action: "end_session",
    });

    await expect(
      harness.authority.command(sessionId, {
        capability: ended.successorCapability,
        action: "request_evaluation",
      }),
    ).rejects.toSatisfy(
      (error: unknown) =>
        isSessionAuthorityError(error) &&
        error.code === "evaluation_not_authorized",
    );
    expect(harness.repository.capabilityCount).toBe(2);
  });

  it("refuses evaluation when settlement is blocked_unsettled", async () => {
    const harness = createHarness();
    const { sessionId, capability, record } = await createSession(harness);
    const ended = await harness.authority.command(sessionId, {
      capability,
      action: "end_session",
    });
    expect(harness.authority.finalizeSettlement(sessionId).settlementState).toBe(
      "blocked_unsettled",
    );

    await expect(
      harness.authority.command(sessionId, {
        capability: ended.successorCapability,
        action: "request_evaluation",
      }),
    ).rejects.toSatisfy(
      (error: unknown) =>
        isSessionAuthorityError(error) &&
        error.code === "evaluation_not_authorized",
    );
    expect(record.phase).toBe("blocked");
    expect(harness.repository.capabilityCount).toBe(2);
  });

  it("authorizes evaluation on a settled session and issues exactly one successor", async () => {
    const harness = createHarness();
    const { sessionId, capability } = await settledSession(harness);
    const capabilityCountBefore = harness.repository.capabilityCount;

    const response = await harness.authority.command(sessionId, {
      capability,
      action: "request_evaluation",
    });

    expect(response.phase).toBe("evaluation_authorized");
    expect(response.state.settlementState).toBe("settled");
    expect(response.state.retryCount).toBe(0);
    expect(response.successorCapability).not.toBe(capability);
    expect(harness.repository.capabilityCount).toBe(capabilityCountBefore + 1);
    expect(
      harness.repository.getCapability(
        harness.repository.capabilityKernel.hash(capability),
      )?.consumed,
    ).toBe(true);
    expect(harness.logSink.snapshot().map((event) => event.event)).toContain(
      "evaluation_authorized",
    );
  });

  it("authorizes evaluation on an explicitly released session", async () => {
    const harness = createHarness();
    const { sessionId, capability } = await createSession(harness);
    const ended = await harness.authority.command(sessionId, {
      capability,
      action: "end_session",
    });
    expect(harness.authority.releaseSession(sessionId).ok).toBe(true);

    const response = await harness.authority.command(sessionId, {
      capability: ended.successorCapability,
      action: "request_evaluation",
    });
    expect(response.phase).toBe("evaluation_authorized");
    expect(response.state.settlementState).toBe("released");
  });

  it("authorizeEvaluation seam consumes a current successor and rejects an unsettled session", async () => {
    const unsettled = createHarness();
    const active = await createSession(unsettled);
    await expect(
      unsettled.authority.authorizeEvaluation(active.sessionId, active.capability),
    ).rejects.toSatisfy(
      (error: unknown) =>
        isSessionAuthorityError(error) &&
        error.code === "evaluation_not_authorized",
    );
    expect(unsettled.repository.capabilityCount).toBe(1);

    const harness = createHarness();
    const { sessionId, capability } = await settledSession(harness);
    const countBefore = harness.repository.capabilityCount;

    const state: SessionState = await harness.authority.authorizeEvaluation(
      sessionId,
      capability,
    );
    expect(state.phase).toBe("evaluation_authorized");
    expect(harness.repository.capabilityCount).toBe(countBefore + 1);
    expect(
      harness.repository.getCapability(
        harness.repository.capabilityKernel.hash(capability),
      )?.consumed,
    ).toBe(true);

    await expect(
      harness.authority.authorizeEvaluation(sessionId, capability),
    ).rejects.toSatisfy(
      (error: unknown) =>
        isSessionAuthorityError(error) && error.code === "invalid_capability",
    );
  });

  it("rejects a malformed capability for evaluation authorization", async () => {
    const harness = createHarness();
    const { sessionId } = await settledSession(harness);
    await expect(
      harness.authority.authorizeEvaluation(sessionId, "not-a-capability"),
    ).rejects.toSatisfy(
      (error: unknown) =>
        isSessionAuthorityError(error) && error.code === "invalid_capability",
    );
  });
});

describe("evaluation execution and truthful failure", () => {
  it("records a successful evaluation as report_ready with the evaluator's report", async () => {
    const spy = createEvaluatorSpy({ kind: "report" });
    const harness = createHarness({
      evaluator: spy.evaluator,
      evidenceReader: { list: (sessionId) => [evidenceFor(sessionId)] },
    });
    const { sessionId, capability, record } = await settledSession(harness);
    const authorized = await harness.authority.command(sessionId, {
      capability,
      action: "request_evaluation",
    });
    expect(authorized.phase).toBe("evaluation_authorized");

    const result = await harness.authority.runAuthorizedEvaluation(sessionId);

    expect(result.ok).toBe(true);
    if (!result.ok) {
      return;
    }
    expect(result.state.phase).toBe("report_ready");
    expect(result.state.settlementState).toBe("settled");
    expect(result.report.reportId).toBe("report-fixture-1");
    expect(record.phase).toBe("report_ready");
    expect(record.reportId).toBe("report-fixture-1");
    expect(spy.calls).toHaveLength(1);
    expect(spy.calls[0].session.settlementState).toBe("settled");
    expect(spy.calls[0].evidence.map((item) => item.evidenceId)).toEqual([
      "evidence-fixture-1",
    ]);
    expect(harness.logSink.snapshot().map((event) => event.event)).toContain(
      "evaluation_completed",
    );

    // A completed report is not re-authorized as a first evaluation.
    await expect(
      harness.authority.command(sessionId, {
        capability: authorized.successorCapability,
        action: "request_evaluation",
      }),
    ).rejects.toSatisfy(
      (error: unknown) =>
        isSessionAuthorityError(error) &&
        error.code === "evaluation_not_authorized",
    );
  });

  it("transitions truthfully to evaluation_failed when the evaluator fails", async () => {
    const spy = createEvaluatorSpy({ kind: "throw" });
    const harness = createHarness({ evaluator: spy.evaluator });
    const { sessionId, capability, record } = await settledSession(harness);
    await harness.authority.command(sessionId, {
      capability,
      action: "request_evaluation",
    });

    const result = await harness.authority.runAuthorizedEvaluation(sessionId);

    expect(result.ok).toBe(false);
    if (result.ok) {
      return;
    }
    expect(result.failure.error.code).toBe("internal_error");
    expect(result.state.phase).toBe("evaluation_failed");
    expect(result.state.settlementState).toBe("settled");
    expect(record.phase).toBe("evaluation_failed");
    expect(record.reportId).toBeNull();
    const failedLog = harness.logSink
      .snapshot()
      .find((event) => event.event === "evaluation_failed");
    expect(failedLog?.outcome).toBe("failure");
    expect(failedLog?.failureClass).toBe("evaluator_failure");
    expect(spy.calls).toHaveLength(1);
  });

  it("treats a report bound to another session as an evaluation failure", async () => {
    const spy = createEvaluatorSpy({
      kind: "report",
      report: () => reportFor("another-session", "report-fixture-other"),
    });
    const harness = createHarness({ evaluator: spy.evaluator });
    const { sessionId, capability, record } = await settledSession(harness);
    await harness.authority.command(sessionId, {
      capability,
      action: "request_evaluation",
    });

    const result = await harness.authority.runAuthorizedEvaluation(sessionId);
    expect(result.ok).toBe(false);
    expect(record.phase).toBe("evaluation_failed");
    expect(record.reportId).toBeNull();
  });

  it("fails truthfully when no evaluator is configured", async () => {
    const harness = createHarness();
    const { sessionId, capability, record } = await settledSession(harness);
    await harness.authority.command(sessionId, {
      capability,
      action: "request_evaluation",
    });

    const result = await harness.authority.runAuthorizedEvaluation(sessionId);
    expect(result.ok).toBe(false);
    expect(record.phase).toBe("evaluation_failed");
    expect(record.reportId).toBeNull();
  });

  it("requires an authorized phase before running evaluation", async () => {
    const harness = createHarness();
    const { sessionId } = await settledSession(harness);
    await expect(
      harness.authority.runAuthorizedEvaluation(sessionId),
    ).rejects.toSatisfy(
      (error: unknown) =>
        isSessionAuthorityError(error) && error.code === "malformed_request",
    );
  });

  it("hands the evaluator an immutable settled projection", async () => {
    const spy = createEvaluatorSpy({ kind: "report" });
    const harness = createHarness({ evaluator: spy.evaluator });
    const { sessionId, capability, record } = await settledSession(harness);
    await harness.authority.command(sessionId, {
      capability,
      action: "request_evaluation",
    });
    const chainHeadBefore = record.capabilityChainHeadHash;

    await harness.authority.runAuthorizedEvaluation(sessionId);
    const handed = spy.calls[0].session;
    handed.phase = "expired";
    handed.sourceSelections.microphone = false;

    expect(record.phase).toBe("report_ready");
    expect(record.sourceSelections.microphone).toBe(true);
    expect(record.capabilityChainHeadHash).toBe(chainHeadBefore);
  });
});

describe("evaluation retry limit 0..2", () => {
  it("permits two retries, blocks the third, and never consumes authority on the blocked retry", async () => {
    const spy = createEvaluatorSpy({ kind: "throw" });
    const harness = createHarness({ evaluator: spy.evaluator });
    const { sessionId, capability, record } = await settledSession(harness);

    const first = await harness.authority.command(sessionId, {
      capability,
      action: "request_evaluation",
    });
    expect(first.state.retryCount).toBe(0);
    await harness.authority.runAuthorizedEvaluation(sessionId);
    expect(record.phase).toBe("evaluation_failed");

    const retryOne = await harness.authority.command(sessionId, {
      capability: first.successorCapability,
      action: "retry_evaluation",
    });
    expect(retryOne.phase).toBe("evaluation_authorized");
    expect(retryOne.state.retryCount).toBe(1);
    await harness.authority.runAuthorizedEvaluation(sessionId);

    const retryTwo = await harness.authority.command(sessionId, {
      capability: retryOne.successorCapability,
      action: "retry_evaluation",
    });
    expect(retryTwo.state.retryCount).toBe(2);
    await harness.authority.runAuthorizedEvaluation(sessionId);
    expect(record.phase).toBe("evaluation_failed");

    const capabilityCountBefore = harness.repository.capabilityCount;
    await expect(
      harness.authority.command(sessionId, {
        capability: retryTwo.successorCapability,
        action: "retry_evaluation",
      }),
    ).rejects.toSatisfy(
      (error: unknown) =>
        isSessionAuthorityError(error) && error.code === "retry_limit_reached",
    );

    expect(harness.repository.capabilityCount).toBe(capabilityCountBefore);
    expect(
      harness.repository.getCapability(
        harness.repository.capabilityKernel.hash(retryTwo.successorCapability),
      )?.consumed,
    ).toBe(false);
    expect(record.retryCount).toBe(2);
    expect(record.phase).toBe("evaluation_failed");
    expect(harness.metrics.snapshot().totals.evaluation_retries).toBe(2);
  });

  it("refuses a retry before any evaluation failure", async () => {
    const harness = createHarness();
    const { sessionId, capability } = await settledSession(harness);
    await expect(
      harness.authority.command(sessionId, {
        capability,
        action: "retry_evaluation",
      }),
    ).rejects.toSatisfy(
      (error: unknown) =>
        isSessionAuthorityError(error) &&
        error.code === "evaluation_not_authorized",
    );
    expect(harness.repository.capabilityCount).toBe(2);
  });
});
