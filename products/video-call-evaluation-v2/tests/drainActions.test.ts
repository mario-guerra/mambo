import { describe, it, expect } from "vitest";
import {
  createSession,
  transition,
  issueCapability,
  authorizeRecordUsage,
  authorizeRecordEvidence,
  authorizeSettleOutstandingReservation,
  authorizeReleaseOutstandingReservation,
  authorizePrimaryMint,
  authorizeFallbackMint,
  authorizeEvaluation,
} from "@/src/authority";
import { resetAuthorityBeforeEachTest } from "./testHelpers";

resetAuthorityBeforeEachTest();

function mustOk<T extends { ok: true } | { ok: false }>(result: T): Extract<T, { ok: true }> {
  expect(result.ok).toBe(true);
  return result as Extract<T, { ok: true }>;
}

function sessionInFlushing(): string {
  const created = mustOk(createSession());
  transition(created.sessionId, "Authorized");
  transition(created.sessionId, "Active");
  transition(created.sessionId, "Flushing");
  return created.sessionId;
}

describe("drain action lifecycle restriction — permitted only in Flushing", () => {
  it("refuses to issue every drain capability before the session reaches Flushing", () => {
    const created = mustOk(createSession());
    transition(created.sessionId, "Authorized");
    for (const action of ["record-usage", "record-evidence", "settle-outstanding-reservation", "release-outstanding-reservation"] as const) {
      expect(issueCapability(created.sessionId, action)).toEqual({ ok: false, reason: "lifecycle-not-permitted" });
    }
    transition(created.sessionId, "Active");
    for (const action of ["record-usage", "record-evidence", "settle-outstanding-reservation", "release-outstanding-reservation"] as const) {
      expect(issueCapability(created.sessionId, action)).toEqual({ ok: false, reason: "lifecycle-not-permitted" });
    }
  });

  it("issues and authorizes every drain action once the session is Flushing", () => {
    const sessionId = sessionInFlushing();
    const recordUsage = mustOk(issueCapability(sessionId, "record-usage"));
    const recordEvidence = mustOk(issueCapability(sessionId, "record-evidence"));
    const settle = mustOk(issueCapability(sessionId, "settle-outstanding-reservation"));
    const release = mustOk(issueCapability(sessionId, "release-outstanding-reservation"));
    expect(authorizeRecordUsage(sessionId, recordUsage.token)).toEqual({ authorized: true });
    expect(authorizeRecordEvidence(sessionId, recordEvidence.token)).toEqual({ authorized: true });
    expect(authorizeSettleOutstandingReservation(sessionId, settle.token)).toEqual({ authorized: true });
    expect(authorizeReleaseOutstandingReservation(sessionId, release.token)).toEqual({ authorized: true });
  });

  it("refuses to authorize a drain action once the session has advanced past Flushing", () => {
    const sessionId = sessionInFlushing();
    const recordUsage = mustOk(issueCapability(sessionId, "record-usage"));
    transition(sessionId, "Evaluating");
    expect(authorizeRecordUsage(sessionId, recordUsage.token)).toEqual({ authorized: false, reason: "lifecycle-not-permitted" });
  });
});

describe("drain capabilities are excluded from chargeable actions", () => {
  it("a record-usage capability can never authorize primary-mint, fallback-mint, or evaluation (action-mismatch)", () => {
    const sessionId = sessionInFlushing();
    const recordUsage = mustOk(issueCapability(sessionId, "record-usage"));
    expect(authorizePrimaryMint(sessionId, recordUsage.token)).toEqual({ authorized: false, reason: "action-mismatch" });
    expect(authorizeFallbackMint(sessionId, recordUsage.token)).toEqual({ authorized: false, reason: "action-mismatch" });
    expect(authorizeEvaluation(sessionId, recordUsage.token)).toEqual({ authorized: false, reason: "action-mismatch" });
  });

  it("a flush-complete capability can never authorize a chargeable action", () => {
    const sessionId = sessionInFlushing();
    const flush = mustOk(issueCapability(sessionId, "flush-complete"));
    expect(authorizePrimaryMint(sessionId, flush.token)).toEqual({ authorized: false, reason: "action-mismatch" });
    expect(authorizeEvaluation(sessionId, flush.token)).toEqual({ authorized: false, reason: "action-mismatch" });
  });

  it("primary-mint/fallback-mint/evaluation capabilities cannot be issued while Flushing (disjoint lifecycle gating)", () => {
    const sessionId = sessionInFlushing();
    expect(issueCapability(sessionId, "primary-mint")).toEqual({ ok: false, reason: "lifecycle-not-permitted" });
    expect(issueCapability(sessionId, "fallback-mint")).toEqual({ ok: false, reason: "lifecycle-not-permitted" });
    expect(issueCapability(sessionId, "evaluation")).toEqual({ ok: false, reason: "lifecycle-not-permitted" });
  });
});
