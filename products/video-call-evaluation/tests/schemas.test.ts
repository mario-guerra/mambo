import { describe, it, expect } from "vitest";
import {
  evidenceEnvelopeSchema,
  transcriptTurnSchema,
  frameMetadataSchema,
  usageSubmissionSchema,
  realtimeResponseUsageSchema,
  transcriptionCompletedUsageSchema,
  reportSchema,
  CATEGORIES,
} from "@/src/schemas";

const sessionId = "11111111-1111-4111-8111-111111111111";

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
      idempotencyKey: { sessionId, sequence: 0 },
      dimensions: { input_text: 10 },
    };
    expect(usageSubmissionSchema.parse(submission)).toBeTruthy();
    expect(() =>
      usageSubmissionSchema.parse({ ...submission, dimensions: { not_a_real_dimension: 1 } }),
    ).toThrow();
    expect(() => usageSubmissionSchema.parse({ ...submission, extraTopLevel: true })).toThrow();
  });

  it("strictly validates documented response.done.response.usage", () => {
    const usage = {
      total_tokens: 10,
      input_tokens: 4,
      output_tokens: 6,
      input_token_details: { text_tokens: 4, audio_tokens: null },
      output_token_details: { text_tokens: 6, audio_tokens: null },
    };
    expect(realtimeResponseUsageSchema.parse(usage)).toBeTruthy();
    expect(() => realtimeResponseUsageSchema.parse({ ...usage, unknownField: 1 })).toThrow();
  });

  it("strictly validates documented transcription-completed usage", () => {
    const usage = { type: "tokens", input_tokens: 5, output_tokens: 0, total_tokens: 5 };
    expect(transcriptionCompletedUsageSchema.parse(usage)).toBeTruthy();
    expect(() => transcriptionCompletedUsageSchema.parse({ ...usage, bogus: 1 })).toThrow();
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
});
