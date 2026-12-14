import { describe, it, expect } from "vitest";
import {
  blockedReadiness,
  readinessEnvelope,
  createFixedClock,
} from "@/src/readiness";

const ISO_8601_UTC = /^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}\.\d{3}Z$/;

describe("blockedReadiness", () => {
  it("returns state: blocked", () => {
    expect(blockedReadiness().state).toBe("blocked");
  });

  it("returns supported: false, fresh: false, and capturePermitted: false", () => {
    const readiness = blockedReadiness();
    expect(readiness.supported).toBe(false);
    expect(readiness.fresh).toBe(false);
    expect(readiness.capturePermitted).toBe(false);
  });

  it("returns exactly [\"missing_attestation\"] as its reasons", () => {
    expect(blockedReadiness().reasons).toEqual(["missing_attestation"]);
  });

  it("generates a checkedAt value that is structurally a valid ISO-8601 UTC timestamp", () => {
    // Validated structurally (shape + parseability), never against
    // wall-clock time, per the ticket's deterministic-coverage requirement.
    const { checkedAt } = blockedReadiness();
    expect(checkedAt).toMatch(ISO_8601_UTC);
    expect(Number.isNaN(Date.parse(checkedAt))).toBe(false);
  });

  it("uses the injected clock's timestamp rather than generating its own", () => {
    const fixed = createFixedClock("2026-01-02T03:04:05.000Z");
    expect(blockedReadiness(fixed).checkedAt).toBe("2026-01-02T03:04:05.000Z");
  });

  it("never includes expiresAt in the baseline decision", () => {
    expect(blockedReadiness().expiresAt).toBeUndefined();
  });
});

describe("readinessEnvelope", () => {
  it("returns schema version \"rehearsal-v3.v1\"", () => {
    expect(readinessEnvelope().schemaVersion).toBe("rehearsal-v3.v1");
  });

  it("wraps the exact blocked readiness decision as data", () => {
    const fixed = createFixedClock("2026-01-02T03:04:05.000Z");
    expect(readinessEnvelope(fixed)).toEqual({
      schemaVersion: "rehearsal-v3.v1",
      data: {
        state: "blocked",
        supported: false,
        fresh: false,
        capturePermitted: false,
        reasons: ["missing_attestation"],
        checkedAt: "2026-01-02T03:04:05.000Z",
      },
    });
  });
});
