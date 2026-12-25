/**
 * MAMBO-4752-04 — Readiness API surface (component C3).
 *
 * `POST /api/readiness/check` accepts exactly one strict `readiness.v1`
 * request body (`lib/contracts/index.ts:17-20`), invokes the C2 readiness
 * verifier and returns either a redacted `ReadinessDecision`
 * (`lib/contracts/index.ts:38-56`) or a typed error envelope.
 *
 * Authority. C2 owns every readiness predicate and the canonical
 * `capturePermitted` polarity (INV-01). This route never evaluates a
 * predicate, never derives `capturePermitted` from `state`, and never
 * fabricates a `supported` decision. A `blocked` decision is a successful
 * (200) readiness outcome, not an error. Failure to obtain a decision from
 * the verifier is a distinct `500 READINESS_VERIFIER_FAILED` and never reuses
 * `READINESS_BLOCKED` (`lib/contracts/index.ts:249`).
 *
 * Redaction. The response is assembled field-by-field from the explicit
 * allowlist of shared `ReadinessDecision` fields and never spreads the
 * verifier result, so attestation bodies, signatures, provider authority,
 * credentials or tokens cannot reach the client.
 *
 * Rate limiting (N-05). A process-local fixed-window limiter admits 30
 * checks per client per minute against the injected server clock. State is
 * bounded: expired buckets are swept on access and before any write, and once
 * the live-key cardinality bound is reached unseen client keys fail closed
 * with `429 RATE_LIMITED` rather than bypassing the limiter or growing the
 * map without bound. Client keys come only from the server-owned socket peer;
 * client-controlled headers, including `X-Forwarded-For`, are never read.
 */

import { randomUUID } from "node:crypto";

import type {
  ErrorCode,
  ReadinessDecision,
  ReadinessReason,
  ReadinessRequest,
} from "../../../../lib/contracts";
import { PROVIDER_FACT_RECORD } from "../../../../lib/provider-facts";
import {
  evaluateReadiness,
  SETTLEMENT_GRACE_MINUTES,
} from "../../../../lib/readiness/evaluateReadiness";
import type {
  ReadinessVerificationDecision,
  ReadinessVerificationInput,
  ReadinessWindow,
  ServerInstant,
} from "../../../../lib/readiness/evaluateReadiness";

/** N-04 request cap: JSON bodies are at most 32 KiB. */
const MAX_BODY_BYTES = 32_768;

/** N-05 readiness check limit: 30 checks per client per fixed minute. */
const RATE_LIMIT_MAX_CHECKS = 30;

/** Fixed window length in milliseconds. */
const RATE_LIMIT_WINDOW_MS = 60_000;

/**
 * Process-local bound on live rate-limit keys. When this many live client
 * keys are tracked, an unseen key fails closed instead of growing the map.
 */
const RATE_LIMIT_MAX_LIVE_KEYS = 1_000;

/** Key used for callers whose socket peer is unavailable: one fail-closed bucket. */
const UNIDENTIFIED_SOCKET_PEER_KEY = "socket-peer:unidentified";

/** Responses carry a per-request readiness decision and must never be cached. */
const NO_STORE_HEADERS = { "cache-control": "no-store" } as const;

/**
 * Typed route error surface. `MALFORMED_INPUT` and `RATE_LIMITED` are shared
 * (`lib/contracts/index.ts:276-277`); the shared taxonomy carries no
 * verifier-infrastructure code, so the distinct route-local
 * `READINESS_VERIFIER_FAILED` is added here rather than reusing
 * `READINESS_BLOCKED`.
 */
type ReadinessRouteErrorCode =
  | Extract<ErrorCode, "MALFORMED_INPUT" | "RATE_LIMITED">
  | "READINESS_VERIFIER_FAILED";

type ReadinessRouteErrorEnvelope = {
  readonly error: { readonly code: ReadinessRouteErrorCode };
};

type UnknownRecord = Record<string, unknown>;

type RateLimitBucket = {
  readonly windowIndex: number;
  count: number;
};

/**
 * Process-local N-05 rate-limit state: one fixed-window counter per resolved
 * client key. It is intentionally module-scoped so it lives exactly as long
 * as the server process and never leaves process memory.
 */
const rateLimitBuckets = new Map<string, RateLimitBucket>();

const UTF8_DECODER = new TextDecoder("utf-8", { fatal: true });

function isRecord(value: unknown): value is UnknownRecord {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

function isString(value: unknown): value is string {
  return typeof value === "string";
}

/**
 * Route-local server clock seam (non-exported): the single time source for
 * the limiter window and the verifier instant. Tests pin it by faking the
 * system clock; no client-supplied time is ever read.
 */
function serverNowMs(): number {
  return Date.now();
}

/**
 * Server-owned request signals. A hosting runtime may attach the socket peer
 * address to the request; that is the only connection identity this route
 * trusts.
 */
type RequestWithServerPeer = Request & { readonly ip?: unknown };

/**
 * Route-local N-05 client-key seam (non-exported): the socket peer by
 * default, failing closed to a single shared bucket when the runtime exposes
 * no peer address. Client-controlled headers — including `X-Forwarded-For` —
 * are never read, so a caller cannot pick its own rate-limit bucket.
 */
function resolveClientKey(request: Request): string {
  const peer: unknown = (request as RequestWithServerPeer).ip;
  if (typeof peer === "string") {
    const trimmed = peer.trim();
    if (trimmed.length > 0) {
      return `socket-peer:${trimmed}`;
    }
  }
  return UNIDENTIFIED_SOCKET_PEER_KEY;
}

/**
 * Sweep every bucket whose fixed window has ended. Called on each access and
 * therefore before any write, so expired entries never block new keys and
 * never accumulate.
 */
function sweepExpiredBuckets(currentWindowIndex: number): void {
  for (const [key, bucket] of rateLimitBuckets) {
    if (bucket.windowIndex !== currentWindowIndex) {
      rateLimitBuckets.delete(key);
    }
  }
}

/**
 * Admit (`true`) or reject (`false`) one readiness check for `clientKey` at
 * server instant `nowMs`. Windows are aligned fixed one-minute windows; the
 * 31st check in a window is rejected. When the live-key cardinality bound is
 * reached, an unseen key fails closed rather than bypassing the limiter or
 * growing the map without bound.
 */
function checkRateLimit(clientKey: string, nowMs: number): boolean {
  const windowIndex = Math.floor(nowMs / RATE_LIMIT_WINDOW_MS);
  sweepExpiredBuckets(windowIndex);

  const bucket = rateLimitBuckets.get(clientKey);
  if (bucket !== undefined) {
    if (bucket.count >= RATE_LIMIT_MAX_CHECKS) return false;
    bucket.count += 1;
    return true;
  }

  if (rateLimitBuckets.size >= RATE_LIMIT_MAX_LIVE_KEYS) return false;
  rateLimitBuckets.set(clientKey, { windowIndex, count: 1 });
  return true;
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

/**
 * Strict `readiness.v1` body validation: exactly `schema_version` and
 * `durationMinutes`, nothing else, with the closed duration set
 * (`lib/contracts/index.ts:17-20`). Any other shape is malformed.
 */
function readReadinessRequest(body: unknown): ReadinessRequest | null {
  if (!isRecord(body)) return null;

  const keys = Object.keys(body);
  if (keys.length !== 2) return null;
  if (
    !Object.hasOwn(body, "schema_version") ||
    !Object.hasOwn(body, "durationMinutes")
  ) {
    return null;
  }

  const { schema_version: schemaVersion, durationMinutes } = body;
  if (schemaVersion !== "readiness.v1") return null;
  if (durationMinutes !== 5 && durationMinutes !== 10 && durationMinutes !== 15) {
    return null;
  }

  return { schema_version: schemaVersion, durationMinutes };
}

/**
 * Parse the request per the `readiness.v1` contract: JSON content type, body
 * within the byte cap, UTF-8 JSON object, strict field set. Returns `null` for
 * every malformed input so the caller can answer `400 MALFORMED_INPUT` before
 * any verifier work.
 */
async function parseReadinessRequest(
  request: Request,
): Promise<ReadinessRequest | null> {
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

  return readReadinessRequest(parsedBody);
}

function readinessWindow(
  durationMinutes: ReadinessRequest["durationMinutes"],
): ReadinessWindow {
  return { durationMinutes, settlementGraceMinutes: SETTLEMENT_GRACE_MINUTES };
}

/**
 * Route-local, non-exported seam: the server-owned C2 verification input.
 *
 * C3 owns only the HTTP surface. The deployment-owned inputs consumed by the
 * verifier — signed attestation, expected binding, trusted Ed25519 keys and
 * the revocation lookup — are not present in this repository state, so this
 * seam hands C2 the committed provider-fact registry with no attestation and
 * no trusted key. C2 then returns its own fail-closed `blocked` decision
 * (`capturePermitted: false`); neither this seam nor the route fabricates a
 * `supported` decision or evaluates a predicate. A deployment that supplies an
 * attestation reads it here and nowhere else.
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
 * Build the redacted response from the explicit `ReadinessDecision`
 * allowlist. The verifier result is never spread, `capturePermitted` and
 * `state` are copied verbatim (never recomputed), and `decisionId` is an
 * opaque per-response identifier carrying no attestation material (C2 owns no
 * generated identifiers, `lib/readiness/evaluateReadiness.ts:80-87`).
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

function errorResponse(
  status: 400 | 429 | 500,
  code: ReadinessRouteErrorCode,
): Response {
  const envelope: ReadinessRouteErrorEnvelope = { error: { code } };
  return Response.json(envelope, { status, headers: NO_STORE_HEADERS });
}

/**
 * `POST /api/readiness/check`. The Node runtime is required: C2 verifies
 * attestation signatures with `node:crypto`.
 */
export const runtime = "nodejs";

export async function POST(request: Request): Promise<Response> {
  const nowMs = serverNowMs();

  // N-05: the limiter is the outermost guard, so no unauthenticated work —
  // parsing or verification — happens for a limited caller.
  if (!checkRateLimit(resolveClientKey(request), nowMs)) {
    return errorResponse(429, "RATE_LIMITED");
  }

  const readinessRequest = await parseReadinessRequest(request);
  if (readinessRequest === null) {
    return errorResponse(400, "MALFORMED_INPUT");
  }

  const now: ServerInstant = new Date(nowMs).toISOString();
  let verifierResult: unknown;
  try {
    verifierResult = evaluateReadiness(
      UNATTESTED_VERIFICATION_INPUT,
      now,
      readinessWindow(readinessRequest.durationMinutes),
    );
  } catch {
    return errorResponse(500, "READINESS_VERIFIER_FAILED");
  }

  const decision = readVerificationDecision(verifierResult);
  if (decision === null) {
    return errorResponse(500, "READINESS_VERIFIER_FAILED");
  }

  return Response.json(redactDecision(decision), {
    status: 200,
    headers: NO_STORE_HEADERS,
  });
}
