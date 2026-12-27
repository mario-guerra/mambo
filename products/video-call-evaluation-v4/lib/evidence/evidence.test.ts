import { describe, expect, it } from "vitest";

import { EvidenceStore } from "./store";
import type { EvidenceCandidate, EvidenceStoreOptions } from "./store";
import { validateEvidence } from "./validity";
import type {
  EventFixture,
  EvidenceInvalidReason,
  EvidenceRecord,
  EvidenceResult,
  EvidenceSessionFixture,
  SourceAuthorizationFixture,
  StatementFixture,
  TransmissionProofFixture,
} from "./validity";

const SESSION_ID = "session-1";
const OTHER_SESSION_ID = "session-2";
const NOW = "2026-05-01T12:00:00.000Z";
const NOW_MS = Date.parse(NOW);
const TWENTY_FOUR_HOURS_MS = 24 * 60 * 60 * 1000;
const DEFAULT_EXPIRES_AT = "2026-05-02T12:00:00.000Z";
const EVENT_EXPIRES_AT = "2026-05-02T12:00:00.000Z";

const REQUIRED_RECORD_KEYS = [
  "createdAt",
  "evidenceId",
  "expiresAt",
  "kind",
  "redactedSummary",
  "schema_version",
  "sessionId",
  "sourceEventRef",
];

const VISUAL_RECORD_KEYS = [
  ...REQUIRED_RECORD_KEYS,
  "sourceAuthorizationRef",
  "transmissionProofRef",
];

function deepFreeze<T>(value: T): T {
  if (value !== null && typeof value === "object") {
    for (const key of Reflect.ownKeys(value)) {
      deepFreeze(Reflect.get(value, key));
    }
    Object.freeze(value);
  }
  return value;
}

function statementFixture(
  overrides: Partial<StatementFixture> = {},
): StatementFixture {
  return {
    statementId: "statement-1",
    sessionId: SESSION_ID,
    approved: true,
    available: true,
    ...overrides,
  };
}

function eventFixture(overrides: Partial<EventFixture> = {}): EventFixture {
  return {
    eventId: "event-1",
    sessionId: SESSION_ID,
    available: true,
    expiresAt: EVENT_EXPIRES_AT,
    ...overrides,
  };
}

function cameraAuthorizationFixture(
  overrides: Partial<SourceAuthorizationFixture> = {},
): SourceAuthorizationFixture {
  return {
    authorizationRef: "auth-camera-1",
    sessionId: SESSION_ID,
    sourceKind: "camera",
    sourceState: "active",
    authorized: true,
    selected: true,
    available: true,
    expiresAt: EVENT_EXPIRES_AT,
    ...overrides,
  };
}

function screenAuthorizationFixture(
  overrides: Partial<SourceAuthorizationFixture> = {},
): SourceAuthorizationFixture {
  return {
    authorizationRef: "auth-screen-1",
    sessionId: SESSION_ID,
    sourceKind: "screen",
    sourceState: "active",
    authorized: true,
    selected: true,
    available: true,
    expiresAt: EVENT_EXPIRES_AT,
    ...overrides,
  };
}

function cameraProofFixture(
  overrides: Partial<TransmissionProofFixture> = {},
): TransmissionProofFixture {
  return {
    proofRef: "proof-camera-1",
    sessionId: SESSION_ID,
    sourceKind: "camera",
    authorizedFrameTransmitted: true,
    ...overrides,
  };
}

function screenProofFixture(
  overrides: Partial<TransmissionProofFixture> = {},
): TransmissionProofFixture {
  return {
    proofRef: "proof-screen-1",
    sessionId: SESSION_ID,
    sourceKind: "screen",
    authorizedFrameTransmitted: true,
    ...overrides,
  };
}

function sessionFixture(
  overrides: Partial<EvidenceSessionFixture> = {},
): EvidenceSessionFixture {
  return deepFreeze({
    sessionId: SESSION_ID,
    statements: [statementFixture()],
    events: [eventFixture()],
    sourceAuthorizations: [
      cameraAuthorizationFixture(),
      screenAuthorizationFixture(),
    ],
    transmissionProofs: [cameraProofFixture(), screenProofFixture()],
    ...overrides,
  });
}

function baseRecord(overrides: Partial<EvidenceRecord> = {}): EvidenceRecord {
  return {
    schema_version: "evidence.v1",
    evidenceId: "evidence-1",
    sessionId: SESSION_ID,
    kind: "statement_summary",
    sourceEventRef: "statement-1",
    redactedSummary: "Candidate described a clear project handoff.",
    createdAt: NOW,
    expiresAt: DEFAULT_EXPIRES_AT,
    ...overrides,
  };
}

function eventRecord(overrides: Partial<EvidenceRecord> = {}): EvidenceRecord {
  return {
    ...baseRecord(),
    kind: "event",
    sourceEventRef: "event-1",
    redactedSummary: "Session started with the planned structure.",
    ...overrides,
  };
}

function cameraVisualRecord(
  overrides: Partial<EvidenceRecord> = {},
): EvidenceRecord {
  return {
    ...baseRecord(),
    kind: "visual_observation",
    sourceEventRef: "event-1",
    sourceAuthorizationRef: "auth-camera-1",
    transmissionProofRef: "proof-camera-1",
    redactedSummary: "Candidate described the shared architecture diagram.",
    ...overrides,
  };
}

function screenVisualRecord(
  overrides: Partial<EvidenceRecord> = {},
): EvidenceRecord {
  return {
    ...cameraVisualRecord(),
    sourceAuthorizationRef: "auth-screen-1",
    transmissionProofRef: "proof-screen-1",
    ...overrides,
  };
}

function statementCandidate(
  overrides: Partial<EvidenceCandidate> = {},
): EvidenceCandidate {
  return {
    evidenceId: "evidence-1",
    sessionId: SESSION_ID,
    kind: "statement_summary",
    sourceEventRef: "statement-1",
    redactedSummary: "Candidate described a clear project handoff.",
    ...overrides,
  };
}

function eventCandidate(
  overrides: Partial<EvidenceCandidate> = {},
): EvidenceCandidate {
  return {
    evidenceId: "evidence-event-1",
    sessionId: SESSION_ID,
    kind: "event",
    sourceEventRef: "event-1",
    redactedSummary: "Session started with the planned structure.",
    ...overrides,
  };
}

function cameraVisualCandidate(
  overrides: Partial<EvidenceCandidate> = {},
): EvidenceCandidate {
  return {
    evidenceId: "evidence-camera-1",
    sessionId: SESSION_ID,
    kind: "visual_observation",
    sourceEventRef: "event-1",
    sourceAuthorizationRef: "auth-camera-1",
    transmissionProofRef: "proof-camera-1",
    redactedSummary: "Candidate described the shared architecture diagram.",
    ...overrides,
  };
}

function screenVisualCandidate(
  overrides: Partial<EvidenceCandidate> = {},
): EvidenceCandidate {
  return {
    ...cameraVisualCandidate(),
    evidenceId: "evidence-screen-1",
    sourceAuthorizationRef: "auth-screen-1",
    transmissionProofRef: "proof-screen-1",
    ...overrides,
  };
}

function expectOk<T>(result: EvidenceResult<T>): T {
  if (!result.ok) {
    throw new Error(
      `expected an accepted result, received ${result.error.code}:${result.error.reason}`,
    );
  }
  return result.value;
}

function expectInvalid(
  result: EvidenceResult<unknown>,
  reason: EvidenceInvalidReason,
): void {
  expect(result.ok).toBe(false);
  if (result.ok) throw new Error("expected a rejected result");
  expect(result.error).toEqual({ code: "EVIDENCE_INVALID", reason });
  expect(Object.keys(result.error).sort()).toEqual(["code", "reason"]);
}

function expectExactKeys(
  record: EvidenceRecord,
  expected: readonly string[],
): void {
  expect(Object.keys(record).sort()).toEqual([...expected].sort());
}

function createStore(
  initialNow = NOW,
  newEvidenceId?: () => string,
): {
  store: EvidenceStore;
  setNow: (next: string) => void;
} {
  let current = initialNow;
  const options: EvidenceStoreOptions =
    newEvidenceId === undefined
      ? { now: () => current }
      : { now: () => current, newEvidenceId };
  const store = new EvidenceStore(options);
  return {
    store,
    setNow: (next: string) => {
      current = next;
    },
  };
}

describe("valid evidence acceptance", () => {
  it("accepts a statement_summary backed by an approved available statement fixture", () => {
    const session = sessionFixture();
    const record = baseRecord();

    const validated = expectOk(validateEvidence(record, session, NOW));
    expect(validated).toEqual(record);
    expect(Object.isFrozen(validated)).toBe(true);

    const { store } = createStore();
    const stored = expectOk(store.add(session, statementCandidate()));
    expect(stored.schema_version).toBe("evidence.v1");
    expect(stored.kind).toBe("statement_summary");
    expect(stored.createdAt).toBe(NOW);
    expect(stored.expiresAt).toBe(DEFAULT_EXPIRES_AT);
    expect(Date.parse(stored.expiresAt)).toBe(
      Date.parse(stored.createdAt) + TWENTY_FOUR_HOURS_MS,
    );
    expectExactKeys(stored, REQUIRED_RECORD_KEYS);
    expect(stored.redactedSummary).toBe(
      "Candidate described a clear project handoff.",
    );
  });

  it("accepts an event backed by an available non-expired event fixture", () => {
    const session = sessionFixture();
    const validated = expectOk(
      validateEvidence(eventRecord(), session, NOW),
    );
    expect(validated.kind).toBe("event");
    expect(validated.sourceEventRef).toBe("event-1");

    const { store } = createStore();
    const stored = expectOk(store.add(session, eventCandidate()));
    expect(stored.kind).toBe("event");
    expectExactKeys(stored, REQUIRED_RECORD_KEYS);
    expect(stored.expiresAt).toBe(DEFAULT_EXPIRES_AT);
  });

  it("accepts camera visual evidence backed by current authorization, transmitted proof, and event fixture", () => {
    const session = sessionFixture();
    const validated = expectOk(
      validateEvidence(cameraVisualRecord(), session, NOW),
    );
    expect(validated.kind).toBe("visual_observation");
    expect(validated.sourceAuthorizationRef).toBe("auth-camera-1");
    expect(validated.transmissionProofRef).toBe("proof-camera-1");

    const { store } = createStore();
    const stored = expectOk(store.add(session, cameraVisualCandidate()));
    expect(stored.kind).toBe("visual_observation");
    expect(stored.sourceAuthorizationRef).toBe("auth-camera-1");
    expect(stored.transmissionProofRef).toBe("proof-camera-1");
    expectExactKeys(stored, VISUAL_RECORD_KEYS);
  });

  it("accepts screen visual evidence backed by current authorization, transmitted proof, and event fixture", () => {
    const session = sessionFixture();
    const validated = expectOk(
      validateEvidence(screenVisualRecord(), session, NOW),
    );
    expect(validated.kind).toBe("visual_observation");
    expect(validated.sourceAuthorizationRef).toBe("auth-screen-1");
    expect(validated.transmissionProofRef).toBe("proof-screen-1");

    const { store } = createStore();
    const stored = expectOk(store.add(session, screenVisualCandidate()));
    expect(stored.kind).toBe("visual_observation");
    expect(stored.sourceAuthorizationRef).toBe("auth-screen-1");
    expect(stored.transmissionProofRef).toBe("proof-screen-1");
    expectExactKeys(stored, VISUAL_RECORD_KEYS);
  });

  it("stamps createdAt from the injected clock and defaults expiresAt to exactly createdAt + 24h in epoch milliseconds", () => {
    const session = sessionFixture();
    const { store } = createStore();
    const forged = {
      ...statementCandidate(),
      createdAt: "1999-01-01T00:00:00.000Z",
    } as unknown as EvidenceCandidate;

    const stored = expectOk(store.add(session, forged));
    expect(stored.createdAt).toBe(NOW);
    expect(Date.parse(stored.expiresAt) - Date.parse(stored.createdAt)).toBe(
      TWENTY_FOUR_HOURS_MS,
    );
    expect(stored.expiresAt).toBe(DEFAULT_EXPIRES_AT);
  });

  it("honors a shorter explicit expiresAt without extending it on get", () => {
    const session = sessionFixture();
    const earlierExpiry = "2026-05-01T13:00:00.000Z";
    const { store, setNow } = createStore();

    const stored = expectOk(
      store.add(
        session,
        statementCandidate({ expiresAt: earlierExpiry }),
      ),
    );
    expect(stored.expiresAt).toBe(earlierExpiry);

    setNow("2026-05-01T12:30:00.000Z");
    const revalidated = expectOk(store.get(session, stored.evidenceId));
    expect(revalidated.expiresAt).toBe(earlierExpiry);
  });

  it("generates omitted evidence ids with the injected generator", () => {
    const session = sessionFixture();
    const generated: string[] = ["generated-1", "generated-2"];
    const { store } = createStore(NOW, () => {
      const next = generated.shift();
      if (next === undefined) throw new Error("generator exhausted");
      return next;
    });

    const first = expectOk(
      store.add(session, statementCandidate({ evidenceId: undefined })),
    );
    const second = expectOk(
      store.add(session, statementCandidate({ evidenceId: undefined })),
    );
    expect(first.evidenceId).toBe("generated-1");
    expect(second.evidenceId).toBe("generated-2");
    expect(expectOk(store.get(session, "generated-1")).evidenceId).toBe(
      "generated-1",
    );
  });

  it("generates unique non-empty evidence ids with the default generator", () => {
    const session = sessionFixture();
    const store = new EvidenceStore({ now: () => NOW });

    const first = expectOk(
      store.add(session, statementCandidate({ evidenceId: undefined })),
    );
    const second = expectOk(
      store.add(session, statementCandidate({ evidenceId: undefined })),
    );
    expect(typeof first.evidenceId).toBe("string");
    expect(first.evidenceId.length).toBeGreaterThan(0);
    expect(second.evidenceId).not.toBe(first.evidenceId);
    expect(expectOk(store.get(session, first.evidenceId)).evidenceId).toBe(
      first.evidenceId,
    );
  });
});

describe("expiry validity", () => {
  it("rejects an already expired record at get and validate without extending expiry", () => {
    const session = sessionFixture();
    const expiry = "2026-05-01T13:00:00.000Z";
    const { store, setNow } = createStore();

    const stored = expectOk(
      store.add(session, statementCandidate({ expiresAt: expiry })),
    );
    expectInvalid(
      validateEvidence(
        { ...stored, createdAt: NOW, expiresAt: NOW },
        session,
        NOW,
      ),
      "expired",
    );

    setNow(expiry);
    expectInvalid(store.get(session, stored.evidenceId), "expired");
  });

  it("rejects a record whose expiry window exceeds 24 hours through validateEvidence and add", () => {
    const session = sessionFixture();
    const overWindow = new Date(
      NOW_MS + TWENTY_FOUR_HOURS_MS + 1,
    ).toISOString();

    expectInvalid(
      validateEvidence(
        { ...baseRecord(), expiresAt: overWindow },
        session,
        NOW,
      ),
      "malformed",
    );

    const { store } = createStore();
    expectInvalid(
      store.add(
        session,
        statementCandidate({
          evidenceId: "evidence-over-window",
          expiresAt: overWindow,
        }),
      ),
      "malformed",
    );
    expectInvalid(
      store.get(session, "evidence-over-window"),
      "unavailable",
    );

    // get revalidates through the same validateEvidence check once a record exists.
    const stored = expectOk(
      store.add(session, statementCandidate({ evidenceId: "evidence-window" })),
    );
    expectInvalid(
      validateEvidence(
        { ...stored, expiresAt: overWindow },
        session,
        NOW,
      ),
      "malformed",
    );
  });

  it("rejects inverted or malformed expiry windows", () => {
    const session = sessionFixture();
    expectInvalid(
      validateEvidence(
        {
          ...baseRecord(),
          createdAt: "2026-05-01T13:00:00.000Z",
          expiresAt: "2026-05-01T12:30:00.000Z",
        },
        session,
        NOW,
      ),
      "malformed",
    );
    expectInvalid(
      validateEvidence(
        { ...baseRecord(), expiresAt: "not-an-instant" },
        session,
        NOW,
      ),
      "malformed",
    );
  });

  it("rejects an already expired candidate at add without storing it", () => {
    const session = sessionFixture();
    const { store } = createStore();
    expectInvalid(
      store.add(
        session,
        statementCandidate({
          evidenceId: "evidence-expired",
          expiresAt: "2026-05-01T11:59:59.999Z",
        }),
      ),
      "expired",
    );
    expectInvalid(store.get(session, "evidence-expired"), "unavailable");
  });

  it("rejects a visual event fixture that is expired at the injected clock", () => {
    const session = sessionFixture({
      events: [
        eventFixture({ expiresAt: "2026-05-01T11:59:59.999Z" }),
      ],
    });
    expectInvalid(
      validateEvidence(cameraVisualRecord(), session, NOW),
      "expired",
    );
    expectInvalid(
      validateEvidence(eventRecord(), session, NOW),
      "expired",
    );
  });
});

describe("cross-session ownership", () => {
  it("rejects a record whose sessionId differs from the session fixture", () => {
    expectInvalid(
      validateEvidence(
        baseRecord({ sessionId: OTHER_SESSION_ID }),
        sessionFixture(),
        NOW,
      ),
      "cross_session",
    );
  });

  it("rejects statement evidence whose statement fixture belongs to another session", () => {
    const session = sessionFixture({
      statements: [statementFixture({ sessionId: OTHER_SESSION_ID })],
    });
    expectInvalid(
      validateEvidence(baseRecord(), session, NOW),
      "cross_session",
    );
  });

  it("rejects event evidence whose event fixture belongs to another session", () => {
    const session = sessionFixture({
      events: [eventFixture({ sessionId: OTHER_SESSION_ID })],
    });
    expectInvalid(
      validateEvidence(eventRecord(), session, NOW),
      "cross_session",
    );
  });

  it("rejects visual evidence whose sourceEventRef resolves to another session's event", () => {
    const session = sessionFixture({
      events: [eventFixture({ sessionId: OTHER_SESSION_ID })],
    });
    expectInvalid(
      validateEvidence(cameraVisualRecord(), session, NOW),
      "cross_session",
    );
  });

  it("rejects visual evidence whose authorization fixture belongs to another session", () => {
    const session = sessionFixture({
      sourceAuthorizations: [
        cameraAuthorizationFixture({ sessionId: OTHER_SESSION_ID }),
      ],
    });
    expectInvalid(
      validateEvidence(cameraVisualRecord(), session, NOW),
      "cross_session",
    );
  });

  it("rejects visual evidence whose transmission proof belongs to another session", () => {
    const session = sessionFixture({
      transmissionProofs: [
        cameraProofFixture({ sessionId: OTHER_SESSION_ID }),
      ],
    });
    expectInvalid(
      validateEvidence(cameraVisualRecord(), session, NOW),
      "cross_session",
    );
  });

  it("rejects store add and get across sessions", () => {
    const ownSession = sessionFixture();
    const foreignSession = sessionFixture({
      sessionId: OTHER_SESSION_ID,
      statements: [],
      events: [],
      sourceAuthorizations: [],
      transmissionProofs: [],
    });
    const { store } = createStore();

    expectInvalid(
      store.add(
        foreignSession,
        statementCandidate({ evidenceId: "evidence-foreign" }),
      ),
      "cross_session",
    );
    expectInvalid(
      store.get(ownSession, "evidence-foreign"),
      "unavailable",
    );

    const stored = expectOk(
      store.add(ownSession, statementCandidate({ evidenceId: "evidence-own" })),
    );
    expectInvalid(
      store.get(foreignSession, stored.evidenceId),
      "cross_session",
    );
  });
});

describe("malformed input", () => {
  it.each([null, undefined, "record", 42, [], ["evidence"]])(
    "rejects a non-plain record (%p) as malformed",
    (value) => {
      expectInvalid(
        validateEvidence(value, sessionFixture(), NOW),
        "malformed",
      );
    },
  );

  it("rejects a record missing required fields or with an empty redactedSummary", () => {
    const session = sessionFixture();
    const missingSummary: Record<string, unknown> = { ...baseRecord() };
    delete missingSummary.redactedSummary;

    expectInvalid(validateEvidence(missingSummary, session, NOW), "malformed");
    expectInvalid(
      validateEvidence(
        { ...baseRecord(), redactedSummary: "   " },
        session,
        NOW,
      ),
      "malformed",
    );
    expectInvalid(
      validateEvidence(
        { ...baseRecord(), evidenceId: "" },
        session,
        NOW,
      ),
      "malformed",
    );
    expectInvalid(
      validateEvidence(
        { ...baseRecord(), sourceEventRef: 42 },
        session,
        NOW,
      ),
      "malformed",
    );
    expectInvalid(
      validateEvidence(
        { ...baseRecord(), sessionId: undefined },
        session,
        NOW,
      ),
      "malformed",
    );
  });

  it("rejects accessor properties and invalid timestamps as malformed", () => {
    const session = sessionFixture();
    const withAccessor: Record<string, unknown> = { ...baseRecord() };
    Object.defineProperty(withAccessor, "redactedSummary", {
      enumerable: true,
      configurable: true,
      get: () => "Candidate described a clear project handoff.",
    });
    expectInvalid(validateEvidence(withAccessor, session, NOW), "malformed");

    expectInvalid(
      validateEvidence(
        { ...baseRecord(), createdAt: "2026-05-01" },
        session,
        NOW,
      ),
      "malformed",
    );
    expectInvalid(
      validateEvidence(
        { ...baseRecord(), expiresAt: "2026-02-30T00:00:00.000Z" },
        session,
        NOW,
      ),
      "malformed",
    );
    expectInvalid(
      validateEvidence(baseRecord(), session, "not-an-instant"),
      "malformed",
    );
  });

  it("rejects malformed session fixtures as malformed", () => {
    expectInvalid(
      validateEvidence(baseRecord(), null as unknown as EvidenceSessionFixture, NOW),
      "malformed",
    );
    expectInvalid(
      validateEvidence(
        baseRecord(),
        {
          sessionId: SESSION_ID,
          statements: [],
          events: [],
          sourceAuthorizations: [],
          transmissionProofs: null,
        } as unknown as EvidenceSessionFixture,
        NOW,
      ),
      "malformed",
    );
  });

  it("rejects a non-object or malformed candidate at add and get", () => {
    const session = sessionFixture();
    const { store } = createStore();

    expectInvalid(
      store.add(session, null as unknown as EvidenceCandidate),
      "malformed",
    );
    expectInvalid(
      store.add(session, statementCandidate({ evidenceId: "" })),
      "malformed",
    );
    expectInvalid(store.get(session, ""), "malformed");
    expectInvalid(
      store.get(session, 42 as unknown as string),
      "malformed",
    );
  });

  it("rejects duplicate evidence ids with malformed only after validation succeeds and never overwrites", () => {
    const session = sessionFixture();
    const { store } = createStore();
    const first = expectOk(
      store.add(
        session,
        statementCandidate({
          evidenceId: "evidence-dup",
          redactedSummary: "Candidate described a clear project handoff.",
        }),
      ),
    );

    expectInvalid(
      store.add(
        session,
        statementCandidate({
          evidenceId: "evidence-dup",
          redactedSummary: "Candidate described a different handoff.",
        }),
      ),
      "malformed",
    );

    // Validation failure wins over the duplicate-id check.
    expectInvalid(
      store.add(
        session,
        statementCandidate({
          evidenceId: "evidence-dup",
          sourceEventRef: "statement-missing",
        }),
      ),
      "unavailable",
    );

    const stored = expectOk(store.get(session, "evidence-dup"));
    expect(stored.redactedSummary).toBe(first.redactedSummary);
  });

  it("rejects a duplicate id produced by the injected generator after validation succeeds", () => {
    const session = sessionFixture();
    const ids: string[] = ["generated-1", "generated-1"];
    const { store } = createStore(NOW, () => {
      const next = ids.shift();
      if (next === undefined) throw new Error("generator exhausted");
      return next;
    });

    const first = expectOk(
      store.add(session, statementCandidate({ evidenceId: undefined })),
    );
    expect(first.evidenceId).toBe("generated-1");
    expectInvalid(
      store.add(session, statementCandidate({ evidenceId: undefined })),
      "malformed",
    );
  });
});

describe("unavailable evidence", () => {
  it("rejects statement evidence when the statement fixture is missing or unavailable", () => {
    expectInvalid(
      validateEvidence(baseRecord(), sessionFixture({ statements: [] }), NOW),
      "unavailable",
    );
    expectInvalid(
      validateEvidence(
        baseRecord(),
        sessionFixture({
          statements: [statementFixture({ available: false })],
        }),
        NOW,
      ),
      "unavailable",
    );
  });

  it("rejects an unapproved statement fixture as unauthorized source", () => {
    expectInvalid(
      validateEvidence(
        baseRecord(),
        sessionFixture({
          statements: [statementFixture({ approved: false })],
        }),
        NOW,
      ),
      "unauthorized_source",
    );
  });

  it("rejects event evidence when the event fixture is missing or unavailable", () => {
    expectInvalid(
      validateEvidence(eventRecord(), sessionFixture({ events: [] }), NOW),
      "unavailable",
    );
    expectInvalid(
      validateEvidence(
        eventRecord(),
        sessionFixture({
          events: [eventFixture({ available: false })],
        }),
        NOW,
      ),
      "unavailable",
    );
  });

  it("rejects visual evidence when the sourceEventRef event is missing or unavailable", () => {
    expectInvalid(
      validateEvidence(
        cameraVisualRecord(),
        sessionFixture({ events: [] }),
        NOW,
      ),
      "unavailable",
    );
    expectInvalid(
      validateEvidence(
        cameraVisualRecord(),
        sessionFixture({
          events: [eventFixture({ available: false })],
        }),
        NOW,
      ),
      "unavailable",
    );
  });

  it("rejects visual evidence when the source authorization is unavailable", () => {
    const session = sessionFixture({
      sourceAuthorizations: [cameraAuthorizationFixture({ available: false })],
    });
    expectInvalid(
      validateEvidence(cameraVisualRecord(), session, NOW),
      "unavailable",
    );

    const stateUnavailable = sessionFixture({
      sourceAuthorizations: [
        cameraAuthorizationFixture({ sourceState: "unavailable" }),
      ],
    });
    expectInvalid(
      validateEvidence(cameraVisualRecord(), stateUnavailable, NOW),
      "unavailable",
    );
  });

  it("returns unavailable for an unknown evidence id and for a fixture that becomes unavailable on get", () => {
    const session = sessionFixture();
    const { store } = createStore();

    expectInvalid(store.get(session, "evidence-unknown"), "unavailable");

    const stored = expectOk(
      store.add(session, statementCandidate({ evidenceId: "evidence-later" })),
    );
    const laterSession = sessionFixture({
      statements: [statementFixture({ available: false })],
    });
    expectInvalid(
      store.get(laterSession, stored.evidenceId),
      "unavailable",
    );
  });
});

describe("unsupported evidence", () => {
  it("rejects an unknown evidence kind with unsupported in validate and add", () => {
    const session = sessionFixture();
    expectInvalid(
      validateEvidence(
        { ...baseRecord(), kind: "transcript" },
        session,
        NOW,
      ),
      "unsupported",
    );

    const { store } = createStore();
    expectInvalid(
      store.add(
        session,
        {
          ...statementCandidate({ evidenceId: "evidence-unsupported" }),
          kind: "transcript",
        } as unknown as EvidenceCandidate,
      ),
      "unsupported",
    );
    expectInvalid(
      store.get(session, "evidence-unsupported"),
      "unavailable",
    );
  });

  it("rejects an unsupported schema version with unsupported", () => {
    const session = sessionFixture();
    expectInvalid(
      validateEvidence(
        { ...baseRecord(), schema_version: "evidence.v2" },
        session,
        NOW,
      ),
      "unsupported",
    );

    const { store } = createStore();
    expectInvalid(
      store.add(
        session,
        {
          ...statementCandidate({ evidenceId: "evidence-v2" }),
          schema_version: "evidence.v2",
        } as unknown as EvidenceCandidate,
      ),
      "unsupported",
    );
  });

  it("rejects a missing or non-string kind as malformed", () => {
    const session = sessionFixture();
    const missingKind: Record<string, unknown> = { ...baseRecord() };
    delete missingKind.kind;
    expectInvalid(validateEvidence(missingKind, session, NOW), "malformed");
    expectInvalid(
      validateEvidence({ ...baseRecord(), kind: 7 }, session, NOW),
      "malformed",
    );
  });
});

describe("visual-specific validity", () => {
  it("rejects visual evidence missing its authorization reference", () => {
    const record: Record<string, unknown> = { ...cameraVisualRecord() };
    delete record.sourceAuthorizationRef;
    expectInvalid(
      validateEvidence(record, sessionFixture(), NOW),
      "unauthorized_source",
    );

    const candidate: Record<string, unknown> = { ...cameraVisualCandidate() };
    delete candidate.sourceAuthorizationRef;
    const { store } = createStore();
    expectInvalid(
      store.add(
        sessionFixture(),
        candidate as unknown as EvidenceCandidate,
      ),
      "unauthorized_source",
    );
  });

  it("rejects visual evidence missing its transmission proof reference", () => {
    const record: Record<string, unknown> = { ...cameraVisualRecord() };
    delete record.transmissionProofRef;
    expectInvalid(
      validateEvidence(record, sessionFixture(), NOW),
      "untransmitted_visual",
    );
  });

  it("rejects visual evidence when the authorization or proof fixture is missing", () => {
    expectInvalid(
      validateEvidence(
        cameraVisualRecord(),
        sessionFixture({ sourceAuthorizations: [] }),
        NOW,
      ),
      "unauthorized_source",
    );
    expectInvalid(
      validateEvidence(
        cameraVisualRecord(),
        sessionFixture({ transmissionProofs: [] }),
        NOW,
      ),
      "untransmitted_visual",
    );
  });

  it("rejects visual evidence without an actually transmitted authorized frame", () => {
    expectInvalid(
      validateEvidence(
        cameraVisualRecord(),
        sessionFixture({
          transmissionProofs: [
            cameraProofFixture({ authorizedFrameTransmitted: false }),
          ],
        }),
        NOW,
      ),
      "untransmitted_visual",
    );
  });

  it("rejects a transmission proof whose source kind does not match the authorized source", () => {
    expectInvalid(
      validateEvidence(
        cameraVisualRecord(),
        sessionFixture({
          transmissionProofs: [screenProofFixture()],
        }),
        NOW,
      ),
      "untransmitted_visual",
    );
  });

  it("rejects an unauthorized, unselected, inactive, or expired source authorization", () => {
    expectInvalid(
      validateEvidence(
        cameraVisualRecord(),
        sessionFixture({
          sourceAuthorizations: [cameraAuthorizationFixture({ authorized: false })],
        }),
        NOW,
      ),
      "unauthorized_source",
    );
    expectInvalid(
      validateEvidence(
        cameraVisualRecord(),
        sessionFixture({
          sourceAuthorizations: [cameraAuthorizationFixture({ selected: false })],
        }),
        NOW,
      ),
      "unauthorized_source",
    );
    expectInvalid(
      validateEvidence(
        cameraVisualRecord(),
        sessionFixture({
          sourceAuthorizations: [
            cameraAuthorizationFixture({ sourceState: "ended" }),
          ],
        }),
        NOW,
      ),
      "unauthorized_source",
    );
    expectInvalid(
      validateEvidence(
        cameraVisualRecord(),
        sessionFixture({
          sourceAuthorizations: [
            cameraAuthorizationFixture({
              expiresAt: "2026-05-01T11:59:59.999Z",
            }),
          ],
        }),
        NOW,
      ),
      "unauthorized_source",
    );
  });

  it("omits optional visual references from non-visual evidence records", () => {
    const session = sessionFixture();
    const statement = expectOk(
      validateEvidence(baseRecord(), session, NOW),
    );
    expect(statement.sourceAuthorizationRef).toBeUndefined();
    expect(statement.transmissionProofRef).toBeUndefined();
    expectExactKeys(statement, REQUIRED_RECORD_KEYS);
  });
});

describe("payload allowlist and redaction", () => {
  it("rejects raw_media, unredacted_summary, and unknown extra payload fields", () => {
    const session = sessionFixture();
    const cases: Record<string, unknown>[] = [
      { ...baseRecord(), raw_media: "raw frame bytes" },
      { ...baseRecord(), unredacted_summary: "full transcript" },
      { ...baseRecord(), payload_extra: "unknown field" },
    ];
    for (const record of cases) {
      expectInvalid(
        validateEvidence(record, session, NOW),
        "prohibited_payload_field",
      );
    }
  });

  it("rejects symbol-keyed payload fields", () => {
    const session = sessionFixture();
    const record = { ...baseRecord(), [Symbol("raw_media")]: "bytes" };
    expectInvalid(
      validateEvidence(record, session, NOW),
      "prohibited_payload_field",
    );
  });

  it("rejects prohibited payload fields through store add and never stores them", () => {
    const session = sessionFixture();
    const { store } = createStore();

    const rawMedia = store.add(
      session,
      {
        ...statementCandidate({ evidenceId: "evidence-raw-media" }),
        raw_media: "raw frame bytes",
      } as unknown as EvidenceCandidate,
    );
    expectInvalid(rawMedia, "prohibited_payload_field");
    expectInvalid(store.get(session, "evidence-raw-media"), "unavailable");

    const unredacted = store.add(
      session,
      {
        ...statementCandidate({ evidenceId: "evidence-unredacted" }),
        unredacted_summary: "full transcript",
      } as unknown as EvidenceCandidate,
    );
    expectInvalid(unredacted, "prohibited_payload_field");
    expectInvalid(store.get(session, "evidence-unredacted"), "unavailable");

    const extra = store.add(
      session,
      {
        ...statementCandidate({ evidenceId: "evidence-extra" }),
        payload_extra: "unknown field",
      } as unknown as EvidenceCandidate,
    );
    expectInvalid(extra, "prohibited_payload_field");
    expectInvalid(store.get(session, "evidence-extra"), "unavailable");
  });

  it("accepts an innocuous summary and stores no fields beyond the allowlist", () => {
    const session = sessionFixture();
    const { store } = createStore();
    const stored = expectOk(
      store.add(
        session,
        statementCandidate({
          evidenceId: "evidence-safe",
          redactedSummary: "Candidate described a clear project handoff.",
        }),
      ),
    );
    expectExactKeys(stored, REQUIRED_RECORD_KEYS);
    expect(Object.keys(stored).every((key) =>
      VISUAL_RECORD_KEYS.includes(key),
    )).toBe(true);
  });
});

describe("fairness denylist", () => {
  it.each<[EvidenceInvalidReason, string]>([
    [
      "protected_dimension",
      "The candidate's age and national origin were noted.",
    ],
    [
      "identity_proxy",
      "The candidate's name and pronouns suggest their background.",
    ],
    [
      "appearance_accent",
      "The candidate's accent and appearance affected the impression.",
    ],
    [
      "socioeconomic_signal",
      "The candidate's socioeconomic background suggests privilege.",
    ],
    [
      "optional_absence_negative",
      "They did not use the camera during the interview.",
    ],
  ])(
    "rejects %s violations in redactedSummary",
    (reason, summary) => {
      expectInvalid(
        validateEvidence(
          { ...baseRecord(), redactedSummary: summary },
          sessionFixture(),
          NOW,
        ),
        reason,
      );
    },
  );

  it("scans case-insensitively and across whitespace", () => {
    expectInvalid(
      validateEvidence(
        {
          ...baseRecord(),
          redactedSummary: "THE CANDIDATE'S\n  ACCENT WAS NOTED.",
        },
        sessionFixture(),
        NOW,
      ),
      "appearance_accent",
    );
  });

  it("rejects fairness violations through store add without storing input", () => {
    const session = sessionFixture();
    const { store } = createStore();
    expectInvalid(
      store.add(
        session,
        statementCandidate({
          evidenceId: "evidence-unfair",
          redactedSummary: "The candidate's name suggests their background.",
        }),
      ),
      "identity_proxy",
    );
    expectInvalid(store.get(session, "evidence-unfair"), "unavailable");
  });

  it("does not match protected words inside larger benign words", () => {
    const session = sessionFixture();
    const validated = expectOk(
      validateEvidence(
        {
          ...baseRecord(),
          redactedSummary:
            "Candidate described management of the project handoff.",
        },
        session,
        NOW,
      ),
    );
    expect(validated.redactedSummary).toBe(
      "Candidate described management of the project handoff.",
    );
  });

  it("requires optional visual context absence to be covered as a limitation rather than negative evidence", () => {
    expectInvalid(
      validateEvidence(
        {
          ...baseRecord(),
          redactedSummary: "No screen share was available during the session.",
        },
        sessionFixture(),
        NOW,
      ),
      "optional_absence_negative",
    );
  });
});

describe("no leakage", () => {
  it("exposes only code and reason and never leaks summary text or raw media", () => {
    const summaryMarker = "PRIVATE-SUMMARY-MARKER-7";
    const rawMarker = "PRIVATE-RAW-MEDIA-MARKER-9";
    const session = sessionFixture();

    const fairnessFailure = validateEvidence(
      {
        ...baseRecord(),
        redactedSummary: `The candidate's accent revealed ${summaryMarker}.`,
      },
      session,
      NOW,
    );
    expectInvalid(fairnessFailure, "appearance_accent");
    expect(JSON.stringify(fairnessFailure)).not.toContain(summaryMarker);

    const payloadFailure = validateEvidence(
      {
        ...baseRecord(),
        redactedSummary: summaryMarker,
        raw_media: rawMarker,
      },
      session,
      NOW,
    );
    expectInvalid(payloadFailure, "prohibited_payload_field");
    const serialized = JSON.stringify(payloadFailure);
    expect(serialized).not.toContain(summaryMarker);
    expect(serialized).not.toContain(rawMarker);
  });

  it("never leaks secret fixture data or rejected candidate data from store operations", () => {
    const summaryMarker = "PRIVATE-SUMMARY-MARKER-11";
    const rawMarker = "PRIVATE-RAW-MEDIA-MARKER-13";
    const fixtureMarker = "PRIVATE-FIXTURE-MARKER-17";
    const session = sessionFixture({
      transmissionProofs: [
        { ...cameraProofFixture(), fixtureNote: fixtureMarker } as unknown as TransmissionProofFixture,
      ],
    });
    const { store } = createStore();

    const rejected = store.add(
      session,
      {
        ...cameraVisualCandidate({ evidenceId: "evidence-secret" }),
        redactedSummary: summaryMarker,
        raw_media: rawMarker,
      } as unknown as EvidenceCandidate,
    );
    expectInvalid(rejected, "prohibited_payload_field");
    const serializedRejection = JSON.stringify(rejected);
    expect(serializedRejection).not.toContain(summaryMarker);
    expect(serializedRejection).not.toContain(rawMarker);
    expect(serializedRejection).not.toContain(fixtureMarker);
    expect(Object.keys(rejected.ok === false ? rejected.error : {})).toEqual([
      "code",
      "reason",
    ]);
    expectInvalid(store.get(session, "evidence-secret"), "unavailable");
  });
});

describe("EvidenceStore configuration", () => {
  it("throws TypeError for missing or invalid injected options", () => {
    expect(() => new EvidenceStore(null as unknown as EvidenceStoreOptions)).toThrow(
      TypeError,
    );
    expect(
      () =>
        new EvidenceStore({
          now: "not-a-function",
        } as unknown as EvidenceStoreOptions),
    ).toThrow(TypeError);
    expect(
      () =>
        new EvidenceStore({
          now: () => NOW,
          newEvidenceId: "not-a-function",
        } as unknown as EvidenceStoreOptions),
    ).toThrow(TypeError);
  });
});
