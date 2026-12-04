import { describe, it, expect } from "vitest";
import { boundTranscriptForEvaluation, truncateToUtf8ByteBudget, utf8ByteLength, acceptFrame } from "@/src/evidence";
import type { TranscriptTurn } from "@/src/schemas";

/**
 * Builds a base64 payload that actually decodes to a well-formed JPEG (SOI
 * `FF D8` ... EOI `FF D9`) of the requested decoded byte length, so frame
 * acceptance tests exercise the real decoded-payload verification rather
 * than a `/9j/`-prefix string coincidence.
 */
function fakeJpegBase64(decodedBytes: number): string {
  const buf = Buffer.alloc(Math.max(decodedBytes, 4));
  buf[0] = 0xff;
  buf[1] = 0xd8;
  buf[buf.length - 2] = 0xff;
  buf[buf.length - 1] = 0xd9;
  return buf.toString("base64");
}

describe("deterministic transcript bounding", () => {
  it("accepts a transcript exactly at the UTF-8 byte boundary", () => {
    const text = "a".repeat(6000);
    expect(utf8ByteLength(text)).toBe(6000);
    const result = boundTranscriptForEvaluation([{ id: "1", timestampMs: 0, source: "participant", text }]);
    expect(result.ok).toBe(true);
    if (result.ok) {
      expect(result.bytes).toBe(6000);
      expect(result.turns[0].text).toBe(text);
    }
  });

  it("truncates deterministically on a Unicode code-point boundary for multibyte text", () => {
    // Each "€" is 3 bytes in UTF-8; 2001 of them exceed 6000 bytes by 3.
    const text = "€".repeat(2001);
    const result = boundTranscriptForEvaluation([{ id: "1", timestampMs: 0, source: "participant", text }]);
    expect(result.ok).toBe(true);
    if (result.ok) {
      expect(result.bytes).toBeLessThanOrEqual(6000);
      expect(utf8ByteLength(result.turns[0].text)).toBeLessThanOrEqual(6000);
      // No split surrogate/partial code point: re-encoding round-trips cleanly.
      expect([...result.turns[0].text].every((cp) => cp === "€")).toBe(true);
    }
  });

  it("never allows aggregate transcript text to exceed the 6000-byte cap", () => {
    const turns: TranscriptTurn[] = Array.from({ length: 50 }, (_, i) => ({
      id: `t${i}`,
      timestampMs: i,
      source: "participant" as const,
      text: "x".repeat(500),
    }));
    const result = boundTranscriptForEvaluation(turns);
    expect(result.ok).toBe(true);
    if (result.ok) {
      const aggregate = result.turns.map((t) => t.text).join("");
      expect(utf8ByteLength(aggregate)).toBeLessThanOrEqual(6000);
    }
  });

  it("truncateToUtf8ByteBudget never splits a code point", () => {
    const text = "a€b";
    const truncated = truncateToUtf8ByteBudget(text, 2);
    expect(truncated).toBe("a");
  });
});

describe("bounded frame acceptance", () => {
  const jpeg = fakeJpegBase64(100);
  it("accepts a well-formed in-budget frame", () => {
    const result = acceptFrame({ id: "f", timestampMs: 0, source: "camera", jpegBase64: jpeg, width: 640, height: 360 }, 0, 0);
    expect(result.accepted).toBe(true);
  });
  it("rejects frames at the fresh-frame cap", () => {
    const result = acceptFrame({ id: "f", timestampMs: 0, source: "camera", jpegBase64: jpeg, width: 640, height: 360 }, 0, 240);
    expect(result.accepted).toBe(false);
  });
  it("rejects non-JPEG payloads", () => {
    const result = acceptFrame({ id: "f", timestampMs: 0, source: "camera", jpegBase64: "notjpeg", width: 640, height: 360 }, 0, 0);
    expect(result.accepted).toBe(false);
  });
  it("F5 — rejects a payload with the historical /9j/ prefix string but no real decoded JPEG SOI/EOI markers", () => {
    // Regression: a previous implementation accepted any string starting
    // with "/9j/" regardless of what it actually decoded to.
    const result = acceptFrame(
      { id: "f", timestampMs: 0, source: "camera", jpegBase64: "/9j/" + "A".repeat(100), width: 640, height: 360 },
      0,
      0,
    );
    expect(result.accepted).toBe(false);
  });
  it("F5 — rejects malformed base64 (invalid alphabet characters)", () => {
    const result = acceptFrame(
      { id: "f", timestampMs: 0, source: "camera", jpegBase64: "not-valid-base64!!", width: 640, height: 360 },
      0,
      0,
    );
    expect(result.accepted).toBe(false);
  });
  it("F5 — rejects a decoded payload missing the JPEG EOI marker", () => {
    const buf = Buffer.alloc(16);
    buf[0] = 0xff;
    buf[1] = 0xd8; // valid SOI, no EOI at the end
    const result = acceptFrame(
      { id: "f", timestampMs: 0, source: "camera", jpegBase64: buf.toString("base64"), width: 640, height: 360 },
      0,
      0,
    );
    expect(result.accepted).toBe(false);
  });
});
