import { z } from "zod";

/**
 * Centralized, server-safe, ticket-pinned configuration for the bounded
 * video-call evaluation lifecycle. Only the fields documented below may be
 * overridden by environment variables; everything else is a frozen constant.
 *
 * See docs/mambo-10-02-verified-facts.md for the provenance of every pinned
 * value and docs/verified-openai-integration.md for the cited provider
 * contracts.
 */

export const PRICED_USAGE_DIMENSIONS = [
  "input_text",
  "cached_input_text",
  "output_text",
  "input_audio",
  "output_audio",
  "input_image",
  "asr_input_audio",
] as const;

export type PricedUsageDimension = (typeof PRICED_USAGE_DIMENSIONS)[number];

const DEFAULT_RATES: Record<PricedUsageDimension, number> = {
  // USD per 1,000,000 units (tokens, or seconds for ASR), pinned to the
  // 2026-12-03 pricing snapshot documented in docs/verified-openai-integration.md.
  input_text: 0.4,
  cached_input_text: 0.1,
  output_text: 1.6,
  input_audio: 32,
  output_audio: 64,
  input_image: 1.0,
  asr_input_audio: 6,
};

const REALTIME_MODEL_PIN = "gpt-realtime-2.1";
const REALTIME_MODEL_FALLBACK = "gpt-realtime-2.1-mini";
const ASR_MODEL_PIN = "gpt-4o-mini-transcribe";
const EVALUATION_MODEL_PIN = "gpt-6.2-sol";

const modelOverrideSchema = (pinned: string, fallback?: string) =>
  z
    .string()
    .refine((value) => value === pinned || value === fallback, {
      message: `must be ${pinned}${fallback ? ` or the approved fallback ${fallback}` : ""}`,
    })
    .default(pinned);

const frameIntervalSchema = z.coerce.number().int().min(2).max(15).default(5);

const envSchema = z.object({
  REALTIME_MODEL: modelOverrideSchema(REALTIME_MODEL_PIN, REALTIME_MODEL_FALLBACK),
  ASR_MODEL: modelOverrideSchema(ASR_MODEL_PIN),
  EVALUATION_MODEL: modelOverrideSchema(EVALUATION_MODEL_PIN),
  FRAME_SAMPLING_INTERVAL_SECONDS: frameIntervalSchema,
});

function loadEnv() {
  const parsed = envSchema.safeParse({
    REALTIME_MODEL: process.env.REALTIME_MODEL,
    ASR_MODEL: process.env.ASR_MODEL,
    EVALUATION_MODEL: process.env.EVALUATION_MODEL,
    FRAME_SAMPLING_INTERVAL_SECONDS: process.env.FRAME_SAMPLING_INTERVAL_SECONDS,
  });
  if (!parsed.success) {
    throw new Error(
      `Invalid configuration override: ${parsed.error.issues.map((issue) => `${issue.path.join(".")}: ${issue.message}`).join("; ")}`,
    );
  }
  return parsed.data;
}

const env = loadEnv();

export const config = Object.freeze({
  // Pinned provider models and the single approved realtime fallback, usable
  // only when the primary realtime model mint is rejected by the provider
  // for capacity reasons (see docs/mambo-10-02-verified-facts.md).
  realtimeModel: env.REALTIME_MODEL,
  realtimeModelFallback: REALTIME_MODEL_FALLBACK,
  asrModel: env.ASR_MODEL,
  evaluationModel: env.EVALUATION_MODEL,

  // Provider context and output bounds.
  contextTruncationRetentionRatio: 0.8,
  postInstructionsCharBudget: 15_000,
  perResponseOutputTokenCap: 500,
  responseBudget: 60, // includes the mandatory greeting response
  transcriptTurnCap: 200,

  // Visual-context sampling.
  frameSamplingIntervalSeconds: env.FRAME_SAMPLING_INTERVAL_SECONDS,
  frameSamplingIntervalMinSeconds: 2,
  frameSamplingIntervalMaxSeconds: 15,
  freshFrameCap: 240,
  evaluationFrameCap: 48,
  imageMaxWidth: 640,
  imageMaxHeight: 360,
  jpegQuality: 0.7,
  maxEncodedFrameBytes: 45_000,

  // Evidence and evaluation bounds.
  evaluationTranscriptByteCap: 6_000,
  sessionDurationCapSeconds: 15 * 60,
  evaluationOutputTokenCap: 4_000,
  maxEvaluationRequestBytes: 10_800_000,

  // Accounting.
  spendCutoffUsd: 4.5,
  pricingSnapshotDate: "2026-12-03",
  rates: DEFAULT_RATES,

  // Usage submission client-side serialization.
  usageSubmissionMaxRetries: 2,
  usageSubmissionBackoffMs: [250, 750] as const,

  // Transcription settlement.
  transcriptionSettlementTimeoutMs: 8_000,
} as const);

export function normalizeInterval(value: number): number {
  return Number.isInteger(value) &&
    value >= config.frameSamplingIntervalMinSeconds &&
    value <= config.frameSamplingIntervalMaxSeconds
    ? value
    : config.frameSamplingIntervalSeconds;
}

export const canStart = (camera: boolean, microphone: boolean, display: boolean, consent: boolean) =>
  camera && microphone && display && consent;

export function estimateCost(dimensions: Record<string, number>): number | null {
  let total = 0;
  for (const [dimension, units] of Object.entries(dimensions)) {
    const rate = config.rates[dimension as PricedUsageDimension];
    if (rate === undefined || !Number.isFinite(units) || units < 0) return null;
    total += (units / 1_000_000) * rate;
  }
  return Number(total.toFixed(6));
}
