import { describe, expect, it } from "vitest";

import { SessionRepository } from "./repository";
import type {
  CreateSessionInput,
  SessionBounds,
  SessionRecord,
  SessionResult,
  TransitionOutcome,
} from "./lifecycle";

const CREATED_AT = "2026-12-25T00:00:00.000Z";
const NOW = "2026-12-25T00:00:00.000Z";

function mutableClock(initial: string) {
  let current = initial;
  return {
    now: () => current,
    set: (next: string) => {
      current = next;
    },
  };
}

function requireSession(result: SessionResult): SessionRecord {
  if (!result.ok) throw new Error(`expected session, got ${result.error}`);
  return result.session;
}

function requireTransition(
  outcome: TransitionOutcome,
): Extract<TransitionOutcome, { ok: true }> {
  if (!outcome.ok) {
    throw new Error(`expected accepted transition, got ${outcome.error}`);
  }
  return outcome;
}

function createAdmitted(
  repository: SessionRepository,
  sessionId: string,
  bounds: SessionBounds = { durationMinutes: 10, spendCapDollars: 3 },
): SessionRecord {
  return requireSession(
    repository.createSession({ sessionId, bounds }),
  );
}

function advanceToEvaluation(
  repository: SessionRepository,
  sessionId: string,
): void {
  requireTransition(repository.transition(sessionId, "start"));
  requireTransition(repository.transition(sessionId, "end"));
  requireTransition(repository.transition(sessionId, "provider_stop_confirmed"));
  requireTransition(repository.transition(sessionId, "settle"));
  requireTransition(repository.transition(sessionId, "request_evaluation"));
}

describe("SessionRepository admission", () => {
  it("initializes the admitted record and reserves exact cents for every cap", () => {
    const clock = mutableClock(CREATED_AT);
    let nextId = 0;
    const repository = new SessionRepository({
      now: clock.now,
      generateSessionId: () => `session-${++nextId}`,
    });

    for (const spendCapDollars of [1, 2, 3, 4, 5] as const) {
      const result = repository.createSession({
        bounds: { durationMinutes: 10, spendCapDollars },
      });
      expect(result.ok).toBe(true);
      if (!result.ok) continue;
      const session = result.session;

      expect(session.sessionId).toBe(`session-${spendCapDollars}`);
      expect(session.phase).toBe("admitted");
      expect(session.bounds).toEqual({
        durationMinutes: 10,
        spendCapDollars,
      });
      expect(session.reservationCents).toBe(spendCapDollars * 100);
      expect(session.authorizationGeneration).toBe(1);
      expect(session.relayAuthorized).toBe(false);
      expect(session.captureStopped).toBe(false);
      expect(session.relayStopped).toBe(false);
      expect(session.settlementState).toBe("none");
      expect(session.retryCount).toBe(0);
      expect(session.processEpoch).toBe(repository.currentProcessEpoch());
      expect(session.processEpoch).toBe(0);
      expect(session.createdAt).toBe(CREATED_AT);
      expect(session.expiresAt).toBe("2026-12-26T00:00:00.000Z");
      expect(session.stopReason).toBeNull();
      expect(session.stoppedAt).toBeNull();
    }
  });

  it("stores only the allowed SessionRecord fields and no media or persistence field", () => {
    const repository = new SessionRepository({
      now: () => CREATED_AT,
      generateSessionId: () => "shape-session",
    });
    const session = requireSession(
      repository.createSession({
        bounds: { durationMinutes: 5, spendCapDollars: 2 },
      }),
    );

    expect(Object.keys(session).sort()).toEqual(
      [
        "authorizationGeneration",
        "bounds",
        "captureStopped",
        "createdAt",
        "expiresAt",
        "phase",
        "processEpoch",
        "relayAuthorized",
        "relayStopped",
        "reservationCents",
        "retryCount",
        "sessionId",
        "settlementState",
        "stopReason",
        "stoppedAt",
      ].sort(),
    );
    for (const forbidden of [
      "rawMedia",
      "media",
      "mediaUrl",
      "transcript",
      "frame",
      "frames",
      "persistence",
      "persisted",
      "storage",
    ]) {
      expect(session).not.toHaveProperty(forbidden);
    }
  });

  it("rejects malformed admission input and stores nothing", () => {
    const clock = mutableClock(CREATED_AT);
    const repository = new SessionRepository({
      now: clock.now,
      generateSessionId: () => "generated-unused",
    });

    const invalidInputs: unknown[] = [
      null,
      { bounds: { durationMinutes: 20, spendCapDollars: 3 }, sessionId: "bad-1" },
      { bounds: { durationMinutes: 10, spendCapDollars: 6 }, sessionId: "bad-2" },
      { bounds: { durationMinutes: 10, spendCapDollars: 3 }, sessionId: "" },
      {
        bounds: { durationMinutes: 10, spendCapDollars: 3 },
        sessionId: "bad-3",
        expiresAt: "2026-02-30T00:00:00.000Z",
      },
      {
        bounds: { durationMinutes: 10, spendCapDollars: 3 },
        sessionId: "bad-4",
        expiresAt: CREATED_AT,
      },
      {
        bounds: { durationMinutes: 10, spendCapDollars: 3 },
        sessionId: "bad-5",
        expiresAt: "2026-12-24T23:59:59.999Z",
      },
    ];

    for (const input of invalidInputs) {
      const result = repository.createSession(
        input as unknown as CreateSessionInput,
      );
      expect(result.ok).toBe(false);
      if (!result.ok) expect(result.error).toBe("MALFORMED_INPUT");
    }

    for (const id of ["bad-1", "bad-2", "bad-3", "bad-4", "bad-5"]) {
      const lookup = repository.getSession(id);
      expect(lookup.ok).toBe(false);
      if (!lookup.ok) expect(lookup.error).toBe("SESSION_NOT_FOUND");
    }
  });

  it("rejects a duplicate explicit session id without overwriting the original", () => {
    const repository = new SessionRepository({ now: () => CREATED_AT });
    const original = createAdmitted(repository, "dup", {
      durationMinutes: 5,
      spendCapDollars: 1,
    });

    const duplicate = repository.createSession({
      sessionId: "dup",
      bounds: { durationMinutes: 15, spendCapDollars: 5 },
    });
    expect(duplicate.ok).toBe(false);
    if (!duplicate.ok) expect(duplicate.error).toBe("MALFORMED_INPUT");

    const stored = requireSession(repository.getSession("dup"));
    expect(stored).toBe(original);
    expect(stored.bounds).toEqual({ durationMinutes: 5, spendCapDollars: 1 });
    expect(stored.reservationCents).toBe(100);
  });

  it("uses injected id generator, explicit expiry, and detects generated collisions", () => {
    const clock = mutableClock(CREATED_AT);
    let nextId = 0;
    const repository = new SessionRepository({
      now: clock.now,
      generateSessionId: () => `generated-${++nextId}`,
    });

    const first = requireSession(
      repository.createSession({ bounds: { durationMinutes: 10, spendCapDollars: 3 } }),
    );
    const second = requireSession(
      repository.createSession({
        bounds: { durationMinutes: 15, spendCapDollars: 4 },
        expiresAt: "2026-12-25T06:00:00.000Z",
      }),
    );
    expect(first.sessionId).toBe("generated-1");
    expect(second.sessionId).toBe("generated-2");
    expect(second.expiresAt).toBe("2026-12-25T06:00:00.000Z");

    const colliding = new SessionRepository({
      now: () => CREATED_AT,
      generateSessionId: () => "same-id",
    });
    const original = requireSession(
      colliding.createSession({ bounds: { durationMinutes: 10, spendCapDollars: 2 } }),
    );
    const secondCreate = colliding.createSession({
      bounds: { durationMinutes: 10, spendCapDollars: 5 },
    });
    expect(secondCreate.ok).toBe(false);
    if (!secondCreate.ok) expect(secondCreate.error).toBe("MALFORMED_INPUT");
    expect(requireSession(colliding.getSession("same-id"))).toBe(original);
  });

  it("validates repository options fail-closed", () => {
    expect(
      () => new SessionRepository({ maxEvaluationRetries: -1 }),
    ).toThrow(RangeError);
    expect(() => new SessionRepository({ processEpoch: 1.5 })).toThrow(
      RangeError,
    );
    expect(() => new SessionRepository({ sessionTtlMs: 0 })).toThrow(
      RangeError,
    );
    expect(
      () =>
        new SessionRepository({
          now: "not-a-function" as unknown as () => string,
        }),
    ).toThrow(TypeError);
  });
});

describe("SessionRepository lookups and process loss", () => {
  it("returns SESSION_NOT_FOUND for unknown session ids", () => {
    const repository = new SessionRepository({ now: () => CREATED_AT });
    const lookup = repository.getSession("missing");
    expect(lookup.ok).toBe(false);
    if (!lookup.ok) expect(lookup.error).toBe("SESSION_NOT_FOUND");

    const transition = repository.transition("missing", "start");
    expect(transition.ok).toBe(false);
    if (!transition.ok) {
      expect(transition.error).toBe("SESSION_NOT_FOUND");
      expect(transition.session).toBeNull();
    }
  });

  it("isolates state per repository instance", () => {
    const repositoryA = new SessionRepository({
      now: () => CREATED_AT,
      generateSessionId: () => "shared-id",
    });
    const repositoryB = new SessionRepository({ now: () => CREATED_AT });
    createAdmitted(repositoryA, "shared-id");

    const lookup = repositoryB.getSession("shared-id");
    expect(lookup.ok).toBe(false);
    if (!lookup.ok) expect(lookup.error).toBe("SESSION_NOT_FOUND");
  });

  it("increments the process epoch on simulated process loss and returns SESSION_LOST for stale records", () => {
    const clock = mutableClock(CREATED_AT);
    let nextId = 0;
    const repository = new SessionRepository({
      now: clock.now,
      generateSessionId: () => `epoch-session-${++nextId}`,
    });

    const first = requireSession(
      repository.createSession({ bounds: { durationMinutes: 10, spendCapDollars: 3 } }),
    );
    expect(first.processEpoch).toBe(0);
    expect(repository.currentProcessEpoch()).toBe(0);

    const newEpoch = repository.simulateProcessLoss();
    expect(newEpoch).toBe(1);
    expect(repository.currentProcessEpoch()).toBe(1);

    const staleLookup = repository.getSession(first.sessionId);
    expect(staleLookup.ok).toBe(false);
    if (!staleLookup.ok) expect(staleLookup.error).toBe("SESSION_LOST");

    const staleTransition = repository.transition(first.sessionId, "start");
    expect(staleTransition.ok).toBe(false);
    if (!staleTransition.ok) {
      expect(staleTransition.error).toBe("SESSION_LOST");
      expect(staleTransition.session?.phase).toBe("admitted");
    }

    const second = requireSession(
      repository.createSession({ bounds: { durationMinutes: 10, spendCapDollars: 3 } }),
    );
    expect(second.processEpoch).toBe(1);
    expect(requireSession(repository.getSession(second.sessionId)).phase).toBe(
      "admitted",
    );

    expect(repository.simulateProcessLoss()).toBe(2);
    for (const staleId of [first.sessionId, second.sessionId]) {
      const lookup = repository.getSession(staleId);
      expect(lookup.ok).toBe(false);
      if (!lookup.ok) expect(lookup.error).toBe("SESSION_LOST");
    }
  });

  it("returns SESSION_EXPIRED past expiresAt and leaves the stored record unchanged", () => {
    const clock = mutableClock(CREATED_AT);
    const repository = new SessionRepository({
      now: clock.now,
      generateSessionId: () => "expiry-session",
    });
    createAdmitted(repository, "expiry-session");
    const started = requireTransition(
      repository.transition("expiry-session", "start"),
    ).session;

    clock.set("2026-12-25T23:59:59.999Z");
    expect(requireSession(repository.getSession("expiry-session")).phase).toBe(
      "active",
    );

    clock.set("2026-12-26T00:00:00.000Z");
    const lookup = repository.getSession("expiry-session");
    expect(lookup.ok).toBe(false);
    if (!lookup.ok) expect(lookup.error).toBe("SESSION_EXPIRED");

    const blocked = repository.transition("expiry-session", "end");
    expect(blocked.ok).toBe(false);
    if (!blocked.ok) {
      expect(blocked.error).toBe("SESSION_EXPIRED");
      expect(blocked.session).toBe(started);
    }

    clock.set("2026-12-25T23:59:59.999Z");
    expect(requireSession(repository.getSession("expiry-session"))).toBe(started);
  });
});

describe("SessionRepository transitions", () => {
  it("walks accepted end, settlement, evaluation, and report completion", () => {
    const repository = new SessionRepository({ now: () => NOW });
    const created = createAdmitted(repository, "path-1");

    const started = requireTransition(repository.transition("path-1", "start"));
    expect(started.session.phase).toBe("active");
    expect(started.session.authorizationGeneration).toBe(2);
    expect(started.session.relayAuthorized).toBe(true);

    const ending = requireTransition(repository.transition("path-1", "end"));
    expect(ending.session.phase).toBe("ending");
    expect(ending.session.stopReason).toBe("end");
    expect(ending.session.stoppedAt).toBe(NOW);
    expect(ending.session.relayAuthorized).toBe(false);
    expect(ending.session.captureStopped).toBe(true);
    expect(ending.session.relayStopped).toBe(true);

    const settling = requireTransition(
      repository.transition("path-1", "provider_stop_confirmed"),
    );
    expect(settling.session.phase).toBe("settling");
    expect(settling.session.settlementState).toBe("pending");

    const settled = requireTransition(repository.transition("path-1", "settle"));
    expect(settled.session.phase).toBe("settled");
    expect(settled.session.settlementState).toBe("settled");

    const evaluating = requireTransition(
      repository.transition("path-1", "request_evaluation"),
    );
    expect(evaluating.session.phase).toBe("evaluating");

    const reportReady = requireTransition(
      repository.transition("path-1", "evaluation_succeeded"),
    );
    expect(reportReady.session.phase).toBe("report_ready");
    expect(requireSession(repository.getSession("path-1"))).toBe(
      reportReady.session,
    );
    expect(created.phase).toBe("admitted");
  });

  it("supports the released and unsettled settlement branches", () => {
    const repository = new SessionRepository({ now: () => NOW });
    createAdmitted(repository, "released-1");
    requireTransition(repository.transition("released-1", "start"));
    requireTransition(repository.transition("released-1", "end"));
    requireTransition(
      repository.transition("released-1", "provider_stop_confirmed"),
    );
    const released = requireTransition(
      repository.transition("released-1", "release"),
    );
    expect(released.session.phase).toBe("released");
    expect(released.session.settlementState).toBe("released");
    expect(
      requireTransition(
        repository.transition("released-1", "request_evaluation"),
      ).session.phase,
    ).toBe("evaluating");

    createAdmitted(repository, "unsettled-1");
    requireTransition(repository.transition("unsettled-1", "start"));
    requireTransition(repository.transition("unsettled-1", "end"));
    requireTransition(
      repository.transition("unsettled-1", "provider_stop_confirmed"),
    );
    const unsettled = requireTransition(
      repository.transition("unsettled-1", "unsettle"),
    );
    expect(unsettled.session.phase).toBe("unsettled");
    expect(unsettled.session.settlementState).toBe("blocked_unsettled");
    expect(unsettled.session.stopReason).toBe("end");
    expect(unsettled.session.relayAuthorized).toBe(false);
    expect(unsettled.session.captureStopped).toBe(true);
    expect(unsettled.session.relayStopped).toBe(true);
  });

  it("leaves the stored record unchanged on illegal edges", () => {
    const repository = new SessionRepository({ now: () => NOW });
    const created = createAdmitted(repository, "illegal-1");

    const illegalFromAdmitted = repository.transition(
      "illegal-1",
      "request_evaluation",
    );
    expect(illegalFromAdmitted.ok).toBe(false);
    if (!illegalFromAdmitted.ok) {
      expect(illegalFromAdmitted.error).toBe("ILLEGAL_TRANSITION");
      expect(illegalFromAdmitted.session).toBe(created);
    }
    expect(requireSession(repository.getSession("illegal-1"))).toBe(created);

    const started = requireTransition(
      repository.transition("illegal-1", "start"),
    ).session;
    const illegalFromActive = repository.transition("illegal-1", "start");
    expect(illegalFromActive.ok).toBe(false);
    if (!illegalFromActive.ok) {
      expect(illegalFromActive.error).toBe("ILLEGAL_TRANSITION");
      expect(illegalFromActive.session).toBe(started);
    }
    expect(requireSession(repository.getSession("illegal-1"))).toBe(started);
    expect(started.authorizationGeneration).toBe(2);
  });

  it("enforces the evaluation retry ceiling with EVALUATION_RETRY_EXHAUSTED", () => {
    const repository = new SessionRepository({
      now: () => NOW,
      generateSessionId: () => "retry-1",
    });
    createAdmitted(repository, "retry-1");
    advanceToEvaluation(repository, "retry-1");

    const firstFailure = requireTransition(
      repository.transition("retry-1", "evaluation_failed"),
    );
    expect(firstFailure.session.phase).toBe("evaluation_failed");
    expect(firstFailure.session.retryCount).toBe(1);

    const firstRetry = requireTransition(
      repository.transition("retry-1", "retry_evaluation"),
    );
    expect(firstRetry.session.phase).toBe("evaluating");
    expect(firstRetry.session.retryCount).toBe(1);

    const secondFailure = requireTransition(
      repository.transition("retry-1", "evaluation_failed"),
    );
    expect(secondFailure.session.retryCount).toBe(2);

    const exhausted = repository.transition("retry-1", "retry_evaluation");
    expect(exhausted.ok).toBe(false);
    if (!exhausted.ok) {
      expect(exhausted.error).toBe("EVALUATION_RETRY_EXHAUSTED");
      expect(exhausted.session).toBe(secondFailure.session);
    }
    const stored = requireSession(repository.getSession("retry-1"));
    expect(stored).toBe(secondFailure.session);
    expect(stored.phase).toBe("evaluation_failed");
    expect(stored.retryCount).toBe(2);
  });

  it("wires a custom maxEvaluationRetries option into the retry predicate", () => {
    const repository = new SessionRepository({
      now: () => NOW,
      generateSessionId: () => "retry-limit-1",
      maxEvaluationRetries: 1,
    });
    createAdmitted(repository, "retry-limit-1");
    advanceToEvaluation(repository, "retry-limit-1");

    const failure = requireTransition(
      repository.transition("retry-limit-1", "evaluation_failed"),
    );
    expect(failure.session.retryCount).toBe(1);

    const blocked = repository.transition("retry-limit-1", "retry_evaluation");
    expect(blocked.ok).toBe(false);
    if (!blocked.ok) expect(blocked.error).toBe("EVALUATION_RETRY_EXHAUSTED");
    expect(requireSession(repository.getSession("retry-limit-1")).phase).toBe(
      "evaluation_failed",
    );
  });

  it("terminates on expire and process_loss and rejects all later transitions", () => {
    const repository = new SessionRepository({ now: () => NOW });
    createAdmitted(repository, "expire-1");
    requireTransition(repository.transition("expire-1", "start"));

    const expired = requireTransition(
      repository.transition("expire-1", "expire"),
    );
    expect(expired.session.phase).toBe("expired");
    expect(expired.session.stopReason).toBe("expire");
    expect(expired.session.stoppedAt).toBe(NOW);
    expect(expired.session.relayAuthorized).toBe(false);
    expect(expired.session.captureStopped).toBe(true);
    expect(expired.session.relayStopped).toBe(true);
    expect(requireSession(repository.getSession("expire-1"))).toBe(
      expired.session,
    );

    for (const action of ["start", "expire", "process_loss"] as const) {
      const later = repository.transition("expire-1", action);
      expect(later.ok).toBe(false);
      if (!later.ok) {
        expect(later.error).toBe("ILLEGAL_TRANSITION");
        expect(later.session).toBe(expired.session);
      }
    }

    createAdmitted(repository, "lost-1");
    requireTransition(repository.transition("lost-1", "start"));
    const lost = requireTransition(
      repository.transition("lost-1", "process_loss"),
    );
    expect(lost.session.phase).toBe("lost");
    expect(lost.session.stopReason).toBe("process_loss");
    expect(requireSession(repository.getSession("lost-1"))).toBe(lost.session);
    for (const action of ["start", "expire", "process_loss"] as const) {
      const later = repository.transition("lost-1", action);
      expect(later.ok).toBe(false);
      if (!later.ok) expect(later.error).toBe("ILLEGAL_TRANSITION");
    }
  });

  it("rejects lifecycle actions from unsettled but allows expire and process_loss", () => {
    const repository = new SessionRepository({ now: () => NOW });
    createAdmitted(repository, "unsettled-expire");
    requireTransition(repository.transition("unsettled-expire", "start"));
    requireTransition(repository.transition("unsettled-expire", "end"));
    requireTransition(
      repository.transition("unsettled-expire", "provider_stop_confirmed"),
    );
    const unsettled = requireTransition(
      repository.transition("unsettled-expire", "unsettle"),
    ).session;

    for (const action of [
      "start",
      "end",
      "request_evaluation",
      "retry_evaluation",
    ] as const) {
      const rejected = repository.transition("unsettled-expire", action);
      expect(rejected.ok).toBe(false);
      if (!rejected.ok) {
        expect(rejected.error).toBe("ILLEGAL_TRANSITION");
        expect(rejected.session).toBe(unsettled);
      }
    }
    const expired = requireTransition(
      repository.transition("unsettled-expire", "expire"),
    );
    expect(expired.session.phase).toBe("expired");

    createAdmitted(repository, "unsettled-loss");
    requireTransition(repository.transition("unsettled-loss", "start"));
    requireTransition(repository.transition("unsettled-loss", "end"));
    requireTransition(
      repository.transition("unsettled-loss", "provider_stop_confirmed"),
    );
    requireTransition(repository.transition("unsettled-loss", "unsettle"));
    const lost = requireTransition(
      repository.transition("unsettled-loss", "process_loss"),
    );
    expect(lost.session.phase).toBe("lost");
  });

  it("preserves the first stopReason and stoppedAt through later transitions", () => {
    const clock = mutableClock("2026-12-25T00:00:00.000Z");
    const repository = new SessionRepository({ now: clock.now });
    createAdmitted(repository, "stop-first");

    clock.set("2026-12-25T00:01:00.000Z");
    requireTransition(repository.transition("stop-first", "start"));
    clock.set("2026-12-25T00:02:00.000Z");
    const ended = requireTransition(
      repository.transition("stop-first", "end"),
    ).session;
    expect(ended.stopReason).toBe("end");
    expect(ended.stoppedAt).toBe("2026-12-25T00:02:00.000Z");

    clock.set("2026-12-25T00:03:00.000Z");
    requireTransition(
      repository.transition("stop-first", "provider_stop_confirmed"),
    );
    requireTransition(repository.transition("stop-first", "settle"));
    clock.set("2026-12-25T00:04:00.000Z");
    requireTransition(repository.transition("stop-first", "expire"));

    const finalRecord = requireSession(repository.getSession("stop-first"));
    expect(finalRecord.phase).toBe("expired");
    expect(finalRecord.stopReason).toBe("end");
    expect(finalRecord.stoppedAt).toBe("2026-12-25T00:02:00.000Z");
    expect(finalRecord.relayAuthorized).toBe(false);
    expect(finalRecord.captureStopped).toBe(true);
    expect(finalRecord.relayStopped).toBe(true);
  });
});
