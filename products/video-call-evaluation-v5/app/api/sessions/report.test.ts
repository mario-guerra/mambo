import { afterEach, describe, expect, it } from "vitest";

import type {
  Evaluator,
  ReportRecord,
  SessionCommandResponse,
  SettledOrReleasedSession,
} from "../../../lib/contracts";
import { NO_STORE_CACHE_CONTROL } from "../../../lib/contracts";
import {
  POST as createSessionPost,
} from "./route";
import { POST as commandPost } from "./[id]/commands/route";
import { GET as reportGet } from "./[id]/report/route";
import {
  SESSION_RUNTIME_BINDING_GLOBAL_KEY,
  SESSION_RUNTIME_GLOBAL_KEY,
  bindSessionRuntime,
  getGlobalSessionRuntime,
} from "./_lib/global-runtime";
import { createSessionReportHandler } from "./_lib/report";
import {
  NOW,
  buildCookieHeader,
  buildRequest,
  createRouteTestRuntime,
  createSessionThroughRoute,
  createStubEvidenceReader,
  extractSessionCookies,
  readEnvelope,
  setCookieHeaders,
} from "./_support/harness";
import type { RouteTestHarness } from "./_support/harness";

const ONE_MINUTE_MS = 60 * 1000;
const ONE_HOUR_MS = 60 * ONE_MINUTE_MS;

afterEach(() => {
  const scope = globalThis as unknown as Record<symbol, unknown>;
  delete scope[SESSION_RUNTIME_GLOBAL_KEY];
  delete scope[SESSION_RUNTIME_BINDING_GLOBAL_KEY];
});

interface ControlledEvaluator {
  readonly evaluator: Evaluator;
  readonly calls: () => number;
}

function createControlledEvaluator(options: {
  readonly expiresInMs?: number;
  readonly fail?: boolean;
} = {}): ControlledEvaluator {
  let calls = 0;
  const evaluator: Evaluator = {
    async evaluate(
      session: SettledOrReleasedSession,
    ): Promise<ReportRecord> {
      calls += 1;
      if (options.fail === true) {
        throw new Error("evaluator fixture failure");
      }
      const createdAtMs = NOW.getTime();
      const expiresAtMs = createdAtMs + (options.expiresInMs ?? ONE_HOUR_MS);
      const evidenceId = `evidence-fixture-${session.sessionId}`;
      return {
        reportId: `report-fixture-${session.sessionId}`,
        sessionId: session.sessionId,
        createdAtServer: new Date(createdAtMs).toISOString(),
        expiresAtServer: new Date(expiresAtMs).toISOString(),
        strengths: [
          {
            itemId: "report-item-fixture-1",
            kind: "observation",
            text: "placeholder-strength-observation",
            evidenceIds: [evidenceId],
          },
        ],
        opportunities: [
          {
            itemId: "report-item-fixture-2",
            kind: "coaching",
            text: "placeholder-opportunity-coaching",
            evidenceIds: [evidenceId],
          },
        ],
        nextActions: [
          {
            itemId: "report-item-fixture-3",
            kind: "next_action",
            text: "placeholder-next-action",
            evidenceIds: [evidenceId],
          },
        ],
        limitations: ["placeholder-limitation"],
        fairnessBoundary: "placeholder-fairness-boundary",
        rehearsalOnlyDisclaimer: "placeholder-disclaimer",
      };
    },
  };
  return { evaluator, calls: () => calls };
}

async function createEvaluationAuthorizedSession(
  harness: RouteTestHarness,
): Promise<{
  readonly sessionId: string;
  readonly cookie: string;
  readonly capability: string;
}> {
  const created = await createSessionThroughRoute(harness);
  const cookie = buildCookieHeader(created.sessionCookie);
  const ended = await harness.handlers.command(
    buildRequest({
      path: `/api/sessions/${created.sessionId}/commands`,
      method: "POST",
      cookie,
      body: { capability: created.capability, action: "end_session" },
    }),
    created.sessionId,
  );
  expect(ended.status).toBe(200);
  const endedEnvelope = await readEnvelope<SessionCommandResponse>(ended);
  expect(endedEnvelope.ok).toBe(true);
  if (!endedEnvelope.ok) {
    throw new Error("expected end_session success");
  }

  const released = harness.runtime.authority.releaseSession(created.sessionId);
  expect(released.ok).toBe(true);

  const evaluation = await harness.handlers.command(
    buildRequest({
      path: `/api/sessions/${created.sessionId}/commands`,
      method: "POST",
      cookie,
      body: {
        capability: endedEnvelope.data.successorCapability,
        action: "request_evaluation",
      },
    }),
    created.sessionId,
  );
  expect(evaluation.status).toBe(200);
  const evaluationEnvelope =
    await readEnvelope<SessionCommandResponse>(evaluation);
  expect(evaluationEnvelope.ok).toBe(true);
  if (!evaluationEnvelope.ok) {
    throw new Error("expected request_evaluation success");
  }
  return {
    sessionId: created.sessionId,
    cookie,
    capability: evaluationEnvelope.data.successorCapability,
  };
}

function reportHandlerFor(harness: RouteTestHarness) {
  return createSessionReportHandler({ resolveRuntime: () => harness.runtime });
}

describe("GET /api/sessions/{id}/report handler", () => {
  it("returns the completed report, records it once, and never consumes or extends expiry", async () => {
    const controlled = createControlledEvaluator();
    const harness = createRouteTestRuntime({
      evaluator: controlled.evaluator,
      evidenceReader: createStubEvidenceReader().reader,
    });
    const { sessionId, cookie } = await createEvaluationAuthorizedSession(
      harness,
    );
    const handler = reportHandlerFor(harness);

    const first = await handler(
      buildRequest({
        path: `/api/sessions/${sessionId}/report`,
        cookie,
      }),
      sessionId,
    );
    expect(first.status).toBe(200);
    expect(first.headers.get("Cache-Control")).toBe(NO_STORE_CACHE_CONTROL);
    const firstEnvelope = await readEnvelope<ReportRecord>(first);
    expect(firstEnvelope.ok).toBe(true);
    if (!firstEnvelope.ok) {
      return;
    }
    expect(firstEnvelope.data.sessionId).toBe(sessionId);
    expect(firstEnvelope.data.reportId).toBe(
      `report-fixture-${sessionId}`,
    );
    expect(firstEnvelope.data.strengths[0].evidenceIds).toEqual([
      `evidence-fixture-${sessionId}`,
    ]);
    expect(controlled.calls()).toBe(1);

    const recordBefore = harness.runtime.repository.getSession(sessionId);
    const capabilityCountBefore = harness.runtime.repository.capabilityCount;
    const second = await handler(
      buildRequest({
        path: `/api/sessions/${sessionId}/report`,
        cookie,
      }),
      sessionId,
    );
    expect(second.status).toBe(200);
    const secondEnvelope = await readEnvelope<ReportRecord>(second);
    expect(secondEnvelope.ok).toBe(true);
    if (!secondEnvelope.ok) {
      return;
    }
    expect(secondEnvelope.data).toEqual(firstEnvelope.data);
    expect(controlled.calls()).toBe(1);
    expect(harness.runtime.repository.capabilityCount).toBe(
      capabilityCountBefore,
    );
    const recordAfter = harness.runtime.repository.getSession(sessionId);
    expect(recordAfter?.expiresAtServer).toBe(recordBefore?.expiresAtServer);
    expect(recordAfter?.reportId).toBe(firstEnvelope.data.reportId);
  });

  it("returns 409 report_not_ready for an active session without running evaluation", async () => {
    const controlled = createControlledEvaluator();
    const harness = createRouteTestRuntime({
      evaluator: controlled.evaluator,
      evidenceReader: createStubEvidenceReader().reader,
    });
    const created = await createSessionThroughRoute(harness);
    const handler = reportHandlerFor(harness);

    const response = await handler(
      buildRequest({
        path: `/api/sessions/${created.sessionId}/report`,
        cookie: buildCookieHeader(created.sessionCookie),
      }),
      created.sessionId,
    );

    expect(response.status).toBe(409);
    expect(response.headers.get("Cache-Control")).toBe(NO_STORE_CACHE_CONTROL);
    const body = await readEnvelope<never>(response);
    expect(body.ok).toBe(false);
    if (!body.ok) {
      expect(body.error.code).toBe("report_not_ready");
      expect(body.error.retryable).toBe(false);
      expect(body.error.nextActions).toEqual(["none"]);
      expect(body.error.message.length).toBeGreaterThan(0);
    }
    expect(controlled.calls()).toBe(0);
    expect(
      harness.runtime.repository.getSession(created.sessionId)?.phase,
    ).toBe("created");
  });

  it("returns 410 report_expired at the retention deadline and never revives the report", async () => {
    const controlled = createControlledEvaluator({
      expiresInMs: ONE_MINUTE_MS,
    });
    const harness = createRouteTestRuntime({
      evaluator: controlled.evaluator,
      evidenceReader: createStubEvidenceReader().reader,
    });
    const { sessionId, cookie } = await createEvaluationAuthorizedSession(
      harness,
    );
    const handler = reportHandlerFor(harness);

    const first = await handler(
      buildRequest({ path: `/api/sessions/${sessionId}/report`, cookie }),
      sessionId,
    );
    expect(first.status).toBe(200);
    const firstEnvelope = await readEnvelope<ReportRecord>(first);
    expect(firstEnvelope.ok).toBe(true);
    if (!firstEnvelope.ok) {
      return;
    }
    const expiresAtServer = firstEnvelope.data.expiresAtServer;

    harness.time.advance(ONE_MINUTE_MS - 1000);
    const beforeExpiry = await handler(
      buildRequest({ path: `/api/sessions/${sessionId}/report`, cookie }),
      sessionId,
    );
    expect(beforeExpiry.status).toBe(200);
    const beforeEnvelope = await readEnvelope<ReportRecord>(beforeExpiry);
    expect(beforeEnvelope.ok).toBe(true);
    if (beforeEnvelope.ok) {
      expect(beforeEnvelope.data.expiresAtServer).toBe(expiresAtServer);
    }

    harness.time.advance(1000);
    const expired = await handler(
      buildRequest({ path: `/api/sessions/${sessionId}/report`, cookie }),
      sessionId,
    );
    expect(expired.status).toBe(410);
    expect(expired.headers.get("Cache-Control")).toBe(NO_STORE_CACHE_CONTROL);
    const expiredBody = await readEnvelope<never>(expired);
    expect(expiredBody.ok).toBe(false);
    if (!expiredBody.ok) {
      expect(expiredBody.error.code).toBe("report_expired");
      expect(expiredBody.error.retryable).toBe(false);
      expect(expiredBody.error.nextActions).toEqual(["return_to_setup"]);
    }

    const repeated = await handler(
      buildRequest({ path: `/api/sessions/${sessionId}/report`, cookie }),
      sessionId,
    );
    expect(repeated.status).toBe(410);
    const repeatedBody = await readEnvelope<never>(repeated);
    if (!repeatedBody.ok) {
      expect(repeatedBody.error.code).toBe("report_expired");
    }
  });

  it("reports evaluator failure truthfully and returns report_not_ready on later retrieval", async () => {
    const controlled = createControlledEvaluator({ fail: true });
    const harness = createRouteTestRuntime({
      evaluator: controlled.evaluator,
      evidenceReader: createStubEvidenceReader().reader,
    });
    const { sessionId, cookie } = await createEvaluationAuthorizedSession(
      harness,
    );
    const handler = reportHandlerFor(harness);

    const failed = await handler(
      buildRequest({ path: `/api/sessions/${sessionId}/report`, cookie }),
      sessionId,
    );
    expect(failed.status).toBe(500);
    const failedBody = await readEnvelope<never>(failed);
    expect(failedBody.ok).toBe(false);
    if (!failedBody.ok) {
      expect(failedBody.error.code).toBe("internal_error");
      expect(failedBody.error.nextActions).toEqual(["retry_evaluation"]);
    }
    expect(controlled.calls()).toBe(1);
    expect(
      harness.runtime.repository.getSession(sessionId)?.phase,
    ).toBe("evaluation_failed");

    const later = await handler(
      buildRequest({ path: `/api/sessions/${sessionId}/report`, cookie }),
      sessionId,
    );
    expect(later.status).toBe(409);
    const laterBody = await readEnvelope<never>(later);
    expect(laterBody.ok).toBe(false);
    if (!laterBody.ok) {
      expect(laterBody.error.code).toBe("report_not_ready");
      expect(laterBody.error.nextActions).toEqual(["retry_evaluation"]);
    }
    expect(controlled.calls()).toBe(1);
  });

  it("fails closed for missing, cross-session, expired, and process-loss cookies", async () => {
    const harness = createRouteTestRuntime({
      evidenceReader: createStubEvidenceReader().reader,
    });
    const first = await createSessionThroughRoute(harness);
    const second = await createSessionThroughRoute(harness);
    const handler = reportHandlerFor(harness);

    const missing = await handler(
      buildRequest({ path: `/api/sessions/${first.sessionId}/report` }),
      first.sessionId,
    );
    expect(missing.status).toBe(404);
    const missingBody = await readEnvelope<never>(missing);
    if (!missingBody.ok) {
      expect(missingBody.error.code).toBe("session_not_found");
    }

    const cross = await handler(
      buildRequest({
        path: `/api/sessions/${second.sessionId}/report`,
        cookie: buildCookieHeader(first.sessionCookie),
      }),
      second.sessionId,
    );
    expect(cross.status).toBe(404);
    const crossBody = await readEnvelope<never>(cross);
    if (!crossBody.ok) {
      expect(crossBody.error.code).toBe("session_not_found");
    }

    harness.time.advance(24 * ONE_HOUR_MS);
    const expired = await handler(
      buildRequest({
        path: `/api/sessions/${first.sessionId}/report`,
        cookie: buildCookieHeader(first.sessionCookie),
      }),
      first.sessionId,
    );
    expect(expired.status).toBe(410);
    const expiredBody = await readEnvelope<never>(expired);
    if (!expiredBody.ok) {
      expect(expiredBody.error.code).toBe("session_expired");
    }

    const otherProcess = createRouteTestRuntime({ processEpoch: "epoch-b" });
    const firstProcess = createRouteTestRuntime({ processEpoch: "epoch-a" });
    const processSession = await createSessionThroughRoute(firstProcess);
    const processLoss = await reportHandlerFor(otherProcess)(
      buildRequest({
        path: `/api/sessions/${processSession.sessionId}/report`,
        cookie: buildCookieHeader(processSession.sessionCookie),
      }),
      processSession.sessionId,
    );
    expect(processLoss.status).toBe(410);
    const processBody = await readEnvelope<never>(processLoss);
    if (!processBody.ok) {
      expect(processBody.error.code).toBe("process_loss");
    }
    const cleared = setCookieHeaders(processLoss);
    expect(cleared).toHaveLength(2);
    expect(cleared.every((header) => header.includes("Max-Age=0"))).toBe(true);
  });

  it("wires the Next.js route to the global runtime and returns the envelope", async () => {
    const harness = createRouteTestRuntime();
    const runtime = bindSessionRuntime(harness.ports, {
      clock: harness.time.clock,
      scheduler: harness.scheduler,
      tariffRegistry: harness.tariffRegistry,
      generateSessionId: () => "session-report-global-1",
      evidenceReader: createStubEvidenceReader().reader,
    });
    expect(getGlobalSessionRuntime()).toBe(runtime);

    const createdResponse = await createSessionPost(
      buildRequest({
        path: "/api/sessions",
        method: "POST",
        body: {
          topic: "A rehearsal topic",
          durationMinutes: 10,
          spendCapDollars: 3,
          cameraSelected: false,
          screenSelected: false,
        },
      }),
    );
    expect(createdResponse.status).toBe(200);
    const createdEnvelope = await readEnvelope<{
      sessionId: string;
      capability: string;
    }>(createdResponse);
    expect(createdEnvelope.ok).toBe(true);
    if (!createdEnvelope.ok) {
      return;
    }
    const sessionId = createdEnvelope.data.sessionId;
    const cookies = extractSessionCookies(createdResponse);
    const cookie = buildCookieHeader(cookies.session);

    const ended = await commandPost(
      buildRequest({
        path: `/api/sessions/${sessionId}/commands`,
        method: "POST",
        cookie,
        body: {
          capability: createdEnvelope.data.capability,
          action: "end_session",
        },
      }),
      { params: Promise.resolve({ id: sessionId }) },
    );
    expect(ended.status).toBe(200);
    const endedEnvelope = await readEnvelope<SessionCommandResponse>(ended);
    expect(endedEnvelope.ok).toBe(true);
    if (!endedEnvelope.ok) {
      return;
    }
    expect(runtime.authority.releaseSession(sessionId).ok).toBe(true);
    const authorized = await commandPost(
      buildRequest({
        path: `/api/sessions/${sessionId}/commands`,
        method: "POST",
        cookie,
        body: {
          capability: endedEnvelope.data.successorCapability,
          action: "request_evaluation",
        },
      }),
      { params: Promise.resolve({ id: sessionId }) },
    );
    expect(authorized.status).toBe(200);

    const reportResponse = await reportGet(
      buildRequest({
        path: `/api/sessions/${sessionId}/report`,
        cookie,
      }),
      { params: Promise.resolve({ id: sessionId }) },
    );
    expect(reportResponse.status).toBe(200);
    expect(reportResponse.headers.get("Cache-Control")).toBe(
      NO_STORE_CACHE_CONTROL,
    );
    const reportEnvelope = await readEnvelope<ReportRecord>(reportResponse);
    expect(reportEnvelope.ok).toBe(true);
    if (reportEnvelope.ok) {
      expect(reportEnvelope.data.sessionId).toBe(sessionId);
      expect(reportEnvelope.data.reportId.length).toBeGreaterThan(0);
    }
  });
});
