import { describe, expect, it } from "vitest";

import type { Phase, SettlementState } from "../contracts";
import {
  applyTransition,
  canRetryEvaluation,
  isTerminalPhase,
  LIFECYCLE_TRANSITION_TABLE,
} from "./lifecycle";
import type {
  LifecycleAction,
  SessionRecord,
  SessionResult,
  StopReason,
  TransitionOutcome,
} from "./lifecycle";
import { SessionRepository } from "./repository";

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

const ALL_PHASES: readonly Phase[] = [...NON_TERMINAL_PHASES, "expired", "lost"];

const HARNESS_SESSION_BOUNDS = {
  durationMinutes: 10,
  spendCapDollars: 3,
} as const;

function requireSession(result: SessionResult): SessionRecord {
  if (!result.ok) throw new Error(`expected session, got ${result.error}`);
  return result.session;
}

function createLifecycleHarness(initialNow: string = CREATED_AT) {
  let currentNow = initialNow;
  let nextSessionNumber = 0;
  const repository = new SessionRepository({
    now: () => currentNow,
    generateSessionId: () => `harness-session-${++nextSessionNumber}`,
  });
  return {
    repository,
    setNow: (next: string) => {
      currentNow = next;
    },
    processLoss: () => repository.simulateProcessLoss(),
    currentProcessEpoch: () => repository.currentProcessEpoch(),
  };
}

const ALLOWED_SESSION_RECORD_KEYS = [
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
].sort();

const RAW_MEDIA_KEY_PATTERN =
  /raw|media|transcript|frame|payload|audio|video|blob|bytes|url/i;

function expectNoRawMediaKeys(session: SessionRecord): void {
  const keys = Object.keys(session);
  expect([...keys].sort()).toEqual(ALLOWED_SESSION_RECORD_KEYS);
  for (const key of keys) {
    expect(RAW_MEDIA_KEY_PATTERN.test(key), `forbidden key: ${key}`).toBe(false);
  }
}

const PHASE_BASELINE_SETTLEMENT: Record<Phase, SettlementState> = {
  admitted: "none",
  active: "none",
  ending: "none",
  settling: "pending",
  settled: "settled",
  released: "released",
  unsettled: "blocked_unsettled",
  evaluating: "settled",
  evaluation_failed: "settled",
  report_ready: "settled",
  expired: "settled",
  lost: "settled",
};

const BASELINE_GENERATION = 5;

type ExpectedEdge = {
  readonly from: Phase;
  readonly action: LifecycleAction;
  readonly to: Phase;
  readonly revokesAuthority: boolean;
  readonly generationDelta: 0 | 1;
  readonly retryDelta: 0 | 1;
  readonly settlementState: SettlementState | null;
  readonly stopReason: StopReason | null;
};

function legalEdge(
  from: Phase,
  action: LifecycleAction,
  to: Phase,
  effects: {
    readonly revokesAuthority?: boolean;
    readonly generationDelta?: 0 | 1;
    readonly retryDelta?: 0 | 1;
    readonly settlementState?: SettlementState;
    readonly stopReason?: StopReason;
  } = {},
): ExpectedEdge {
  return {
    from,
    action,
    to,
    revokesAuthority: effects.revokesAuthority ?? false,
    generationDelta: effects.generationDelta ?? 0,
    retryDelta: effects.retryDelta ?? 0,
    settlementState: effects.settlementState ?? null,
    stopReason: effects.stopReason ?? null,
  };
}

const EXPLICIT_LEGAL_EDGES: readonly ExpectedEdge[] = [
  legalEdge("admitted", "start", "active", { generationDelta: 1 }),
  legalEdge("admitted", "end", "ending", {
    revokesAuthority: true,
    stopReason: "end",
  }),
  legalEdge("active", "end", "ending", {
    revokesAuthority: true,
    stopReason: "end",
  }),
  legalEdge("active", "cutoff", "ending", {
    revokesAuthority: true,
    stopReason: "cutoff",
  }),
  legalEdge("active", "readiness_invalidated", "ending", {
    revokesAuthority: true,
    stopReason: "readiness_invalidated",
  }),
  legalEdge("active", "session_authority_loss", "ending", {
    revokesAuthority: true,
    stopReason: "session_authority_loss",
  }),
  legalEdge("active", "terminal_relay_failure", "ending", {
    revokesAuthority: true,
    stopReason: "terminal_relay_failure",
  }),
  legalEdge("ending", "provider_stop_confirmed", "settling", {
    settlementState: "pending",
  }),
  legalEdge("settling", "settle", "settled", {
    settlementState: "settled",
  }),
  legalEdge("settling", "release", "released", {
    settlementState: "released",
  }),
  legalEdge("settling", "unsettle", "unsettled", {
    revokesAuthority: true,
    stopReason: "unsettle",
    settlementState: "blocked_unsettled",
  }),
  legalEdge("settled", "request_evaluation", "evaluating"),
  legalEdge("released", "request_evaluation", "evaluating"),
  legalEdge("evaluating", "evaluation_succeeded", "report_ready"),
  legalEdge("evaluating", "evaluation_failed", "evaluation_failed", {
    retryDelta: 1,
  }),
  legalEdge("evaluation_failed", "retry_evaluation", "evaluating"),
];

const TERMINAL_SWEEP_EDGES: readonly ExpectedEdge[] =
  NON_TERMINAL_PHASES.flatMap((phase): ExpectedEdge[] => [
    legalEdge(phase, "expire", "expired", {
      revokesAuthority: true,
      stopReason: "expire",
    }),
    legalEdge(phase, "process_loss", "lost", {
      revokesAuthority: true,
      stopReason: "process_loss",
    }),
  ]);

const EXPECTED_LEGAL_EDGES: readonly ExpectedEdge[] = [
  ...EXPLICIT_LEGAL_EDGES,
  ...TERMINAL_SWEEP_EDGES,
];

function baselineRecord(phase: Phase): SessionRecord {
  return sessionRecord({
    phase,
    authorizationGeneration: BASELINE_GENERATION,
    relayAuthorized: true,
    captureStopped: false,
    relayStopped: false,
    settlementState: PHASE_BASELINE_SETTLEMENT[phase],
    retryCount: 0,
    stopReason: null,
    stoppedAt: null,
  });
}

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

describe("deterministic lifecycle verification suite", () => {
  const REPOSITORY_PATH_TO_PHASE: Partial<
    Record<Phase, readonly LifecycleAction[]>
  > = {
    admitted: [],
    active: ["start"],
    ending: ["start", "end"],
    settling: ["start", "end", "provider_stop_confirmed"],
    settled: ["start", "end", "provider_stop_confirmed", "settle"],
    released: ["start", "end", "provider_stop_confirmed", "release"],
    unsettled: [
      "start",
      "end",
      "provider_stop_confirmed",
      "unsettle",
    ],
    evaluating: [
      "start",
      "end",
      "provider_stop_confirmed",
      "settle",
      "request_evaluation",
    ],
    evaluation_failed: [
      "start",
      "end",
      "provider_stop_confirmed",
      "settle",
      "request_evaluation",
      "evaluation_failed",
    ],
    report_ready: [
      "start",
      "end",
      "provider_stop_confirmed",
      "settle",
      "request_evaluation",
      "evaluation_succeeded",
    ],
  };

  it("declares exactly the expected legal transition edge set", () => {
    const actual = LIFECYCLE_TRANSITION_TABLE.map(
      (entry) => `${entry.from}:${entry.action}->${entry.to}`,
    ).sort();
    const expected = EXPECTED_LEGAL_EDGES.map(
      (edge) => `${edge.from}:${edge.action}->${edge.to}`,
    ).sort();
    expect(actual).toEqual(expected);
  });

  for (const edge of EXPECTED_LEGAL_EDGES) {
    it(`accepts ${edge.from} + ${edge.action} -> ${edge.to} with deterministic effects`, () => {
      const before = baselineRecord(edge.from);
      const outcome = accepted(
        applyTransition(before, edge.action, { now: NOW }),
      );
      const expectedSettlement =
        edge.settlementState ?? PHASE_BASELINE_SETTLEMENT[edge.from];

      expect(outcome.action).toBe(edge.action);
      expect(outcome.fromPhase).toBe(edge.from);
      expect(outcome.toPhase).toBe(edge.to);
      expect(outcome.authorityRevoked).toBe(edge.revokesAuthority);
      expect(outcome.generationIncremented).toBe(edge.generationDelta === 1);
      expect(outcome.session).not.toBe(before);
      expect(Object.isFrozen(outcome.session)).toBe(true);
      expect(outcome.session.phase).toBe(edge.to);
      expect(outcome.session.authorizationGeneration).toBe(
        BASELINE_GENERATION + edge.generationDelta,
      );
      expect(outcome.session.relayAuthorized).toBe(!edge.revokesAuthority);
      expect(outcome.session.captureStopped).toBe(edge.revokesAuthority);
      expect(outcome.session.relayStopped).toBe(edge.revokesAuthority);
      expect(outcome.session.settlementState).toBe(expectedSettlement);
      expect(outcome.session.retryCount).toBe(edge.retryDelta);
      expect(outcome.session.stopReason).toBe(edge.stopReason);
      expect(outcome.session.stoppedAt).toBe(
        edge.revokesAuthority ? NOW : null,
      );
      expect(outcome.session.processEpoch).toBe(before.processEpoch);
      expect(outcome.session.expiresAt).toBe(before.expiresAt);
      expect(outcome.session.createdAt).toBe(before.createdAt);
      expect(before).toEqual(baselineRecord(edge.from));
    });
  }

  it("increments authorization generation only on start across every legal edge", () => {
    for (const edge of EXPECTED_LEGAL_EDGES) {
      const before = baselineRecord(edge.from);
      const outcome = accepted(
        applyTransition(before, edge.action, { now: NOW }),
      );
      expect(
        outcome.session.authorizationGeneration -
          before.authorizationGeneration,
        `${edge.from} + ${edge.action}`,
      ).toBe(edge.action === "start" ? 1 : 0);
    }
  });

  it("rejects every non-legal phase/action pair with ILLEGAL_TRANSITION and leaves the record unchanged", () => {
    const legalKeys = new Set(
      EXPECTED_LEGAL_EDGES.map((edge) => `${edge.from}:${edge.action}`),
    );
    let rejectedPairs = 0;
    for (const phase of ALL_PHASES) {
      const before = baselineRecord(phase);
      for (const action of ALL_ACTIONS) {
        if (legalKeys.has(`${phase}:${action}`)) continue;
        rejectedPairs += 1;
        const outcome = applyTransition(before, action, { now: NOW });
        expect(outcome.ok, `${phase} + ${action}`).toBe(false);
        if (!outcome.ok) {
          expect(outcome.error, `${phase} + ${action}`).toBe(
            "ILLEGAL_TRANSITION",
          );
          expect(outcome.session).toBe(before);
        }
      }
    }
    expect(rejectedPairs).toBe(
      ALL_PHASES.length * ALL_ACTIONS.length -
        EXPECTED_LEGAL_EDGES.length,
    );
  });

  it("allows release only from settling", () => {
    for (const phase of ALL_PHASES) {
      const before = baselineRecord(phase);
      const outcome = applyTransition(before, "release", { now: NOW });
      if (phase === "settling") {
        const acceptedOutcome = accepted(outcome);
        expect(acceptedOutcome.session.phase).toBe("released");
        expect(acceptedOutcome.session.settlementState).toBe("released");
      } else {
        expect(outcome.ok, `release from ${phase}`).toBe(false);
        if (!outcome.ok) {
          expect(outcome.error).toBe("ILLEGAL_TRANSITION");
          expect(outcome.session).toBe(before);
        }
      }
    }
  });

  it("rejects retry_evaluation with ILLEGAL_TRANSITION from every phase other than evaluation_failed", () => {
    for (const phase of ALL_PHASES) {
      if (phase === "evaluation_failed") continue;
      const before = baselineRecord(phase);
      const outcome = applyTransition(before, "retry_evaluation", {
        now: NOW,
      });
      expect(outcome.ok, `retry_evaluation from ${phase}`).toBe(false);
      if (!outcome.ok) {
        expect(outcome.error).toBe("ILLEGAL_TRANSITION");
        expect(outcome.session).toBe(before);
      }
    }
  });

  it("returns EVALUATION_RETRY_EXHAUSTED without a phase change when retries are exhausted", () => {
    for (const retryCount of [2, 3]) {
      const before = sessionRecord({
        phase: "evaluation_failed",
        settlementState: "settled",
        retryCount,
      });
      const outcome = applyTransition(before, "retry_evaluation", {
        now: NOW,
      });
      expect(outcome.ok).toBe(false);
      if (!outcome.ok) {
        expect(outcome.error).toBe("EVALUATION_RETRY_EXHAUSTED");
        expect(outcome.session).toBe(before);
        expect(outcome.session?.phase).toBe("evaluation_failed");
        expect(outcome.session?.retryCount).toBe(retryCount);
      }
    }
  });

  it("initializes admission defaults and exact cent reservation for every supported bounds combination", () => {
    for (const durationMinutes of [5, 10, 15] as const) {
      for (const spendCapDollars of [1, 2, 3, 4, 5] as const) {
        const harness = createLifecycleHarness(CREATED_AT);
        const session = requireSession(
          harness.repository.createSession({
            bounds: { durationMinutes, spendCapDollars },
          }),
        );

        expect(session.sessionId).toBe("harness-session-1");
        expect(session.phase).toBe("admitted");
        expect(session.bounds).toEqual({ durationMinutes, spendCapDollars });
        expect(session.reservationCents).toBe(spendCapDollars * 100);
        expect(session.authorizationGeneration).toBe(1);
        expect(session.relayAuthorized).toBe(false);
        expect(session.captureStopped).toBe(false);
        expect(session.relayStopped).toBe(false);
        expect(session.settlementState).toBe("none");
        expect(session.retryCount).toBe(0);
        expect(session.stopReason).toBeNull();
        expect(session.stoppedAt).toBeNull();
        expect(session.processEpoch).toBe(harness.currentProcessEpoch());
        expect(session.processEpoch).toBe(0);
        expect(session.createdAt).toBe(CREATED_AT);
        expect(session.expiresAt).toBe(EXPIRES_AT);
        expectNoRawMediaKeys(session);
      }
    }
  });

  for (const edge of EXPECTED_LEGAL_EDGES) {
    const path = REPOSITORY_PATH_TO_PHASE[edge.from];
    if (path === undefined) continue;
    it(`repository accepts ${edge.from} + ${edge.action} -> ${edge.to} and stores the transitioned record`, () => {
      const harness = createLifecycleHarness(CREATED_AT);
      const sessionId = "edge-session";
      requireSession(
        harness.repository.createSession({
          sessionId,
          bounds: HARNESS_SESSION_BOUNDS,
        }),
      );
      for (const action of path) {
        accepted(harness.repository.transition(sessionId, action));
      }
      const before = requireSession(harness.repository.getSession(sessionId));
      expect(before.phase).toBe(edge.from);

      const outcome = accepted(
        harness.repository.transition(sessionId, edge.action),
      );
      const stored = requireSession(harness.repository.getSession(sessionId));
      const expectedSettlement =
        edge.settlementState ?? before.settlementState;
      const expectedStopReason = edge.revokesAuthority
        ? (before.stopReason ?? edge.stopReason)
        : before.stopReason;
      const expectedStoppedAt = edge.revokesAuthority
        ? (before.stoppedAt ?? CREATED_AT)
        : before.stoppedAt;
      const expectedRelayAuthorized = edge.revokesAuthority
        ? false
        : edge.action === "start"
          ? true
          : before.relayAuthorized;

      expect(outcome.fromPhase).toBe(edge.from);
      expect(outcome.toPhase).toBe(edge.to);
      expect(outcome.authorityRevoked).toBe(edge.revokesAuthority);
      expect(outcome.generationIncremented).toBe(edge.generationDelta === 1);
      expect(stored).toBe(outcome.session);
      expect(stored.phase).toBe(edge.to);
      expect(stored.settlementState).toBe(expectedSettlement);
      expect(stored.relayAuthorized).toBe(expectedRelayAuthorized);
      expect(stored.captureStopped).toBe(
        edge.revokesAuthority ? true : before.captureStopped,
      );
      expect(stored.relayStopped).toBe(
        edge.revokesAuthority ? true : before.relayStopped,
      );
      expect(stored.authorizationGeneration).toBe(
        before.authorizationGeneration + edge.generationDelta,
      );
      expect(stored.retryCount).toBe(before.retryCount + edge.retryDelta);
      expect(stored.stopReason).toBe(expectedStopReason);
      expect(stored.stoppedAt).toBe(expectedStoppedAt);
      expect(stored.processEpoch).toBe(before.processEpoch);
      expect(stored.expiresAt).toBe(before.expiresAt);
      expectNoRawMediaKeys(stored);
    });
  }

  it("rejects every non-legal phase/action pair through the repository and leaves stored records unchanged", () => {
    const legalKeys = new Set(
      EXPECTED_LEGAL_EDGES.map((edge) => `${edge.from}:${edge.action}`),
    );
    let rejectedPairs = 0;
    for (const phase of ALL_PHASES) {
      const path: readonly LifecycleAction[] | undefined =
        phase === "expired"
          ? ["expire"]
          : phase === "lost"
            ? ["process_loss"]
            : REPOSITORY_PATH_TO_PHASE[phase];
      if (path === undefined) {
        throw new Error(`no repository path to phase ${phase}`);
      }
      for (const action of ALL_ACTIONS) {
        if (legalKeys.has(`${phase}:${action}`)) continue;
        rejectedPairs += 1;
        const harness = createLifecycleHarness(CREATED_AT);
        const sessionId = "illegal-edge-session";
        requireSession(
          harness.repository.createSession({
            sessionId,
            bounds: HARNESS_SESSION_BOUNDS,
          }),
        );
        for (const pathAction of path) {
          accepted(harness.repository.transition(sessionId, pathAction));
        }
        const before = requireSession(
          harness.repository.getSession(sessionId),
        );
        expect(before.phase).toBe(phase);

        const outcome = harness.repository.transition(sessionId, action);
        expect(outcome.ok, `${phase} + ${action}`).toBe(false);
        if (!outcome.ok) {
          expect(outcome.error).toBe("ILLEGAL_TRANSITION");
          expect(outcome.session).toBe(before);
        }
        expect(
          requireSession(harness.repository.getSession(sessionId)),
        ).toBe(before);
      }
    }
    expect(rejectedPairs).toBe(
      ALL_PHASES.length * ALL_ACTIONS.length -
        EXPECTED_LEGAL_EDGES.length,
    );
  });

  it("returns SESSION_NOT_FOUND for unknown ids and SESSION_EXPIRED past expiresAt", () => {
    const harness = createLifecycleHarness(CREATED_AT);
    for (const unknownId of ["missing-1", "missing-2"]) {
      const lookup = harness.repository.getSession(unknownId);
      expect(lookup.ok).toBe(false);
      if (!lookup.ok) expect(lookup.error).toBe("SESSION_NOT_FOUND");

      const transition = harness.repository.transition(unknownId, "start");
      expect(transition.ok).toBe(false);
      if (!transition.ok) {
        expect(transition.error).toBe("SESSION_NOT_FOUND");
        expect(transition.session).toBeNull();
      }
    }

    const sessionId = "expiry-session";
    requireSession(
      harness.repository.createSession({
        sessionId,
        bounds: HARNESS_SESSION_BOUNDS,
      }),
    );
    const started = accepted(
      harness.repository.transition(sessionId, "start"),
    ).session;

    harness.setNow("2026-12-25T23:59:59.999Z");
    expect(requireSession(harness.repository.getSession(sessionId))).toBe(
      started,
    );

    harness.setNow(EXPIRES_AT);
    const expiredLookup = harness.repository.getSession(sessionId);
    expect(expiredLookup.ok).toBe(false);
    if (!expiredLookup.ok) expect(expiredLookup.error).toBe("SESSION_EXPIRED");

    const expiredTransition = harness.repository.transition(sessionId, "end");
    expect(expiredTransition.ok).toBe(false);
    if (!expiredTransition.ok) {
      expect(expiredTransition.error).toBe("SESSION_EXPIRED");
      expect(expiredTransition.session).toBe(started);
    }

    harness.setNow("2026-12-25T23:59:59.999Z");
    expect(requireSession(harness.repository.getSession(sessionId))).toBe(
      started,
    );

    harness.setNow(EXPIRES_AT);
    const explicitExpire = accepted(
      harness.repository.transition(sessionId, "expire"),
    );
    expect(explicitExpire.session.phase).toBe("expired");
    expect(explicitExpire.session.stopReason).toBe("expire");
    expect(
      requireSession(harness.repository.getSession(sessionId)),
    ).toBe(explicitExpire.session);
  });

  it("simulates process loss through a new epoch and returns SESSION_LOST for stale records", () => {
    const harness = createLifecycleHarness(CREATED_AT);
    const sessionId = "process-loss-session";
    const created = requireSession(
      harness.repository.createSession({
        sessionId,
        bounds: HARNESS_SESSION_BOUNDS,
      }),
    );
    accepted(harness.repository.transition(sessionId, "start"));
    const beforeLoss = requireSession(
      harness.repository.getSession(sessionId),
    );
    expect(created.processEpoch).toBe(0);
    expect(beforeLoss.processEpoch).toBe(0);
    expect(harness.currentProcessEpoch()).toBe(0);

    expect(harness.processLoss()).toBe(1);
    expect(harness.currentProcessEpoch()).toBe(1);

    const staleLookup = harness.repository.getSession(sessionId);
    expect(staleLookup.ok).toBe(false);
    if (!staleLookup.ok) expect(staleLookup.error).toBe("SESSION_LOST");

    const staleTransition = harness.repository.transition(sessionId, "end");
    expect(staleTransition.ok).toBe(false);
    if (!staleTransition.ok) {
      expect(staleTransition.error).toBe("SESSION_LOST");
      expect(staleTransition.session).toBe(beforeLoss);
      expect(staleTransition.session?.phase).toBe("active");
      expect(staleTransition.session?.processEpoch).toBe(0);
    }

    const fresh = requireSession(
      harness.repository.createSession({
        bounds: HARNESS_SESSION_BOUNDS,
      }),
    );
    expect(fresh.processEpoch).toBe(1);
    expect(
      requireSession(harness.repository.getSession(fresh.sessionId)).phase,
    ).toBe("admitted");

    expect(harness.processLoss()).toBe(2);
    for (const staleId of [sessionId, fresh.sessionId]) {
      const lookup = harness.repository.getSession(staleId);
      expect(lookup.ok).toBe(false);
      if (!lookup.ok) expect(lookup.error).toBe("SESSION_LOST");
    }
  });

  it("rejects every action from repository terminal phases expired and lost with ILLEGAL_TRANSITION", () => {
    for (const [terminalAction, terminalPhase] of [
      ["expire", "expired"],
      ["process_loss", "lost"],
    ] as const) {
      for (const action of ALL_ACTIONS) {
        const harness = createLifecycleHarness(CREATED_AT);
        const sessionId = "terminal-session";
        requireSession(
          harness.repository.createSession({
            sessionId,
            bounds: HARNESS_SESSION_BOUNDS,
          }),
        );
        accepted(harness.repository.transition(sessionId, terminalAction));
        const before = requireSession(
          harness.repository.getSession(sessionId),
        );
        expect(before.phase).toBe(terminalPhase);

        const outcome = harness.repository.transition(sessionId, action);
        expect(outcome.ok, `${terminalPhase} + ${action}`).toBe(false);
        if (!outcome.ok) {
          expect(outcome.error).toBe("ILLEGAL_TRANSITION");
          expect(outcome.session).toBe(before);
        }
        expect(
          requireSession(harness.repository.getSession(sessionId)),
        ).toBe(before);
      }
    }
  });

  it("rejects every action from unsettled except expire and process_loss", () => {
    const setupUnsettled = () => {
      const harness = createLifecycleHarness(CREATED_AT);
      const sessionId = "unsettled-session";
      requireSession(
        harness.repository.createSession({
          sessionId,
          bounds: HARNESS_SESSION_BOUNDS,
        }),
      );
      for (const action of [
        "start",
        "end",
        "provider_stop_confirmed",
        "unsettle",
      ] as const) {
        accepted(harness.repository.transition(sessionId, action));
      }
      return {
        harness,
        sessionId,
        before: requireSession(harness.repository.getSession(sessionId)),
      };
    };

    for (const action of ALL_ACTIONS) {
      if (action === "expire" || action === "process_loss") continue;
      const { harness, sessionId, before } = setupUnsettled();
      expect(before.phase).toBe("unsettled");
      expect(before.settlementState).toBe("blocked_unsettled");

      const outcome = harness.repository.transition(sessionId, action);
      expect(outcome.ok, `unsettled + ${action}`).toBe(false);
      if (!outcome.ok) {
        expect(outcome.error).toBe("ILLEGAL_TRANSITION");
        expect(outcome.session).toBe(before);
      }
      expect(
        requireSession(harness.repository.getSession(sessionId)),
      ).toBe(before);
    }

    for (const [action, target] of [
      ["expire", "expired"],
      ["process_loss", "lost"],
    ] as const) {
      const { harness, sessionId } = setupUnsettled();
      const outcome = accepted(
        harness.repository.transition(sessionId, action),
      );
      expect(outcome.session.phase).toBe(target);
      expect(outcome.session.stopReason).toBe("end");
      expect(outcome.session.settlementState).toBe("blocked_unsettled");
    }
  });

  it("preserves the first stop reason and timestamp across later revoking transitions", () => {
    const firstStops = [
      ["end", ["start", "end"]],
      ["cutoff", ["start", "cutoff"]],
      ["readiness_invalidated", ["start", "readiness_invalidated"]],
      ["session_authority_loss", ["start", "session_authority_loss"]],
      ["terminal_relay_failure", ["start", "terminal_relay_failure"]],
    ] as const;

    for (const [reason, path] of firstStops) {
      const harness = createLifecycleHarness(CREATED_AT);
      const sessionId = "stop-reason-session";
      requireSession(
        harness.repository.createSession({
          sessionId,
          bounds: HARNESS_SESSION_BOUNDS,
        }),
      );
      for (const action of path) {
        accepted(harness.repository.transition(sessionId, action));
      }
      const stopped = requireSession(
        harness.repository.getSession(sessionId),
      );
      expect(stopped.stopReason).toBe(reason);
      expect(stopped.stoppedAt).toBe(CREATED_AT);

      harness.setNow(NOW);
      for (const action of [
        "provider_stop_confirmed",
        "settle",
        "expire",
      ] as const) {
        accepted(harness.repository.transition(sessionId, action));
      }
      const expired = requireSession(
        harness.repository.getSession(sessionId),
      );
      expect(expired.phase).toBe("expired");
      expect(expired.stopReason).toBe(reason);
      expect(expired.stoppedAt).toBe(CREATED_AT);
    }
  });

  it("enforces retry exhaustion without storing a phase change", () => {
    const harness = createLifecycleHarness(CREATED_AT);
    const sessionId = "retry-exhaustion";
    requireSession(
      harness.repository.createSession({
        sessionId,
        bounds: HARNESS_SESSION_BOUNDS,
      }),
    );
    for (const action of [
      "start",
      "end",
      "provider_stop_confirmed",
      "settle",
      "request_evaluation",
      "evaluation_failed",
      "retry_evaluation",
      "evaluation_failed",
    ] as const) {
      accepted(harness.repository.transition(sessionId, action));
    }
    const before = requireSession(harness.repository.getSession(sessionId));
    expect(before.phase).toBe("evaluation_failed");
    expect(before.retryCount).toBe(2);

    const outcome = harness.repository.transition(
      sessionId,
      "retry_evaluation",
    );
    expect(outcome.ok).toBe(false);
    if (!outcome.ok) {
      expect(outcome.error).toBe("EVALUATION_RETRY_EXHAUSTED");
      expect(outcome.session).toBe(before);
      expect(outcome.session?.phase).toBe("evaluation_failed");
      expect(outcome.session?.retryCount).toBe(2);
    }
    const stored = requireSession(harness.repository.getSession(sessionId));
    expect(stored).toBe(before);
    expect(stored.phase).toBe("evaluation_failed");
    expect(stored.retryCount).toBe(2);
  });

  it("stores no raw media, transcript, frame, media-URL, or persistence keys on SessionRecord", () => {
    const harness = createLifecycleHarness(CREATED_AT);
    const sessionId = "raw-media-exclusion";
    const created = requireSession(
      harness.repository.createSession({
        sessionId,
        bounds: HARNESS_SESSION_BOUNDS,
      }),
    );
    expectNoRawMediaKeys(created);

    for (const action of [
      "start",
      "end",
      "provider_stop_confirmed",
      "settle",
      "request_evaluation",
      "evaluation_succeeded",
    ] as const) {
      const outcome = accepted(
        harness.repository.transition(sessionId, action),
      );
      expectNoRawMediaKeys(outcome.session);
    }

    const stored = requireSession(harness.repository.getSession(sessionId));
    expect(stored.phase).toBe("report_ready");
    expectNoRawMediaKeys(stored);
  });
});
