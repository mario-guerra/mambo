/**
 * MAMBO-4752-15-B — session-bound evidence retrieval API surface (C14).
 *
 * `GET /api/sessions/{id}/evidence/{evidenceId}` requires the session-bound
 * recovery cookie (no capability or query fallback), applies the shared
 * 30 requests/min/session retrieval limiter, and returns only the redacted
 * evidence record plus its validity facts for the path session, with
 * `Cache-Control: no-store`. Cross-session or unknown evidence is
 * indistinguishable from unavailable
 * (`404 EVIDENCE_INVALID {reason: "unavailable"}`); expired evidence returns
 * `410 EVIDENCE_INVALID {reason: "expired"}`. It never mutates or extends
 * `expiresAt` and never reads the operational journal into session authority.
 */

import type { RetrievalRouteContext } from "../../../../../../lib/retention/retrieval-route";
import { handleEvidenceRetrieval } from "../../../../../../lib/retention/retrieval-route";

/** The Node runtime is required: C5 reads recovery cookie hashes with `node:crypto`. */
export const runtime = "nodejs";

export async function GET(
  request: Request,
  context: RetrievalRouteContext,
): Promise<Response> {
  return handleEvidenceRetrieval(request, context);
}
