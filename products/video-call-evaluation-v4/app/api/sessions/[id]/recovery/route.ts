/**
 * MAMBO-4752-08-RECOVERYSNAPSHOT — read-only recovery API surface (C7).
 *
 * `POST /api/sessions/{id}/recovery` authenticates the session-bound recovery
 * cookie (read-only, never a capability input), applies its own route-local
 * fixed-window limiter (10 requests/min/session), delegates to the committed
 * C4 read-only session lookup (`SessionRepository.getSession`) and the
 * committed C5 non-consuming head read (`CapabilityChain.readHeadForRecovery`),
 * and returns `200 OK` with the committed `RecoveryView`
 * (`lib/contracts/index.ts:143-155`) including `headCapability`.
 *
 * Read-only guarantee. Recovery never consumes, rotates, mutates, or reissues
 * chain authority: only the non-consuming C5 snapshot is read. Terminal
 * (`unsettled`, `expired`, `lost`) phases and revoked/expired heads expose
 * `headCapability: null`.
 *
 * Rate limiting (N-05). The limiter bucket map is route-local and distinct
 * from snapshot's, so exhausting recovery does not exhaust snapshot. The
 * server clock and deterministic key resolver are injectable in non-production
 * tests through the same `globalThis` seam mechanism as the create and
 * lifecycle routes.
 *
 * Redaction. Error envelopes carry only the committed error code: no
 * capability value, recovery cookie value, or topic text is echoed or logged.
 * C11's allowlist logger interface is not present at this tree state, so no
 * logging path is added.
 */

import type { RecoveryView } from "../../../../../lib/contracts";
import {
  authorizeReadOnlyRequest,
  createFixedWindowRateLimiter,
  isRecoveryRequestBodyAcceptable,
  loadReadOnlySessionView,
  readOnlyErrorResponse,
} from "../../../../../lib/session/read-only-route";
import type { ReadOnlyRouteContext } from "../../../../../lib/session/read-only-route";
import { RECOVERY_ROUTE_TEST_SEAMS_GLOBAL_KEYS } from "../../../../../lib/session/runtime";

/** N-05 recovery limit: 10 requests per session per fixed minute. */
const RATE_LIMIT_MAX_REQUESTS = 10;

/** Responses carry recovery state or a typed error and must never be cached. */
const NO_STORE_HEADERS = { "cache-control": "no-store" } as const;

const recoveryRateLimiter = createFixedWindowRateLimiter({
  limit: RATE_LIMIT_MAX_REQUESTS,
  seamGlobalKeys: RECOVERY_ROUTE_TEST_SEAMS_GLOBAL_KEYS,
});

/**
 * `POST /api/sessions/{id}/recovery`. The Node runtime is required: C5 reads
 * and hashes recovery capability state with `node:crypto`.
 */
export const runtime = "nodejs";

export async function POST(
  request: Request,
  context: ReadOnlyRouteContext,
): Promise<Response> {
  const authorized = await authorizeReadOnlyRequest(
    request,
    context,
    recoveryRateLimiter,
  );
  if (!authorized.ok) return authorized.response;

  let bodyAcceptable: boolean;
  try {
    bodyAcceptable = await isRecoveryRequestBodyAcceptable(request);
  } catch {
    bodyAcceptable = false;
  }
  if (!bodyAcceptable) {
    return readOnlyErrorResponse("MALFORMED_INPUT");
  }

  const loaded = await loadReadOnlySessionView(
    authorized.sessionId,
    authorized.nowMs,
  );
  if (!loaded.ok) return readOnlyErrorResponse(loaded.code);

  const { session } = loaded;
  const body: RecoveryView = {
    schema_version: "session.v1",
    phase: session.phase,
    headCapability: loaded.headCapability,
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
