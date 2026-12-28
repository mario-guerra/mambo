/**
 * Rehearsal v5 — GET /api/sessions/{id}/report handler
 * (MAMBO-57569-05-INTEGRATION).
 *
 * Thin server adapter over the existing session runtime, auth, envelope, and
 * Lane C evaluation/retention seams. The handler authenticates the session
 * cookie, reads authoritative session state, triggers evaluation only when the
 * session is already `evaluation_authorized`, and returns the completed report
 * only while it is unexpired. Every outcome is one frozen envelope:
 *
 * - `200` `ApiSuccess<ReportRecord>` for an unexpired completed report;
 * - `409` `report_not_ready` when the session is not in a report-ready state;
 * - `410` `report_expired` when the stored report passed its retention
 *   deadline;
 * - existing `404`/`410`/`500` auth and unexpected-failure envelopes.
 *
 * Retrieval never consumes a capability, never re-runs evaluation for a
 * completed report, and never extends capability, session, evidence, or report
 * expiry.
 */

import type {
  ApiFailure,
  NextAction,
  Phase,
  ReportRecord,
  SessionId,
} from "../../../../lib/contracts";
import { isReportExpired } from "../../../../lib/retention";
import { apiFailure } from "../../../../lib/session/errors";
import {
  authenticateSessionCookie,
  type SessionAuthenticationFailure,
} from "./auth";
import {
  failureResponse,
  failureResponseFromError,
  internalErrorResponse,
  successResponse,
} from "./envelope";
import type { SessionRuntime } from "./runtime";

/** Injection point for the runtime each handler operates on. */
export interface SessionReportHandlerDependencies {
  readonly resolveRuntime: () => SessionRuntime;
}

export type SessionReportGetHandler = (
  request: Request,
  sessionId: string,
) => Promise<Response>;

function authFailureResponse(
  runtime: SessionRuntime,
  failure: SessionAuthenticationFailure,
): Response {
  if (!failure.clearCookies) {
    return failureResponse(failure.failure);
  }
  const expired = runtime.cookieAuthority.expireAll();
  return failureResponse(failure.failure, {
    setCookies: [expired.session, expired.recovery],
  });
}

function resolveRuntime(
  deps: SessionReportHandlerDependencies,
): SessionRuntime | null {
  try {
    const runtime: unknown = deps.resolveRuntime();
    if (typeof runtime !== "object" || runtime === null) {
      return null;
    }
    return runtime as SessionRuntime;
  } catch {
    return null;
  }
}

function reportExpiredFailure(): ApiFailure {
  return apiFailure(
    "report_expired",
    false,
    ["return_to_setup"],
    "The report has expired and cannot be recovered.",
  );
}

function reportUnavailableFailure(): ApiFailure {
  return apiFailure(
    "internal_error",
    false,
    ["retry_evaluation"],
    "The stored report is unavailable.",
  );
}

function reportNotReadyFailure(phase: Phase): ApiFailure {
  const nextActions: readonly NextAction[] =
    phase === "evaluation_failed" ? ["retry_evaluation"] : ["none"];
  const retryable = phase === "evaluating" || phase === "evaluation_authorized";
  return apiFailure(
    "report_not_ready",
    retryable,
    nextActions,
    "The report is not ready yet.",
  );
}

function isReportRecordForSession(
  report: unknown,
  sessionId: SessionId,
): report is ReportRecord {
  if (typeof report !== "object" || report === null || Array.isArray(report)) {
    return false;
  }
  const candidate = report as { reportId?: unknown; sessionId?: unknown };
  return (
    candidate.sessionId === sessionId &&
    typeof candidate.reportId === "string" &&
    candidate.reportId.length > 0
  );
}

function readServerNow(runtime: SessionRuntime): Date | null {
  try {
    const now = runtime.clock.nowServer();
    return now instanceof Date && !Number.isNaN(now.getTime()) ? now : null;
  } catch {
    return null;
  }
}

function completedReportResponse(
  report: unknown,
  sessionId: SessionId,
  serverNow: Date | null,
): Response {
  if (serverNow === null) {
    return internalErrorResponse();
  }
  if (!isReportRecordForSession(report, sessionId)) {
    return failureResponse(reportUnavailableFailure());
  }
  try {
    if (isReportExpired(report, serverNow)) {
      return failureResponse(reportExpiredFailure());
    }
  } catch {
    return internalErrorResponse();
  }
  return successResponse(report);
}

/**
 * Builds the `GET /api/sessions/{id}/report` handler around an injected
 * runtime resolver. Evaluation is performed only for the already-authorized
 * `evaluation_authorized` phase; completed reports are served from the
 * runtime's recorded report seam without re-evaluation.
 */
export function createSessionReportHandler(
  deps: SessionReportHandlerDependencies,
): SessionReportGetHandler {
  return async (request: Request, sessionId: string): Promise<Response> => {
    const runtime = resolveRuntime(deps);
    if (runtime === null) {
      return internalErrorResponse();
    }

    const authenticated = authenticateSessionCookie(
      runtime,
      request,
      sessionId,
      "session",
    );
    if (!authenticated.ok) {
      return authFailureResponse(runtime, authenticated);
    }

    const record = authenticated.record;
    const serverNow = readServerNow(runtime);
    if (serverNow === null) {
      return internalErrorResponse();
    }

    try {
      if (record.phase === "evaluation_authorized") {
        const result =
          await runtime.authority.runAuthorizedEvaluation(record.sessionId);
        if (!result.ok) {
          return failureResponse(result.failure);
        }
        return completedReportResponse(
          result.report,
          record.sessionId,
          readServerNow(runtime),
        );
      }

      if (record.phase === "report_ready") {
        if (record.reportId === null) {
          return failureResponse(reportUnavailableFailure());
        }
        const stored = runtime.reports.retrieve(record.sessionId);
        if (stored === null || stored.reportId !== record.reportId) {
          return failureResponse(reportUnavailableFailure());
        }
        return completedReportResponse(stored, record.sessionId, serverNow);
      }

      if (record.phase === "expired") {
        return failureResponse(reportExpiredFailure());
      }

      return failureResponse(reportNotReadyFailure(record.phase));
    } catch (error) {
      return failureResponseFromError(error);
    }
  };
}
