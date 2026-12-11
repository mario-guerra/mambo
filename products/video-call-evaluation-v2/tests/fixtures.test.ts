import { describe, it, expect, afterEach, vi } from "vitest";
import { createSession, transition, authorizePrimaryMint, authorizeEvaluation } from "@/src/authority";
import { installFixtureCapability } from "@/src/authority/fixtures";
import { resetAuthorityBeforeEachTest } from "./testHelpers";

resetAuthorityBeforeEachTest();

function mustOk<T extends { ok: true } | { ok: false }>(result: T): Extract<T, { ok: true }> {
  expect(result.ok).toBe(true);
  return result as Extract<T, { ok: true }>;
}

describe("test/probe-only synthetic capability fixture seam", () => {
  it("installs a capability outside the normal issuance lifecycle gating, clearly marked with a `fixture:` prefix", () => {
    const created = mustOk(createSession()); // still "Prepared" -- primary-mint normally requires "Authorized"
    const fixture = mustOk(installFixtureCapability({ sessionId: created.sessionId, action: "primary-mint" }));
    expect(fixture.token.startsWith("fixture:")).toBe(true);
  });

  it("a fixture capability authorizes exactly like a production one through the same synchronous single-use seam", () => {
    const created = mustOk(createSession());
    transition(created.sessionId, "Authorized");
    transition(created.sessionId, "Active");
    transition(created.sessionId, "Flushing");
    transition(created.sessionId, "Evaluating");
    const fixture = mustOk(installFixtureCapability({ sessionId: created.sessionId, action: "evaluation" }));
    expect(authorizeEvaluation(created.sessionId, fixture.token)).toEqual({ authorized: true });
    expect(authorizeEvaluation(created.sessionId, fixture.token)).toEqual({ authorized: false, reason: "consumed" });
  });

  it("lets a test directly install an already-expired fixture to exercise expiry without waiting on a real clock", () => {
    const created = mustOk(createSession());
    const fixture = mustOk(installFixtureCapability({ sessionId: created.sessionId, action: "primary-mint", expiresAtMs: 1 }));
    expect(authorizePrimaryMint(created.sessionId, fixture.token)).toEqual({ authorized: false, reason: "expired" });
  });

  it("lets a test directly install a capability bound to a different session, for cross-session-substitution tests", () => {
    const created = mustOk(createSession());
    const other = mustOk(createSession());
    const fixture = mustOk(installFixtureCapability({ sessionId: other.sessionId, action: "primary-mint" }));
    expect(authorizePrimaryMint(created.sessionId, fixture.token)).toEqual({ authorized: false, reason: "cross-session" });
  });

  describe("fail-closed outside test/probe environments", () => {
    const originalNodeEnv = process.env.NODE_ENV;
    afterEach(() => {
      vi.stubEnv("NODE_ENV", originalNodeEnv ?? "test");
    });

    it("throws instead of installing a fixture when NODE_ENV is production", () => {
      const created = mustOk(createSession());
      vi.stubEnv("NODE_ENV", "production");
      expect(() => installFixtureCapability({ sessionId: created.sessionId, action: "primary-mint" })).toThrow();
    });
  });
});
