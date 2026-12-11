import { describe, it, expect } from "vitest";
import { createSession, transition, issueCapability, authorizePrimaryMint, createManualClock, MAX_CAPABILITY_LIFETIME_MS } from "@/src/authority";
import { resetAuthorityBeforeEachTest } from "./testHelpers";

resetAuthorityBeforeEachTest();

function mustCreateAuthorizedSession(clock: ReturnType<typeof createManualClock>): string {
  const created = createSession({ clock });
  expect(created.ok).toBe(true);
  if (!created.ok) throw new Error("unreachable");
  transition(created.sessionId, "Authorized", { clock });
  return created.sessionId;
}

describe("capability expiration cap (operator-stated MAMBO-7528-02 Functional Requirement 4)", () => {
  it("caps a requested expiry at session start + 900 seconds, even when a far longer lifetime is requested", () => {
    const clock = createManualClock(1_000_000);
    const sessionId = mustCreateAuthorizedSession(clock);
    const issued = issueCapability(sessionId, "primary-mint", { clock, expiresInMs: 10 * MAX_CAPABILITY_LIFETIME_MS });
    expect(issued.ok).toBe(true);
    if (!issued.ok) return;
    expect(issued.expiresAtMs).toBe(1_000_000 + MAX_CAPABILITY_LIFETIME_MS);
  });

  it("issues a shorter-than-cap capability unmodified when a shorter lifetime is requested", () => {
    const clock = createManualClock(1_000_000);
    const sessionId = mustCreateAuthorizedSession(clock);
    const issued = issueCapability(sessionId, "primary-mint", { clock, expiresInMs: 30_000 });
    expect(issued.ok).toBe(true);
    if (!issued.ok) return;
    expect(issued.expiresAtMs).toBe(1_000_000 + 30_000);
  });

  it("fails closed (does not silently issue an already-expired capability) once the session is already past its 900-second ceiling", () => {
    const clock = createManualClock(0);
    const sessionId = mustCreateAuthorizedSession(clock);
    clock.advanceMs(MAX_CAPABILITY_LIFETIME_MS + 1);
    const issued = issueCapability(sessionId, "primary-mint", { clock, expiresInMs: 1_000 });
    expect(issued).toEqual({ ok: false, reason: "expired" });
  });

  it("denies authorization with `expired` once the clock passes a capability's expiresAtMs, even though it was never used", () => {
    const clock = createManualClock(0);
    const sessionId = mustCreateAuthorizedSession(clock);
    const issued = issueCapability(sessionId, "primary-mint", { clock, expiresInMs: 10_000 });
    expect(issued.ok).toBe(true);
    if (!issued.ok) return;
    clock.advanceMs(10_001);
    expect(authorizePrimaryMint(sessionId, issued.token, { clock })).toEqual({ authorized: false, reason: "expired" });
  });

  it("still authorizes a capability presented exactly at (not yet past) its expiry boundary", () => {
    const clock = createManualClock(0);
    const sessionId = mustCreateAuthorizedSession(clock);
    const issued = issueCapability(sessionId, "primary-mint", { clock, expiresInMs: 10_000 });
    expect(issued.ok).toBe(true);
    if (!issued.ok) return;
    clock.advanceMs(9_999);
    expect(authorizePrimaryMint(sessionId, issued.token, { clock })).toEqual({ authorized: true });
  });
});
