import { NextResponse } from "next/server";
import { config } from "@/src/config";
import { createSession } from "@/src/store";

const MINT_URL = "https://api.openai.com/v1/realtime/client_secrets";

/**
 * GA session payload for POST /v1/realtime/client_secrets, verified live
 * on 2026-12-04 (see docs/mambo-10-04 ticket, fact 3): voice, transcription
 * and turn detection live under `audio`; `truncation` and
 * `max_output_tokens` stay at the session top level.
 */
function sessionConfig(model: string) {
  return {
    type: "realtime" as const,
    model,
    audio: {
      input: {
        transcription: { model: config.asrModel },
        turn_detection: { type: "server_vad" },
      },
      output: { voice: "verse" },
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

/**
 * Mints a server-only Realtime ephemeral credential via the documented
 * POST /v1/realtime/client_secrets endpoint and returns only the
 * browser-safe credential and metadata the client needs to establish
 * WebRTC. OPENAI_API_KEY never leaves this route.
 *
 * Failure taxonomy: provider 4xx is an operator configuration problem
 * (503, non-retryable, no fallback attempt); an explicit provider
 * 500-599 earns exactly one fallback mint with the approved mini model,
 * and any remaining failure — fallback miss, odd status, network error,
 * malformed credential — is a retryable realtime_unavailable (502).
 */
export async function POST() {
  const apiKey = process.env.OPENAI_API_KEY;
  if (!apiKey) return configurationError();

  try {
    let response = await mint(apiKey, config.realtimeModel);
    let mintedModel = config.realtimeModel;

    if (!response.ok) {
      await logMintFailure("primary", response);
      if (response.status >= 400 && response.status < 500) {
        // Bad key, bad payload, bad account: retrying cannot help.
        return configurationError();
      }
      if (response.status < 500 || response.status > 599) {
        // Not provider unavailability: no fallback eligibility.
        return unavailableError();
      }
      // Approved fallback: only on an explicit provider 5xx does the
      // server retry the mint with the documented mini fallback model,
      // using the same GA payload. The browser never sees this choice.
      response = await mint(apiKey, config.realtimeModelFallback);
      mintedModel = config.realtimeModelFallback;
      if (!response.ok) {
        await logMintFailure("fallback", response);
        return unavailableError();
      }
    }

    // Documented shape: a short-lived top-level `value` (see
    // docs/verified-openai-integration.md). An undocumented nested
    // `client_secret.value` fallback was previously accepted; that silently
    // widened the trusted credential surface and is rejected outright.
    const provider = (await response.json()) as { value?: unknown; expires_at?: number };
    const credential = typeof provider.value === "string" && provider.value.length > 0 ? provider.value : undefined;
    if (!credential) return unavailableError();

    return NextResponse.json({
      sessionId: createSession(),
      credential,
      model: mintedModel,
      asrModel: config.asrModel,
      frameSamplingIntervalSeconds: config.frameSamplingIntervalSeconds,
      expiresAt: provider.expires_at,
    });
  } catch {
    // Network rejection or other transport failure: retryable.
    return unavailableError();
  }
}
