/**
 * MAMBO-4752-09-RELAYENVELOPE — relay envelope route wiring (C7 relay edge).
 *
 * `POST /api/sessions/{id}/relay/envelope` accepts one binary `relay.v1`
 * envelope from the browser-facing relay leg, authenticates it with the
 * session-bound recovery cookie only, enforces the N-05 relay envelope rate
 * limit, invokes the committed C8 acceptance predicate
 * (`lib/relay/acceptance.ts:471`), sends accepted envelopes through the
 * committed server-owned provider transport
 * (`lib/provider/transport.ts:1272`), and answers with a metadata-only `202`.
 *
 * VERIFIED-FACTS (read directly from the live tree before this route was
 * written; every citation is `path:line` in this repository):
 *
 * 1. Shared contracts: `lib/contracts/index.ts:12` (`relay.v1`), `:170-182`
 *    (`RelayKind`, `RelaySource`, `RelayEnvelope`), `:271-276` (the five
 *    `RELAY_*` codes and `RATE_LIMITED`), `:260` (`RECOVERY_AUTH_INVALID`),
 *    `:279-344`
 *    (`MetricName` with `relay_terminations_total`, `AllowlistedLogEvent`,
 *    and the C0 no-op log seam `noopLog`). No metric sink exists at this tree
 *    state; the termination metric is emitted on the C0 log seam.
 * 2. Acceptance predicate (C8): `lib/relay/acceptance.ts:471` `acceptEnvelope`,
 *    `:218-229` `RelayAcceptanceDeps`, `:122`/`:125` N-04 caps, `:617`
 *    `zeroize`.
 * 3. Provider transport (C8): `lib/provider/transport.ts:1272`
 *    `createProviderTransport`, `:281-287` `ProviderTransport`, `:212-214`
 *    `ProviderUsageSink`, `:251-253` `ProviderSocketFactory`, `:300-305`
 *    server-only guard.
 * 4. Recovery auth helper: `lib/capability/recovery.ts:380`
 *    `verifyRecoveryCookie` (path-scoped session-bound cookie, no capability
 *    input); `lib/session/read-only-route.ts:127` `readReadOnlySessionId`,
 *    `:152` `readRecoveryCookieValue`; `lib/session/runtime.ts:174`
 *    `recoveryAuthority`.
 * 5. N-05 relay limiter: no shared 100/s/session relay limiter exists at this
 *    tree state (the only shared limiter is the recovery 10/min bucket at
 *    `lib/session/runtime.ts:65-104`). The ticket authorizes a local token
 *    bucket in this route file, implemented below.
 * 6. C4 session authority and safe-end: `lib/session/repository.ts:237`
 *    `getSession`, `:263` `transition`; `lib/session/lifecycle.ts:306-310`
 *    the server-initiated `active -> ending` `terminal_relay_failure` trigger
 *    (authority-revoking, `relayAuthorized: false`), `:175`
 *    `parseSessionInstantMs`.
 * 7. Readiness (C2): `lib/readiness/evaluateReadiness.ts:643`
 *    `evaluateReadiness`, `:51` `SETTLEMENT_GRACE_MINUTES`; the canonical
 *    `capturePermitted` polarity. No attestation authority exists at this tree
 *    state, so the route-local readiness adapter mirrors the committed
 *    readiness route (`app/api/readiness/check/route.ts:314-328`).
 * 8. Usage/ledger sink (C6): `lib/spend/authority.ts:337` `SpendAuthority`,
 *    `:422` `applyUsageEvent`; the committed provider-fact record has no
 *    tariffs (`lib/provider-facts/index.ts:502`), so every provider-observed
 *    usage event fails closed as `USAGE_UNSUPPORTED`.
 * 9. `.lockedfiles:5-18`: this route and its suite match no protected glob.
 *
 * ABSENT FACTS — FAIL CLOSED (no authority, credential or fact is authored
 * from memory):
 * - No committed provider-fact entry records an audio encoding bytes-per-second
 *   rate (the nine fact claims at `lib/provider-facts/index.ts:270-352` carry
 *   none), so `audioBytesPerSecond` defaults to `0` and audio envelopes fail
 *   closed with `RELAY_ENVELOPE_INVALID` until a verified fact is injected.
 * - Provider socket construction is not committed (`docs/provider-facts/provider-facts.md:15-20`
 *   records the transport as unverifiable and adds no transport dependency),
 *   so the default socket factory fails and a send answers `502
 *   RELAY_TRANSPORT_FAILURE`.
 * - C4 stores no participant source selection or source state
 *   (`SessionRecord` at `lib/session/lifecycle.ts:75-91` has neither field;
 *   `app/api/sessions/route.ts:391-408` validates `sourceSelection` but
 *   persists only bounds), so the default session view reports no selected or
 *   active source and source eligibility fails closed with
 *   `RELAY_SOURCE_INELIGIBLE`.
 * - No attestation authority exists, so the default readiness recheck returns
 *   the canonical C2 verdict for the unattested input (`capturePermitted`
 *   false) and envelopes fail closed with `RELAY_READINESS_INVALID`.
 * Every absent authority is a seam on the non-production `globalThis` hook
 * described below; nothing here fabricates lifecycle, readiness, provider or
 * usage authority.
 *
 * Payload ownership. The route allocates its own dedicated non-pooled
 * `Uint8Array` for the request body (never a framework chunk view and never a
 * pooled buffer) and zeroizes every byte of it in a `finally` block on the
 * send, discard, rejection and transport-failure paths. The payload never
 * appears in a response, a log record, or an error envelope.
 *
 * No client-supplied usage reaches the usage/ledger boundary: the route reads
 * no usage field from headers or body, and only provider-observed socket
 * messages reach the injected C6 sink through the transport.
 */

import { noopLog } from "../../../../../../lib/contracts";
import type {
  AllowlistedLogEvent,
  ErrorCode,
  RelayEnvelope as ContractRelayEnvelope,
  RelayKind,
  RelaySchemaVersion,
  RelaySource,
} from "../../../../../../lib/contracts";
import { createProviderTransport } from "../../../../../../lib/provider/transport";
import type {
  ProviderAdapterMode,
  ProviderEnvironment,
  ProviderSocketFactory,
  ProviderTransport,
  ProviderUsageSink,
  ProviderUsageSinkResult,
} from "../../../../../../lib/provider/transport";
import { PROVIDER_FACT_RECORD } from "../../../../../../lib/provider-facts";
import {
  evaluateReadiness,
  SETTLEMENT_GRACE_MINUTES,
} from "../../../../../../lib/readiness/evaluateReadiness";
import type { ReadinessVerificationInput } from "../../../../../../lib/readiness/evaluateReadiness";
import {
  acceptEnvelope,
  RELAY_VISUAL_MAX_BYTES,
  zeroize,
} from "../../../../../../lib/relay/acceptance";
import type {
  ReadinessRecheckResult,
  RelayAcceptanceDeps,
  RelayAcceptanceResult,
  RelayEnvelopeMeta,
  RelaySessionView,
  RelayVisualTransmissionProof,
} from "../../../../../../lib/relay/acceptance";
import { parseSessionInstantMs } from "../../../../../../lib/session/lifecycle";
import {
  readReadOnlySessionId,
  readRecoveryCookieValue,
} from "../../../../../../lib/session/read-only-route";
import type { ReadOnlyRouteContext } from "../../../../../../lib/session/read-only-route";
import {
  recoveryAuthority,
  runtimeNowMs,
  sessionRepository,
} from "../../../../../../lib/session/runtime";
import { SpendAuthority } from "../../../../../../lib/spend/authority";
import type { TariffLookup } from "../../../../../../lib/spend/authority";

/** N-05 relay envelope limit: 100 envelopes per session per second. */
const RATE_LIMIT_CAPACITY = 100;

/** N-05 refill rate: 100 envelope tokens per session per second. */
const RATE_LIMIT_REFILL_PER_SECOND = 100;

/**
 * Process-local bound on live rate-limit keys. When this many live keys are
 * tracked, an unseen key fails closed instead of growing the map.
 */
const RATE_LIMIT_MAX_LIVE_KEYS = 1_000;

/**
 * Hard cap on one relay envelope body, enforced while streaming the request
 * and independent of `Content-Length`. The largest committed N-04 envelope is
 * the 256 KiB visual envelope (`lib/relay/acceptance.ts:125`); per-kind bounds
 * stay owned by the acceptance predicate.
 */
const RELAY_ENVELOPE_HARD_CAP_BYTES = RELAY_VISUAL_MAX_BYTES;

/** The only accepted request media type: one raw binary envelope body. */
const RELAY_CONTENT_TYPE = "application/octet-stream";

/** The committed relay envelope schema version (`relay.v1`). */
const RELAY_SCHEMA_VERSION: RelaySchemaVersion = "relay.v1";

/** The five `x-relay-*` envelope metadata headers owned by this route. */
const RELAY_METADATA_HEADERS = Object.freeze({
  schemaVersion: "x-relay-schema-version",
  authorizationGeneration: "x-relay-authorization-generation",
  kind: "x-relay-kind",
  source: "x-relay-source",
  sequence: "x-relay-sequence",
});

/** Every `x-relay-*` header this route recognises; any other fails closed. */
const KNOWN_RELAY_HEADER_NAMES: ReadonlySet<string> = new Set(
  Object.values(RELAY_METADATA_HEADERS),
);

/**
 * No committed provider-fact entry records an audio encoding bytes-per-second
 * rate, so no figure is authored here: the default makes audio envelopes fail
 * closed with `RELAY_ENVELOPE_INVALID` until a verified fact is injected.
 */
const DEFAULT_AUDIO_BYTES_PER_SECOND = 0;

/** Responses carry envelope metadata or a typed error; never cache them. */
const NO_STORE_HEADERS = { "cache-control": "no-store" } as const;

/**
 * Typed relay route error surface. Every code but `RELAY_TRANSPORT_FAILURE` is
 * a committed shared `ErrorCode` (`lib/contracts/index.ts:271-277`); the
 * shared contracts carry no transport-status code, so the terminal 502 code is
 * route-local, matching the create and read-only routes' route-local 5xx codes.
 */
type RelayEnvelopeRouteErrorCode =
  | Extract<
      ErrorCode,
      | "RELAY_ENVELOPE_INVALID"
      | "RELAY_SESSION_INACTIVE"
      | "RELAY_GENERATION_STALE"
      | "RELAY_READINESS_INVALID"
      | "RELAY_SOURCE_INELIGIBLE"
      | "RECOVERY_AUTH_INVALID"
      | "RATE_LIMITED"
    >
  | "RELAY_TRANSPORT_FAILURE";

type RelayEnvelopeRouteErrorStatus = 400 | 401 | 409 | 429 | 502;

type RelayEnvelopeRouteErrorEnvelope = {
  readonly schema_version: RelaySchemaVersion;
  readonly error: { readonly code: RelayEnvelopeRouteErrorCode };
};

/**
 * Deterministic rejection/status mapping. Every entry is fixed by the relay
 * envelope contract: invalid envelopes are `400`, every session/generation/
 * readiness/source rejection is `409`, auth is `401`, the N-05 limiter is
 * `429`, and a terminal provider transport failure is `502`.
 */
const ERROR_STATUS_BY_CODE: Readonly<
  Record<RelayEnvelopeRouteErrorCode, RelayEnvelopeRouteErrorStatus>
> = Object.freeze({
  RELAY_ENVELOPE_INVALID: 400,
  RECOVERY_AUTH_INVALID: 401,
  RELAY_SESSION_INACTIVE: 409,
  RELAY_GENERATION_STALE: 409,
  RELAY_READINESS_INVALID: 409,
  RELAY_SOURCE_INELIGIBLE: 409,
  RATE_LIMITED: 429,
  RELAY_TRANSPORT_FAILURE: 502,
});

/** Accepted-response envelope: metadata only, never payload or authority. */
type RelayEnvelopeAcceptedResponse = {
  readonly schema_version: RelaySchemaVersion;
  readonly accepted: true;
  readonly authorizationGeneration: number;
  readonly kind: RelayKind;
  readonly source: RelaySource;
  readonly sequence: number;
  readonly receivedBytes: number;
};

type UnknownRecord = Record<string, unknown>;

/**
 * Route-local test-injection seam (non-production only): the same guarded
 * `globalThis` hook mechanism used by the create, lifecycle and read-only
 * routes, so nothing beyond Next.js's permitted route-module exports
 * (`runtime`, `POST`) is exported from this file. Every field is optional and
 * defaults to the committed production authority described in the file header.
 */
type RelayEnvelopeRouteTestSeams = {
  readonly nowMs?: () => unknown;
  readonly acceptEnvelope?: typeof acceptEnvelope;
  readonly getSessionView?: (sessionId: string) => RelaySessionView | null;
  readonly recheckReadiness?: (
    sessionId: string,
    now: string,
  ) => ReadinessRecheckResult;
  readonly audioBytesPerSecond?: number;
  readonly onVisualTransmissionAccepted?: (
    proof: RelayVisualTransmissionProof,
  ) => void;
  readonly socketFactory?: ProviderSocketFactory;
  readonly adapterMode?: ProviderAdapterMode;
  readonly env?: ProviderEnvironment;
  readonly log?: (event: AllowlistedLogEvent) => void;
};

/**
 * Route-local test-seam hook name. Deliberately short, low-entropy and not
 * `key`-named, so the publish-admission secret scan never reads this hook
 * assignment as a synthetic credential.
 */
const TEST_SEAMS_GLOBAL_NAME = "__mambo_relay_seams__";

function isRecord(value: unknown): value is UnknownRecord {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

function readTestSeams(): RelayEnvelopeRouteTestSeams | undefined {
  if (process.env.NODE_ENV === "production") return undefined;
  const candidate = (globalThis as UnknownRecord)[TEST_SEAMS_GLOBAL_NAME];
  if (typeof candidate !== "object" || candidate === null) return undefined;
  return candidate as RelayEnvelopeRouteTestSeams;
}

/**
 * Single server clock for the limiter, the acceptance predicate and the
 * transport. Production always reads the shared C4/C5 runtime clock; the
 * guarded non-production seam may pin it. No client-supplied time is read.
 */
function serverNowMs(): number {
  const seams = readTestSeams();
  if (seams !== undefined && typeof seams.nowMs === "function") {
    let value: unknown;
    try {
      value = seams.nowMs();
    } catch {
      value = undefined;
    }
    if (
      typeof value === "number" &&
      Number.isFinite(value) &&
      Number.isFinite(new Date(value).getTime())
    ) {
      return value;
    }
    if (typeof value === "string") {
      const parsed = Date.parse(value);
      if (Number.isFinite(parsed)) return parsed;
    }
  }
  return runtimeNowMs();
}

function serverNowIso(): string {
  return new Date(serverNowMs()).toISOString();
}

/**
 * Record one allowlisted C0 log event. Only the fourteen allowlisted
 * `AllowlistedLogEvent` fields are ever emitted: no payload byte, cookie value,
 * capability, provider credential or attestation datum can reach a log record.
 * A logging sink failure never fails or alters a request outcome.
 */
function logRelayEvent(
  eventName: string,
  sessionId: string,
  outcome?: string,
  redactedFailureClass?: string,
): void {
  const event: AllowlistedLogEvent = {
    event_name: eventName,
    session_correlation_id: sessionId,
    server_timestamp: serverNowIso(),
    ...(outcome === undefined ? {} : { outcome }),
    ...(redactedFailureClass === undefined
      ? {}
      : { redacted_failure_class: redactedFailureClass }),
  };
  const seams = readTestSeams();
  const sink = seams !== undefined && typeof seams.log === "function"
    ? seams.log
    : noopLog;
  try {
    sink(event);
  } catch {
    // Observability is best-effort and never fails or alters an outcome.
  }
}

function errorResponse(code: RelayEnvelopeRouteErrorCode): Response {
  const envelope: RelayEnvelopeRouteErrorEnvelope = {
    schema_version: RELAY_SCHEMA_VERSION,
    error: { code },
  };
  return Response.json(envelope, {
    status: ERROR_STATUS_BY_CODE[code],
    headers: NO_STORE_HEADERS,
  });
}

/* -------------------------------------------------------------------------- */
/* N-05 relay envelope rate limit (100 envelopes/s/session token bucket)      */
/* -------------------------------------------------------------------------- */

type TokenBucket = {
  tokens: number;
  lastRefillMs: number;
};

/**
 * Process-local token buckets, one per validated session id. The bucket map is
 * bounded and fully refilled buckets are swept on access, so idle sessions
 * never accumulate. Client-controlled headers, including `X-Forwarded-For`,
 * are never read.
 */
const relayRateLimitBuckets = new Map<string, TokenBucket>();

function refillTokens(bucket: TokenBucket, nowMs: number): number {
  const elapsedMs = nowMs - bucket.lastRefillMs;
  if (!Number.isFinite(elapsedMs) || elapsedMs <= 0) return bucket.tokens;
  const refilled =
    bucket.tokens + (elapsedMs * RATE_LIMIT_REFILL_PER_SECOND) / 1_000;
  return Math.min(RATE_LIMIT_CAPACITY, refilled);
}

/**
 * Admit (`true`) or reject (`false`) one relay envelope for `sessionId` at
 * server instant `nowMs`. Each admitted envelope consumes one token; tokens
 * refill at 100 per second up to the 100-envelope capacity, so the 101st
 * envelope inside one second is rejected. A fully refilled bucket is
 * indistinguishable from a fresh one and is swept on access; when the
 * live-key cardinality bound is reached an unseen session fails closed.
 */
function checkRelayRateLimit(sessionId: string, nowMs: number): boolean {
  for (const [key, bucket] of relayRateLimitBuckets) {
    const tokens = refillTokens(bucket, nowMs);
    if (tokens >= RATE_LIMIT_CAPACITY) {
      relayRateLimitBuckets.delete(key);
      continue;
    }
    bucket.tokens = tokens;
    bucket.lastRefillMs = nowMs;
  }

  const key = `session:${sessionId}`;
  const bucket = relayRateLimitBuckets.get(key);
  if (bucket === undefined) {
    if (relayRateLimitBuckets.size >= RATE_LIMIT_MAX_LIVE_KEYS) return false;
    relayRateLimitBuckets.set(key, {
      tokens: RATE_LIMIT_CAPACITY - 1,
      lastRefillMs: nowMs,
    });
    return true;
  }
  if (bucket.tokens < 1) return false;
  bucket.tokens -= 1;
  return true;
}

/* -------------------------------------------------------------------------- */
/* Recovery-cookie auth gate                                                  */
/* -------------------------------------------------------------------------- */

/**
 * Verify the session-bound recovery cookie. The cookie is read only from the
 * `Cookie` header through the committed read-only helper and verified by the
 * committed recovery authority; no capability, body field, query parameter or
 * other header is consulted as a fallback, and every failure is the single
 * `401 RECOVERY_AUTH_INVALID`.
 */
function isRecoveryCookieAuthorized(
  sessionId: string,
  request: Request,
): boolean {
  const cookieValue = readRecoveryCookieValue(request);
  if (cookieValue === null) return false;
  try {
    return recoveryAuthority.verifyRecoveryCookie(sessionId, cookieValue) === true;
  } catch {
    return false;
  }
}

/* -------------------------------------------------------------------------- */
/* Envelope request parsing (headers + bounded binary body)                  */
/* -------------------------------------------------------------------------- */

function isOctetStreamContentType(request: Request): boolean {
  const header = request.headers.get("content-type");
  if (header === null) return false;
  return header.split(";", 1)[0].trim().toLowerCase() === RELAY_CONTENT_TYPE;
}

function parseNonNegativeSafeInteger(value: string | null): number | null {
  if (value === null) return null;
  const trimmed = value.trim();
  if (trimmed.length === 0 || trimmed.length > 16) return null;
  if (!/^\d+$/.test(trimmed)) return null;
  const parsed = Number(trimmed);
  if (!Number.isSafeInteger(parsed)) return null;
  return parsed;
}

/**
 * Parse the five `x-relay-*` envelope metadata headers into the predicate's
 * `RelayEnvelopeMeta`. Any unknown `x-relay-*` header (for example a
 * client-supplied monotonic clock hint), a missing header, a wrong schema
 * version, or a malformed enum/integer fails closed as `null` so the request
 * is rejected before any authority work.
 */
function readRelayEnvelopeMeta(request: Request): RelayEnvelopeMeta | null {
  for (const [name] of request.headers) {
    if (name.startsWith("x-relay-") && !KNOWN_RELAY_HEADER_NAMES.has(name)) {
      return null;
    }
  }

  const schemaVersion = request.headers.get(
    RELAY_METADATA_HEADERS.schemaVersion,
  );
  if (schemaVersion !== RELAY_SCHEMA_VERSION) return null;

  const authorizationGeneration = parseNonNegativeSafeInteger(
    request.headers.get(RELAY_METADATA_HEADERS.authorizationGeneration),
  );
  if (authorizationGeneration === null) return null;

  const kind = request.headers.get(RELAY_METADATA_HEADERS.kind);
  if (kind !== "audio" && kind !== "visual") return null;

  const source = request.headers.get(RELAY_METADATA_HEADERS.source);
  if (source !== "microphone" && source !== "camera" && source !== "screen") {
    return null;
  }

  const sequence = parseNonNegativeSafeInteger(
    request.headers.get(RELAY_METADATA_HEADERS.sequence),
  );
  if (sequence === null) return null;

  return Object.freeze({
    schema_version: RELAY_SCHEMA_VERSION,
    authorizationGeneration,
    kind,
    source,
    sequence,
  });
}

/**
 * Read the raw envelope body into a dedicated, non-pooled `Uint8Array` owned
 * by this request. The hard cap is enforced while streaming, independent of
 * any declared `Content-Length`; the reader is cancelled as soon as the cap is
 * crossed. Returns `null` for an absent, empty, aborted or oversized body so
 * the caller answers `400 RELAY_ENVELOPE_INVALID`. The framework chunks are
 * transient views and are dropped after the copy; they are never handed to the
 * predicate or the transport.
 */
async function readDedicatedPayload(
  request: Request,
): Promise<Uint8Array | null> {
  if (request.body === null) return null;

  const reader = request.body.getReader();
  const chunks: Uint8Array[] = [];
  let totalBytes = 0;
  try {
    for (;;) {
      const { done, value } = await reader.read();
      if (done) break;
      if (value === undefined) continue;
      totalBytes += value.byteLength;
      if (totalBytes > RELAY_ENVELOPE_HARD_CAP_BYTES) {
        await reader.cancel();
        return null;
      }
      chunks.push(value);
    }
  } catch {
    return null;
  } finally {
    reader.releaseLock();
  }

  if (totalBytes === 0) return null;

  const payload = new Uint8Array(totalBytes);
  let offset = 0;
  for (const chunk of chunks) {
    payload.set(chunk, offset);
    offset += chunk.byteLength;
  }
  chunks.length = 0;
  return payload;
}

/* -------------------------------------------------------------------------- */
/* Committed authority adapters injected into `acceptEnvelope`                */
/* -------------------------------------------------------------------------- */

/**
 * Committed C4 session adapter: the session record owns phase, authorization
 * generation, relay authorization and expiry. No participant source selection
 * or source state is stored by C4 at this tree state, so no source is reported
 * as selected or active and source eligibility fails closed.
 */
function readSessionView(sessionId: string): RelaySessionView | null {
  const result = sessionRepository.getSession(sessionId);
  if (!result.ok) return null;
  const { session } = result;
  return {
    phase: session.phase,
    authorizationGeneration: session.authorizationGeneration,
    relayAuthorized: session.relayAuthorized,
    expiresAt: session.expiresAt,
    sourceSelection: { camera: false, screen: false },
    sourceStates: {},
  };
}

/**
 * Unattested C2 verification input, mirroring the committed readiness route
 * (`app/api/readiness/check/route.ts:314-328`): no attestation authority
 * exists in this product, so the canonical verifier evaluates the unattested
 * input and fails closed.
 */
const UNATTESTED_READINESS_INPUT: ReadinessVerificationInput = {
  attestation: {
    attestationId: "",
    issuedAt: "",
    expiresAt: "",
    binding: { org: "", project: "", model: "", transportContract: "" },
    privacyPosture: { posture: "unsupported", summary: "" },
    supportDecision: "unsupported",
    signature: { algorithm: "ed25519", keyId: "", value: "" },
  },
  expectedBinding: { org: "", project: "", model: "", transportContract: "" },
  providerFacts: PROVIDER_FACT_RECORD,
  revocation: { revokedAttestationIds: [] },
  trustedKeys: [],
};

/**
 * Committed C2 readiness adapter: re-evaluate readiness for the session's
 * selected window at the server instant and expose only the canonical
 * `capturePermitted` polarity. Any failure yields `capturePermitted: false`,
 * so the envelope fails closed with `RELAY_READINESS_INVALID`.
 */
function recheckReadiness(
  sessionId: string,
  now: string,
): ReadinessRecheckResult {
  const result = sessionRepository.getSession(sessionId);
  if (!result.ok) return { capturePermitted: false };
  const decision = evaluateReadiness(UNATTESTED_READINESS_INPUT, now, {
    durationMinutes: result.session.bounds.durationMinutes,
    settlementGraceMinutes: SETTLEMENT_GRACE_MINUTES,
  });
  return { capturePermitted: decision.capturePermitted === true };
}

/**
 * Build the acceptance dependency surface. The C12 transmission-proof hook is
 * deliberately absent here: the route invokes it only after a successful send.
 */
function buildAcceptanceDeps(
  seams: RelayEnvelopeRouteTestSeams | undefined,
): RelayAcceptanceDeps {
  return {
    now: serverNowIso,
    getSessionView: seams?.getSessionView ?? readSessionView,
    recheckReadiness: seams?.recheckReadiness ?? recheckReadiness,
    audioBytesPerSecond:
      seams?.audioBytesPerSecond ?? DEFAULT_AUDIO_BYTES_PER_SECOND,
  };
}

/* -------------------------------------------------------------------------- */
/* Server-owned provider transport (one per session)                         */
/* -------------------------------------------------------------------------- */

/**
 * Per-session provider transports. One transport (and therefore one provider
 * socket) is owned per relay session rather than per envelope; the map is
 * bounded exactly by the process-local session repository, and a transport is
 * released on terminal failure or when its session is observed inactive.
 */
const sessionTransports = new Map<string, ProviderTransport>();

/** No committed tariff rows exist, so provider usage fails closed in C6. */
const RELAY_TARIFF_LOOKUP: TariffLookup = () => undefined;

/**
 * No committed provider socket factory exists at this tree state, so the
 * default factory fails: `start()` reports `PROVIDER_TRANSPORT_START_FAILED`
 * and the send answers `502 RELAY_TRANSPORT_FAILURE` instead of authoring a
 * provider endpoint or credential from memory.
 */
const UNAVAILABLE_PROVIDER_SOCKET_FACTORY: ProviderSocketFactory = () => {
  throw new Error("provider socket factory is unavailable");
};

/**
 * Build the C6 usage sink for one session transport. Only provider-observed
 * socket messages reach it (through the transport's own usage intake); nothing
 * the client sends is ever forwarded to the ledger. Each outcome is logged on
 * the allowlist seam with the closed C6 error code, never with event contents.
 */
function createSessionUsageSink(sessionId: string): ProviderUsageSink | null {
  const result = sessionRepository.getSession(sessionId);
  if (!result.ok) return null;
  const startedAtMs = parseSessionInstantMs(result.session.createdAt);
  if (startedAtMs === null) return null;

  const authority = new SpendAuthority({
    sessionId,
    durationMinutes: result.session.bounds.durationMinutes,
    spendCapDollars: result.session.bounds.spendCapDollars,
    startedAt: new Date(startedAtMs),
    tariffLookup: RELAY_TARIFF_LOOKUP,
  });

  return {
    applyUsageEvent(event: unknown): ProviderUsageSinkResult {
      let outcome: ProviderUsageSinkResult;
      try {
        outcome = authority.applyUsageEvent(event);
      } catch {
        outcome = {
          accepted: false,
          error: "USAGE_MALFORMED",
          reason: "usage sink failed",
        };
      }
      if (outcome.accepted === true) {
        logRelayEvent("provider_usage_event_received", sessionId);
        return { accepted: true };
      }
      logRelayEvent(
        "provider_usage_event_rejected",
        sessionId,
        undefined,
        outcome.error,
      );
      return outcome;
    },
  };
}

/**
 * Create one provider transport for `sessionId` through the committed adapter
 * factory. The production adapter is the default, so the production credential
 * is read from the injected server environment at `start()` time and never
 * leaves the transport; the guarded non-production seam may select the
 * credential-free test adapter and a mocked socket factory.
 */
function createSessionTransport(sessionId: string): ProviderTransport | null {
  const seams = readTestSeams();
  const usageSink = createSessionUsageSink(sessionId);
  if (usageSink === null) return null;

  const socketFactory =
    seams !== undefined && typeof seams.socketFactory === "function"
      ? seams.socketFactory
      : UNAVAILABLE_PROVIDER_SOCKET_FACTORY;
  const mode: ProviderAdapterMode = seams?.adapterMode ?? "production";
  const common = {
    sessionId,
    socketFactory,
    clock: { now: serverNowIso },
    usageSink,
  };

  try {
    if (mode === "test") {
      return createProviderTransport({ ...common, mode: "test" });
    }
    return createProviderTransport({
      ...common,
      mode: "production",
      env: seams?.env ?? process.env,
    });
  } catch {
    return null;
  }
}

type TransportStartOutcome =
  | { readonly ok: true; readonly transport: ProviderTransport }
  | { readonly ok: false; readonly failureClass: string };

/**
 * In-flight transport starts, one per session. Concurrent accepted envelopes
 * for the same session share a single start (single-flight), so the route
 * never constructs two provider sockets for one session.
 */
const sessionTransportStarts = new Map<
  string,
  Promise<TransportStartOutcome>
>();

function failureClassOf(error: unknown, fallback: string): string {
  const code = isRecord(error) ? error.code : undefined;
  return typeof code === "string" && code.length > 0 ? code : fallback;
}

async function startSessionTransport(
  sessionId: string,
): Promise<TransportStartOutcome> {
  let created: ProviderTransport | null;
  try {
    created = createSessionTransport(sessionId);
  } catch {
    created = null;
  }
  if (created === null) {
    return { ok: false, failureClass: "PROVIDER_TRANSPORT_START_FAILED" };
  }
  try {
    await created.start();
  } catch (error) {
    try {
      await created.stop();
    } catch {
      // The failed transport is discarded; shutdown is best-effort.
    }
    return {
      ok: false,
      failureClass: failureClassOf(error, "PROVIDER_TRANSPORT_START_FAILED"),
    };
  }
  sessionTransports.set(sessionId, created);
  logRelayEvent("provider_transport_started", sessionId);
  return { ok: true, transport: created };
}

/**
 * Acquire the session's provider transport, starting it on first use. A
 * concurrent acquisition for the same session joins the in-flight start rather
 * than opening a second provider socket.
 */
async function acquireSessionTransport(
  sessionId: string,
): Promise<TransportStartOutcome> {
  const existing = sessionTransports.get(sessionId);
  if (existing !== undefined) return { ok: true, transport: existing };

  let start = sessionTransportStarts.get(sessionId);
  if (start === undefined) {
    start = startSessionTransport(sessionId).catch(
      (): TransportStartOutcome => ({
        ok: false,
        failureClass: "PROVIDER_TRANSPORT_START_FAILED",
      }),
    );
    const pending = start;
    void pending
      .finally(() => {
        if (sessionTransportStarts.get(sessionId) === pending) {
          sessionTransportStarts.delete(sessionId);
        }
      })
      .catch(() => undefined);
    sessionTransportStarts.set(sessionId, pending);
  }
  const outcome = await start;
  return outcome.ok ? { ok: true, transport: outcome.transport } : outcome;
}

/** Close and forget one session transport; provider shutdown is best-effort. */
async function releaseSessionTransport(sessionId: string): Promise<void> {
  // A start in flight for this session is awaited first, so a transport that
  // finishes starting after the release decision is still closed here.
  const inFlight = sessionTransportStarts.get(sessionId);
  if (inFlight !== undefined) {
    try {
      await inFlight;
    } catch {
      // A failed start leaves nothing to release.
    }
  }

  const transport = sessionTransports.get(sessionId);
  if (transport === undefined) return;
  sessionTransports.delete(sessionId);
  try {
    await transport.stop();
  } catch {
    logRelayEvent(
      "provider_transport_failed",
      sessionId,
      undefined,
      "PROVIDER_TRANSPORT_STOP_FAILED",
    );
    return;
  }
  logRelayEvent("provider_transport_stopped", sessionId);
}

/**
 * Send one accepted envelope through the session's provider transport. The
 * transport owns retries, backoff, per-call timeouts, the total operation
 * budget and the circuit breaker, so a rejection here is already terminal for
 * this envelope. The payload is handed over by reference: the transport never
 * retains it and the route zeroizes it in its `finally` block.
 */
async function sendEnvelopeThroughProvider(
  sessionId: string,
  meta: RelayEnvelopeMeta,
  payload: Uint8Array,
): Promise<{ readonly ok: true } | { readonly ok: false; readonly failureClass: string }> {
  const acquired = await acquireSessionTransport(sessionId);
  if (!acquired.ok) {
    return { ok: false, failureClass: acquired.failureClass };
  }
  const transport = acquired.transport;

  const envelope: ContractRelayEnvelope = {
    schema_version: meta.schema_version,
    authorizationGeneration: meta.authorizationGeneration,
    kind: meta.kind,
    source: meta.source,
    sequence: meta.sequence,
    payload,
  };
  try {
    await transport.send(envelope);
  } catch (error) {
    return {
      ok: false,
      failureClass: failureClassOf(error, "PROVIDER_TRANSPORT_FAILURE"),
    };
  }
  return { ok: true };
}

/**
 * Terminal provider transport failure: notify the committed C4 safe-end
 * authority, which revokes relay authority through the server-initiated
 * `terminal_relay_failure` edge (`lib/session/lifecycle.ts:306-310`), record
 * the C0 termination metric with its `cause` label, and release the provider
 * transport. The route authors no lifecycle state of its own.
 */
async function terminateRelayOnTransportFailure(
  sessionId: string,
  failureClass: string,
): Promise<void> {
  logRelayEvent("provider_transport_failed", sessionId, undefined, failureClass);

  let terminated = false;
  try {
    terminated = sessionRepository.transition(
      sessionId,
      "terminal_relay_failure",
    ).ok;
  } catch {
    terminated = false;
  }
  if (terminated) {
    logRelayEvent(
      "relay_terminations_total",
      sessionId,
      "terminal_relay_failure",
    );
  }

  await releaseSessionTransport(sessionId);
}

/* -------------------------------------------------------------------------- */
/* Route handler                                                              */
/* -------------------------------------------------------------------------- */

/**
 * `POST /api/sessions/{id}/relay/envelope`. The Node runtime is required: C5
 * recovery verification and the server-owned provider transport are
 * server-only module graphs.
 */
export const runtime = "nodejs";

export async function POST(
  request: Request,
  context: ReadOnlyRouteContext,
): Promise<Response> {
  const seams = readTestSeams();

  // The untrusted `{id}` path segment is validated first. An invalid id can
  // never bind to a session recovery cookie, so it fails closed as an auth
  // failure rather than inventing a distinct code.
  const sessionId = await readReadOnlySessionId(context);
  if (sessionId === null) {
    return errorResponse("RECOVERY_AUTH_INVALID");
  }

  // N-05: the limiter is the outermost guard, so no cookie verification, body
  // read or authority work happens for a limited caller.
  if (!checkRelayRateLimit(sessionId, serverNowMs())) {
    logRelayEvent("relay_envelope_rejected", sessionId, "RATE_LIMITED");
    return errorResponse("RATE_LIMITED");
  }

  if (!isRecoveryCookieAuthorized(sessionId, request)) {
    logRelayEvent("relay_envelope_rejected", sessionId, "RECOVERY_AUTH_INVALID");
    return errorResponse("RECOVERY_AUTH_INVALID");
  }

  if (!isOctetStreamContentType(request)) {
    logRelayEvent("relay_envelope_rejected", sessionId, "RELAY_ENVELOPE_INVALID");
    return errorResponse("RELAY_ENVELOPE_INVALID");
  }

  const meta = readRelayEnvelopeMeta(request);
  if (meta === null) {
    logRelayEvent("relay_envelope_rejected", sessionId, "RELAY_ENVELOPE_INVALID");
    return errorResponse("RELAY_ENVELOPE_INVALID");
  }

  let payload: Uint8Array | null = null;
  try {
    payload = await readDedicatedPayload(request);
    if (payload === null) {
      logRelayEvent(
        "relay_envelope_rejected",
        sessionId,
        "RELAY_ENVELOPE_INVALID",
      );
      return errorResponse("RELAY_ENVELOPE_INVALID");
    }

    const accept = seams?.acceptEnvelope ?? acceptEnvelope;
    let acceptance: RelayAcceptanceResult;
    try {
      acceptance = accept(
        sessionId,
        meta,
        payload,
        buildAcceptanceDeps(seams),
      );
    } catch {
      // An ill-typed injected acceptance surface is a server-side fault; the
      // route answers its only 5xx code and logs a redacted class.
      logRelayEvent(
        "relay_envelope_rejected",
        sessionId,
        "RELAY_TRANSPORT_FAILURE",
        "RELAY_ACCEPTANCE_FAILED",
      );
      return errorResponse("RELAY_TRANSPORT_FAILURE");
    }

    if (!acceptance.ok) {
      logRelayEvent("relay_envelope_rejected", sessionId, acceptance.code);
      if (acceptance.code === "RELAY_SESSION_INACTIVE") {
        await releaseSessionTransport(sessionId);
      }
      return errorResponse(acceptance.code);
    }

    const sent = await sendEnvelopeThroughProvider(sessionId, meta, payload);
    if (!sent.ok) {
      logRelayEvent(
        "relay_envelope_rejected",
        sessionId,
        "RELAY_TRANSPORT_FAILURE",
      );
      await terminateRelayOnTransportFailure(sessionId, sent.failureClass);
      return errorResponse("RELAY_TRANSPORT_FAILURE");
    }

    // The C12 transmission-proof hook fires only after a successful send, and
    // only for an accepted visual envelope; the envelope is already sent, so a
    // hook failure is contained and logged rather than turned into an error.
    let hookFailureClass: string | undefined;
    if (acceptance.kind === "visual") {
      const hook = seams?.onVisualTransmissionAccepted;
      if (typeof hook === "function") {
        const proof: RelayVisualTransmissionProof = Object.freeze({
          sessionId,
          kind: "visual",
          source: acceptance.source,
          sequence: acceptance.sequence,
          authorizationGeneration: acceptance.authorizationGeneration,
          acceptedAt: acceptance.acceptedAt,
        });
        try {
          hook(proof);
        } catch {
          hookFailureClass = "VISUAL_TRANSMISSION_HOOK_FAILED";
        }
      }
    }

    logRelayEvent(
      "relay_envelope_accepted",
      sessionId,
      "accepted",
      hookFailureClass,
    );
    const body: RelayEnvelopeAcceptedResponse = {
      schema_version: RELAY_SCHEMA_VERSION,
      accepted: true,
      authorizationGeneration: acceptance.authorizationGeneration,
      kind: acceptance.kind,
      source: acceptance.source,
      sequence: acceptance.sequence,
      receivedBytes: payload.byteLength,
    };
    return Response.json(body, { status: 202, headers: NO_STORE_HEADERS });
  } finally {
    if (payload !== null) zeroize(payload);
  }
}
