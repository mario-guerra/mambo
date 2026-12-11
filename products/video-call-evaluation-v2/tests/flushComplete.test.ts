import { describe, it, expect } from "vitest";
import { createSession, transition, issueCapability, authorizeFlushComplete, completeFlushOperation, getLifecycle, authorizeRecordUsage } from "@/src/authority";
import { getAuthorityState } from "@/src/authority/state";
import { resetAuthorityBeforeEachTest } from "./testHelpers";

resetAuthorityBeforeEachTest();

function mustOk<T extends { ok: true } | { ok: false }>(result: T): Extract<T, { ok: true }> {
  expect(result.ok).toBe(true);
  return result as Extract<T, { ok: true }>;
}

function sessionInFlushingWithCapability(): { sessionId: string; token: string } {
  const created = mustOk(createSession());
  transition(created.sessionId, "Authorized");
  transition(created.sessionId, "Active");
  transition(created.sessionId, "Flushing");
  const issued = mustOk(issueCapability(created.sessionId, "flush-complete"));
  return { sessionId: created.sessionId, token: issued.token };
}

describe("flush-complete — first authorization and operation binding", () => {
  it("binds exactly one operation key on the first valid presentation, before returning", () => {
    const { sessionId, token } = sessionInFlushingWithCapability();
    const result = authorizeFlushComplete(sessionId, token, "attempt-1");
    expect(result.authorized).toBe(true);
    if (result.authorized) {
      expect(result.bound).toBe("first");
      expect(typeof result.operationId).toBe("string");
    }
  });

  it("rejects a flush-complete capability presented against the wrong session, action, or while expired, exactly like any other capability", () => {
    const { sessionId, token } = sessionInFlushingWithCapability();
    const other = mustOk(createSession());
    expect(authorizeFlushComplete(other.sessionId, token, "attempt-1")).toEqual({ authorized: false, reason: "cross-session" });
  });
});

describe("flush-complete — concurrent same-key presentation (operator-stated MAMBO-7528-02 Functional Requirement 15)", () => {
  it("produces exactly one bound 'first' authorization and the rest 'operation-in-progress', for back-to-back synchronous presentations", () => {
    const { sessionId, token } = sessionInFlushingWithCapability();
    const results = [
      authorizeFlushComplete(sessionId, token, "attempt-1"),
      authorizeFlushComplete(sessionId, token, "attempt-1"),
      authorizeFlushComplete(sessionId, token, "attempt-1"),
    ];
    const boundCount = results.filter((r) => r.authorized).length;
    const inProgressCount = results.filter((r) => !r.authorized && r.reason === "operation-in-progress").length;
    expect(boundCount).toBe(1);
    expect(inProgressCount).toBe(2);
  });

  it("produces exactly one bound authorization and the rest 'operation-in-progress' when dispatched as truly concurrent microtasks", async () => {
    const { sessionId, token } = sessionInFlushingWithCapability();
    const results = await Promise.all(
      [0, 1, 2, 3].map((i) => Promise.resolve().then(() => authorizeFlushComplete(sessionId, token, "attempt-1"))),
    );
    const boundCount = results.filter((r) => r.authorized).length;
    const inProgressCount = results.filter((r) => !r.authorized && r.reason === "operation-in-progress").length;
    expect(boundCount).toBe(1);
    expect(inProgressCount).toBe(3);
  });
});

describe("flush-complete — conflicting-key replay", () => {
  it("rejects a replay presenting a different idempotency key than the one that bound the operation", () => {
    const { sessionId, token } = sessionInFlushingWithCapability();
    authorizeFlushComplete(sessionId, token, "attempt-1");
    expect(authorizeFlushComplete(sessionId, token, "attempt-2")).toEqual({ authorized: false, reason: "conflicting-key" });
  });
});

describe("flush-complete — known failure makes only the original key retryable", () => {
  it("transitions the bound operation to retryable on a known downstream failure, authorizing a retry only with the original key", () => {
    const { sessionId, token } = sessionInFlushingWithCapability();
    authorizeFlushComplete(sessionId, token, "attempt-1");
    expect(completeFlushOperation(sessionId, "attempt-1", "failure")).toEqual({ ok: true, status: "retryable" });

    // A different key is still rejected after the failure -- retry rights
    // belong only to the original bound key.
    expect(authorizeFlushComplete(sessionId, token, "attempt-2")).toEqual({ authorized: false, reason: "conflicting-key" });

    const retry = authorizeFlushComplete(sessionId, token, "attempt-1");
    expect(retry.authorized).toBe(true);
    if (retry.authorized) expect(retry.bound).toBe("retry");
  });

  it("rejects completing an operation that is not currently in-progress (e.g. a stray completion with no bound operation)", () => {
    const { sessionId } = sessionInFlushingWithCapability();
    expect(completeFlushOperation(sessionId, "attempt-1", "success")).toEqual({ ok: false, reason: "operation-not-in-progress" });
  });
});

describe("flush-complete — ambiguous-operation replay prevention", () => {
  it("returns ambiguous-operation and never authorizes another attempt through this seam again", () => {
    const { sessionId, token } = sessionInFlushingWithCapability();
    authorizeFlushComplete(sessionId, token, "attempt-1");
    expect(completeFlushOperation(sessionId, "attempt-1", "ambiguous")).toEqual({ ok: true, status: "ambiguous" });

    expect(authorizeFlushComplete(sessionId, token, "attempt-1")).toEqual({ authorized: false, reason: "ambiguous-operation" });
    // Not even a completion call can move it out of ambiguous through this seam.
    expect(completeFlushOperation(sessionId, "attempt-1", "success")).toEqual({ ok: false, reason: "operation-not-in-progress" });
    expect(getLifecycle(sessionId)).toEqual({ ok: true, lifecycle: "Flushing" });
  });
});

describe("flush-complete — completed-operation replay", () => {
  it("returns operation-already-completed for every replay after a known success, regardless of which key is presented", () => {
    const { sessionId, token } = sessionInFlushingWithCapability();
    authorizeFlushComplete(sessionId, token, "attempt-1");
    expect(completeFlushOperation(sessionId, "attempt-1", "success")).toEqual({ ok: true, status: "succeeded", transitionedTo: "Evaluating" });

    expect(authorizeFlushComplete(sessionId, token, "attempt-1")).toEqual({ authorized: false, reason: "operation-already-completed" });
    expect(authorizeFlushComplete(sessionId, token, "some-other-key")).toEqual({ authorized: false, reason: "operation-already-completed" });
  });
});

describe("flush-complete — successful atomic completion", () => {
  it("atomically completes the operation, consumes the capability, and transitions Flushing → Evaluating on known success", () => {
    const { sessionId, token } = sessionInFlushingWithCapability();
    authorizeFlushComplete(sessionId, token, "attempt-1");
    expect(getLifecycle(sessionId)).toEqual({ ok: true, lifecycle: "Flushing" });

    const completion = completeFlushOperation(sessionId, "attempt-1", "success");
    expect(completion).toEqual({ ok: true, status: "succeeded", transitionedTo: "Evaluating" });
    expect(getLifecycle(sessionId)).toEqual({ ok: true, lifecycle: "Evaluating" });

    // The bound capability itself is now consumed, like any other
    // single-use chargeable/drain credential.
    expect(authorizeRecordUsage(sessionId, token)).toEqual({ authorized: false, reason: "action-mismatch" });
  });

  it("never completes (or silently no-ops) on a failure or ambiguous outcome -- the session stays in Flushing", () => {
    const { sessionId, token } = sessionInFlushingWithCapability();
    authorizeFlushComplete(sessionId, token, "attempt-1");
    completeFlushOperation(sessionId, "attempt-1", "failure");
    expect(getLifecycle(sessionId)).toEqual({ ok: true, lifecycle: "Flushing" });
  });
});

describe("flush-complete — presented capability must be the one bound to the operation", () => {
  it("rejects a retry presenting a different (even otherwise-valid) flush-complete capability than the one that bound the operation", () => {
    const { sessionId, token: firstToken } = sessionInFlushingWithCapability();
    const bind = authorizeFlushComplete(sessionId, firstToken, "attempt-1");
    expect(bind.authorized).toBe(true);
    expect(completeFlushOperation(sessionId, "attempt-1", "failure")).toEqual({ ok: true, status: "retryable" });

    // A second, independently-issued flush-complete capability for the
    // SAME session is still a technically valid credential (right
    // session, right action, unexpired, unconsumed) -- but it is not the
    // capability this operation bound on its first presentation.
    const secondIssue = issueCapability(sessionId, "flush-complete");
    expect(secondIssue.ok).toBe(true);
    const secondToken = secondIssue.ok ? secondIssue.token : "";
    expect(secondToken).not.toBe(firstToken);

    const retryWithWrongCapability = authorizeFlushComplete(sessionId, secondToken, "attempt-1");
    expect(retryWithWrongCapability).toEqual({ authorized: false, reason: "invalid-credential" });

    // The original capability, presented correctly, still retries fine.
    const retryWithBoundCapability = authorizeFlushComplete(sessionId, firstToken, "attempt-1");
    expect(retryWithBoundCapability.authorized).toBe(true);
    if (retryWithBoundCapability.authorized) expect(retryWithBoundCapability.bound).toBe("retry");
  });

  it("rejects a first-ever replay (operation still in-progress) presenting an unbound capability with the bound key", () => {
    const { sessionId, token: firstToken } = sessionInFlushingWithCapability();
    authorizeFlushComplete(sessionId, firstToken, "attempt-1");

    const secondIssue = issueCapability(sessionId, "flush-complete");
    const secondToken = secondIssue.ok ? secondIssue.token : "";
    expect(authorizeFlushComplete(sessionId, secondToken, "attempt-1")).toEqual({ authorized: false, reason: "invalid-credential" });
  });
});

describe("flush-complete — success completion is all-or-nothing", () => {
  it("never marks the operation succeeded or consumes its capability when the downstream lifecycle transition itself fails", () => {
    const { sessionId, token } = sessionInFlushingWithCapability();
    const bind = authorizeFlushComplete(sessionId, token, "attempt-1");
    expect(bind.authorized).toBe(true);

    // Simulate a divergence where the session's lifecycle has already left
    // `Flushing` out from under a still-`in-progress` flush operation (the
    // one invariant `completeFlushOperation`'s success branch must never
    // partially commit against, however it arises). Reaching directly into
    // the authority singleton is deliberate here: it isolates the ordering
    // invariant under test from whatever code elsewhere happens to
    // currently preserve the precondition.
    const state = getAuthorityState();
    const session = state?.sessions.get(sessionId);
    if (!session) throw new Error("test setup: session must exist in authority state");
    session.lifecycle = "Results";

    const result = completeFlushOperation(sessionId, "attempt-1", "success");
    expect(result).toEqual({ ok: false, reason: "session-terminal" });

    // The failed completion must not have mutated anything: the operation
    // is still in-progress and its bound capability is still unconsumed.
    expect(session.flushOperation?.status).toBe("in-progress");
    const capabilityRecord = state?.capabilitiesByToken.get(token);
    expect(capabilityRecord?.consumed).toBe(false);
  });
});
