/**
 * Rehearsal v5 — POST /api/readiness handler (MAMBO-57569-02-F2).
 *
 * The route accepts exactly one JSON object `{ durationMinutes }` where
 * `durationMinutes` is one of the contract's supported values (5, 10, 15)
 * and rejects every other body — invalid JSON, empty body, non-object body,
 * missing/wrong-type/non-integer/unsupported duration, and extra fields
 * (including any client-supplied clock or time) — with the frozen
 * `ReadinessDecision` shape carrying `capturePermitted: false` and the
 * canonical reason `malformed_input`.
 *
 * Every response is the frozen `ReadinessDecision` object from
 * `lib/contracts/index.ts` (serialized as-is, with no local envelope) and
 * carries `Cache-Control: no-store`. Valid durations invoke the injected
 * `ReadinessVerifier` with the injected server clock's current instant and
 * return the verifier's decision unchanged; client-supplied time is never
 * read. An unexpected verifier failure is caught and mapped to
 * `unverifiable_configuration`. Nothing is cached, no console output is
 * emitted, and no browser capture global is referenced.
 */

import {
  NO_STORE_CACHE_CONTROL,
  SUPPORTED_DURATION_MINUTES,
} from "../../../../lib/contracts";
import type {
  Clock,
  DurationMinutes,
  ReadinessDecision,
  ReadinessReason,
  ReadinessVerifier,
} from "../../../../lib/contracts";
import {
  createDefaultReadinessDeps,
  createReadinessVerifier,
} from "../../../../lib/readiness";

/** Same convention the canonical verifier uses for an invalid server instant. */
const EPOCH_ISO = "1970-01-01T00:00:00.000Z";

/** Readiness responses are per-request decisions and must never be cached. */
const NO_STORE_HEADERS = {
  "Cache-Control": NO_STORE_CACHE_CONTROL,
} as const;

/** Injected dependencies for `createReadinessPost`. */
export interface ReadinessPostDependencies {
  /** Server clock; browser clocks and client-supplied times are never read. */
  clock: Clock;
  /** Canonical readiness verifier; invoked afresh on every request. */
  verifier: ReadinessVerifier;
}

/** Next.js App Router POST handler shape. */
export type ReadinessPostHandler = (request: Request) => Promise<Response>;

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

function isSupportedDuration(value: unknown): value is DurationMinutes {
  return (
    typeof value === "number" &&
    Number.isInteger(value) &&
    (SUPPORTED_DURATION_MINUTES as readonly number[]).includes(value)
  );
}

function blockedDecision(
  reason: ReadinessReason,
  serverNow: Date | null,
): ReadinessDecision {
  const checkedAtServer = serverNow
    ? serverNow.toISOString()
    : EPOCH_ISO;
  return {
    capturePermitted: false,
    reason,
    checkedAtServer,
    validUntilServer: checkedAtServer,
    operatingWindowSeconds: 0,
  };
}

function decisionResponse(decision: ReadinessDecision): Response {
  return Response.json(decision, {
    status: 200,
    headers: NO_STORE_HEADERS,
  });
}

/**
 * Reads the single supported server-clock instant once for this request. A
 * clock that throws or yields an invalid Date is treated as an unavailable
 * server instant rather than being allowed to surface as an exception.
 */
function readServerNow(clock: Clock): Date | null {
  try {
    const now = clock.nowServer();
    return now instanceof Date && !Number.isNaN(now.getTime()) ? now : null;
  } catch {
    return null;
  }
}

/**
 * Strict request validation: the body must parse as a JSON object whose only
 * own property is `durationMinutes`, with a supported integer duration. Any
 * extra property is rejected, so client-supplied clock or time fields can
 * never reach the verifier.
 */
async function readDurationMinutes(
  request: Request,
): Promise<DurationMinutes | null> {
  let rawBody: string;
  try {
    rawBody = await request.text();
  } catch {
    return null;
  }

  let parsedBody: unknown;
  try {
    parsedBody = JSON.parse(rawBody);
  } catch {
    return null;
  }

  if (!isRecord(parsedBody)) {
    return null;
  }
  const keys = Object.keys(parsedBody);
  if (keys.length !== 1 || keys[0] !== "durationMinutes") {
    return null;
  }

  const durationMinutes = parsedBody.durationMinutes;
  return isSupportedDuration(durationMinutes) ? durationMinutes : null;
}

/**
 * Builds a POST handler around an injected server clock and readiness
 * verifier. Each request re-evaluates from scratch: the clock is read and the
 * verifier is invoked once per call, with no cached decision.
 */
export function createReadinessPost(
  deps: ReadinessPostDependencies,
): ReadinessPostHandler {
  return async (request: Request): Promise<Response> => {
    const serverNow = readServerNow(deps.clock);
    const durationMinutes = await readDurationMinutes(request);
    if (durationMinutes === null) {
      return decisionResponse(blockedDecision("malformed_input", serverNow));
    }
    if (serverNow === null) {
      return decisionResponse(
        blockedDecision("unverifiable_configuration", null),
      );
    }

    try {
      const decision = deps.verifier.verify({ durationMinutes, serverNow });
      return decisionResponse(decision);
    } catch {
      return decisionResponse(
        blockedDecision("unverifiable_configuration", serverNow),
      );
    }
  };
}

/**
 * Default fail-closed handler instance: the production environment wiring
 * from `createDefaultReadinessDeps` with the real server clock. With no
 * deployment configuration present the verifier returns
 * `unverifiable_configuration`; no test adapter is ever selected implicitly.
 */
export function createDefaultReadinessPost(): ReadinessPostHandler {
  return createReadinessPost({
    clock: { nowServer: () => new Date() },
    verifier: createReadinessVerifier(createDefaultReadinessDeps()),
  });
}
