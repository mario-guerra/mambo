/**
 * MAMBO-4752-15-B — session-bound report retrieval API surface (C14).
 *
 * `GET /api/sessions/{id}/report` requires the session-bound recovery cookie
 * (no capability or query fallback), applies the shared 30 requests/min/session
 * retrieval limiter, reads only the path session's retained report through the
 * read-only C14 retention store, and returns the committed `Report` envelope
 * with `Cache-Control: no-store`. It never mutates or extends `expiresAt` and
 * never reads the operational journal into session authority.
 *
 * Expiry states are typed: post-expiry retrieval returns `410 REPORT_EXPIRED`
 * and cannot revive the report; a live session that never had a report
 * returns the parked route-local `404 REPORT_UNAVAILABLE` (never a misleading
 * `REPORT_EXPIRED` or session code). Auth, limiter, and session errors map to
 * `401 RECOVERY_AUTH_INVALID`, `429 RATE_LIMITED`, `400 MALFORMED_INPUT`,
 * `404 SESSION_NOT_FOUND`, `410 SESSION_LOST`, and `410 SESSION_EXPIRED`.
 */

import type { RetrievalRouteContext } from "../../../../../lib/retention/retrieval-route";
import { handleReportRetrieval } from "../../../../../lib/retention/retrieval-route";

/** The Node runtime is required: C5 reads recovery cookie hashes with `node:crypto`. */
export const runtime = "nodejs";

export async function GET(
  request: Request,
  context: RetrievalRouteContext,
): Promise<Response> {
  return handleReportRetrieval(request, context);
}
