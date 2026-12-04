import { NextResponse } from "next/server";
import { config } from "@/src/config";
import { createSession } from "@/src/store";

/**
 * Mints a server-only Realtime ephemeral credential via the documented
 * POST /v1/realtime/client_secrets endpoint
 * (https://platform.openai.com/docs/api-reference/realtime-sessions/create-client-secret)
 * and returns only the browser-safe credential and metadata the client
 * needs to establish WebRTC. OPENAI_API_KEY never leaves this route.
 */
export async function POST() {
  const apiKey = process.env.OPENAI_API_KEY;
  if (!apiKey) {
    return NextResponse.json(
      { error: { code: "configuration", message: "OpenAI is not configured", retryable: false } },
      { status: 503 },
    );
  }

  const sessionConfig = {
    type: "realtime" as const,
    model: config.realtimeModel,
    voice: "verse",
    input_audio_transcription: { model: config.asrModel },
    truncation: { type: "retention_ratio", retention_ratio: config.contextTruncationRetentionRatio },
    max_output_tokens: config.perResponseOutputTokenCap,
    turn_detection: { type: "server_vad" },
  };

  try {
    let response = await fetch("https://api.openai.com/v1/realtime/client_secrets", {
      method: "POST",
      headers: { Authorization: `Bearer ${apiKey}`, "Content-Type": "application/json" },
      body: JSON.stringify({ session: sessionConfig }),
    });

    let mintedModel = config.realtimeModel;
    if (!response.ok && response.status >= 500) {
      // Approved fallback: only on provider-side capacity/availability
      // failure does the server retry the mint with the documented mini
      // fallback model. The browser never chooses or sees this fallback.
      response = await fetch("https://api.openai.com/v1/realtime/client_secrets", {
        method: "POST",
        headers: { Authorization: `Bearer ${apiKey}`, "Content-Type": "application/json" },
        body: JSON.stringify({ session: { ...sessionConfig, model: config.realtimeModelFallback } }),
      });
      mintedModel = config.realtimeModelFallback;
    }
    if (!response.ok) throw new Error("mint failed");

    // Documented shape: a short-lived top-level `value` (see
    // docs/verified-openai-integration.md). An undocumented nested
    // `client_secret.value` fallback was previously accepted; that silently
    // widened the trusted credential surface and is rejected outright.
    const provider = (await response.json()) as { value?: unknown; expires_at?: number };
    const credential = typeof provider.value === "string" && provider.value.length > 0 ? provider.value : undefined;
    if (!credential) throw new Error("malformed credential");

    return NextResponse.json({
      sessionId: createSession(),
      credential,
      model: mintedModel,
      asrModel: config.asrModel,
      frameSamplingIntervalSeconds: config.frameSamplingIntervalSeconds,
      expiresAt: provider.expires_at,
    });
  } catch {
    return NextResponse.json(
      { error: { code: "realtime_unavailable", message: "Could not start realtime session", retryable: true } },
      { status: 502 },
    );
  }
}
