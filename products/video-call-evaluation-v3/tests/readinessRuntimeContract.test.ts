import { describe, it, expect } from "vitest";
import { evaluateRuntimeReadiness } from "@/src/readiness/runtimeContract";
import { ALL_VERIFICATION_REASONS, READINESS_SCHEMA_VERSION, createFixedClock } from "@/src/readiness";
import type { ReadinessStatus, VerificationReason } from "@/src/readiness";

/** A fixed instant between `READY.checkedAt` and `READY.expiresAt` below. */
const WITHIN_VALIDITY_CLOCK = createFixedClock("2026-01-01T00:00:35.000Z");
/** A fixed instant after `READY.expiresAt` below. */
const AFTER_EXPIRY_CLOCK = createFixedClock("2026-01-01T00:05:00.001Z");

const READY: ReadinessStatus = {
  state: "ready",
  supported: true,
  fresh: true,
  capturePermitted: true,
  reasons: [],
  checkedAt: "2026-01-01T00:00:30.000Z",
  expiresAt: "2026-01-01T00:05:00.000Z",
};

const BLOCKED: ReadinessStatus = {
  state: "blocked",
  supported: false,
  fresh: false,
  capturePermitted: false,
  reasons: ["live_provider_facts_absent"],
  checkedAt: "2026-01-01T00:00:00.000Z",
};

function envelope(data: unknown, schemaVersion: string = READINESS_SCHEMA_VERSION) {
  return { schemaVersion, data };
}

describe("evaluateRuntimeReadiness — the sole runtime capture-permission authority", () => {
  it("permits a fully coherent ready decision evaluated within its validity window", () => {
    const result = evaluateRuntimeReadiness(envelope(READY), WITHIN_VALIDITY_CLOCK);
    expect(result.kind).toBe("permitted");
  });

  it("blocks (does not permit) the canonical fail-closed decision", () => {
    const result = evaluateRuntimeReadiness(envelope(BLOCKED));
    expect(result.kind).toBe("blocked");
  });

  it("every declared VerificationReason is covered by ALL_VERIFICATION_REASONS (14 reasons, no drift)", () => {
    expect(ALL_VERIFICATION_REASONS.length).toBe(14);
    const asSet = new Set<VerificationReason>(ALL_VERIFICATION_REASONS);
    expect(asSet.size).toBe(14);
  });

  // --- Structural malformation (never crashes, never permits) --------

  it("rejects a non-object envelope", () => {
    expect(evaluateRuntimeReadiness(null).kind).toBe("invalid");
    expect(evaluateRuntimeReadiness(undefined).kind).toBe("invalid");
    expect(evaluateRuntimeReadiness("ready").kind).toBe("invalid");
    expect(evaluateRuntimeReadiness(42).kind).toBe("invalid");
    expect(evaluateRuntimeReadiness([]).kind).toBe("invalid");
  });

  it("rejects an unsupported schema version even when data looks fully ready", () => {
    const result = evaluateRuntimeReadiness(envelope(READY, "rehearsal-v3.v2-unreleased"));
    expect(result.kind).toBe("invalid");
  });

  it("rejects a null data field", () => {
    expect(evaluateRuntimeReadiness(envelope(null)).kind).toBe("invalid");
  });

  it("rejects a non-object data field", () => {
    expect(evaluateRuntimeReadiness(envelope("ready")).kind).toBe("invalid");
    expect(evaluateRuntimeReadiness(envelope(["ready"])).kind).toBe("invalid");
  });

  it("rejects data missing capturePermitted entirely", () => {
    const { capturePermitted: _omit, ...rest } = READY;
    expect(evaluateRuntimeReadiness(envelope(rest)).kind).toBe("invalid");
  });

  it("rejects a non-boolean capturePermitted", () => {
    expect(evaluateRuntimeReadiness(envelope({ ...READY, capturePermitted: "true" })).kind).toBe("invalid");
  });

  it("rejects an unrecognized state value", () => {
    expect(evaluateRuntimeReadiness(envelope({ ...READY, state: "pending" })).kind).toBe("invalid");
  });

  it("rejects a reasons field that is not an array", () => {
    expect(evaluateRuntimeReadiness(envelope({ ...BLOCKED, reasons: "live_provider_facts_absent" })).kind).toBe(
      "invalid",
    );
  });

  it("rejects a reasons array containing an unrecognized reason code", () => {
    expect(evaluateRuntimeReadiness(envelope({ ...BLOCKED, reasons: ["not_a_real_reason"] })).kind).toBe("invalid");
  });

  it("rejects a missing/empty checkedAt", () => {
    expect(evaluateRuntimeReadiness(envelope({ ...READY, checkedAt: "" })).kind).toBe("invalid");
    const { checkedAt: _omit, ...rest } = READY;
    expect(evaluateRuntimeReadiness(envelope(rest)).kind).toBe("invalid");
  });

  it("rejects a non-string expiresAt", () => {
    expect(evaluateRuntimeReadiness(envelope({ ...READY, expiresAt: 12345 })).kind).toBe("invalid");
  });

  // --- Coherence invariants: a shape-valid but contradictory decision -
  // must never be treated as permitted, even when capturePermitted
  // itself is literally `true` in the payload.

  it("never permits a payload claiming capturePermitted=true while state is blocked", () => {
    const result = evaluateRuntimeReadiness(envelope({ ...BLOCKED, capturePermitted: true }));
    expect(result.kind).not.toBe("permitted");
  });

  it("never permits a payload claiming capturePermitted=true while supported=false (unsupported provider contract)", () => {
    const result = evaluateRuntimeReadiness(envelope({ ...READY, supported: false }));
    expect(result.kind).not.toBe("permitted");
  });

  it("never permits a payload claiming capturePermitted=true while fresh=false", () => {
    const result = evaluateRuntimeReadiness(envelope({ ...READY, fresh: false }));
    expect(result.kind).not.toBe("permitted");
  });

  it("never permits a payload claiming capturePermitted=true while reasons is non-empty", () => {
    const result = evaluateRuntimeReadiness(envelope({ ...READY, reasons: ["stale"] }));
    expect(result.kind).not.toBe("permitted");
  });

  it("never permits a ready/capturePermitted=true payload missing expiresAt", () => {
    const { expiresAt: _omit, ...rest } = READY;
    const result = evaluateRuntimeReadiness(envelope(rest));
    expect(result.kind).not.toBe("permitted");
  });

  it("never permits a payload claiming state=ready with capturePermitted=false (inverse contradiction)", () => {
    const result = evaluateRuntimeReadiness(envelope({ ...READY, capturePermitted: false }));
    expect(result.kind).not.toBe("permitted");
  });

  it("a blocked decision may still be supported=true and fresh=false (e.g. a stale-only decision) and is correctly classified blocked, not invalid", () => {
    const stale: ReadinessStatus = {
      state: "blocked",
      supported: true,
      fresh: false,
      capturePermitted: false,
      reasons: ["stale"],
      checkedAt: "2026-01-01T00:00:00.000Z",
      expiresAt: "2026-01-01T00:05:00.000Z",
    };
    const result = evaluateRuntimeReadiness(envelope(stale), WITHIN_VALIDITY_CLOCK);
    expect(result.kind).toBe("blocked");
  });

  // --- Clock-based expiry (MAMBO-69249-03-01 remediation) --------------
  // A `capturePermitted: true` decision is only trustworthy relative to
  // the clock actually evaluating it, not only the clock that produced
  // it: `evaluateRuntimeReadiness` must re-derive expiry itself instead
  // of trusting a `capturePermitted: true`/`expiresAt` pair indefinitely.

  it("never permits a structurally/coherently ready decision once its expiresAt has passed, relative to the evaluating clock", () => {
    const result = evaluateRuntimeReadiness(envelope(READY), AFTER_EXPIRY_CLOCK);
    expect(result.kind).toBe("blocked");
  });

  it("permits the same decision an instant before expiry and blocks it an instant at/after expiry (boundary)", () => {
    const justBefore = evaluateRuntimeReadiness(envelope(READY), createFixedClock("2026-01-01T00:04:59.999Z"));
    const atExpiry = evaluateRuntimeReadiness(envelope(READY), createFixedClock("2026-01-01T00:05:00.000Z"));
    expect(justBefore.kind).toBe("permitted");
    expect(atExpiry.kind).toBe("blocked");
  });

  it("rejects a non-canonical/malformed expiresAt even when every other field looks ready", () => {
    const result = evaluateRuntimeReadiness(
      envelope({ ...READY, expiresAt: "2026-01-01 00:05:00.000Z" }),
      WITHIN_VALIDITY_CLOCK,
    );
    expect(result.kind).toBe("invalid");
  });

  it("rejects a non-canonical/malformed checkedAt even when every other field looks ready", () => {
    const result = evaluateRuntimeReadiness(
      envelope({ ...READY, checkedAt: "2026-01-01T00:00:30Z" }),
      WITHIN_VALIDITY_CLOCK,
    );
    expect(result.kind).toBe("invalid");
  });

  it("rejects a non-canonical/malformed checkedAt on a blocked decision too (checkedAt is validated independently of state)", () => {
    const result = evaluateRuntimeReadiness(envelope({ ...BLOCKED, checkedAt: "not-a-timestamp" }));
    expect(result.kind).toBe("invalid");
  });

  it("fails closed by default (no clock argument) once a decision's declared expiresAt is in the past relative to the real system clock", () => {
    const now = Date.now();
    const expiredByRealClock: ReadinessStatus = {
      ...READY,
      checkedAt: new Date(now - 10 * 60 * 1000).toISOString(),
      expiresAt: new Date(now - 60 * 1000).toISOString(),
    };
    const result = evaluateRuntimeReadiness(envelope(expiredByRealClock));
    expect(result.kind).toBe("blocked");
  });
});
