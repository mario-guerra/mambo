import { describe, expect, it } from "vitest";

import type { Phase } from "../contracts";
import {
  applyTransition,
  canRetryEvaluation,
  isTerminalPhase,
  LIFECYCLE_TRANSITION_TABLE,
} from "./lifecycle";
import type {
  LifecycleAction,
  SessionRecord,
  TransitionOutcome,
} from "./lifecycle";

const CREATED_AT = "2026-12-25T00:00:00.000Z";
const EXPIRES_AT = "2026-12-26T00:00:00.000Z";
const NOW = "2026-12-25T00:10:00.000Z";

function sessionRecord(
  overrides: Partial<SessionRecord> = {},
): SessionRecord {
  return Object.freeze({
    sessionId: "session-1",
    phase: "admitted" as Phase,
    bounds: { durationMinutes: 10, spendCapDollars: 3 } as const,
    reservationCents: 300,
    authorizationGeneration: 1,
    relayAuthorized: false,
    captureStopped: false,
    relayStopped: false,
    settlementState: "none" as const,
    retryCount: 0,
    stopReason: null,
    stoppedAt: null,
    processEpoch: 0,
    createdAt: CREATED_AT,
    expiresAt: EXPIRES_AT,
    ...overrides,
  });
}

function accepted(outcome: TransitionOutcome) {
  if (!outcome.ok) {
    throw new Error(`expected accepted transition, got ${outcome.error}`);
  }
  return outcome;
}

const ALL_ACTIONS: readonly LifecycleAction[] = [
  "start",
  "end",
  "request_evaluation",
  "retry_evaluation",
  "cutoff",
  "readiness_invalidated",
  "session_authority_loss",
  "terminal_relay_failure",
  "provider_stop_confirmed",
  "settle",
  "release",
  "unsettle",
  "evaluation_succeeded",
  "evaluation_failed",
  "expire",
  "process_loss",
];

const NON_TERMINAL_PHASES: readonly Phase[] = [
  "admitted",
  "active",
  "ending",
  "settling",
  "settled",
  "released",
  "unsettled",
  "evaluating",
  "evaluation_failed",
  "report_ready",
];

describe("lifecycle transition table", () => {
  it("publishes a frozen authoritative table with one row per legal edge", () => {
    expect(Object.isFrozen(LIFECYCLE_TRANSITION_TABLE)).toBe(true);
    expect(LIFECYCLE_TRANSITION_TABLE.every(Object.isFrozen)).toBe(true);
    const keys = LIFECYCLE_TRANSITION_TABLE.map(
      (entry) => `${entry.from}:${entry.action}`,
    );
    expect(new Set(keys).size).toBe(keys.length);
  });

  it("start activates relay and increments authorization generation", () => {
    const session = sessionRecord();
    const outcome = accepted(applyTransition(session, "start", { now: NOW }));

    expect(outcome.fromPhase).toBe("admitted");
    expect(outcome.toPhase).toBe("active");
    expect(outcome.authorityRevoked).toBe(false);
    expect(outcome.generationIncremented).toBe(true);
    expect(outcome.session.phase).toBe("active");
    expect(outcome.session.authorizationGeneration).toBe(2);
    expect(outcome.session.relayAuthorized).toBe(true);
    expect(outcome.session.captureStopped).toBe(false);
    expect(outcome.session.relayStopped).toBe(false);
    expect(outcome.session.stopReason).toBeNull();
    expect(outcome.session.stoppedAt).toBeNull();

    // The input record is never mutated.
    expect(session.phase).toBe("admitted");
    expect(session.authorizationGeneration).toBe(1);
    expect(session.relayAuthorized).toBe(false);
  });

  it("end from admitted or active revokes authority with stopReason end", () => {
    for (const phase of ["admitted", "active"] as const) {
      const session = sessionRecord({
        phase,
        relayAuthorized: phase === "active",
        authorizationGeneration: phase === "active" ? 2 : 1,
      });
      const outcome = accepted(
        applyTransition(session, "end", { now: NOW }),
      );
      expect(outcome.toPhase).toBe("ending");
      expect(outcome.authorityRevoked).toBe(true);
      expect(outcome.session.relayAuthorized).toBe(false);
      expect(outcome.session.captureStopped).toBe(true);
      expect(outcome.session.relayStopped).toBe(true);
      expect(outcome.session.stopReason).toBe("end");
      expect(outcome.session.stoppedAt).toBe(NOW);
    }
  });

  it.each([
    ["cutoff", "cutoff"],
    ["readiness_invalidated", "readiness_invalidated"],
    ["session_authority_loss", "session_authority_loss"],
    ["terminal_relay_failure", "terminal_relay_failure"],
  ] as const)(
    "active + %s ends the session with stopReason %s",
    (action, stopReason) => {
      const session = sessionRecord({
        phase: "active",
        relayAuthorized: true,
        authorizationGeneration: 2,
      });
      const outcome = accepted(applyTransition(session, action, { now: NOW }));

      expect(outcome.fromPhase).toBe("active");
      expect(outcome.toPhase).toBe("ending");
      expect(outcome.authorityRevoked).toBe(true);
      expect(outcome.session.relayAuthorized).toBe(false);
      expect(outcome.session.captureStopped).toBe(true);
      expect(outcome.session.relayStopped).toBe(true);
      expect(outcome.session.stopReason).toBe(stopReason);
      expect(outcome.session.stoppedAt).toBe(NOW);
    },
  );

  it("preserves the first stopReason and stoppedAt across later revoking edges", () => {
    const started = accepted(
      applyTransition(sessionRecord(), "start", {
        now: "2026-12-25T00:01:00.000Z",
      }),
    ).session;
    const cut = accepted(
      applyTransition(started, "cutoff", {
        now: "2026-12-25T00:02:00.000Z",
      }),
    ).session;
    expect(cut.stopReason).toBe("cutoff");
    expect(cut.stoppedAt).toBe("2026-12-25T00:02:00.000Z");

    const settling = accepted(
      applyTransition(cut, "provider_stop_confirmed", {
        now: "2026-12-25T00:03:00.000Z",
      }),
    ).session;
    expect(settling.stopReason).toBe("cutoff");
    expect(settling.stoppedAt).toBe("2026-12-25T00:02:00.000Z");

    const released = accepted(
      applyTransition(settling, "release", {
        now: "2026-12-25T00:04:00.000Z",
      }),
    ).session;
    const expired = accepted(
      applyTransition(released, "expire", {
        now: "2026-12-25T00:05:00.000Z",
      }),
    ).session;

    expect(expired.phase).toBe("expired");
    expect(expired.stopReason).toBe("cutoff");
    expect(expired.stoppedAt).toBe("2026-12-25T00:02:00.000Z");
    expect(expired.relayAuthorized).toBe(false);
    expect(expired.captureStopped).toBe(true);
    expect(expired.relayStopped).toBe(true);
  });

  it("walks ending through settlement outcomes", () => {
    const ending = sessionRecord({ phase: "ending" });
    const settling = accepted(
      applyTransition(ending, "provider_stop_confirmed", { now: NOW }),
    );
    expect(settling.toPhase).toBe("settling");
    expect(settling.session.settlementState).toBe("pending");

    const settled = accepted(
      applyTransition(settling.session, "settle", { now: NOW }),
    );
    expect(settled.session.phase).toBe("settled");
    expect(settled.session.settlementState).toBe("settled");

    const released = accepted(
      applyTransition(settling.session, "release", { now: NOW }),
    );
    expect(released.session.phase).toBe("released");
    expect(released.session.settlementState).toBe("released");

    const unsettled = accepted(
      applyTransition(settling.session, "unsettle", { now: NOW }),
    );
    expect(unsettled.session.phase).toBe("unsettled");
    expect(unsettled.session.settlementState).toBe("blocked_unsettled");
    expect(unsettled.authorityRevoked).toBe(true);
    expect(unsettled.session.relayAuthorized).toBe(false);
    expect(unsettled.session.captureStopped).toBe(true);
    expect(unsettled.session.relayStopped).toBe(true);
    expect(unsettled.session.stopReason).toBe("unsettle");
    expect(unsettled.session.stoppedAt).toBe(NOW);
  });

  it("allows request_evaluation only from settled or released", () => {
    for (const phase of ["settled", "released"] as const) {
      const outcome = accepted(
        applyTransition(
          sessionRecord({ phase, settlementState: phase }),
          "request_evaluation",
          { now: NOW },
        ),
      );
      expect(outcome.session.phase).toBe("evaluating");
      expect(outcome.session.settlementState).toBe(phase);
    }

    const illegal = applyTransition(
      sessionRecord({ phase: "active", relayAuthorized: true }),
      "request_evaluation",
      { now: NOW },
    );
    expect(illegal.ok).toBe(false);
    if (!illegal.ok) expect(illegal.error).toBe("ILLEGAL_TRANSITION");
  });

  it("moves evaluating to report_ready only on evaluation success", () => {
    const outcome = accepted(
      applyTransition(
        sessionRecord({ phase: "evaluating", settlementState: "settled" }),
        "evaluation_succeeded",
        { now: NOW },
      ),
    );
    expect(outcome.session.phase).toBe("report_ready");
    expect(outcome.session.settlementState).toBe("settled");
  });

  it("increments retryCount on evaluation_failed and bounds retry_evaluation", () => {
    const firstFailure = accepted(
      applyTransition(sessionRecord({ phase: "evaluating" }), "evaluation_failed", {
        now: NOW,
      }),
    );
    expect(firstFailure.session.phase).toBe("evaluation_failed");
    expect(firstFailure.session.retryCount).toBe(1);

    const retried = accepted(
      applyTransition(firstFailure.session, "retry_evaluation", { now: NOW }),
    );
    expect(retried.session.phase).toBe("evaluating");
    expect(retried.session.retryCount).toBe(1);

    const secondFailure = accepted(
      applyTransition(retried.session, "evaluation_failed", { now: NOW }),
    );
    expect(secondFailure.session.phase).toBe("evaluation_failed");
    expect(secondFailure.session.retryCount).toBe(2);

    const exhausted = applyTransition(secondFailure.session, "retry_evaluation", {
      now: NOW,
    });
    expect(exhausted.ok).toBe(false);
    if (!exhausted.ok) {
      expect(exhausted.error).toBe("EVALUATION_RETRY_EXHAUSTED");
      expect(exhausted.session).toBe(secondFailure.session);
    }
  });

  it("honors a custom maxEvaluationRetries ceiling", () => {
    const failure = accepted(
      applyTransition(sessionRecord({ phase: "evaluating" }), "evaluation_failed", {
        now: NOW,
      }),
    ).session;
    const blocked = applyTransition(failure, "retry_evaluation", {
      now: NOW,
      maxEvaluationRetries: 1,
    });
    expect(blocked.ok).toBe(false);
    if (!blocked.ok) expect(blocked.error).toBe("EVALUATION_RETRY_EXHAUSTED");

    const allowed = accepted(
      applyTransition(failure, "retry_evaluation", {
        now: NOW,
        maxEvaluationRetries: 2,
      }),
    );
    expect(allowed.session.phase).toBe("evaluating");
  });

  it("evaluates the retry predicate from phase, retryCount and ceiling", () => {
    expect(
      canRetryEvaluation(
        sessionRecord({ phase: "evaluation_failed", retryCount: 1 }),
        2,
      ),
    ).toBe(true);
    expect(
      canRetryEvaluation(
        sessionRecord({ phase: "evaluation_failed", retryCount: 2 }),
        2,
      ),
    ).toBe(false);
    expect(
      canRetryEvaluation(sessionRecord({ phase: "evaluating", retryCount: 0 }), 2),
    ).toBe(false);
    expect(
      canRetryEvaluation(
        sessionRecord({ phase: "evaluation_failed", retryCount: 1 }),
        1,
      ),
    ).toBe(false);
  });

  it("rejects every transition from terminal phases expired and lost", () => {
    for (const phase of ["expired", "lost"] as const) {
      expect(isTerminalPhase(phase)).toBe(true);
      for (const action of ALL_ACTIONS) {
        const session = sessionRecord({ phase });
        const outcome = applyTransition(session, action, { now: NOW });
        expect(outcome.ok).toBe(false);
        if (!outcome.ok) {
          expect(outcome.error).toBe("ILLEGAL_TRANSITION");
          expect(outcome.session).toBe(session);
        }
      }
    }
    expect(isTerminalPhase("unsettled")).toBe(false);
  });

  it("rejects all transitions from unsettled except expire and process_loss", () => {
    const unsettled = sessionRecord({
      phase: "unsettled",
      settlementState: "blocked_unsettled",
      captureStopped: true,
      relayStopped: true,
      stopReason: "unsettle",
      stoppedAt: NOW,
    });
    for (const action of ALL_ACTIONS) {
      if (action === "expire" || action === "process_loss") continue;
      const outcome = applyTransition(unsettled, action, { now: NOW });
      expect(outcome.ok).toBe(false);
      if (!outcome.ok) {
        expect(outcome.error).toBe("ILLEGAL_TRANSITION");
        expect(outcome.session).toBe(unsettled);
      }
    }

    const expired = accepted(
      applyTransition(unsettled, "expire", {
        now: "2026-12-25T00:20:00.000Z",
      }),
    );
    expect(expired.session.phase).toBe("expired");
    expect(expired.session.stopReason).toBe("unsettle");
    expect(expired.session.stoppedAt).toBe(NOW);

    const lost = accepted(
      applyTransition(unsettled, "process_loss", {
        now: "2026-12-25T00:20:00.000Z",
      }),
    );
    expect(lost.session.phase).toBe("lost");
    expect(lost.session.stopReason).toBe("unsettle");
    expect(lost.session.stoppedAt).toBe(NOW);
  });

  it("rejects illegal edges through every non-terminal phase unchanged", () => {
    const illegalByPhase: Record<Phase, readonly LifecycleAction[]> = {
      admitted: [
        "request_evaluation",
        "retry_evaluation",
        "cutoff",
        "readiness_invalidated",
        "session_authority_loss",
        "terminal_relay_failure",
        "provider_stop_confirmed",
        "settle",
        "release",
        "unsettle",
        "evaluation_succeeded",
        "evaluation_failed",
      ],
      active: [
        "start",
        "request_evaluation",
        "retry_evaluation",
        "provider_stop_confirmed",
        "settle",
        "release",
        "unsettle",
        "evaluation_succeeded",
        "evaluation_failed",
      ],
      ending: [
        "start",
        "end",
        "cutoff",
        "request_evaluation",
        "retry_evaluation",
        "settle",
        "release",
        "unsettle",
        "evaluation_succeeded",
        "evaluation_failed",
      ],
      settling: [
        "start",
        "end",
        "cutoff",
        "request_evaluation",
        "retry_evaluation",
        "provider_stop_confirmed",
        "evaluation_succeeded",
        "evaluation_failed",
      ],
      settled: [
        "start",
        "end",
        "cutoff",
        "retry_evaluation",
        "provider_stop_confirmed",
        "settle",
        "release",
        "unsettle",
        "evaluation_succeeded",
        "evaluation_failed",
      ],
      released: [
        "start",
        "end",
        "cutoff",
        "retry_evaluation",
        "provider_stop_confirmed",
        "settle",
        "release",
        "unsettle",
        "evaluation_succeeded",
        "evaluation_failed",
      ],
      unsettled: [],
      evaluating: [
        "start",
        "end",
        "cutoff",
        "request_evaluation",
        "retry_evaluation",
        "provider_stop_confirmed",
        "settle",
        "release",
        "unsettle",
      ],
      evaluation_failed: [
        "start",
        "end",
        "cutoff",
        "request_evaluation",
        "provider_stop_confirmed",
        "settle",
        "release",
        "unsettle",
        "evaluation_succeeded",
        "evaluation_failed",
      ],
      report_ready: [
        "start",
        "end",
        "cutoff",
        "request_evaluation",
        "retry_evaluation",
        "provider_stop_confirmed",
        "settle",
        "release",
        "unsettle",
        "evaluation_succeeded",
        "evaluation_failed",
      ],
      expired: [],
      lost: [],
    };

    for (const phase of NON_TERMINAL_PHASES) {
      const session = sessionRecord({ phase });
      for (const action of illegalByPhase[phase]) {
        const outcome = applyTransition(session, action, { now: NOW });
        expect(outcome.ok, `${phase} + ${action} should be illegal`).toBe(false);
        if (!outcome.ok) {
          expect(outcome.error).toBe("ILLEGAL_TRANSITION");
          expect(outcome.session).toBe(session);
        }
      }
    }
  });

  it("allows expire and process_loss from every non-terminal phase with revocation", () => {
    for (const phase of NON_TERMINAL_PHASES) {
      const base = sessionRecord({
        phase,
        relayAuthorized: true,
        captureStopped: false,
        relayStopped: false,
      });
      for (const [action, target, reason] of [
        ["expire", "expired", "expire"],
        ["process_loss", "lost", "process_loss"],
      ] as const) {
        const outcome = accepted(applyTransition(base, action, { now: NOW }));
        expect(outcome.toPhase).toBe(target);
        expect(outcome.authorityRevoked).toBe(true);
        expect(outcome.session.phase).toBe(target);
        expect(outcome.session.relayAuthorized).toBe(false);
        expect(outcome.session.captureStopped).toBe(true);
        expect(outcome.session.relayStopped).toBe(true);
        expect(outcome.session.stopReason).toBe(reason);
        expect(outcome.session.stoppedAt).toBe(NOW);
      }
    }
  });

  it("returns SESSION_EXPIRED for normal actions past expiresAt but still allows explicit expire", () => {
    const expiredByClock = sessionRecord({
      phase: "active",
      relayAuthorized: true,
      authorizationGeneration: 2,
      expiresAt: "2026-12-25T00:05:00.000Z",
    });
    const rejected = applyTransition(expiredByClock, "end", {
      now: "2026-12-25T00:05:00.000Z",
    });
    expect(rejected.ok).toBe(false);
    if (!rejected.ok) {
      expect(rejected.error).toBe("SESSION_EXPIRED");
      expect(rejected.session).toBe(expiredByClock);
    }

    const beforeExpiry = accepted(
      applyTransition(expiredByClock, "end", {
        now: "2026-12-25T00:04:59.999Z",
      }),
    );
    expect(beforeExpiry.session.phase).toBe("ending");

    const explicitExpire = accepted(
      applyTransition(expiredByClock, "expire", {
        now: "2026-12-25T00:05:00.000Z",
      }),
    );
    expect(explicitExpire.session.phase).toBe("expired");
    expect(explicitExpire.session.stopReason).toBe("expire");
  });

  it("rejects malformed transition context without mutating the record", () => {
    const session = sessionRecord();
    const badNow = applyTransition(session, "start", { now: "not-an-instant" });
    expect(badNow.ok).toBe(false);
    if (!badNow.ok) {
      expect(badNow.error).toBe("MALFORMED_INPUT");
      expect(badNow.session).toBe(session);
    }

    const badMax = applyTransition(session, "start", {
      now: NOW,
      maxEvaluationRetries: -1,
    });
    expect(badMax.ok).toBe(false);
    if (!badMax.ok) {
      expect(badMax.error).toBe("MALFORMED_INPUT");
      expect(badMax.session).toBe(session);
    }
  });
});
