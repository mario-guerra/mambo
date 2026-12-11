import { describe, it, expect } from "vitest";
import { createSession, transition, issueCapability, recordPrimaryMintOutcome, recordServerObservedSdpNegotiationFailure, isFallbackEligible } from "@/src/authority";
import { resetAuthorityBeforeEachTest } from "./testHelpers";

resetAuthorityBeforeEachTest();

function mustOk<T extends { ok: true } | { ok: false }>(result: T): Extract<T, { ok: true }> {
  expect(result.ok).toBe(true);
  return result as Extract<T, { ok: true }>;
}

function authorizedSession(): string {
  const created = mustOk(createSession());
  transition(created.sessionId, "Authorized");
  return created.sessionId;
}

describe("fallback eligibility — server-observed evidence only", () => {
  it("denies fallback-mint issuance before any qualifying evidence is recorded", () => {
    const sessionId = authorizedSession();
    expect(isFallbackEligible(sessionId)).toEqual({ ok: true, eligible: false });
    expect(issueCapability(sessionId, "fallback-mint")).toEqual({ ok: false, reason: "fallback-ineligible" });
  });

  it("becomes eligible once a server-observed qualifying primary-mint 5xx outcome is recorded", () => {
    const sessionId = authorizedSession();
    recordPrimaryMintOutcome(sessionId, 503);
    expect(isFallbackEligible(sessionId)).toEqual({ ok: true, eligible: true });
    expect(issueCapability(sessionId, "fallback-mint").ok).toBe(true);
  });

  it("does NOT become eligible on a non-5xx primary-mint outcome (2xx/3xx/4xx never qualify)", () => {
    const sessionId = authorizedSession();
    recordPrimaryMintOutcome(sessionId, 200);
    recordPrimaryMintOutcome(sessionId, 404);
    expect(isFallbackEligible(sessionId)).toEqual({ ok: true, eligible: false });
    expect(issueCapability(sessionId, "fallback-mint")).toEqual({ ok: false, reason: "fallback-ineligible" });
  });

  it("becomes eligible once the ratified server-owned SDP-negotiation failure evidence is recorded", () => {
    const sessionId = authorizedSession();
    recordServerObservedSdpNegotiationFailure(sessionId);
    expect(isFallbackEligible(sessionId)).toEqual({ ok: true, eligible: true });
    expect(issueCapability(sessionId, "fallback-mint").ok).toBe(true);
  });
});

describe("rejection of browser-originated fallback assertions", () => {
  it("recordPrimaryMintOutcome accepts only an HTTP status integer -- there is no field for a client-supplied reason/code/message", () => {
    const sessionId = authorizedSession();
    // @ts-expect-error -- deliberately probing that no extra argument / shape is accepted
    expect(() => recordPrimaryMintOutcome(sessionId, { status: 503, clientReported: true })).not.toThrow();
    // the malformed, non-integer "evidence" above must not have set eligibility
    expect(isFallbackEligible(sessionId)).toEqual({ ok: true, eligible: false });
  });

  it("recordServerObservedSdpNegotiationFailure's signature carries no payload parameter at all, so no browser-reported negotiation failure, event error, timeout, transport change, client failure, request field, or query parameter can ever be threaded through it", () => {
    expect(recordServerObservedSdpNegotiationFailure.length).toBe(1);
  });

  it("an out-of-range or non-integer status never sets eligibility (fails closed as `invalid-outcome`, not silently ignored as success)", () => {
    const sessionId = authorizedSession();
    expect(recordPrimaryMintOutcome(sessionId, 9999)).toEqual({ ok: false, reason: "invalid-outcome" });
    expect(recordPrimaryMintOutcome(sessionId, 503.5)).toEqual({ ok: false, reason: "invalid-outcome" });
    expect(isFallbackEligible(sessionId)).toEqual({ ok: true, eligible: false });
  });
});
