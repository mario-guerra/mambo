/**
 * MAMBO-4752-08-RECOVERYSNAPSHOT — read-only snapshot API surface (C7).
 *
 * `GET /api/sessions/{id}/snapshot` authenticates the same session-bound
 * recovery cookie as recovery, applies its own route-local fixed-window
 * limiter (12 requests/min/session), delegates to the committed C4 read-only
 * session lookup (`SessionRepository.getSession`) and the committed C5
 * non-consuming head read (`CapabilityChain.readHeadForRecovery`) for the
 * chain epoch, and returns `200 OK` with the committed `SessionSnapshot`
 * (`lib/contracts/index.ts:157-168`).
 *
 * The snapshot body is assembled from an explicit allowlist and omits
 * `headCapability` entirely (the property is absent, not null or empty), so a
 * reconciliation read never exposes capability material.
 *
 * Rate limiting (N-05). The limiter bucket map is route-local and distinct
 * from recovery's, so exhausting snapshot does not exhaust recovery. The
 * server clock and deterministic key resolver are injectable in non-production
 * tests through the same `globalThis` seam mechanism as the create and
 * lifecycle routes.
 *
 * Redaction. Error envelopes carry only the committed error code: no
 * capability value, recovery cookie value, or topic text is echoed or logged.
 * C11's allowlist logger interface is not present at this tree state, so no
 * logging path is added.
 */

import type { SessionSnapshot } from "../../../../../lib/contracts";
import {
  authorizeReadOnlyRequest,
  createFixedWindowRateLimiter,
  loadReadOnlySessionView,
  readOnlyErrorResponse,
} from "../../../../../lib/session/read-only-route";
import type { ReadOnlyRouteContext } from "../../../../../lib/session/read-only-route";
import { SNAPSHOT_ROUTE_TEST_SEAMS_GLOBAL_KEYS } from "../../../../../lib/session/runtime";

/** N-05 snapshot limit: 12 requests per session per fixed minute. */
const RATE_LIMIT_MAX_REQUESTS = 12;

/** Responses carry snapshot state or a typed error and must never be cached. */
const NO_STORE_HEADERS = { "cache-control": "no-store" } as const;

const snapshotRateLimiter = createFixedWindowRateLimiter({
  limit: RATE_LIMIT_MAX_REQUESTS,
  seamGlobalKeys: SNAPSHOT_ROUTE_TEST_SEAMS_GLOBAL_KEYS,
});

/**
 * `GET /api/sessions/{id}/snapshot`. The Node runtime is required: C5 reads
 * recovery capability state with `node:crypto`.
 */
export const runtime = "nodejs";

export async function GET(
  request: Request,
  context: ReadOnlyRouteContext,
): Promise<Response> {
  const authorized = await authorizeReadOnlyRequest(
    request,
    context,
    snapshotRateLimiter,
  );
  if (!authorized.ok) return authorized.response;

  const loaded = await loadReadOnlySessionView(
    authorized.sessionId,
    authorized.nowMs,
  );
  if (!loaded.ok) return readOnlyErrorResponse(loaded.code);

  const { session } = loaded;
  const body: SessionSnapshot = {
    schema_version: "session.v1",
    phase: session.phase,
    chainEpoch: loaded.chainEpoch,
    bounds: {
      durationMinutes: session.bounds.durationMinutes,
      spendCapDollars: session.bounds.spendCapDollars,
    },
    limits: loaded.limits,
    settlementState: session.settlementState,
    readinessState: loaded.readinessState,
    retryCount: session.retryCount,
    expiresAt: session.expiresAt,
    allowedNextActions: loaded.allowedNextActions,
  };

  return Response.json(body, {
    status: 200,
    headers: NO_STORE_HEADERS,
  });
}
