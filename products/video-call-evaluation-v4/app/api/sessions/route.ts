/**
 * MAMBO-4752-08-CREATE — Session creation API surface (component C7 create).
 *
 * `POST /api/sessions` accepts one strict `session.v1` `CreateSessionRequest`
 * (`lib/contracts/index.ts:57-64`), requires a fresh permitted readiness
 * decision for the selected duration plus the fixed five-minute settlement
 * grace, admits the session through C4, asks C6 for the exact selected-dollar
 * reservation/limit view, issues the first C5 capability, sets the C5
 * recovery cookie, and returns `201 Created` with a redacted
 * `CreateSessionResponse` (`lib/contracts/index.ts:66-75`).
 *
 * Authority. Readiness is never re-evaluated here: the route invokes the C2
 * verifier (`lib/readiness/evaluateReadiness.ts:643`) with the selected
 * window and treats the decision's `capturePermitted` as opaque truth
 * (INV-01). Session state comes from `SessionRepository.createSession`
 * (`lib/session/repository.ts:157`); the spend reservation and participant-
 * facing dollars come from `SpendAuthority.deriveLimits`
 * (`lib/spend/authority.ts:519`) with no arithmetic in this route; capability
 * issuance comes from `CapabilityChain.issueInitial`
 * (`lib/capability/chain.ts:283`); recovery-cookie minting comes from
 * `RecoveryAuthority.issueCookie` (`lib/capability/recovery.ts:290`).
 *
 * Redaction. Responses are assembled field-by-field from the explicit
 * `CreateSessionResponse`, `LimitView` and `ReadinessDecision` allowlists and
 * never spread authority results. The first capability appears only in the
 * JSON body; the recovery cookie value appears only in `Set-Cookie`; topic
 * text, capability values, cookie values and secrets are never logged, placed
 * in a URL, or copied into an error body. C11's allowlist logger interface is
 * not present at this tree state, so no logging path is added
 * (`lib/contracts/index.ts:279-344` carries only the C0 no-op seam).
 *
 * Rate limiting (N-05). A route-local fixed-window limiter admits 6 creates
 * per client per minute against the injected server clock and key resolver.
 * The default resolver uses only the server-owned socket peer; a missing
 * deterministic key falls closed to the socket peer and, when that is also
 * absent, into one shared bucket. Client-controlled headers, including
 * `X-Forwarded-For`, are never read. The live-key map is bounded and expired
 * buckets are swept on access.
 */

import { randomUUID } from "node:crypto";

import type {
  CreateSessionRequest,
  CreateSessionResponse,
  ErrorCode,
  LimitView,
  ReadinessDecision,
  ReadinessReason,
} from "../../../lib/contracts";
import { CapabilityChain } from "../../../lib/capability/chain";
import {
  RecoveryAuthority,
  type RateLimiter,
} from "../../../lib/capability/recovery";
import { PROVIDER_FACT_RECORD } from "../../../lib/provider-facts";
import {
  evaluateReadiness,
  SETTLEMENT_GRACE_MINUTES,
} from "../../../lib/readiness/evaluateReadiness";
import type {
  ReadinessVerificationDecision,
  ReadinessVerificationInput,
  ReadinessWindow,
  ServerInstant,
} from "../../../lib/readiness/evaluateReadiness";
import { SessionRepository } from "../../../lib/session/repository";
import { SpendAuthority, type TariffLookup } from "../../../lib/spend/authority";

/** N-04 request cap: JSON bodies are at most 32 KiB. */
const MAX_BODY_BYTES = 32_768;

/** N-05 session-create limit: 6 creates per client per fixed minute. */
const RATE_LIMIT_MAX_REQUESTS = 6;

/** N-05 recovery limit used to construct the shared recovery authority. */
const RECOVERY_RATE_LIMIT_MAX_ATTEMPTS = 10;

/** Fixed window length in milliseconds. */
const RATE_LIMIT_WINDOW_MS = 60_000;

/**
 * Process-local bound on live rate-limit keys. When this many live client
 * keys are tracked, an unseen key fails closed instead of growing the map.
 */
const RATE_LIMIT_MAX_LIVE_KEYS = 1_000;

/** Key used for callers whose socket peer is unavailable: one fail-closed bucket. */
const UNIDENTIFIED_SOCKET_PEER_KEY = "socket-peer:unidentified";

/** Responses carry a first capability or typed error and must never be cached. */
const NO_STORE_HEADERS = { "cache-control": "no-store" } as const;

/**
 * Typed route error surface. `MALFORMED_INPUT`, `READINESS_BLOCKED` and
 * `RATE_LIMITED` are committed shared codes (`lib/contracts/index.ts:249`,
 * `:276-277`); the shared taxonomy carries no verifier- or authority-
 * infrastructure codes, so distinct route-local 500 codes are added rather
 * than reusing a client-facing code. The shared contracts module carries no
 * HTTP-status mapping, so the deterministic mapping below is route-local.
 */
type CreateRouteErrorCode =
  | Extract<
      ErrorCode,
      "MALFORMED_INPUT" | "READINESS_BLOCKED" | "RATE_LIMITED"
    >
  | "READINESS_VERIFIER_FAILED"
  | "SESSION_CREATE_FAILED"
  | "SPEND_RESERVATION_FAILED"
  | "CAPABILITY_ISSUE_FAILED"
  | "RECOVERY_COOKIE_FAILED";

type CreateRouteErrorStatus = 400 | 409 | 429 | 500;

type CreateRouteErrorEnvelope = {
  readonly error: { readonly code: CreateRouteErrorCode };
};

const ERROR_STATUS_BY_CODE: Readonly<
  Record<CreateRouteErrorCode, CreateRouteErrorStatus>
> = Object.freeze({
  MALFORMED_INPUT: 400,
  READINESS_BLOCKED: 409,
  RATE_LIMITED: 429,
  READINESS_VERIFIER_FAILED: 500,
  SESSION_CREATE_FAILED: 500,
  SPEND_RESERVATION_FAILED: 500,
  CAPABILITY_ISSUE_FAILED: 500,
  RECOVERY_COOKIE_FAILED: 500,
});

type UnknownRecord = Record<string, unknown>;

type FixedWindowBucket = {
  readonly windowIndex: number;
  count: number;
};

/**
 * Route-local test-injection seam: a guarded `globalThis` hook available only
 * outside production. Tests drive the server clock and client-key resolver
 * deterministically without exporting anything beyond Next.js's permitted
 * route-module exports (`runtime`, `POST`).
 */
type CreateRouteTestSeams = {
  readonly nowMs?: () => unknown;
  readonly resolveClientKey?: (request: Request) => unknown;
};

const TEST_SEAMS_GLOBAL_KEY = "__MAMBO_4752_CREATE_SESSION_TEST_SEAMS__";

function readTestSeams(): CreateRouteTestSeams | undefined {
  if (process.env.NODE_ENV === "production") return undefined;
  const candidate = (globalThis as UnknownRecord)[TEST_SEAMS_GLOBAL_KEY];
  if (typeof candidate !== "object" || candidate === null) return undefined;
  return candidate as CreateRouteTestSeams;
}

/**
 * Route-local server clock seam: the single time source for the limiter
 * window, readiness verification, session expiry, capability and recovery
 * cookie lifetime. The guarded test hook may pin it; production always reads
 * the process clock. No client-supplied time is ever read.
 */
function serverNowMs(): number {
  const seams = readTestSeams();
  if (seams !== undefined && typeof seams.nowMs === "function") {
    try {
      const value = seams.nowMs();
      if (
        typeof value === "number" &&
        Number.isFinite(value) &&
        Number.isFinite(new Date(value).getTime())
      ) {
        return value;
      }
    } catch {
      // A broken test seam falls back to the real process clock.
    }
  }
  return Date.now();
}

function serverNowIso(): string {
  return new Date(serverNowMs()).toISOString();
}

/**
 * Server-owned request signals. A hosting runtime may attach the socket peer
 * address to the request; that is the only connection identity this route
 * trusts by default.
 */
type RequestWithServerPeer = Request & { readonly ip?: unknown };

/**
 * Route-local N-05 client-key resolver. An injected resolver may supply a
 * deterministic key; when it returns no deterministic key (or throws) the
 * resolver falls closed to the server-owned socket peer, and when that is
 * absent to one shared fail-closed bucket. Client-controlled headers,
 * including `X-Forwarded-For`, are never read.
 */
function resolveClientKey(request: Request): string {
  const seams = readTestSeams();
  if (seams !== undefined && typeof seams.resolveClientKey === "function") {
    let resolved: unknown;
    try {
      resolved = seams.resolveClientKey(request);
    } catch {
      resolved = undefined;
    }
    if (typeof resolved === "string") {
      const trimmed = resolved.trim();
      if (trimmed.length > 0) return `resolved:${trimmed}`;
    }
  }

  const peer: unknown = (request as RequestWithServerPeer).ip;
  if (typeof peer === "string") {
    const trimmed = peer.trim();
    if (trimmed.length > 0) return `socket-peer:${trimmed}`;
  }
  return UNIDENTIFIED_SOCKET_PEER_KEY;
}

/**
 * Process-local fixed-window buckets. Each map lives exactly as long as the
 * server module instance and never leaves process memory.
 */
const createRateLimitBuckets = new Map<string, FixedWindowBucket>();
const recoveryRateLimitBuckets = new Map<string, FixedWindowBucket>();

/**
 * Sweep every bucket whose fixed window has ended. Called on each access and
 * therefore before any write, so expired entries never block new keys and
 * never accumulate.
 */
function sweepExpiredBuckets(
  buckets: Map<string, FixedWindowBucket>,
  currentWindowIndex: number,
): void {
  for (const [key, bucket] of buckets) {
    if (bucket.windowIndex !== currentWindowIndex) {
      buckets.delete(key);
    }
  }
}

/**
 * Admit (`true`) or reject (`false`) one request for `clientKey` at server
 * instant `nowMs`. Windows are aligned fixed one-minute windows; the
 * `(limit + 1)`th request in a window is rejected. When the live-key
 * cardinality bound is reached, an unseen key fails closed rather than
 * bypassing the limiter or growing the map without bound.
 */
function checkFixedWindow(
  buckets: Map<string, FixedWindowBucket>,
  clientKey: string,
  limit: number,
  nowMs: number,
): boolean {
  const windowIndex = Math.floor(nowMs / RATE_LIMIT_WINDOW_MS);
  sweepExpiredBuckets(buckets, windowIndex);

  const bucket = buckets.get(clientKey);
  if (bucket !== undefined) {
    if (bucket.count >= limit) return false;
    bucket.count += 1;
    return true;
  }

  if (buckets.size >= RATE_LIMIT_MAX_LIVE_KEYS) return false;
  buckets.set(clientKey, { windowIndex, count: 1 });
  return true;
}

function checkCreateRateLimit(clientKey: string, nowMs: number): boolean {
  return checkFixedWindow(
    createRateLimitBuckets,
    clientKey,
    RATE_LIMIT_MAX_REQUESTS,
    nowMs,
  );
}

const recoveryRateLimiter: RateLimiter = Object.freeze({
  admit(sessionId: string): boolean {
    return checkFixedWindow(
      recoveryRateLimitBuckets,
      sessionId,
      RECOVERY_RATE_LIMIT_MAX_ATTEMPTS,
      serverNowMs(),
    );
  },
});

const UTF8_DECODER = new TextDecoder("utf-8", { fatal: true });

function isRecord(value: unknown): value is UnknownRecord {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

function isString(value: unknown): value is string {
  return typeof value === "string";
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

const CREATE_SESSION_REQUEST_KEYS: ReadonlySet<string> = new Set([
  "schema_version",
  "durationMinutes",
  "spendCapDollars",
  "presetId",
  "topic",
  "sourceSelection",
]);

const SOURCE_SELECTION_KEYS: ReadonlySet<string> = new Set([
  "camera",
  "screen",
]);

/**
 * Strict `session.v1` `CreateSessionRequest` validation
 * (`lib/contracts/index.ts:57-64`): the committed field set with no unknown
 * keys, closed duration and dollar-cap sets, a non-empty topic string, an
 * optional non-empty preset id, and a strict boolean `camera`/`screen`
 * source selection. Any other shape is malformed.
 */
function readCreateSessionRequest(body: unknown): CreateSessionRequest | null {
  if (!isRecord(body)) return null;

  for (const key of Object.keys(body)) {
    if (!CREATE_SESSION_REQUEST_KEYS.has(key)) return null;
  }
  if (
    !Object.hasOwn(body, "schema_version") ||
    !Object.hasOwn(body, "durationMinutes") ||
    !Object.hasOwn(body, "spendCapDollars") ||
    !Object.hasOwn(body, "topic") ||
    !Object.hasOwn(body, "sourceSelection")
  ) {
    return null;
  }

  const {
    schema_version: schemaVersion,
    durationMinutes,
    spendCapDollars,
    presetId,
    topic,
    sourceSelection,
  } = body;

  if (schemaVersion !== "session.v1") return null;
  if (durationMinutes !== 5 && durationMinutes !== 10 && durationMinutes !== 15) {
    return null;
  }
  if (
    spendCapDollars !== 1 &&
    spendCapDollars !== 2 &&
    spendCapDollars !== 3 &&
    spendCapDollars !== 4 &&
    spendCapDollars !== 5
  ) {
    return null;
  }
  if (typeof topic !== "string" || topic.trim().length === 0) return null;
  if (
    presetId !== undefined &&
    (typeof presetId !== "string" || presetId.trim().length === 0)
  ) {
    return null;
  }

  if (!isRecord(sourceSelection)) return null;
  const selectionKeys = Object.keys(sourceSelection);
  if (
    selectionKeys.length !== SOURCE_SELECTION_KEYS.size ||
    !Object.hasOwn(sourceSelection, "camera") ||
    !Object.hasOwn(sourceSelection, "screen")
  ) {
    return null;
  }
  const { camera, screen } = sourceSelection;
  if (typeof camera !== "boolean" || typeof screen !== "boolean") return null;

  const request: CreateSessionRequest = {
    schema_version: schemaVersion,
    durationMinutes,
    spendCapDollars,
    topic,
    sourceSelection: { camera, screen },
  };
  return presetId === undefined ? request : { ...request, presetId };
}

/**
 * Parse the request per the `session.v1` contract: JSON content type, body
 * within the byte cap, UTF-8 JSON object, strict field set. Returns `null` for
 * every malformed input so the caller can answer `400 MALFORMED_INPUT` before
 * any readiness, session, or spend authority work.
 */
async function parseCreateSessionRequest(
  request: Request,
): Promise<CreateSessionRequest | null> {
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

  return readCreateSessionRequest(parsedBody);
}

/**
 * Route-local, non-exported seam: the server-owned C2 verification input.
 *
 * The deployment-owned inputs consumed by the verifier — signed attestation,
 * expected binding, trusted Ed25519 keys and the revocation lookup — are not
 * present in this repository state, so this seam hands C2 the committed
 * provider-fact registry with no attestation and no trusted key. C2 then
 * returns its own fail-closed `blocked` decision (`capturePermitted: false`);
 * neither this seam nor the route fabricates a `supported` decision or
 * evaluates a readiness predicate. A deployment that supplies an attestation
 * reads it here and nowhere else.
 */
const UNATTESTED_VERIFICATION_INPUT: ReadinessVerificationInput = {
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

function readinessWindow(
  durationMinutes: CreateSessionRequest["durationMinutes"],
): ReadinessWindow {
  return { durationMinutes, settlementGraceMinutes: SETTLEMENT_GRACE_MINUTES };
}

function readDecisionWindow(value: unknown): ReadinessWindow | null {
  if (!isRecord(value)) return null;
  const { durationMinutes, settlementGraceMinutes } = value;
  if (durationMinutes !== 5 && durationMinutes !== 10 && durationMinutes !== 15) {
    return null;
  }
  if (settlementGraceMinutes !== SETTLEMENT_GRACE_MINUTES) return null;
  return {
    durationMinutes,
    settlementGraceMinutes: SETTLEMENT_GRACE_MINUTES,
  };
}

function readDecisionBinding(value: unknown): ReadinessDecision["binding"] | null {
  if (!isRecord(value)) return null;
  const { org, project, model, transportContract } = value;
  if (
    !isString(org) ||
    !isString(project) ||
    !isString(model) ||
    !isString(transportContract)
  ) {
    return null;
  }
  return { org, project, model, transportContract };
}

/**
 * Validate that the verifier returned an actual decision. A non-decision
 * result (null, a scalar, an object missing required fields) is a verifier
 * infrastructure failure, never a silently fabricated decision. Extra fields
 * are ignored here and never copied: redaction is owned by the explicit
 * allowlist in `redactDecision`.
 */
function readVerificationDecision(
  value: unknown,
): ReadinessVerificationDecision | null {
  if (!isRecord(value)) return null;

  const {
    schema_version: schemaVersion,
    state,
    capturePermitted,
    reasonCodes,
    evaluatedAt,
    validUntil,
    window,
    binding,
    providerPosture,
    policyVersion,
  } = value;

  if (schemaVersion !== "readiness.v1") return null;
  if (state !== "supported" && state !== "blocked") return null;
  if (typeof capturePermitted !== "boolean") return null;
  if (!Array.isArray(reasonCodes) || !reasonCodes.every(isString)) return null;
  if (!isString(evaluatedAt) || !isString(validUntil)) return null;
  const decisionWindow = readDecisionWindow(window);
  if (decisionWindow === null) return null;
  const decisionBinding = readDecisionBinding(binding);
  if (decisionBinding === null) return null;
  if (!isRecord(providerPosture) || !isString(providerPosture.summary)) {
    return null;
  }
  if (!isString(policyVersion)) return null;

  return {
    schema_version: schemaVersion,
    state,
    capturePermitted,
    // C2 is the sole producer of reason codes and types them as
    // `ReadinessReason[]`; the structural check above rejects any non-string
    // array, so the closed vocabulary is not re-declared here.
    reasonCodes: [...reasonCodes] as ReadinessReason[],
    evaluatedAt,
    validUntil,
    window: decisionWindow,
    binding: decisionBinding,
    providerPosture: { summary: providerPosture.summary },
    policyVersion,
  };
}

/**
 * Build the response readiness decision from the explicit `ReadinessDecision`
 * allowlist. The verifier result is never spread, `capturePermitted` and
 * `state` are copied verbatim (never recomputed), and `decisionId` is an
 * opaque per-response identifier carrying no attestation material.
 */
function redactDecision(
  decision: ReadinessVerificationDecision,
): ReadinessDecision {
  return {
    schema_version: decision.schema_version,
    decisionId: randomUUID(),
    state: decision.state,
    capturePermitted: decision.capturePermitted,
    reasonCodes: [...decision.reasonCodes],
    evaluatedAt: decision.evaluatedAt,
    validUntil: decision.validUntil,
    window: {
      durationMinutes: decision.window.durationMinutes,
      settlementGraceMinutes: decision.window.settlementGraceMinutes,
    },
    binding: {
      org: decision.binding.org,
      project: decision.binding.project,
      model: decision.binding.model,
      transportContract: decision.binding.transportContract,
    },
    providerPosture: { summary: decision.providerPosture.summary },
    policyVersion: decision.policyVersion,
  };
}

/**
 * No usage exists at admission, so no tariff can be resolved while the
 * creation limit view is derived; any subsequent usage intake supplies its
 * own tariff lookup. C6 still owns the exact selected-dollar reservation.
 */
const ADMISSION_TARIFF_LOOKUP: TariffLookup = () => undefined;

/**
 * Derive the admission `LimitView` through committed C6. The route performs
 * no cent or dollar arithmetic: it hands C6 the selected `spendCapDollars`
 * and copies the authoritative limit fields field-by-field (never spreads
 * the internal `LimitState`, whose extra fields are not part of `LimitView`).
 */
function deriveAdmissionLimits(
  sessionId: string,
  request: CreateSessionRequest,
  startedAtMs: number,
): LimitView {
  const spendAuthority = new SpendAuthority({
    sessionId,
    durationMinutes: request.durationMinutes,
    spendCapDollars: request.spendCapDollars,
    startedAt: new Date(startedAtMs),
    tariffLookup: ADMISSION_TARIFF_LOOKUP,
  });
  const limits = spendAuthority.deriveLimits(new Date(startedAtMs));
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
 * Process-local authorities: one C4 session repository, one C5 capability
 * chain and the C5 recovery authority bound to both, all driven by the
 * injected server clock. They live exactly as long as the server module.
 */
const sessionRepository = new SessionRepository({
  now: serverNowIso,
});

const capabilityChain = new CapabilityChain({
  now: serverNowIso,
});

const recoveryAuthority = new RecoveryAuthority({
  chain: capabilityChain,
  authorityReader: (sessionId) => {
    const result = sessionRepository.getSession(sessionId);
    if (!result.ok) return null;
    const { phase } = result.session;
    return {
      phase,
      recoverable:
        phase !== "unsettled" && phase !== "expired" && phase !== "lost",
    };
  },
  rateLimiter: recoveryRateLimiter,
  clock: { now: serverNowIso },
});

function errorResponse(code: CreateRouteErrorCode): Response {
  const envelope: CreateRouteErrorEnvelope = { error: { code } };
  return Response.json(envelope, {
    status: ERROR_STATUS_BY_CODE[code],
    headers: NO_STORE_HEADERS,
  });
}

/**
 * `POST /api/sessions`. The Node runtime is required: C2 verifies attestation
 * signatures with `node:crypto` and C5 mints capability/recovery tokens with
 * `node:crypto`.
 */
export const runtime = "nodejs";

export async function POST(request: Request): Promise<Response> {
  const nowMs = serverNowMs();

  // N-05: the limiter is the outermost guard, so no unauthenticated work —
  // parsing, readiness, admission or reservation — happens for a limited
  // caller.
  if (!checkCreateRateLimit(resolveClientKey(request), nowMs)) {
    return errorResponse("RATE_LIMITED");
  }

  const createRequest = await parseCreateSessionRequest(request);
  if (createRequest === null) {
    return errorResponse("MALFORMED_INPUT");
  }

  const now: ServerInstant = new Date(nowMs).toISOString();
  let verifierResult: unknown;
  try {
    verifierResult = evaluateReadiness(
      UNATTESTED_VERIFICATION_INPUT,
      now,
      readinessWindow(createRequest.durationMinutes),
    );
  } catch {
    return errorResponse("READINESS_VERIFIER_FAILED");
  }

  const decision = readVerificationDecision(verifierResult);
  if (decision === null) {
    return errorResponse("READINESS_VERIFIER_FAILED");
  }
  if (
    decision.window.durationMinutes !== createRequest.durationMinutes ||
    decision.window.settlementGraceMinutes !== SETTLEMENT_GRACE_MINUTES
  ) {
    return errorResponse("READINESS_VERIFIER_FAILED");
  }

  // INV-01: capturePermitted is opaque truth; no predicate is recomputed.
  if (decision.capturePermitted !== true) {
    return errorResponse("READINESS_BLOCKED");
  }

  let sessionResult;
  try {
    sessionResult = sessionRepository.createSession({
      bounds: {
        durationMinutes: createRequest.durationMinutes,
        spendCapDollars: createRequest.spendCapDollars,
      },
    });
  } catch {
    return errorResponse("SESSION_CREATE_FAILED");
  }
  if (!sessionResult.ok || sessionResult.session.phase !== "admitted") {
    return errorResponse("SESSION_CREATE_FAILED");
  }
  const session = sessionResult.session;

  let limits: LimitView;
  try {
    limits = deriveAdmissionLimits(session.sessionId, createRequest, nowMs);
  } catch {
    return errorResponse("SPEND_RESERVATION_FAILED");
  }

  let capabilityResult;
  try {
    capabilityResult = capabilityChain.issueInitial(session.sessionId, {
      expiresAt: session.expiresAt,
    });
  } catch {
    return errorResponse("CAPABILITY_ISSUE_FAILED");
  }
  if (!capabilityResult.ok) {
    return errorResponse("CAPABILITY_ISSUE_FAILED");
  }

  let cookieResult;
  try {
    cookieResult = await recoveryAuthority.issueCookie(session.sessionId);
  } catch {
    return errorResponse("RECOVERY_COOKIE_FAILED");
  }
  if (!cookieResult.ok) {
    return errorResponse("RECOVERY_COOKIE_FAILED");
  }

  const body: CreateSessionResponse = {
    schema_version: "session.v1",
    sessionId: session.sessionId,
    phase: "admitted",
    bounds: {
      durationMinutes: session.bounds.durationMinutes,
      spendCapDollars: session.bounds.spendCapDollars,
    },
    capability: capabilityResult.capability,
    capabilityExpiresAt: capabilityResult.capabilityExpiresAt,
    readiness: redactDecision(decision),
    limits,
  };

  return Response.json(body, {
    status: 201,
    headers: {
      ...NO_STORE_HEADERS,
      "set-cookie": cookieResult.setCookie,
    },
  });
}
