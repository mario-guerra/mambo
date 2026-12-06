import { NextRequest, NextResponse } from "next/server";
import { config, estimateRealtimeConnectionReservationUsd } from "@/src/config";
import { AGENT_INSTRUCTIONS } from "@/src/contracts";
import { sessionMintRequestSchema } from "@/src/schemas";
import { createSession, capabilityMatches, sessionExists, reserveRealtimeConnection, releaseRealtimeConnection, deleteSession } from "@/src/store";
import { sessionCloseRequestSchema } from "@/src/schemas";

const MINT_URL = `https://${config.providerApiHost}/v1/realtime/client_secrets`;

/** Browser-side WebRTC SDP exchange endpoint on the same provider host. */
const SDP_URL = `https://${config.providerApiHost}/v1/realtime/calls`;

/**
 * GA session payload for POST /v1/realtime/client_secrets, verified live
 * on 2026-12-04 (see docs/mambo-10-04 ticket, fact 3): voice, transcription
 * and turn detection live under `audio`; `truncation`, `instructions`, and
 * `max_output_tokens` stay at the session top level. Voice `marin` with
 * `speed: 1.15` and session instructions verified live on 2026-12-06
 * (mint 200, all three echoed back).
 */
function sessionConfig(model: string) {
  return {
    type: "realtime" as const,
    model,
    instructions: AGENT_INSTRUCTIONS,
    audio: {
      input: {
        transcription: { model: config.asrModel },
        turn_detection: { type: "server_vad" },
      },
      output: { voice: "marin", speed: 1.15 },
    },
    truncation: { type: "retention_ratio", retention_ratio: config.contextTruncationRetentionRatio },
    max_output_tokens: config.perResponseOutputTokenCap,
  };
}

function mint(apiKey: string, model: string): Promise<Response> {
  return fetch(MINT_URL, {
    method: "POST",
    headers: { Authorization: `Bearer ${apiKey}`, "Content-Type": "application/json" },
    body: JSON.stringify({ session: sessionConfig(model) }),
  });
}

/**
 * Logs a mint failure server-side with only the provider status and the
 * documented error classification fields. Never the API key, never any
 * credential, never request or response bodies wholesale.
 */
async function logMintFailure(attempt: "primary" | "fallback", response: Response): Promise<void> {
  let code: unknown;
  let param: unknown;
  let type: unknown;
  try {
    const body = (await response.json()) as { error?: { code?: unknown; param?: unknown; type?: unknown } };
    code = body.error?.code;
    param = body.error?.param;
    type = body.error?.type;
  } catch {
    // Non-JSON provider body: the status alone is still diagnosable.
  }
  console.error(
    `realtime mint failed (${attempt}): status=${response.status} code=${String(code)} param=${String(param)} type=${String(type)}`,
  );
}

const configurationError = () =>
  NextResponse.json(
    { error: { code: "configuration", message: "OpenAI is not configured", retryable: false } },
    { status: 503 },
  );

const unavailableError = () =>
  NextResponse.json(
    { error: { code: "realtime_unavailable", message: "Could not start realtime session", retryable: true } },
    { status: 502 },
  );

const unauthorizedError = () =>
  NextResponse.json(
    { error: { code: "unauthorized", message: "Unknown session or capability", retryable: false } },
    { status: 401 },
  );

const cutoffError = () =>
  NextResponse.json(
    { error: { code: "spend_cutoff", message: "Session has reached its spend cutoff; no new connection is admitted", retryable: false } },
    { status: 409 },
  );

/**
 * Mints a server-only Realtime ephemeral credential via the documented
 * POST /v1/realtime/client_secrets endpoint and returns only the
 * browser-safe credential and metadata the client needs to establish
 * WebRTC. OPENAI_API_KEY never leaves this route.
 *
 * With no request body (or an empty body), mints for a brand-new session:
 * a new in-memory session and unguessable capability are created. With a
 * `{sessionId, capability}` body (an explicit reconnect), the capability
 * must match the existing active session exactly; only a fresh ephemeral
 * credential is minted -- the session, its capability, and its retained
 * evidence/usage state are preserved, and the prior credential is never
 * reused. Every mint (initial or reconnect) reserves one Realtime
 * connection operation against the session's spend admission bounds
 * (4.50 USD accounted-cost cutoff / 5.00 USD reservation ceiling); a mint
 * that would breach either bound is rejected before any provider call.
 *
 * Failure taxonomy: provider 4xx is an operator configuration problem
 * (503, non-retryable, no fallback attempt); an explicit provider
 * 500-599 earns exactly one fallback mint with the approved mini model,
 * and any remaining failure — fallback miss, odd status, network error,
 * malformed credential — is a retryable realtime_unavailable (502).
 */
export async function POST(request: NextRequest) {
  const apiKey = process.env.OPENAI_API_KEY;
  if (!apiKey) return configurationError();

  let reconnect: { sessionId: string; capability: string } | undefined;
  try {
    const raw = await request.text();
    if (raw.length > 0) {
      const parsed = sessionMintRequestSchema.safeParse(JSON.parse(raw));
      if (!parsed.success) return unauthorizedError();
      reconnect = parsed.data;
    }
  } catch {
    return unauthorizedError();
  }

  let sessionId: string;
  let capability: string;
  if (reconnect) {
    if (!sessionExists(reconnect.sessionId) || !capabilityMatches(reconnect.sessionId, reconnect.capability)) {
      return unauthorizedError();
    }
    sessionId = reconnect.sessionId;
    capability = reconnect.capability;
  } else {
    const created = createSession();
    sessionId = created.sessionId;
    capability = created.capability;
  }

  const reservation = reserveRealtimeConnection(sessionId, estimateRealtimeConnectionReservationUsd());
  if (!reservation.admitted) return cutoffError();

  try {
    let response = await mint(apiKey, config.realtimeModel);
    let mintedModel = config.realtimeModel;

    if (!response.ok) {
      await logMintFailure("primary", response);
      if (response.status >= 400 && response.status < 500) {
        // Bad key, bad payload, bad account: retrying cannot help. The
        // operation never reached a billable provider call: release.
        releaseRealtimeConnection(sessionId);
        return configurationError();
      }
      if (response.status < 500 || response.status > 599) {
        // Not provider unavailability: no fallback eligibility.
        releaseRealtimeConnection(sessionId);
        return unavailableError();
      }
      // Approved fallback: only on an explicit provider 5xx does the
      // server retry the mint with the documented mini fallback model,
      // using the same GA payload. The browser never sees this choice.
      response = await mint(apiKey, config.realtimeModelFallback);
      mintedModel = config.realtimeModelFallback;
      if (!response.ok) {
        await logMintFailure("fallback", response);
        releaseRealtimeConnection(sessionId);
        return unavailableError();
      }
    }

    // Documented shape: a short-lived top-level `value` (see
    // docs/verified-openai-integration.md). An undocumented nested
    // `client_secret.value` fallback was previously accepted; that silently
    // widened the trusted credential surface and is rejected outright.
    const provider = (await response.json()) as { value?: unknown; expires_at?: number };
    const credential = typeof provider.value === "string" && provider.value.length > 0 ? provider.value : undefined;
    if (!credential) {
      releaseRealtimeConnection(sessionId);
      return unavailableError();
    }

    return NextResponse.json({
      sessionId,
      capability,
      // The reserved operation identity for this Realtime connection. The
      // browser must include it as `operationId` on every usage submission
      // produced by this connection, so `applyUsage` can settle (release)
      // the matching reservation as real usage is confirmed.
      connectionId: reservation.operationId,
      credential,
      model: mintedModel,
      asrModel: config.asrModel,
      // The provider endpoint the browser must POST its WebRTC offer to;
      // region-pinned keys mint credentials only their regional host accepts.
      sdpUrl: SDP_URL,
      frameSamplingIntervalSeconds: config.frameSamplingIntervalSeconds,
      expiresAt: provider.expires_at,
    });
  } catch {
    // Network rejection or other transport failure: the connection never
    // produced billable usage either; release and let the caller retry.
    releaseRealtimeConnection(sessionId);
    return unavailableError();
  }
}

/**
 * Start New Session: clears all retained in-memory state (evidence, usage,
 * reservations, evaluation state) for one authenticated session and returns
 * the application to a clean Landing state within the same server process.
 */
export async function DELETE(request: NextRequest) {
  let body: unknown;
  try {
    body = JSON.parse(await request.text());
  } catch {
    return unauthorizedError();
  }
  const parsed = sessionCloseRequestSchema.safeParse(body);
  if (!parsed.success) return unauthorizedError();
  if (!sessionExists(parsed.data.sessionId) || !capabilityMatches(parsed.data.sessionId, parsed.data.capability)) {
    return unauthorizedError();
  }
  deleteSession(parsed.data.sessionId);
  return NextResponse.json({ cleared: true });
}
