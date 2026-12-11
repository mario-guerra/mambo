import { describe, it, expect } from "vitest";
import { createSession, issueCapability, getOrCreateOperationRecord, transition, type RandomSource } from "@/src/authority";
import { installFixtureCapability } from "@/src/authority/fixtures";
import { resetAuthorityBeforeEachTest } from "./testHelpers";

resetAuthorityBeforeEachTest();

/**
 * A deliberately broken `RandomSource`: every seam is injectable
 * (MAMBO-7528-02-01 "Provide an injected clock seam"/random seam), so a
 * misconfigured or future-broken implementation must never have its
 * output trusted and stored just because it came from "the random seam".
 * Every generated identifier this product hands out is declared with a
 * schema (session identifiers, capability tokens, operation identifiers)
 * for exactly this reason -- the schema must actually run against what
 * the seam produces.
 */
const malformedRandom: RandomSource = {
  sessionId: () => "not-a-uuid",
  capabilityToken: () => "x",
  operationId: () => "not-a-uuid",
};

function mustOkSession(): string {
  const created = createSession();
  if (!created.ok) throw new Error("test setup: createSession failed");
  return created.sessionId;
}

describe("generated session/capability/operation values are validated against their declared schemas, not trusted blindly", () => {
  it("fails closed instead of storing a session id that does not conform to the session-id schema", () => {
    expect(() => createSession({ random: malformedRandom })).toThrow();
  });

  it("fails closed instead of storing a capability token that does not conform to the capability-token schema", () => {
    const sessionId = mustOkSession();
    transition(sessionId, "Authorized");
    expect(() => issueCapability(sessionId, "primary-mint", { random: malformedRandom })).toThrow();
  });

  it("fails closed instead of storing an operation id that does not conform to the operation-id schema", () => {
    const sessionId = mustOkSession();
    expect(() => getOrCreateOperationRecord(sessionId, "record-usage", "seq-1", { random: malformedRandom })).toThrow();
  });

  it("fails closed instead of storing a synthetic fixture capability token that does not conform to the capability-token schema", () => {
    const sessionId = mustOkSession();
    expect(() => installFixtureCapability({ sessionId, action: "primary-mint" }, { random: malformedRandom })).toThrow();
  });

  it("fails closed instead of storing a computed capability expiry that does not conform to the expiry schema (e.g. a non-finite requested lifetime)", () => {
    const sessionId = mustOkSession();
    transition(sessionId, "Authorized");
    expect(() => issueCapability(sessionId, "primary-mint", { expiresInMs: Number.NaN })).toThrow();
  });

  it("fails closed instead of storing a fixture-installed expiry that does not conform to the expiry schema", () => {
    const sessionId = mustOkSession();
    expect(() => installFixtureCapability({ sessionId, action: "primary-mint", expiresAtMs: Number.NaN })).toThrow();
  });
});
