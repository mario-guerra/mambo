import { describe, it, expect } from "vitest";
import { createSession, transition, issueCapability, authorizePrimaryMint, getDiagnosticsSnapshot } from "@/src/authority";
import { resetAuthorityBeforeEachTest } from "./testHelpers";

resetAuthorityBeforeEachTest();

function mustOk<T extends { ok: true } | { ok: false }>(result: T): Extract<T, { ok: true }> {
  expect(result.ok).toBe(true);
  return result as Extract<T, { ok: true }>;
}

describe("capability redaction — typed outcomes, snapshots, diagnostics, assertions", () => {
  it("never includes the raw token in the authorization result", () => {
    const created = mustOk(createSession());
    transition(created.sessionId, "Authorized");
    const issued = mustOk(issueCapability(created.sessionId, "primary-mint"));
    const result = authorizePrimaryMint(created.sessionId, issued.token);
    expect(JSON.stringify(result)).not.toContain(issued.token);
    expect(Object.values(result)).not.toContain(issued.token);
  });

  it("never includes the raw token anywhere in a diagnostics snapshot", () => {
    const created = mustOk(createSession());
    transition(created.sessionId, "Authorized");
    const issued = mustOk(issueCapability(created.sessionId, "primary-mint"));
    const snapshot = mustOk(getDiagnosticsSnapshot(created.sessionId));
    expect(JSON.stringify(snapshot)).not.toContain(issued.token);
    for (const capability of snapshot.capabilities) {
      expect(capability).not.toHaveProperty("token");
      expect(capability.tokenRedacted).toBe(true);
    }
  });

  it("a denial result never carries a token field even when the presented credential was well-formed", () => {
    const created = mustOk(createSession());
    transition(created.sessionId, "Authorized");
    const result = authorizePrimaryMint(created.sessionId, "z".repeat(40));
    expect(result).not.toHaveProperty("token");
    expect(result).toEqual({ authorized: false, reason: "invalid-credential" });
  });
});
