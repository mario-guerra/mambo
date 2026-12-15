import { describe, it, expect } from "vitest";
import { SESSIONS_SCHEMA_VERSION, validateCreateSessionRequest } from "@/src/sessions/requestValidation";

const VALID_BODY = {
  schemaVersion: SESSIONS_SCHEMA_VERSION,
  topic: "Behavioral practice",
  preset: "behavioral",
  maxDurationSeconds: 600,
  maxSpendCents: 500,
  mediaSelection: { microphone: true, camera: true, screen: false },
};

describe("validateCreateSessionRequest", () => {
  it("accepts a fully valid request", () => {
    const result = validateCreateSessionRequest(VALID_BODY);
    expect(result).toEqual({ ok: true, value: VALID_BODY });
  });

  it("accepts a request with no preset", () => {
    const { preset: _preset, ...withoutPreset } = VALID_BODY;
    const result = validateCreateSessionRequest(withoutPreset);
    expect(result.ok).toBe(true);
  });

  it("rejects before any other validation when schemaVersion is unsupported", () => {
    const result = validateCreateSessionRequest({ ...VALID_BODY, schemaVersion: "unsupported.v0", maxSpendCents: -1 });
    expect(result).toEqual({ ok: false, reason: "unsupported_schema_version" });
  });

  it("rejects when schemaVersion is absent", () => {
    const { schemaVersion: _schemaVersion, ...withoutVersion } = VALID_BODY;
    const result = validateCreateSessionRequest(withoutVersion);
    expect(result).toEqual({ ok: false, reason: "unsupported_schema_version" });
  });

  it("rejects a non-object body", () => {
    expect(validateCreateSessionRequest(null)).toEqual({ ok: false, reason: "invalid_request", details: expect.any(Array) });
    expect(validateCreateSessionRequest("a string")).toEqual({ ok: false, reason: "invalid_request", details: expect.any(Array) });
  });

  it("rejects a missing topic", () => {
    const { topic: _topic, ...withoutTopic } = VALID_BODY;
    const result = validateCreateSessionRequest(withoutTopic);
    expect(result.ok).toBe(false);
  });

  it("rejects an unsupported preset", () => {
    const result = validateCreateSessionRequest({ ...VALID_BODY, preset: "unsupported" });
    expect(result.ok).toBe(false);
  });

  it("rejects a negative maxSpendCents", () => {
    const result = validateCreateSessionRequest({ ...VALID_BODY, maxSpendCents: -1 });
    expect(result.ok).toBe(false);
  });

  it("rejects a fractional maxSpendCents", () => {
    const result = validateCreateSessionRequest({ ...VALID_BODY, maxSpendCents: 1.5 });
    expect(result.ok).toBe(false);
  });

  it("rejects an absent maxSpendCents", () => {
    const { maxSpendCents: _maxSpendCents, ...withoutSpend } = VALID_BODY;
    const result = validateCreateSessionRequest(withoutSpend);
    expect(result.ok).toBe(false);
  });

  it("rejects a non-positive maxDurationSeconds", () => {
    expect(validateCreateSessionRequest({ ...VALID_BODY, maxDurationSeconds: 0 }).ok).toBe(false);
    expect(validateCreateSessionRequest({ ...VALID_BODY, maxDurationSeconds: -60 }).ok).toBe(false);
  });

  it("rejects a fractional maxDurationSeconds", () => {
    expect(validateCreateSessionRequest({ ...VALID_BODY, maxDurationSeconds: 60.5 }).ok).toBe(false);
  });

  it("rejects mediaSelection.microphone when not literally true", () => {
    const result = validateCreateSessionRequest({ ...VALID_BODY, mediaSelection: { microphone: false, camera: true, screen: false } });
    expect(result.ok).toBe(false);
  });

  it("rejects a malformed mediaSelection", () => {
    expect(validateCreateSessionRequest({ ...VALID_BODY, mediaSelection: null }).ok).toBe(false);
    expect(validateCreateSessionRequest({ ...VALID_BODY, mediaSelection: { microphone: true, camera: "yes", screen: false } }).ok).toBe(false);
  });
});
