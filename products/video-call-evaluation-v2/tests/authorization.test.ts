import { describe, it, expect } from "vitest";
import {
  createSession,
  transition,
  issueCapability,
  authorizePrimaryMint,
  authorizeFallbackMint,
  authorizeEvaluation,
  recordPrimaryMintOutcome,
  getActiveCapabilityActions,
  getDiagnosticsSnapshot,
} from "@/src/authority";
import { resetAuthorityBeforeEachTest } from "./testHelpers";

resetAuthorityBeforeEachTest();

function mustOk<T extends { ok: true } | { ok: false }>(result: T): Extract<T, { ok: true }> {
  expect(result.ok).toBe(true);
  return result as Extract<T, { ok: true }>;
}

function sessionAt(lifecycle: "Authorized" | "Evaluating"): string {
  const created = mustOk(createSession());
  transition(created.sessionId, "Authorized");
  if (lifecycle === "Evaluating") {
    transition(created.sessionId, "Active");
    transition(created.sessionId, "Flushing");
    transition(created.sessionId, "Evaluating");
  }
  return created.sessionId;
}

describe("synchronous single-use authorization — primary mint, fallback mint, evaluation", () => {
  it("authorizes primary-mint exactly once; the second presentation of the same token is `consumed`", () => {
    const sessionId = sessionAt("Authorized");
    const issued = mustOk(issueCapability(sessionId, "primary-mint"));
    expect(authorizePrimaryMint(sessionId, issued.token)).toEqual({ authorized: true });
    expect(authorizePrimaryMint(sessionId, issued.token)).toEqual({ authorized: false, reason: "consumed" });
  });

  it("authorizes fallback-mint exactly once after qualifying evidence, then consumed on replay", () => {
    const sessionId = sessionAt("Authorized");
    recordPrimaryMintOutcome(sessionId, 503);
    const issued = mustOk(issueCapability(sessionId, "fallback-mint"));
    expect(authorizeFallbackMint(sessionId, issued.token)).toEqual({ authorized: true });
    expect(authorizeFallbackMint(sessionId, issued.token)).toEqual({ authorized: false, reason: "consumed" });
  });

  it("authorizes evaluation exactly once; the second presentation is `consumed`", () => {
    const sessionId = sessionAt("Evaluating");
    const issued = mustOk(issueCapability(sessionId, "evaluation"));
    expect(authorizeEvaluation(sessionId, issued.token)).toEqual({ authorized: true });
    expect(authorizeEvaluation(sessionId, issued.token)).toEqual({ authorized: false, reason: "consumed" });
  });

  it("two independently-issued capabilities for the same action are each still exactly single-use", () => {
    const sessionId = sessionAt("Authorized");
    const first = mustOk(issueCapability(sessionId, "primary-mint"));
    const second = mustOk(issueCapability(sessionId, "primary-mint"));
    expect(authorizePrimaryMint(sessionId, first.token)).toEqual({ authorized: true });
    expect(authorizePrimaryMint(sessionId, second.token)).toEqual({ authorized: true });
    expect(authorizePrimaryMint(sessionId, first.token)).toEqual({ authorized: false, reason: "consumed" });
    expect(authorizePrimaryMint(sessionId, second.token)).toEqual({ authorized: false, reason: "consumed" });
  });
});

describe("credential validation — cross-session, action mismatch, and collapsed invalid-credential category", () => {
  it("rejects a token minted for one session when presented against a different session (`cross-session`)", () => {
    const sessionA = sessionAt("Authorized");
    const sessionB = sessionAt("Authorized");
    const issuedForA = mustOk(issueCapability(sessionA, "primary-mint"));
    expect(authorizePrimaryMint(sessionB, issuedForA.token)).toEqual({ authorized: false, reason: "cross-session" });
    // the token is still valid for its real session afterwards -- cross-session
    // presentation must not have consumed or otherwise mutated it.
    expect(authorizePrimaryMint(sessionA, issuedForA.token)).toEqual({ authorized: true });
  });

  it("rejects a token presented for an action other than the one it was issued for (`action-mismatch`)", () => {
    const sessionId = sessionAt("Authorized");
    const issued = mustOk(issueCapability(sessionId, "primary-mint"));
    expect(authorizeFallbackMint(sessionId, issued.token)).toEqual({ authorized: false, reason: "action-mismatch" });
  });

  it("collapses a missing credential into `invalid-credential`", () => {
    const sessionId = sessionAt("Authorized");
    expect(authorizePrimaryMint(sessionId, undefined)).toEqual({ authorized: false, reason: "invalid-credential" });
  });

  it("collapses a malformed credential (fails the token shape schema) into the same `invalid-credential` category", () => {
    const sessionId = sessionAt("Authorized");
    expect(authorizePrimaryMint(sessionId, "too-short")).toEqual({ authorized: false, reason: "invalid-credential" });
  });

  it("collapses an unknown (well-formed but never-issued) credential into the same `invalid-credential` category", () => {
    const sessionId = sessionAt("Authorized");
    const neverIssuedButWellFormed = "z".repeat(43);
    expect(authorizePrimaryMint(sessionId, neverIssuedButWellFormed)).toEqual({ authorized: false, reason: "invalid-credential" });
  });
});

describe("terminal-session invalidation", () => {
  it("invalidates an outstanding, never-used capability the instant its session reaches a terminal state", () => {
    const sessionId = sessionAt("Authorized");
    const issued = mustOk(issueCapability(sessionId, "primary-mint"));
    transition(sessionId, "Active");
    transition(sessionId, "Flushing");
    transition(sessionId, "TerminalFailure");
    expect(authorizePrimaryMint(sessionId, issued.token)).toEqual({ authorized: false, reason: "session-terminal" });
  });

  it("distinguishes terminal invalidation from an ordinary single-use `consumed` denial", () => {
    const sessionId = sessionAt("Evaluating");
    const issued = mustOk(issueCapability(sessionId, "evaluation"));
    // consume it normally first
    expect(authorizeEvaluation(sessionId, issued.token)).toEqual({ authorized: true });
    expect(authorizeEvaluation(sessionId, issued.token)).toEqual({ authorized: false, reason: "consumed" });
    transition(sessionId, "Results");
    // after terminal entry the SAME already-consumed token now reports the
    // terminal reason, not the ordinary single-use reason, because
    // invalidation is a distinct, independently observable event.
    expect(authorizeEvaluation(sessionId, issued.token)).toEqual({ authorized: false, reason: "session-terminal" });
  });

  it("prevents any later mint, drain, or evaluation authorization once terminal", () => {
    const sessionId = sessionAt("Authorized");
    transition(sessionId, "Active");
    transition(sessionId, "Flushing");
    transition(sessionId, "TerminalFailure");
    expect(issueCapability(sessionId, "primary-mint")).toEqual({ ok: false, reason: "session-terminal" });
    expect(issueCapability(sessionId, "record-usage")).toEqual({ ok: false, reason: "session-terminal" });
    expect(issueCapability(sessionId, "evaluation")).toEqual({ ok: false, reason: "session-terminal" });
  });

  it("removes every terminal capability's entry from both the global and the per-session token index, not just the per-action index", () => {
    const terminalSessionId = sessionAt("Authorized");
    const issuedPrimary = mustOk(issueCapability(terminalSessionId, "primary-mint"));
    transition(terminalSessionId, "Active");
    transition(terminalSessionId, "Flushing");
    // `record-usage` is a drain action, only issuable once `Flushing`.
    const issuedRecordUsage = mustOk(issueCapability(terminalSessionId, "record-usage"));

    // Sanity-check the indexes are populated before the terminal
    // transition, so the post-transition assertions below actually prove
    // removal rather than vacuous absence.
    const beforeActions = mustOk(getActiveCapabilityActions(terminalSessionId));
    expect(beforeActions.actions.sort()).toEqual(["primary-mint", "record-usage"].sort());
    const beforeSnapshot = mustOk(getDiagnosticsSnapshot(terminalSessionId));
    expect(beforeSnapshot.capabilities.length).toBe(2);

    transition(terminalSessionId, "TerminalFailure");

    // `session.capabilityIndexByAction` (per-action index) is cleared: no
    // action is reported as having any outstanding capability.
    const afterActions = mustOk(getActiveCapabilityActions(terminalSessionId));
    expect(afterActions.actions).toEqual([]);

    // `session.capabilitiesByToken` (per-session token index) is cleared:
    // the diagnostics snapshot, which iterates it directly, reports zero
    // capabilities instead of two terminal-but-still-indexed records.
    const afterSnapshot = mustOk(getDiagnosticsSnapshot(terminalSessionId));
    expect(afterSnapshot.capabilities).toEqual([]);

    // `state.capabilitiesByToken` (the global cross-session token index)
    // is cleared too: present the now-terminal-invalidated token under a
    // DIFFERENT, still-live session. If the global index still held the
    // record, this would resolve to `cross-session` (the record found,
    // owning session mismatched); because the entry is actually gone, it
    // instead collapses into `invalid-credential`, exactly like any other
    // unknown token -- proving the global index entry was removed, not
    // merely marked.
    const otherSessionId = sessionAt("Authorized");
    expect(authorizePrimaryMint(otherSessionId, issuedPrimary.token)).toEqual({ authorized: false, reason: "invalid-credential" });
    expect(authorizePrimaryMint(otherSessionId, issuedRecordUsage.token)).toEqual({ authorized: false, reason: "invalid-credential" });
  });
});
