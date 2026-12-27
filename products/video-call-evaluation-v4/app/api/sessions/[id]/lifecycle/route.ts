/**
 * MAMBO-4752-08-LIFECYCLE — Atomic lifecycle mutation API surface (C7).
 *
 * `POST /api/sessions/{id}/lifecycle` accepts one strict `session.v1`
 * `LifecycleMutationRequest` (`lib/contracts/index.ts:83-92`) in the JSON
 * body, delegates the atomic consume -> mutate -> successor sequence to the
 * committed C5 capability chain (`lib/capability/chain.ts:357`) and the
 * committed C4 session repository (`lib/session/repository.ts:263`), and
 * returns `200 OK` with the committed `LifecycleMutationResponse`
 * (`lib/contracts/index.ts:94-101`) only when the mutation is accepted.
 *
 * Authority. The route is a thin envelope: it never decides a transition, never
 * issues or hashes a capability, and never executes an evaluation.
 * `start`, `end`, `request_evaluation`, and `retry_evaluation` are handed to
 * C4 unchanged; `request_evaluation` and `retry_evaluation` therefore perform
 * transition/validation only. The successor comes from C5 and is present only
 * on an accepted mutation. Limits come from C6 (`SpendAuthority.deriveLimits`,
 * `lib/spend/authority.ts:519`) with no arithmetic in this route, and
 * `allowedNextActions` is derived from the authoritative C4 transition table
 * (`lib/session/lifecycle.ts:275`).
 *
 * Capability hygiene. The submitted capability is read only from the JSON
 * body, never from the URL, query string, headers, or a cookie, and is never
 * echoed in an error envelope, a response header, or a log. The successor is
 * carried only in the `200` JSON body. No logging path is added because C11's
 * logger/metrics interface is not present at this tree state (only the C0 no-op
 * seam in `lib/contracts/index.ts:279-344`).
 *
 * Rate limiting (N-05). A route-local fixed-window limiter admits 30 lifecycle
 * mutations per session per minute against the injected server clock and
 * deterministic key resolver. The default key is the validated session id;
 * client-controlled headers, including `X-Forwarded-For`, are never read. The
 * live-key map is bounded and expired buckets are swept on access, matching
 * the create limiter's fail-closed posture.
 */

import type {
  ErrorCode,
  LifecycleAction,
  LifecycleMutationRequest,
  LifecycleMutationResponse,
  LimitView,
  SourceState,
} from "../../../../../lib/contracts";
import {
  canRetryEvaluation,
  DEFAULT_MAX_EVALUATION_RETRIES,
  LIFECYCLE_TRANSITION_TABLE,
  parseSessionInstantMs,
} from "../../../../../lib/session/lifecycle";
import type { SessionRecord } from "../../../../../lib/session/lifecycle";
import {
  capabilityChain,
  runtimeNowIso,
  runtimeNowMs,
  sessionRepository,
} from "../../../../../lib/session/runtime";
import {
  SpendAuthority,
  type TariffLookup,
} from "../../../../../lib/spend/authority";

/** N-04 request cap: JSON bodies are at most 32 KiB. */
const MAX_BODY_BYTES = 32_768;

/** N-05 lifecycle mutation limit: 30 requests per session per fixed minute. */
const RATE_LIMIT_MAX_REQUESTS = 30;

/** Fixed window length in milliseconds. */
const RATE_LIMIT_WINDOW_MS = 60_000;

/**
 * Process-local bound on live rate-limit keys. When this many live keys are
 * tracked, an unseen key fails closed instead of growing the map.
 */
const RATE_LIMIT_MAX_LIVE_KEYS = 1_000;

/** Maximum accepted session-id length; the HTTP path segment is untrusted. */
const MAX_SESSION_ID_LENGTH = 128;

/** Safe session-id alphabet; rejects empty, whitespace, slash, and traversal ids. */
const SESSION_ID_PATTERN = /^[A-Za-z0-9._:-]+$/;

/** Responses carry a successor or typed error and must never be cached. */
const NO_STORE_HEADERS = { "cache-control": "no-store" } as const;

/**
 * Typed route error surface. Every code is a committed shared `ErrorCode`
 * (`lib/contracts/index.ts:248-277`) and maps to one of the route's permitted
 * status codes (400/401/403/404/409/410/429) as fixed by the lifecycle
 * contract. The shared contracts module carries no HTTP-status mapping, so the
 * deterministic mapping is route-local, matching the create and readiness
 * routes.
 */
type LifecycleRouteErrorCode = Extract<
  ErrorCode,
  | "MALFORMED_INPUT"
  | "CAPABILITY_MALFORMED"
  | "CAPABILITY_CONSUMED"
  | "CAPABILITY_EXPIRED"
  | "CAPABILITY_REVOKED"
  | "CAPABILITY_CROSS_SESSION"
  | "CAPABILITY_SUPERSEDED"
  | "ILLEGAL_TRANSITION"
  | "SESSION_NOT_FOUND"
  | "SESSION_EXPIRED"
  | "SESSION_LOST"
  | "EVALUATION_RETRY_EXHAUSTED"
  | "RATE_LIMITED"
>;

type LifecycleRouteErrorStatus = 400 | 401 | 403 | 404 | 409 | 410 | 429;

type LifecycleRouteErrorEnvelope = {
  readonly error: { readonly code: LifecycleRouteErrorCode };
};

const ERROR_STATUS_BY_CODE: Readonly<
  Record<LifecycleRouteErrorCode, LifecycleRouteErrorStatus>
> = Object.freeze({
  MALFORMED_INPUT: 400,
  CAPABILITY_MALFORMED: 400,
  CAPABILITY_CROSS_SESSION: 403,
  CAPABILITY_REVOKED: 403,
  SESSION_NOT_FOUND: 404,
  CAPABILITY_CONSUMED: 409,
  CAPABILITY_SUPERSEDED: 409,
  ILLEGAL_TRANSITION: 409,
  EVALUATION_RETRY_EXHAUSTED: 409,
  CAPABILITY_EXPIRED: 410,
  SESSION_EXPIRED: 410,
  SESSION_LOST: 410,
  RATE_LIMITED: 429,
});

type UnknownRecord = Record<string, unknown>;

type FixedWindowBucket = {
  readonly windowIndex: number;
  count: number;
};

/**
 * Route-local test-injection seam (non-production only): the same
 * `globalThis` hook mechanism used by the create route. Tests drive the server
 * clock and the deterministic rate-limit key resolver. The clock hook is read
 * by the shared C4/C5 runtime (`lib/session/runtime.ts`), so injected time also
 * drives capability and session expiry deterministically.
 */
type LifecycleRouteTestSeams = {
  readonly nowMs?: () => unknown;
  readonly resolveSessionKey?: (
    sessionId: string,
    request: Request,
  ) => unknown;
};

const TEST_SEAMS_GLOBAL_KEY = "__MAMBO_4752_LIFECYCLE_TEST_SEAMS__";

function readTestSeams(): LifecycleRouteTestSeams | undefined {
  if (process.env.NODE_ENV === "production") return undefined;
  const candidate = (globalThis as UnknownRecord)[TEST_SEAMS_GLOBAL_KEY];
  if (typeof candidate !== "object" || candidate === null) return undefined;
  return candidate as LifecycleRouteTestSeams;
}

/**
 * Route-local N-05 lifecycle key resolver: keyed by the validated session id.
 * An injected resolver may supply a deterministic key; when it returns no
 * deterministic key (or throws) the resolver falls closed to the session id.
 * Client-controlled headers, including `X-Forwarded-For`, are never read.
 */
function resolveRateLimitKey(sessionId: string, request: Request): string {
  const seams = readTestSeams();
  if (seams !== undefined && typeof seams.resolveSessionKey === "function") {
    let resolved: unknown;
    try {
      resolved = seams.resolveSessionKey(sessionId, request);
    } catch {
      resolved = undefined;
    }
    if (typeof resolved === "string") {
      const trimmed = resolved.trim();
      if (trimmed.length > 0) return `resolved:${trimmed}`;
    }
  }
  return `session:${sessionId}`;
}

/** Process-local fixed-window buckets; one counter per resolved session key. */
const lifecycleRateLimitBuckets = new Map<string, FixedWindowBucket>();

/**
 * Sweep every bucket whose fixed window has ended. Called on each access and
 * therefore before any write, so expired entries never block new keys and
 * never accumulate.
 */
function sweepExpiredBuckets(currentWindowIndex: number): void {
  for (const [key, bucket] of lifecycleRateLimitBuckets) {
    if (bucket.windowIndex !== currentWindowIndex) {
      lifecycleRateLimitBuckets.delete(key);
    }
  }
}

/**
 * Admit (`true`) or reject (`false`) one lifecycle request for `key` at server
 * instant `nowMs`. Windows are aligned fixed one-minute windows; the 31st
 * request in a window is rejected. When the live-key cardinality bound is
 * reached, an unseen key fails closed rather than bypassing the limiter or
 * growing the map without bound.
 */
function checkLifecycleRateLimit(key: string, nowMs: number): boolean {
  const windowIndex = Math.floor(nowMs / RATE_LIMIT_WINDOW_MS);
  sweepExpiredBuckets(windowIndex);

  const bucket = lifecycleRateLimitBuckets.get(key);
  if (bucket !== undefined) {
    if (bucket.count >= RATE_LIMIT_MAX_REQUESTS) return false;
    bucket.count += 1;
    return true;
  }

  if (lifecycleRateLimitBuckets.size >= RATE_LIMIT_MAX_LIVE_KEYS) return false;
  lifecycleRateLimitBuckets.set(key, { windowIndex, count: 1 });
  return true;
}

const UTF8_DECODER = new TextDecoder("utf-8", { fatal: true });

function isRecord(value: unknown): value is UnknownRecord {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

function isJsonContentType(request: Request): boolean {
  const header = request.headers.get("content-type");
  if (header === null) return false;
  const mediaType = header.split(";", 1)[0].trim().toLowerCase();
  return mediaType === "application/json";
}

/**
 * Read the request body as bytes with the 32,768-byte cap enforced. A declared
 * `Content-Length` over the cap is rejected before any byte is buffered; a
 * chunked body is counted while streaming and cancelled as soon as it crosses
 * the cap. Returns `null` when the body is oversized or the declared length is
 * not a non-negative integer.
 */
async function readBoundedBodyBytes(request: Request): Promise<Uint8Array | null> {
  const declaredLength = request.headers.get("content-length");
  if (declaredLength !== null) {
    const declaredBytes = Number(declaredLength);
    if (!Number.isInteger(declaredBytes) || declaredBytes < 0) return null;
    if (declaredBytes > MAX_BODY_BYTES) return null;
  }

  if (request.body === null) return new Uint8Array(0);

  const reader = request.body.getReader();
  const chunks: Uint8Array[] = [];
  let totalBytes = 0;
  try {
    for (;;) {
      const { done, value } = await reader.read();
      if (done) break;
      if (value === undefined) continue;
      totalBytes += value.byteLength;
      if (totalBytes > MAX_BODY_BYTES) {
        await reader.cancel();
        return null;
      }
      chunks.push(value);
    }
  } finally {
    reader.releaseLock();
  }

  const body = new Uint8Array(totalBytes);
  let offset = 0;
  for (const chunk of chunks) {
    body.set(chunk, offset);
    offset += chunk.byteLength;
  }
  return body;
}

const LIFECYCLE_MUTATION_REQUEST_KEYS: ReadonlySet<string> = new Set([
  "schema_version",
  "capability",
  "action",
  "sourceReport",
]);

const SOURCE_REPORT_KEYS: ReadonlySet<string> = new Set([
  "microphone",
  "camera",
  "screen",
]);

const LIFECYCLE_ACTIONS: readonly LifecycleAction[] = Object.freeze([
  "start",
  "end",
  "request_evaluation",
  "retry_evaluation",
]);

const SOURCE_STATES: readonly SourceState[] = Object.freeze([
  "not_requested",
  "requesting",
  "active",
  "denied",
  "ended",
  "unavailable",
  "blocked",
]);

function isLifecycleAction(value: unknown): value is LifecycleAction {
  return (
    typeof value === "string" &&
    (LIFECYCLE_ACTIONS as readonly string[]).includes(value)
  );
}

function isSourceState(value: unknown): value is SourceState {
  return (
    typeof value === "string" &&
    (SOURCE_STATES as readonly string[]).includes(value)
  );
}

function readSourceReport(
  value: unknown,
): LifecycleMutationRequest["sourceReport"] | null {
  if (!isRecord(value)) return null;
  for (const key of Object.keys(value)) {
    if (!SOURCE_REPORT_KEYS.has(key)) return null;
  }
  if (!Object.hasOwn(value, "microphone")) return null;
  const { microphone, camera, screen } = value;
  if (!isSourceState(microphone)) return null;
  if (camera !== undefined && !isSourceState(camera)) return null;
  if (screen !== undefined && !isSourceState(screen)) return null;

  return {
    microphone,
    ...(camera === undefined ? {} : { camera }),
    ...(screen === undefined ? {} : { screen }),
  };
}

/**
 * Strict `session.v1` `LifecycleMutationRequest` validation
 * (`lib/contracts/index.ts:83-92`): the committed field set with no unknown
 * keys, closed action vocabulary, a string capability (token syntax is owned
 * by C5), and an optional strict `sourceReport` whose `microphone` state is
 * required and whose `camera`/`screen` states are optional.
 */
function readLifecycleMutationRequest(
  body: unknown,
): LifecycleMutationRequest | null {
  if (!isRecord(body)) return null;

  for (const key of Object.keys(body)) {
    if (!LIFECYCLE_MUTATION_REQUEST_KEYS.has(key)) return null;
  }
  if (
    !Object.hasOwn(body, "schema_version") ||
    !Object.hasOwn(body, "capability") ||
    !Object.hasOwn(body, "action")
  ) {
    return null;
  }

  const { schema_version: schemaVersion, capability, action, sourceReport } = body;
  if (schemaVersion !== "session.v1") return null;
  if (typeof capability !== "string") return null;
  if (!isLifecycleAction(action)) return null;

  let parsedSourceReport: LifecycleMutationRequest["sourceReport"];
  if (sourceReport !== undefined) {
    const parsed = readSourceReport(sourceReport);
    if (parsed === null) return null;
    parsedSourceReport = parsed;
  }

  const request: LifecycleMutationRequest = {
    schema_version: schemaVersion,
    capability,
    action,
  };
  return parsedSourceReport === undefined
    ? request
    : { ...request, sourceReport: parsedSourceReport };
}

/**
 * Parse the request per the `session.v1` contract: JSON content type, body
 * within the byte cap, UTF-8 JSON object, strict field set. Returns `null` for
 * every malformed input so the caller can answer `400 MALFORMED_INPUT` before
 * any capability or session authority work.
 */
async function parseLifecycleMutationRequest(
  request: Request,
): Promise<LifecycleMutationRequest | null> {
  if (!isJsonContentType(request)) return null;

  let bodyBytes: Uint8Array | null;
  try {
    bodyBytes = await readBoundedBodyBytes(request);
  } catch {
    // An aborted or otherwise unreadable request stream is a malformed body,
    // never an unhandled error path.
    return null;
  }
  if (bodyBytes === null) return null;

  let text: string;
  try {
    text = UTF8_DECODER.decode(bodyBytes);
  } catch {
    return null;
  }

  let parsedBody: unknown;
  try {
    parsedBody = JSON.parse(text);
  } catch {
    return null;
  }

  return readLifecycleMutationRequest(parsedBody);
}

/**
 * Route context as supplied by Next.js dynamic route handlers. Next.js 16
 * passes `params` as a promise; awaiting also accepts a plain params object.
 */
type LifecycleRouteContext = {
  readonly params?: Promise<{ readonly id?: unknown }> | { readonly id?: unknown };
};

/**
 * Validate the untrusted `{id}` path segment before any limiter or authority
 * lookup. Returns the exact id string, or `null` for a missing, empty,
 * oversized, or unsafe id.
 */
async function readSessionId(context: LifecycleRouteContext): Promise<string | null> {
  let paramsValue: unknown;
  try {
    paramsValue = await context.params;
  } catch {
    return null;
  }
  if (!isRecord(paramsValue)) return null;
  const id = paramsValue.id;
  if (typeof id !== "string") return null;
  if (id.length === 0 || id.length > MAX_SESSION_ID_LENGTH) return null;
  if (!SESSION_ID_PATTERN.test(id)) return null;
  if (id === "." || id === "..") return null;
  return id;
}

/**
 * Committed `LifecycleAction` participants in canonical contract order, used
 * only to project C4's authoritative transition table into the response's
 * `allowedNextActions` view.
 */
const PARTICIPANT_ACTIONS: readonly LifecycleAction[] = Object.freeze([
  "start",
  "end",
  "request_evaluation",
  "retry_evaluation",
]);

/**
 * Derive `allowedNextActions` from the authoritative C4 transition table for
 * the resulting session phase: only participant actions with a legal edge from
 * the current phase, respecting the evaluation retry ceiling. Terminal and
 * `unsettled` phases therefore yield an empty list.
 */
function allowedNextActionsFor(session: SessionRecord): LifecycleAction[] {
  const actions: LifecycleAction[] = [];
  for (const action of PARTICIPANT_ACTIONS) {
    const matched = LIFECYCLE_TRANSITION_TABLE.find(
      (entry) => entry.from === session.phase && entry.action === action,
    );
    if (matched === undefined) continue;
    if (
      matched.requiresRetryAvailable &&
      !canRetryEvaluation(session, DEFAULT_MAX_EVALUATION_RETRIES)
    ) {
      continue;
    }
    actions.push(action);
  }
  return actions;
}

/**
 * No usage intake exists at this tree state, so no tariff can be resolved
 * while deriving the lifecycle limit view; C6 still owns elapsed time, duration,
 * spend cap, and warning/cutoff derivation.
 */
const LIFECYCLE_TARIFF_LOOKUP: TariffLookup = () => undefined;

/**
 * Derive the current `LimitView` through committed C6. The route performs no
 * cent or dollar arithmetic: it hands C6 the session bounds and admission
 * instant and copies the authoritative `LimitView` fields field-by-field
 * (never spreading the internal `LimitState`, whose extra fields are not part
 * of the contract).
 */
function deriveLifecycleLimits(
  session: SessionRecord,
  nowIso: string,
): LimitView {
  const startedAtMs = parseSessionInstantMs(session.createdAt);
  const nowMs = parseSessionInstantMs(nowIso);
  if (startedAtMs === null || nowMs === null) {
    throw new RangeError(
      "lifecycle limit derivation requires valid server instants",
    );
  }
  const spendAuthority = new SpendAuthority({
    sessionId: session.sessionId,
    durationMinutes: session.bounds.durationMinutes,
    spendCapDollars: session.bounds.spendCapDollars,
    startedAt: new Date(startedAtMs),
    tariffLookup: LIFECYCLE_TARIFF_LOOKUP,
  });
  const limits = spendAuthority.deriveLimits(new Date(nowMs));
  return {
    elapsedSeconds: limits.elapsedSeconds,
    durationSeconds: limits.durationSeconds,
    trustedSpendDollars: limits.trustedSpendDollars,
    spendCapDollars: limits.spendCapDollars,
    inFlightAttributableDollars: limits.inFlightAttributableDollars,
    warning: limits.warning,
    cutoffReached: limits.cutoffReached,
  };
}

/**
 * Map any authority error code onto the route's committed typed envelope
 * vocabulary. The reachable C4/C5 lifecycle codes map one-to-one; any
 * unexpected authority code fails closed as `ILLEGAL_TRANSITION` (409) with no
 * successor and no state fabricated.
 */
function toLifecycleErrorCode(error: ErrorCode): LifecycleRouteErrorCode {
  switch (error) {
    case "MALFORMED_INPUT":
    case "CAPABILITY_MALFORMED":
    case "CAPABILITY_CONSUMED":
    case "CAPABILITY_EXPIRED":
    case "CAPABILITY_REVOKED":
    case "CAPABILITY_CROSS_SESSION":
    case "CAPABILITY_SUPERSEDED":
    case "ILLEGAL_TRANSITION":
    case "SESSION_NOT_FOUND":
    case "SESSION_EXPIRED":
    case "SESSION_LOST":
    case "EVALUATION_RETRY_EXHAUSTED":
    case "RATE_LIMITED":
      return error;
    default:
      return "ILLEGAL_TRANSITION";
  }
}

function errorResponse(code: LifecycleRouteErrorCode): Response {
  const envelope: LifecycleRouteErrorEnvelope = { error: { code } };
  return Response.json(envelope, {
    status: ERROR_STATUS_BY_CODE[code],
    headers: NO_STORE_HEADERS,
  });
}

/**
 * `POST /api/sessions/{id}/lifecycle`. The Node runtime is required: C5 mints
 * and hashes capability tokens with `node:crypto`.
 */
export const runtime = "nodejs";

export async function POST(
  request: Request,
  context: LifecycleRouteContext,
): Promise<Response> {
  const sessionId = await readSessionId(context);
  if (sessionId === null) {
    return errorResponse("MALFORMED_INPUT");
  }

  // N-05: the limiter is the outermost guard, so no body parsing, capability
  // verification, or transition work happens for a limited caller.
  const nowMs = runtimeNowMs();
  const rateLimitKey = resolveRateLimitKey(sessionId, request);
  if (!checkLifecycleRateLimit(rateLimitKey, nowMs)) {
    return errorResponse("RATE_LIMITED");
  }

  const mutationRequest = await parseLifecycleMutationRequest(request);
  if (mutationRequest === null) {
    return errorResponse("MALFORMED_INPUT");
  }

  const committed: {
    session: SessionRecord | null;
    now: string | null;
  } = { session: null, now: null };

  let consumeResult;
  try {
    // C5's single per-session critical section validates the capability,
    // applies the C4 transition inside the callback, consumes the submitted
    // capability, and issues exactly one successor only when C4 accepted.
    consumeResult = await capabilityChain.consume(
      sessionId,
      mutationRequest.capability,
      (mutationContext) => {
        const transition = sessionRepository.transition(
          sessionId,
          mutationRequest.action,
        );
        if (!transition.ok) {
          return { ok: false, error: transition.error };
        }
        committed.session = transition.session;
        committed.now = mutationContext.now;
        return { ok: true };
      },
    );
  } catch {
    // A thrown authority failure leaves C5 uncommitted (no consumption, no
    // successor); fail closed with a typed envelope and no successor.
    return errorResponse("ILLEGAL_TRANSITION");
  }

  if (!consumeResult.ok) {
    return errorResponse(toLifecycleErrorCode(consumeResult.error));
  }

  let session = committed.session;
  if (session === null) {
    const read = sessionRepository.getSession(sessionId);
    if (!read.ok) {
      return errorResponse(toLifecycleErrorCode(read.error));
    }
    session = read.session;
  }

  let limits: LimitView;
  try {
    limits = deriveLifecycleLimits(
      session,
      committed.now ?? runtimeNowIso(),
    );
  } catch {
    return errorResponse("ILLEGAL_TRANSITION");
  }

  const body: LifecycleMutationResponse = {
    schema_version: "session.v1",
    phase: session.phase,
    successor: consumeResult.successor,
    limits,
    settlementState: session.settlementState,
    allowedNextActions: allowedNextActionsFor(session),
  };

  return Response.json(body, {
    status: 200,
    headers: NO_STORE_HEADERS,
  });
}
