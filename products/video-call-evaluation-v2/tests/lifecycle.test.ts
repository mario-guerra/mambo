import { describe, it, expect } from "vitest";
import { createSession, transition, getLifecycle } from "@/src/authority";
import { resetAuthorityBeforeEachTest, NEVER_ISSUED_SESSION_ID } from "./testHelpers";

resetAuthorityBeforeEachTest();

function mustCreateSession(): string {
  const created = createSession();
  expect(created.ok).toBe(true);
  if (!created.ok) throw new Error("unreachable");
  return created.sessionId;
}

describe("session lifecycle — permitted transitions", () => {
  it("walks the full ratified path Prepared → Authorized → Active → Flushing → Evaluating → Results", () => {
    const sessionId = mustCreateSession();
    expect(getLifecycle(sessionId)).toEqual({ ok: true, lifecycle: "Prepared" });

    for (const to of ["Authorized", "Active", "Flushing", "Evaluating", "Results"] as const) {
      const result = transition(sessionId, to);
      expect(result).toMatchObject({ ok: true, to });
    }
    expect(getLifecycle(sessionId)).toEqual({ ok: true, lifecycle: "Results" });
  });

  it("permits Flushing → TerminalFailure", () => {
    const sessionId = mustCreateSession();
    transition(sessionId, "Authorized");
    transition(sessionId, "Active");
    transition(sessionId, "Flushing");
    expect(transition(sessionId, "TerminalFailure")).toMatchObject({ ok: true, to: "TerminalFailure" });
  });

  it("permits Evaluating → TerminalFailure", () => {
    const sessionId = mustCreateSession();
    transition(sessionId, "Authorized");
    transition(sessionId, "Active");
    transition(sessionId, "Flushing");
    transition(sessionId, "Evaluating");
    expect(transition(sessionId, "TerminalFailure")).toMatchObject({ ok: true, to: "TerminalFailure" });
  });
});

describe("session lifecycle — forbidden transitions rejected", () => {
  it("rejects skipping a state (Prepared → Active)", () => {
    const sessionId = mustCreateSession();
    expect(transition(sessionId, "Active")).toEqual({ ok: false, reason: "transition-not-permitted" });
  });

  it("rejects every reverse transition", () => {
    const sessionId = mustCreateSession();
    transition(sessionId, "Authorized");
    expect(transition(sessionId, "Prepared")).toEqual({ ok: false, reason: "transition-not-permitted" });
  });

  it("rejects Active → TerminalFailure (only Flushing and Evaluating may exit to it)", () => {
    const sessionId = mustCreateSession();
    transition(sessionId, "Authorized");
    transition(sessionId, "Active");
    expect(transition(sessionId, "TerminalFailure")).toEqual({ ok: false, reason: "transition-not-permitted" });
  });

  it("rejects Flushing → Results directly (Evaluating must come between)", () => {
    const sessionId = mustCreateSession();
    transition(sessionId, "Authorized");
    transition(sessionId, "Active");
    transition(sessionId, "Flushing");
    expect(transition(sessionId, "Results")).toEqual({ ok: false, reason: "transition-not-permitted" });
  });

  it("rejects transitions for an unknown session", () => {
    expect(transition(NEVER_ISSUED_SESSION_ID, "Authorized")).toEqual({ ok: false, reason: "unknown-session" });
  });
});

describe("terminal dominance", () => {
  it("rejects every transition out of Results, including to TerminalFailure", () => {
    const sessionId = mustCreateSession();
    transition(sessionId, "Authorized");
    transition(sessionId, "Active");
    transition(sessionId, "Flushing");
    transition(sessionId, "Evaluating");
    transition(sessionId, "Results");
    expect(transition(sessionId, "TerminalFailure")).toEqual({ ok: false, reason: "session-terminal" });
    expect(transition(sessionId, "Evaluating")).toEqual({ ok: false, reason: "session-terminal" });
  });

  it("rejects every transition out of TerminalFailure, including to Results", () => {
    const sessionId = mustCreateSession();
    transition(sessionId, "Authorized");
    transition(sessionId, "Active");
    transition(sessionId, "Flushing");
    transition(sessionId, "TerminalFailure");
    expect(transition(sessionId, "Results")).toEqual({ ok: false, reason: "session-terminal" });
    expect(transition(sessionId, "Evaluating")).toEqual({ ok: false, reason: "session-terminal" });
  });
});
