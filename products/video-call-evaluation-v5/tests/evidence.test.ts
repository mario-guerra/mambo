import { describe, expect, it } from "vitest";

import {
  ERROR_CODES,
  EVIDENCE_TTL_HOURS,
  SOURCE_STATES,
} from "../lib/contracts";
import type {
  ErrorCode,
  EvidenceAppendRequest,
  EvidenceDraft,
  EvidenceRecord,
  EvidenceStore,
  SessionState,
  SourceState,
} from "../lib/contracts";
import {
  EVIDENCE_FIXTURES,
  INTERVIEW_EVENT_EVIDENCE_FIXTURE,
  LIFECYCLE_EVENT_EVIDENCE_FIXTURE,
  SESSION_BOUNDS_FIXTURE,
  SESSION_CREATION_RESPONSE_FIXTURE,
  SNAPSHOT_RESPONSE_FIXTURE,
  SOURCE_SELECTIONS_FIXTURE,
  STATEMENT_SUMMARY_EVIDENCE_FIXTURE,
  VISUAL_OBSERVATION_EVIDENCE_FIXTURE,
} from "../lib/contracts/fixtures";
import {
  EvidenceValidationError,
  InMemoryTransmissionProofRegistry,
  createInMemoryEvidenceStore,
  isEvidenceValidationError,
} from "../lib/evidence";
import type {
  EvidenceValidationReason,
  TransmissionProof,
} from "../lib/evidence";

const SESSION_ID = SESSION_CREATION_RESPONSE_FIXTURE.sessionId;
const VALID_SERVER_NOW = "2026-01-01T00:00:30.000Z";

function addHours(iso: string, hours: number): string {
  return new Date(new Date(iso).getTime() + hours * 60 * 60 * 1000).toISOString();
}

function makeSession(overrides: Partial<SessionState> = {}): SessionState {
  return {
    phase: "active",
    bounds: SESSION_BOUNDS_FIXTURE,
    elapsedSecondsServer: SNAPSHOT_RESPONSE_FIXTURE.elapsedSecondsServer,
    trustedAccruedCents: SNAPSHOT_RESPONSE_FIXTURE.trustedAccruedCents,
    attributableInFlightCents:
      SNAPSHOT_RESPONSE_FIXTURE.attributableInFlightCents,
    spendCapCents: SNAPSHOT_RESPONSE_FIXTURE.spendCapCents,
    warningReason: SNAPSHOT_RESPONSE_FIXTURE.warningReason,
    limitState: SNAPSHOT_RESPONSE_FIXTURE.limitState,
    sourceSelections: { ...SOURCE_SELECTIONS_FIXTURE },
    authorizationGeneration: SNAPSHOT_RESPONSE_FIXTURE.authorizationGeneration,
    reservationState: "reserved",
    settlementState: SNAPSHOT_RESPONSE_FIXTURE.settlementState,
    retryCount: 0,
    ...overrides,
  };
}

function makeProof(overrides: Partial<TransmissionProof> = {}): TransmissionProof {
  return {
    transmissionProofId: VISUAL_OBSERVATION_EVIDENCE_FIXTURE.transmissionProofId,
    sessionId: SESSION_ID,
    sourceKind: "camera",
    authorizationGeneration: SNAPSHOT_RESPONSE_FIXTURE.authorizationGeneration,
    transmitted: true,
    transmittedAtServer: "2026-01-01T00:00:29.000Z",
    ...overrides,
  };
}

interface HarnessOptions {
  session?: SessionState;
  proof?: TransmissionProof;
}

function createHarness(options: HarnessOptions = {}) {
  const sessions = new Map<string, SessionState>();
  sessions.set(SESSION_ID, options.session ?? makeSession());
  const proofs = new InMemoryTransmissionProofRegistry();
  proofs.register(options.proof ?? makeProof());
  const store = createInMemoryEvidenceStore({
    sessions: { readSessionProjection: (id) => sessions.get(id) ?? null },
    transmissionProofs: proofs,
  });
  return { store, sessions, proofs };
}

function contentOf(record: EvidenceRecord): Record<string, unknown> {
  const { evidenceId, recordedAtServer, expiresAtServer, ...content } = record;
  void evidenceId;
  void recordedAtServer;
  void expiresAtServer;
  return content;
}

const STATEMENT_DRAFT: EvidenceDraft = {
  kind: "statement_summary",
  statementSummary: STATEMENT_SUMMARY_EVIDENCE_FIXTURE.statementSummary,
};

const LIFECYCLE_DRAFT: EvidenceDraft = {
  kind: "lifecycle_event",
  event: LIFECYCLE_EVENT_EVIDENCE_FIXTURE.event,
  sourceKind: "microphone",
  sourceState: "active",
};

const INTERVIEW_DRAFT: EvidenceDraft = {
  kind: "interview_event",
  event: INTERVIEW_EVENT_EVIDENCE_FIXTURE.event,
  sourceKind: "microphone",
  sourceState: "active",
};

function visualDraft(
  overrides: Record<string, unknown> = {},
): Record<string, unknown> {
  return {
    kind: "transmitted_visual_observation",
    observation: VISUAL_OBSERVATION_EVIDENCE_FIXTURE.observation,
    sourceKind: "camera",
    sourceState: "active",
    transmissionProofId: VISUAL_OBSERVATION_EVIDENCE_FIXTURE.transmissionProofId,
    ...overrides,
  };
}

const VISUAL_DRAFT: EvidenceDraft = visualDraft() as unknown as EvidenceDraft;

const VALID_CASES: {
  name: string;
  fixture: EvidenceRecord;
  draft: EvidenceDraft;
  serverNow: string;
}[] = [
  {
    name: "statement_summary",
    fixture: STATEMENT_SUMMARY_EVIDENCE_FIXTURE,
    draft: STATEMENT_DRAFT,
    serverNow: STATEMENT_SUMMARY_EVIDENCE_FIXTURE.recordedAtServer,
  },
  {
    name: "lifecycle_event",
    fixture: LIFECYCLE_EVENT_EVIDENCE_FIXTURE,
    draft: LIFECYCLE_DRAFT,
    serverNow: LIFECYCLE_EVENT_EVIDENCE_FIXTURE.recordedAtServer,
  },
  {
    name: "interview_event",
    fixture: INTERVIEW_EVENT_EVIDENCE_FIXTURE,
    draft: INTERVIEW_DRAFT,
    serverNow: INTERVIEW_EVENT_EVIDENCE_FIXTURE.recordedAtServer,
  },
  {
    name: "transmitted_visual_observation",
    fixture: VISUAL_OBSERVATION_EVIDENCE_FIXTURE,
    draft: VISUAL_DRAFT,
    serverNow: VISUAL_OBSERVATION_EVIDENCE_FIXTURE.recordedAtServer,
  },
];

function attempt(
  store: EvidenceStore,
  request: unknown,
): Promise<unknown> {
  return store.validateAndAppend(request as EvidenceAppendRequest);
}

async function expectFailure(
  promise: Promise<unknown>,
  expected: { reason: EvidenceValidationReason; code: ErrorCode },
): Promise<EvidenceValidationError> {
  let caught: unknown;
  try {
    await promise;
  } catch (error) {
    caught = error;
  }
  expect(caught).toBeInstanceOf(EvidenceValidationError);
  expect(isEvidenceValidationError(caught)).toBe(true);
  const failure = caught as EvidenceValidationError;
  expect(failure.name).toBe("EvidenceValidationError");
  expect(failure.reason).toBe(expected.reason);
  expect(failure.code).toBe(expected.code);
  expect(ERROR_CODES).toContain(failure.code);
  expect(failure.message.length).toBeGreaterThan(0);
  return failure;
}

function expectSyncFailure(
  action: () => unknown,
  expected: { reason: EvidenceValidationReason; code: ErrorCode },
): EvidenceValidationError {
  let caught: unknown;
  try {
    action();
  } catch (error) {
    caught = error;
  }
  expect(caught).toBeInstanceOf(EvidenceValidationError);
  const failure = caught as EvidenceValidationError;
  expect(failure.reason).toBe(expected.reason);
  expect(failure.code).toBe(expected.code);
  return failure;
}

describe("valid evidence acceptance", () => {
  it.each(VALID_CASES)(
    "accepts valid $name evidence and records server timestamps",
    async ({ draft, fixture, serverNow }) => {
      const { store } = createHarness();
      const record = await store.validateAndAppend({
        sessionId: fixture.sessionId,
        draft,
        serverNow: new Date(serverNow),
      });

      expect(record.evidenceId).toEqual(expect.any(String));
      expect(record.evidenceId.length).toBeGreaterThan(0);
      expect(record.evidenceId).not.toBe(fixture.evidenceId);
      expect(contentOf(record)).toEqual(contentOf(fixture));
      expect(record.recordedAtServer).toBe(serverNow);
      expect(record.expiresAtServer).toBe(addHours(serverNow, EVIDENCE_TTL_HOURS));
      expect(Object.isFrozen(record)).toBe(true);
    },
  );

  it("implements the contract EvidenceStore seam", async () => {
    const { store } = createHarness();
    const seam: EvidenceStore = store;
    const record = await seam.validateAndAppend({
      sessionId: SESSION_ID,
      draft: STATEMENT_DRAFT,
      serverNow: new Date(STATEMENT_SUMMARY_EVIDENCE_FIXTURE.recordedAtServer),
    });
    expect(record.kind).toBe("statement_summary");
    expect(record.sessionId).toBe(SESSION_ID);
  });

  it("accepts a session-level event without a source binding", async () => {
    const { store } = createHarness();
    const record = await store.validateAndAppend({
      sessionId: SESSION_ID,
      draft: { kind: "lifecycle_event", event: "session-ended" },
      serverNow: new Date(VALID_SERVER_NOW),
    });
    expect(record.kind).toBe("lifecycle_event");
    if (record.kind === "lifecycle_event") {
      expect(record.event).toBe("session-ended");
      expect(record.sourceKind).toBeUndefined();
      expect(record.sourceState).toBeUndefined();
    }
  });

  it("appends accepted records in order and scopes listing by session", async () => {
    const { store } = createHarness();
    const appended: EvidenceRecord[] = [];
    for (const entry of VALID_CASES) {
      appended.push(
        await store.validateAndAppend({
          sessionId: entry.fixture.sessionId,
          draft: entry.draft,
          serverNow: new Date(entry.serverNow),
        }),
      );
    }

    const listed = store.list(SESSION_ID);
    expect(listed).toEqual(appended);
    expect(new Set(listed.map((record) => record.evidenceId)).size).toBe(4);
    expect(store.list("session-other")).toEqual([]);
    listed.pop();
    expect(store.list(SESSION_ID)).toHaveLength(4);
  });
});

describe("malformed evidence rejection", () => {
  const malformedRequests: { name: string; request: unknown }[] = [
    { name: "null request", request: null },
    { name: "array request", request: [] },
    {
      name: "empty session id",
      request: {
        sessionId: "",
        draft: STATEMENT_DRAFT,
        serverNow: new Date(VALID_SERVER_NOW),
      },
    },
    {
      name: "non-string session id",
      request: {
        sessionId: 7,
        draft: STATEMENT_DRAFT,
        serverNow: new Date(VALID_SERVER_NOW),
      },
    },
    {
      name: "invalid serverNow",
      request: {
        sessionId: SESSION_ID,
        draft: STATEMENT_DRAFT,
        serverNow: new Date("not-a-date"),
      },
    },
    {
      name: "non-Date serverNow",
      request: {
        sessionId: SESSION_ID,
        draft: STATEMENT_DRAFT,
        serverNow: VALID_SERVER_NOW,
      },
    },
  ];

  it.each(malformedRequests)("rejects a $name", async ({ request }) => {
    const { store } = createHarness();
    await expectFailure(attempt(store, request), {
      reason: "malformed",
      code: "malformed_request",
    });
  });

  const malformedDrafts: { name: string; draft: unknown }[] = [
    { name: "undefined draft", draft: undefined },
    { name: "null draft", draft: null },
    { name: "array draft", draft: [] },
    { name: "non-string kind", draft: { kind: 42 } },
    { name: "missing statement summary", draft: { kind: "statement_summary" } },
    {
      name: "empty statement summary",
      draft: { kind: "statement_summary", statementSummary: "   " },
    },
    {
      name: "non-string statement summary",
      draft: { kind: "statement_summary", statementSummary: 7 },
    },
    {
      name: "raw media data-uri statement summary",
      draft: {
        kind: "statement_summary",
        statementSummary: "data:image/webp;base64,AAAA",
      },
    },
    {
      name: "unsupported extra field",
      draft: {
        kind: "statement_summary",
        statementSummary: "placeholder-statement-summary",
        payload: "raw-frame-bytes",
      },
    },
    { name: "missing event", draft: { kind: "lifecycle_event" } },
    {
      name: "empty event",
      draft: { kind: "interview_event", event: "" },
    },
    {
      name: "event with sourceKind but no sourceState",
      draft: { kind: "lifecycle_event", event: "x", sourceKind: "microphone" },
    },
    {
      name: "event with sourceState but no sourceKind",
      draft: { kind: "lifecycle_event", event: "x", sourceState: "active" },
    },
    {
      name: "event with unsupported source state",
      draft: {
        kind: "lifecycle_event",
        event: "x",
        sourceKind: "microphone",
        sourceState: "sleeping",
      },
    },
    {
      name: "visual missing observation",
      draft: visualDraft({ observation: undefined }),
    },
    {
      name: "visual missing sourceKind",
      draft: visualDraft({ sourceKind: undefined }),
    },
    {
      name: "visual missing sourceState",
      draft: visualDraft({ sourceState: undefined }),
    },
    {
      name: "visual with non-string proof id",
      draft: visualDraft({ transmissionProofId: 99 }),
    },
    {
      name: "visual with extra raw field",
      draft: visualDraft({ frameBytes: "AAAA" }),
    },
  ];

  it.each(malformedDrafts)("rejects $name as malformed", async ({ draft }) => {
    const { store } = createHarness();
    await expectFailure(
      store.validateAndAppend({
        sessionId: SESSION_ID,
        draft: draft as EvidenceDraft,
        serverNow: new Date(VALID_SERVER_NOW),
      }),
      { reason: "malformed", code: "malformed_request" },
    );
  });
});

describe("unsupported evidence rejection", () => {
  it.each([
    { name: "unknown evidence kind", draft: { kind: "video_frame" } },
    {
      name: "prohibited scoring evidence kind",
      draft: { kind: "protected_trait_score" },
    },
    {
      name: "unsupported event source kind",
      draft: {
        kind: "lifecycle_event",
        event: "x",
        sourceKind: "hologram",
        sourceState: "active",
      },
    },
    {
      name: "microphone used as a visual source",
      draft: visualDraft({ sourceKind: "microphone" }),
    },
  ])("rejects $name as unsupported_kind", async ({ draft }) => {
    const { store } = createHarness();
    await expectFailure(
      store.validateAndAppend({
        sessionId: SESSION_ID,
        draft: draft as EvidenceDraft,
        serverNow: new Date(VALID_SERVER_NOW),
      }),
      { reason: "unsupported_kind", code: "malformed_request" },
    );
  });
});

describe("unavailable and unauthorized source rejection", () => {
  const inactiveStates = SOURCE_STATES.filter(
    (state) => state !== "active",
  ) as SourceState[];

  it.each(inactiveStates)(
    "rejects event evidence whose source state is %s",
    async (sourceState) => {
      const { store } = createHarness();
      await expectFailure(
        store.validateAndAppend({
          sessionId: SESSION_ID,
          draft: {
            kind: "lifecycle_event",
            event: "placeholder-lifecycle-event",
            sourceKind: "microphone",
            sourceState,
          },
          serverNow: new Date(VALID_SERVER_NOW),
        }),
        { reason: "unavailable_source", code: "malformed_request" },
      );
    },
  );

  it("rejects visual evidence whose source state is not active", async () => {
    const { store } = createHarness();
    await expectFailure(
      store.validateAndAppend({
        sessionId: SESSION_ID,
        draft: {
          ...VISUAL_DRAFT,
          sourceState: "ended",
        } as EvidenceDraft,
        serverNow: new Date(VALID_SERVER_NOW),
      }),
      { reason: "unavailable_source", code: "malformed_request" },
    );
  });

  it("rejects event evidence for a source the session did not select", async () => {
    const { store } = createHarness();
    await expectFailure(
      store.validateAndAppend({
        sessionId: SESSION_ID,
        draft: {
          kind: "interview_event",
          event: "placeholder-interview-event",
          sourceKind: "screen",
          sourceState: "active",
        },
        serverNow: new Date(VALID_SERVER_NOW),
      }),
      { reason: "unauthorized_source", code: "invalid_capability" },
    );
  });

  it("rejects visual evidence when the session no longer authorizes the source", async () => {
    const { store } = createHarness({
      session: makeSession({
        sourceSelections: { microphone: true, camera: false, screen: false },
      }),
    });
    await expectFailure(
      store.validateAndAppend({
        sessionId: SESSION_ID,
        draft: VISUAL_DRAFT,
        serverNow: new Date(VALID_SERVER_NOW),
      }),
      { reason: "unauthorized_source", code: "invalid_capability" },
    );
  });

  it("rejects visual evidence outside the active session phase", async () => {
    const { store } = createHarness({
      session: makeSession({ phase: "settled" }),
    });
    await expectFailure(
      store.validateAndAppend({
        sessionId: SESSION_ID,
        draft: VISUAL_DRAFT,
        serverNow: new Date(VALID_SERVER_NOW),
      }),
      { reason: "unauthorized_source", code: "invalid_capability" },
    );
  });
});

describe("session ownership rejection", () => {
  it("rejects evidence for a session with no owned projection", async () => {
    const { store } = createHarness();
    const failure = await expectFailure(
      store.validateAndAppend({
        sessionId: "session-missing",
        draft: STATEMENT_DRAFT,
        serverNow: new Date(VALID_SERVER_NOW),
      }),
      { reason: "ungrounded", code: "session_not_found" },
    );
    expect(failure.sessionId).toBe("session-missing");
  });

  it("rejects visual evidence whose transmission proof belongs to another session", async () => {
    const { store } = createHarness({
      proof: makeProof({ sessionId: "session-other" }),
    });
    await expectFailure(
      store.validateAndAppend({
        sessionId: SESSION_ID,
        draft: VISUAL_DRAFT,
        serverNow: new Date(VALID_SERVER_NOW),
      }),
      { reason: "cross_session", code: "invalid_capability" },
    );
  });
});

describe("visual transmission proof requirement", () => {
  it.each([
    { name: "absent proof id", value: undefined },
    { name: "null proof id", value: null },
    { name: "empty proof id", value: "   " },
  ])("rejects a visual observation with $name", async ({ value }) => {
    const { store } = createHarness();
    await expectFailure(
      store.validateAndAppend({
        sessionId: SESSION_ID,
        draft: visualDraft({ transmissionProofId: value }) as unknown as EvidenceDraft,
        serverNow: new Date(VALID_SERVER_NOW),
      }),
      { reason: "missing_visual_proof", code: "malformed_request" },
    );
  });

  it("rejects a visual observation with an unknown proof reference", async () => {
    const { store } = createHarness();
    await expectFailure(
      store.validateAndAppend({
        sessionId: SESSION_ID,
        draft: visualDraft({
          transmissionProofId: "transmission-proof-missing",
        }) as unknown as EvidenceDraft,
        serverNow: new Date(VALID_SERVER_NOW),
      }),
      { reason: "invalid_visual_proof", code: "relay_rejected" },
    );
  });

  it("rejects a proof that records no actual transmission", async () => {
    const { store } = createHarness({
      proof: makeProof({ transmitted: false }),
    });
    await expectFailure(
      store.validateAndAppend({
        sessionId: SESSION_ID,
        draft: VISUAL_DRAFT,
        serverNow: new Date(VALID_SERVER_NOW),
      }),
      { reason: "invalid_visual_proof", code: "relay_rejected" },
    );
  });

  it("rejects a proof whose source does not match the observation", async () => {
    const { store } = createHarness({
      proof: makeProof({ sourceKind: "screen" }),
    });
    await expectFailure(
      store.validateAndAppend({
        sessionId: SESSION_ID,
        draft: VISUAL_DRAFT,
        serverNow: new Date(VALID_SERVER_NOW),
      }),
      { reason: "invalid_visual_proof", code: "relay_rejected" },
    );
  });

  it("rejects a proof from a stale authorization generation", async () => {
    const { store } = createHarness({
      proof: makeProof({ authorizationGeneration: 1 }),
    });
    await expectFailure(
      store.validateAndAppend({
        sessionId: SESSION_ID,
        draft: VISUAL_DRAFT,
        serverNow: new Date(VALID_SERVER_NOW),
      }),
      { reason: "invalid_visual_proof", code: "relay_rejected" },
    );
  });

  it("rejects a proof timestamped after the server clock", async () => {
    const { store } = createHarness({
      proof: makeProof({ transmittedAtServer: "2026-01-01T00:00:31.000Z" }),
    });
    await expectFailure(
      store.validateAndAppend({
        sessionId: SESSION_ID,
        draft: VISUAL_DRAFT,
        serverNow: new Date(VALID_SERVER_NOW),
      }),
      { reason: "invalid_visual_proof", code: "relay_rejected" },
    );
  });

  it("rejects a proof older than the 24-hour evidence retention window", async () => {
    const { store } = createHarness({
      proof: makeProof({ transmittedAtServer: "2025-12-31T00:00:00.000Z" }),
    });
    await expectFailure(
      store.validateAndAppend({
        sessionId: SESSION_ID,
        draft: VISUAL_DRAFT,
        serverNow: new Date(VALID_SERVER_NOW),
      }),
      { reason: "expired", code: "session_expired" },
    );
  });
});

describe("expired evidence rejection", () => {
  it("rejects evidence appended to an expired session", async () => {
    const { store } = createHarness({
      session: makeSession({ phase: "expired" }),
    });
    await expectFailure(
      store.validateAndAppend({
        sessionId: SESSION_ID,
        draft: STATEMENT_DRAFT,
        serverNow: new Date(VALID_SERVER_NOW),
      }),
      { reason: "expired", code: "session_expired" },
    );
  });

  it("accepts a stored record just before its 24-hour expiry", () => {
    const { store } = createHarness();
    const justBefore = addHours(
      STATEMENT_SUMMARY_EVIDENCE_FIXTURE.recordedAtServer,
      EVIDENCE_TTL_HOURS,
    );
    const validAt = new Date(new Date(justBefore).getTime() - 1).toISOString();
    expect(store.validateRecord(STATEMENT_SUMMARY_EVIDENCE_FIXTURE, new Date(validAt))).toBe(
      STATEMENT_SUMMARY_EVIDENCE_FIXTURE,
    );
  });

  it.each([
    { name: "at the 24-hour expiry instant", offsetMs: 0 },
    { name: "after the 24-hour expiry instant", offsetMs: 1 },
  ])("rejects stored evidence $name", ({ offsetMs }) => {
    const { store } = createHarness();
    const expiresAt = addHours(
      STATEMENT_SUMMARY_EVIDENCE_FIXTURE.recordedAtServer,
      EVIDENCE_TTL_HOURS,
    );
    const serverNow = new Date(new Date(expiresAt).getTime() + offsetMs);
    const failure = expectSyncFailure(
      () => store.validateRecord(STATEMENT_SUMMARY_EVIDENCE_FIXTURE, serverNow),
      { reason: "expired", code: "session_expired" },
    );
    expect(failure.sessionId).toBe(SESSION_ID);
  });

  it("rejects a stored record whose expiry exceeds 24 hours after recording", () => {
    const { store } = createHarness();
    const forged = {
      ...STATEMENT_SUMMARY_EVIDENCE_FIXTURE,
      expiresAtServer: addHours(
        STATEMENT_SUMMARY_EVIDENCE_FIXTURE.recordedAtServer,
        EVIDENCE_TTL_HOURS + 1,
      ),
    } as EvidenceRecord;
    expectSyncFailure(
      () => store.validateRecord(forged, new Date("2026-01-01T01:00:00.000Z")),
      { reason: "malformed", code: "malformed_request" },
    );
  });

  it("rejects a stored record that expires before it was recorded", () => {
    const { store } = createHarness();
    const inverted = {
      ...STATEMENT_SUMMARY_EVIDENCE_FIXTURE,
      expiresAtServer: STATEMENT_SUMMARY_EVIDENCE_FIXTURE.recordedAtServer,
    } as EvidenceRecord;
    expectSyncFailure(
      () => store.validateRecord(inverted, new Date("2026-01-01T01:00:00.000Z")),
      { reason: "malformed", code: "malformed_request" },
    );
  });
});

describe("stored evidence record validation", () => {
  it.each(EVIDENCE_FIXTURES)(
    "accepts a valid stored $kind record within its TTL",
    (fixture) => {
      const { store } = createHarness();
      const serverNow = new Date("2026-01-01T01:00:00.000Z");
      expect(store.validateRecord(fixture, serverNow)).toBe(fixture);
    },
  );

  const malformedRecords: { name: string; record: unknown }[] = [
    {
      name: "empty evidence id",
      record: { ...STATEMENT_SUMMARY_EVIDENCE_FIXTURE, evidenceId: "" },
    },
    {
      name: "empty statement summary",
      record: { ...STATEMENT_SUMMARY_EVIDENCE_FIXTURE, statementSummary: "" },
    },
    {
      name: "data-uri statement summary",
      record: {
        ...STATEMENT_SUMMARY_EVIDENCE_FIXTURE,
        statementSummary: "data:image/webp;base64,AAAA",
      },
    },
    {
      name: "raw-media extra field",
      record: { ...STATEMENT_SUMMARY_EVIDENCE_FIXTURE, payload: "AAAA" },
    },
    {
      name: "unparseable recordedAtServer",
      record: {
        ...STATEMENT_SUMMARY_EVIDENCE_FIXTURE,
        recordedAtServer: "not-a-timestamp",
      },
    },
  ];

  it.each(malformedRecords)("rejects a stored record with $name", ({ record }) => {
    const { store } = createHarness();
    expectSyncFailure(
      () =>
        store.validateRecord(
          record as EvidenceRecord,
          new Date("2026-01-01T01:00:00.000Z"),
        ),
      { reason: "malformed", code: "malformed_request" },
    );
  });

  it("rejects a stored visual record with a non-active source state", () => {
    const { store } = createHarness();
    const unavailable = {
      ...VISUAL_OBSERVATION_EVIDENCE_FIXTURE,
      sourceState: "ended",
    } as EvidenceRecord;
    expectSyncFailure(
      () =>
        store.validateRecord(
          unavailable,
          new Date("2026-01-01T01:00:00.000Z"),
        ),
      { reason: "unavailable_source", code: "malformed_request" },
    );
  });

  it("rejects a stored visual record with a missing proof id", () => {
    const { store } = createHarness();
    const missing = {
      ...VISUAL_OBSERVATION_EVIDENCE_FIXTURE,
      transmissionProofId: "",
    } as EvidenceRecord;
    expectSyncFailure(
      () =>
        store.validateRecord(
          missing,
          new Date("2026-01-01T01:00:00.000Z"),
        ),
      { reason: "missing_visual_proof", code: "malformed_request" },
    );
  });

  it("rejects a stored visual record with an unknown proof id", () => {
    const { store } = createHarness();
    const unknown = {
      ...VISUAL_OBSERVATION_EVIDENCE_FIXTURE,
      transmissionProofId: "transmission-proof-missing",
    } as EvidenceRecord;
    expectSyncFailure(
      () =>
        store.validateRecord(
          unknown,
          new Date("2026-01-01T01:00:00.000Z"),
        ),
      { reason: "invalid_visual_proof", code: "relay_rejected" },
    );
  });

  it("rejects a stored record with an unsupported kind", () => {
    const { store } = createHarness();
    const unsupported = {
      ...STATEMENT_SUMMARY_EVIDENCE_FIXTURE,
      kind: "video_frame",
    } as unknown as EvidenceRecord;
    expectSyncFailure(
      () => store.validateRecord(unsupported, new Date("2026-01-01T01:00:00.000Z")),
      { reason: "unsupported_kind", code: "malformed_request" },
    );
  });

  it("rejects a stored record from an unowned session", () => {
    const { store } = createHarness();
    const foreign = {
      ...STATEMENT_SUMMARY_EVIDENCE_FIXTURE,
      sessionId: "session-missing",
    } as EvidenceRecord;
    expectSyncFailure(
      () => store.validateRecord(foreign, new Date("2026-01-01T01:00:00.000Z")),
      { reason: "ungrounded", code: "session_not_found" },
    );
  });

  it("rejects a stored visual record whose proof belongs to another session", () => {
    const { store } = createHarness({
      proof: makeProof({ sessionId: "session-other" }),
    });
    expectSyncFailure(
      () =>
        store.validateRecord(
          VISUAL_OBSERVATION_EVIDENCE_FIXTURE,
          new Date("2026-01-01T01:00:00.000Z"),
        ),
      { reason: "cross_session", code: "invalid_capability" },
    );
  });
});

describe("in-memory transmission proof registry", () => {
  it("stores a frozen copy and reads it back by proof id", () => {
    const registry = new InMemoryTransmissionProofRegistry();
    const proof = makeProof();
    registry.register(proof);
    const stored = registry.readTransmissionProof(proof.transmissionProofId);
    expect(stored).toEqual(proof);
    expect(stored).not.toBe(proof);
    expect(Object.isFrozen(stored)).toBe(true);
    expect(
      registry.readTransmissionProof("transmission-proof-missing"),
    ).toBeNull();
  });

  it.each([
    { name: "empty proof id", proof: makeProof({ transmissionProofId: "" }) },
    { name: "unsupported source kind", proof: makeProof({ sourceKind: "hologram" as never }) },
    {
      name: "invalid authorization generation",
      proof: makeProof({ authorizationGeneration: 1.5 }),
    },
    {
      name: "unparseable proof timestamp",
      proof: makeProof({ transmittedAtServer: "not-a-timestamp" }),
    },
  ])("rejects a proof with $name", ({ proof }) => {
    const registry = new InMemoryTransmissionProofRegistry();
    expect(() => registry.register(proof)).toThrow(TypeError);
  });
});

describe("stored record server-timestamp integrity", () => {
  it("rejects a stored record recorded after the server clock", () => {
    const { store } = createHarness();
    expectSyncFailure(
      () =>
        store.validateRecord(
          STATEMENT_SUMMARY_EVIDENCE_FIXTURE,
          new Date("2026-01-01T00:00:19.000Z"),
        ),
      { reason: "malformed", code: "malformed_request" },
    );
  });
});
