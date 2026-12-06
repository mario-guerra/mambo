import { z } from "zod";
import { PRICED_USAGE_DIMENSIONS, config } from "./config";

/**
 * Strict, unknown-key-rejecting Zod schemas for every application-owned
 * input described by MAMBO-10-02-01. Provider Responses payloads are
 * intentionally validated with a separate, forward-compatible (non-strict)
 * schema set in src/responsesParser.ts.
 */

export const CATEGORIES = [
  "Presence",
  "Dress Code",
  "Body Language",
  "Communication",
  "Conversation",
  "Environment",
  "Screen Content",
  "Screen Activity",
  "Professionalism",
  "Overall Performance",
] as const;

export type Category = (typeof CATEGORIES)[number];

export const evidenceIdSchema = z.string().min(1).max(200);
export const timestampMsSchema = z.number().int().nonnegative();

/**
 * Server-issued, unguessable per-session capability. Every session-mutating
 * request (evidence, usage, evaluation, reconnect mint) must present the
 * exact capability returned for that session's `sessionId`; a mismatched,
 * missing, or cross-session capability is rejected without mutating any
 * retained state.
 */
export const capabilitySchema = z.string().uuid();

/** Hard per-turn text cap; the client bounds committed turns to this at the evidence seam. */
export const TRANSCRIPT_TURN_TEXT_MAX_CHARS = 10_000;

export const transcriptTurnSchema = z
  .object({
    id: evidenceIdSchema,
    timestampMs: timestampMsSchema,
    source: z.enum(["participant", "assistant"]),
    text: z.string().min(1).max(TRANSCRIPT_TURN_TEXT_MAX_CHARS),
  })
  .strict();
export type TranscriptTurn = z.infer<typeof transcriptTurnSchema>;

export const frameMetadataSchema = z
  .object({
    id: evidenceIdSchema,
    timestampMs: timestampMsSchema,
    source: z.enum(["camera", "screen"]),
    jpegBase64: z.string().min(1),
    width: z.number().int().positive().max(config.imageMaxWidth),
    height: z.number().int().positive().max(config.imageMaxHeight),
  })
  .strict();
export type FrameMetadata = z.infer<typeof frameMetadataSchema>;

export const evidenceEnvelopeSchema = z
  .object({
    sessionId: z.string().uuid(),
    transcript: z.array(transcriptTurnSchema).max(config.transcriptTurnCap),
    frames: z.array(frameMetadataSchema).max(config.evaluationFrameCap),
  })
  .strict();
export type EvidenceEnvelope = z.infer<typeof evidenceEnvelopeSchema>;

export const evidenceFlushRequestSchema = z
  .object({
    sessionId: z.string().uuid(),
    capability: capabilitySchema,
    // Monotonically increasing per-session evidence sequence. Each accepted
    // submission is an authoritative, cumulative snapshot of all evidence
    // retained so far; a sequence that is not strictly greater than the
    // last accepted sequence is rejected (duplicate/stale/out-of-order)
    // without mutating retained evidence. `final: true` marks the
    // submission (always sent by End Session) that finalizes the session's
    // evidence for evaluation; earlier submissions (periodic, mid-session)
    // use `final: false` and keep the session active.
    sequence: z.number().int().nonnegative(),
    final: z.boolean(),
    evidence: evidenceEnvelopeSchema.omit({ sessionId: true }),
  })
  .strict();

export const usageDimensionsSchema = z
  .record(z.enum(PRICED_USAGE_DIMENSIONS), z.number().finite().nonnegative())
  .refine((value) => Object.keys(value).length > 0, "at least one dimension is required");

export const usageIdempotencyKeySchema = z
  .object({
    sessionId: z.string().uuid(),
    sequence: z.number().int().nonnegative(),
  })
  .strict();

/**
 * Identifies which billable provider usage this submission reports:
 * `realtime_response` usage (`response.done.response.usage`) or
 * `transcription` (ASR) usage, both carried over the same Realtime
 * connection `operationId` (see `src/store.ts:
 * reserveRealtimeConnection`/`applyUsage`).
 */
export const usageSourceSchema = z.enum(["realtime_response", "transcription"]);

export const usageSubmissionSchema = z
  .object({
    sessionId: z.string().uuid(),
    capability: capabilitySchema,
    idempotencyKey: usageIdempotencyKeySchema,
    /** The reserved operation (Realtime connection) this usage settles against. */
    operationId: z.string().min(1),
    source: usageSourceSchema,
    dimensions: usageDimensionsSchema,
  })
  .strict()
  .refine((value) => value.sessionId === value.idempotencyKey.sessionId, {
    message: "idempotency key session must match submission session",
  });
export type UsageSubmission = z.infer<typeof usageSubmissionSchema>;

/**
 * Loose structural envelope for an incoming usage submission: validates
 * everything needed to authenticate the request (session ID, capability,
 * idempotency key) without validating `dimensions` itself. Used by the
 * usage route to authenticate a request *before* strictly validating
 * priced quantities, so a malformed/missing/negative/non-finite/empty
 * `dimensions` payload can still be attributed to a known, authenticated
 * session and drive that session fail-closed, rather than being rejected
 * as an anonymous 400 that leaves the session's spend exposure untracked.
 */
export const usageEnvelopeSchema = z
  .object({
    sessionId: z.string().uuid(),
    capability: capabilitySchema,
    idempotencyKey: usageIdempotencyKeySchema,
    operationId: z.string().min(1),
    source: usageSourceSchema,
    dimensions: z.unknown(),
  })
  .strict()
  .refine((value) => value.sessionId === value.idempotencyKey.sessionId, {
    message: "idempotency key session must match submission session",
  });
export type UsageEnvelope = z.infer<typeof usageEnvelopeSchema>;

export const usageResponseSchema = z
  .object({
    accepted: z.boolean(),
    replay: z.boolean(),
    cost: z.number().nullable(),
    cutoffReached: z.boolean(),
  })
  .strict();
export type UsageResponse = z.infer<typeof usageResponseSchema>;

export const consumedUsageProjectionSchema = z
  .object({
    dimensions: usageDimensionsSchema,
    unpriceable: z.boolean(),
  })
  .strict();
export type ConsumedUsageProjection = z.infer<typeof consumedUsageProjectionSchema>;

// Shape of `response.done.response.usage` from the Realtime API, verified
// against the live GA endpoint on 2026-12-04 (see
// docs/verified-openai-integration.md). This is a PROVIDER-owned payload:
// additive fields (`output_token_details.reasoning_tokens`,
// `input_token_details.cached_tokens_details`, and whatever ships next) are
// subset breakdowns of the priced counts and are stripped, never rejected —
// a `.strict()` here turned the 2026 GA additions into an instant
// fail-closed spend cutoff. Priced fields stay validated: absent or null
// consumed counts are unpriceable and still force cutoff downstream.
export const realtimeResponseUsageSchema = z.object({
  total_tokens: z.number().int().nonnegative(),
  input_tokens: z.number().int().nonnegative(),
  output_tokens: z.number().int().nonnegative(),
  input_token_details: z
    .object({
      text_tokens: z.number().int().nonnegative().nullable().optional(),
      audio_tokens: z.number().int().nonnegative().nullable().optional(),
      image_tokens: z.number().int().nonnegative().nullable().optional(),
      cached_tokens: z.number().int().nonnegative().nullable().optional(),
    })
    .optional(),
  output_token_details: z
    .object({
      text_tokens: z.number().int().nonnegative().nullable().optional(),
      audio_tokens: z.number().int().nonnegative().nullable().optional(),
    })
    .optional(),
});
export type RealtimeResponseUsage = z.infer<typeof realtimeResponseUsageSchema>;

// `conversation.item.input_audio_transcription.completed` usage shape for
// ASR, verified against the live GA endpoint on 2026-12-04 (see
// docs/verified-openai-integration.md). Provider-owned like the realtime
// usage above: additive fields (`input_token_details`, and whatever ships
// next) are stripped, never rejected. Priced fields stay validated.
export const transcriptionCompletedUsageSchema = z.object({
  type: z.enum(["tokens", "duration"]),
  seconds: z.number().nonnegative().nullable().optional(),
  input_tokens: z.number().int().nonnegative().nullable().optional(),
  output_tokens: z.number().int().nonnegative().nullable().optional(),
  total_tokens: z.number().int().nonnegative().nullable().optional(),
});
export type TranscriptionCompletedUsage = z.infer<typeof transcriptionCompletedUsageSchema>;

// Consumed usage fields from the OpenAI Responses API payload returned by
// /v1/responses. Unrelated/forward-compatible fields on the payload are
// explicitly permitted (passthrough); only the two consumed token counts are
// validated, and a missing/null/non-numeric count is never defaulted to zero
// -- it is treated as unpriceable by the caller.
export const responsesProviderUsageSchema = z
  .object({
    input_tokens: z.number().int().nonnegative().nullable().optional(),
    output_tokens: z.number().int().nonnegative().nullable().optional(),
  })
  .passthrough();
export type ResponsesProviderUsage = z.infer<typeof responsesProviderUsageSchema>;

export const evaluationRequestSchema = z
  .object({
    sessionId: z.string().uuid(),
    capability: capabilitySchema,
    retry: z.boolean().optional().default(false),
  })
  .strict();
export type EvaluationRequest = z.infer<typeof evaluationRequestSchema>;

/**
 * Session-mint request body. Omitted (or `undefined`) for a brand-new
 * Start Session mint, which creates a new in-memory session and capability.
 * Present for an explicit reconnect: `sessionId`/`capability` must match an
 * existing active session, in which case only a fresh ephemeral credential
 * is minted for that same session (evidence, usage, and transcript
 * continuity are preserved; the prior credential is never reused).
 */
export const sessionMintRequestSchema = z
  .object({
    sessionId: z.string().uuid(),
    capability: capabilitySchema,
  })
  .strict()
  .optional();
export type SessionMintRequest = z.infer<typeof sessionMintRequestSchema>;

/** Start New Session cleanup request body: clears a session's retained state. */
export const sessionCloseRequestSchema = z
  .object({
    sessionId: z.string().uuid(),
    capability: capabilitySchema,
  })
  .strict();
export type SessionCloseRequest = z.infer<typeof sessionCloseRequestSchema>;

export const categoryReportSchema = z
  .object({
    name: z.enum(CATEGORIES),
    status: z.enum(["scored", "insufficient_evidence"]),
    score: z.number().min(0).max(10).optional(),
    citations: z.array(evidenceIdSchema),
  })
  .strict();

export const observationSchema = z
  .object({
    timestampMs: timestampMsSchema,
    citation: evidenceIdSchema,
    text: z.string().min(1),
  })
  .strict();

export const reportSchema = z
  .object({
    summary: z.string().min(1),
    strengths: z.array(z.string()),
    weaknesses: z.array(z.string()),
    categories: z.array(categoryReportSchema),
    observations: z.array(observationSchema).min(3),
    recommendations: z.array(z.string().min(1)).min(3),
  })
  .strict();
export type Report = z.infer<typeof reportSchema>;
