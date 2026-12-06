import { describe, it, expect } from "vitest";
import {
  evidenceEnvelopeSchema,
  evidenceFlushRequestSchema,
  transcriptTurnSchema,
  frameMetadataSchema,
  usageSubmissionSchema,
  realtimeResponseUsageSchema,
  transcriptionCompletedUsageSchema,
  reportSchema,
  capabilitySchema,
  CATEGORIES,
} from "@/src/schemas";

const sessionId = "11111111-1111-4111-8111-111111111111";
const capability = "22222222-2222-4222-8222-222222222222";

describe("strict application-owned schemas", () => {
  it("rejects unknown keys on transcript turns", () => {
    expect(() =>
      transcriptTurnSchema.parse({ id: "a", timestampMs: 1, source: "participant", text: "hi", extra: true }),
    ).toThrow();
    expect(transcriptTurnSchema.parse({ id: "a", timestampMs: 1, source: "participant", text: "hi" })).toBeTruthy();
  });

  it("rejects unknown keys on bounded frame metadata", () => {
    const frame = { id: "f1", timestampMs: 1, source: "camera", jpegBase64: "/9j/", width: 10, height: 10 };
    expect(frameMetadataSchema.parse(frame)).toBeTruthy();
    expect(() => frameMetadataSchema.parse({ ...frame, unexpected: 1 })).toThrow();
  });

  it("rejects unknown keys on the evidence envelope", () => {
    const envelope = { sessionId, transcript: [], frames: [] };
    expect(evidenceEnvelopeSchema.parse(envelope)).toBeTruthy();
    expect(() => evidenceEnvelopeSchema.parse({ ...envelope, somethingElse: 1 })).toThrow();
  });

  it("rejects unknown usage dimensions and unknown keys on usage submissions", () => {
    const submission = {
      sessionId,
      capability,
      idempotencyKey: { sessionId, sequence: 0 },
      operationId: "realtime:op-1",
      source: "realtime_response" as const,
      dimensions: { input_text: 10 },
    };
    expect(usageSubmissionSchema.parse(submission)).toBeTruthy();
    expect(() =>
      usageSubmissionSchema.parse({ ...submission, dimensions: { not_a_real_dimension: 1 } }),
    ).toThrow();
    expect(() => usageSubmissionSchema.parse({ ...submission, extraTopLevel: true })).toThrow();
  });

  it("validates response.done.response.usage priced fields and tolerates provider-additive fields", () => {
    const usage = {
      total_tokens: 10,
      input_tokens: 4,
      output_tokens: 6,
      input_token_details: { text_tokens: 4, audio_tokens: null },
      output_token_details: { text_tokens: 6, audio_tokens: null },
    };
    expect(realtimeResponseUsageSchema.parse(usage)).toBeTruthy();
    expect(() => realtimeResponseUsageSchema.parse({ ...usage, total_tokens: "ten" })).toThrow();
    expect(() => realtimeResponseUsageSchema.parse({ input_tokens: 4, output_tokens: 6 })).toThrow();
  });

  it("accepts the exact GA response usage shape captured live on 2026-12-04 (additive subset breakdowns)", () => {
    const liveGaUsage = {
      total_tokens: 60,
      input_tokens: 0,
      output_tokens: 60,
      input_token_details: {
        text_tokens: 0,
        audio_tokens: 0,
        image_tokens: 0,
        cached_tokens: 0,
        cached_tokens_details: { text_tokens: 0, audio_tokens: 0, image_tokens: 0 },
      },
      output_token_details: { text_tokens: 60, audio_tokens: 0, reasoning_tokens: 55 },
    };
    const parsed = realtimeResponseUsageSchema.parse(liveGaUsage);
    expect(parsed.output_token_details?.text_tokens).toBe(60);
    expect(parsed.input_token_details?.cached_tokens).toBe(0);
  });

  it("validates transcription-completed usage priced fields and tolerates provider-additive fields", () => {
    const usage = { type: "tokens", input_tokens: 5, output_tokens: 0, total_tokens: 5 };
    expect(transcriptionCompletedUsageSchema.parse(usage)).toBeTruthy();
    expect(() => transcriptionCompletedUsageSchema.parse({ ...usage, type: "bogus" })).toThrow();
  });

  it("accepts the exact GA transcription usage shape captured live on 2026-12-04", () => {
    const liveGaUsage = {
      type: "tokens",
      total_tokens: 56,
      input_tokens: 39,
      input_token_details: { text_tokens: 0, audio_tokens: 39 },
      output_tokens: 17,
    };
    const parsed = transcriptionCompletedUsageSchema.parse(liveGaUsage);
    expect(parsed.input_tokens).toBe(39);
  });

  it("rejects evaluation reports with fewer than three observations or recommendations", () => {
    const base = {
      summary: "s",
      strengths: [],
      weaknesses: [],
      categories: CATEGORIES.map((name) => ({ name, status: "insufficient_evidence" as const, citations: [] })),
      observations: [
        { timestampMs: 1, citation: "a", text: "x" },
        { timestampMs: 2, citation: "b", text: "y" },
      ],
      recommendations: ["one", "two"],
    };
    expect(() => reportSchema.parse(base)).toThrow();
    expect(
      reportSchema.parse({
        ...base,
        observations: [...base.observations, { timestampMs: 3, citation: "c", text: "z" }],
        recommendations: ["one", "two", "three"],
      }),
    ).toBeTruthy();
  });

  it("requires an unguessable capability token on evidence submission requests", () => {
    expect(() => capabilitySchema.parse("not-a-uuid")).toThrow();
    expect(capabilitySchema.parse(capability)).toBe(capability);

    const flush = {
      sessionId,
      capability,
      sequence: 0,
      final: true,
      evidence: { transcript: [], frames: [] },
    };
    expect(evidenceFlushRequestSchema.parse(flush)).toBeTruthy();
    expect(() => evidenceFlushRequestSchema.parse({ ...flush, capability: undefined })).toThrow();
    expect(() => evidenceFlushRequestSchema.parse({ ...flush, sequence: -1 })).toThrow();
  });
});
