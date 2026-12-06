import { describe, it, expect, vi, afterEach } from "vitest";
import { config, normalizeInterval, canStart, estimateCost } from "@/src/config";

describe("centralized configuration", () => {
  it("pins ticket-required models and limits", () => {
    expect(config.realtimeModel).toBe("gpt-realtime-2.1");
    expect(config.asrModel).toBe("gpt-4o-mini-transcribe");
    expect(config.evaluationModel).toBe("gpt-6.2-sol");
    expect(config.contextTruncationRetentionRatio).toBe(0.8);
    expect(config.postInstructionsCharBudget).toBe(15_000);
    // Pinned per the ticket's required Realtime session configuration: the
    // Realtime session is configured with max_output_tokens: 1000 and the
    // client asserts this before accepting provider output.
    expect(config.perResponseOutputTokenCap).toBe(1_000);
    expect(config.responseBudget).toBe(60);
    expect(config.transcriptTurnCap).toBe(200);
    expect(config.frameSamplingIntervalSeconds).toBe(5);
    expect(config.freshFrameCap).toBe(240);
    expect(config.evaluationFrameCap).toBe(48);
    expect(config.evaluationTranscriptByteCap).toBe(6_000);
    expect(config.sessionDurationCapSeconds).toBe(900);
    expect(config.spendCutoffUsd).toBe(4.5);
    expect(config.reservationCeilingUsd).toBe(5.0);
    expect(config.evaluationOutputTokenCap).toBe(4_000);
    expect(config.evaluationTimeoutMs).toBe(60_000);
  });

  it("normalizes the configurable frame interval to the 2-15s range", () => {
    expect(normalizeInterval(1)).toBe(config.frameSamplingIntervalSeconds);
    expect(normalizeInterval(16)).toBe(config.frameSamplingIntervalSeconds);
    expect(normalizeInterval(2)).toBe(2);
    expect(normalizeInterval(15)).toBe(15);
  });

  it("gates start on every required input and explicit consent", () => {
    for (const camera of [false, true])
      for (const microphone of [false, true])
        for (const screen of [false, true])
          for (const consent of [false, true])
            expect(canStart(camera, microphone, screen, consent)).toBe(camera && microphone && screen && consent);
  });

  it("prices every accepted dimension and never defaults unpriceable usage to zero", () => {
    expect(estimateCost({ input_text: 1_000_000 })).toBeCloseTo(config.rates.input_text, 5);
    expect(estimateCost({ unknown_dimension: 1 })).toBeNull();
    expect(estimateCost({ input_text: Number.NaN })).toBeNull();
    expect(estimateCost({ input_text: -1 })).toBeNull();
  });
});

describe("provider API host override", () => {
  afterEach(() => vi.unstubAllEnvs());

  it("defaults to the global host", () => {
    expect(config.providerApiHost).toBe("api.openai.com");
  });

  it("accepts a regional host for region-pinned keys", async () => {
    vi.stubEnv("OPENAI_API_HOST", "us.api.openai.com");
    const fresh = await import("@/src/config?provider-host-regional");
    expect(fresh.config.providerApiHost).toBe("us.api.openai.com");
  });

  it("rejects non-OpenAI hosts at startup so the key cannot be exfiltrated", async () => {
    vi.stubEnv("OPENAI_API_HOST", "evil.example.com");
    await expect(import("@/src/config?provider-host-invalid")).rejects.toThrow(/OPENAI_API_HOST/);
  });
});

describe("operator-configurable spend bounds", () => {
  afterEach(() => vi.unstubAllEnvs());

  it("lets the operator raise or effectively disable the session spend ceiling", async () => {
    vi.stubEnv("SPEND_CUTOFF_USD", "100000");
    vi.stubEnv("RESERVATION_CEILING_USD", "100000");
    const fresh = await import("@/src/config?spend-bounds-override");
    expect(fresh.config.spendCutoffUsd).toBe(100000);
    expect(fresh.config.reservationCeilingUsd).toBe(100000);
  });

  it("rejects non-positive spend bounds at startup", async () => {
    vi.stubEnv("SPEND_CUTOFF_USD", "0");
    await expect(import("@/src/config?spend-bounds-invalid")).rejects.toThrow(/SPEND_CUTOFF_USD/);
  });
});
