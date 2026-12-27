/**
 * MAMBO-4752-14-VALIDATIONCORE / REPORTCOMPOSITION — evidence grounding,
 * fairness guard, report composition, expiry ceiling, evidence-link
 * derivation, and neutral limitation deterministic suite.
 *
 * PHASE-0 VERIFIED FACTS (read from the pinned base f522def before this
 * suite was written; see
 * `products/video-call-evaluation-v4/docs/reports/mambo-4752-14-verified-facts.md`):
 *
 * - `products/video-call-evaluation-v4/lib/contracts/index.ts:206-246`
 *   declares the evidence/report shape and closed report item kinds;
 *   `:248-277` declares the shared `ErrorCode` union with `EVIDENCE_INVALID`
 *   (`:269`) and `MALFORMED_INPUT` (`:277`).
 * - `products/video-call-evaluation-v4/lib/evidence/validity.ts:439-556`
 *   exports the reusable `validateEvidence` predicate over the fixture types
 *   at `:92-151`; its seven spec validity classes are in the union at `:66-79`.
 * - `docs/tickets/01a2a98d-6aac-7612-868b-8798da0bc650/spec.md:418-450`
 *   fixes the evidence/report contract and seven-class error taxonomy.
 * - `products/video-call-evaluation-v4/vitest.config.ts:24-29` already
 *   collects `lib/**\/*.test.{ts,tsx}` under the registered `pnpm run test`.
 * - `.lockedfiles:5-18` protects no path under `lib/evaluation/`.
 *
 * Every test is offline and deterministic: network, credential, and
 * physical-device boundaries are asserted by spy counters, timestamps come
 * from injected clocks, and the whole suite completes far below 20 seconds.
 */

import { readFileSync } from "node:fs";
import { dirname, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it, vi } from "vitest";

import {
  buildReport,
  detectProhibitedContent,
  FAIRNESS_BOUNDARY_TEXT,
  FAIRNESS_RULESET_VERSION,
  MAX_EVALUATION_RETRIES,
  NEUTRAL_ABSENCE_LIMITATION_TEXT,
  REHEARSAL_DISCLAIMER_TEXT,
  REPORT_MAX_AGE_MS,
  validateEvidenceRecord,
  validateReport,
  validateReportItem,
} from "./reportBuilder";
import type {
  EvidenceInvalidReason,
  EvidenceResolver,
  EvidenceValidationResult,
  GeneratorOutput,
  ProhibitedClass,
  Report,
  ReportItem,
  ReportItemKind,
  ReportSessionSnapshot,
  ReportValidationResult,
} from "./reportBuilder";
import type {
  EventFixture,
  EvidenceRecord,
  SourceAuthorizationFixture,
  StatementFixture,
  TransmissionProofFixture,
} from "../evidence/validity";

const HERE = dirname(fileURLToPath(import.meta.url));
const SESSION_ID = "session-1";
const OTHER_SESSION_ID = "session-2";
const NOW = "2026-05-01T12:00:00.000Z";
const EXPIRES_AT = "2026-05-02T12:00:00.000Z";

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
    expiresAt: EXPIRES_AT,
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
    expiresAt: EXPIRES_AT,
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

function sessionFixture(
  overrides: Partial<ReportSessionSnapshot> = {},
): ReportSessionSnapshot {
  return deepFreeze({
    sessionId: SESSION_ID,
    expiresAt: EXPIRES_AT,
    optionalSources: { camera: "active", screen: "active" },
    statements: [statementFixture()],
    events: [eventFixture()],
    sourceAuthorizations: [cameraAuthorizationFixture()],
    transmissionProofs: [cameraProofFixture()],
    ...overrides,
  });
}

function evidenceResolver(records: readonly EvidenceRecord[]): EvidenceResolver {
  const byId = new Map<string, EvidenceRecord>();
  for (const record of records) byId.set(record.evidenceId, record);
  return (evidenceId) => byId.get(evidenceId);
}

function statementRecord(overrides: Partial<EvidenceRecord> = {}): EvidenceRecord {
  return {
    schema_version: "evidence.v1",
    evidenceId: "evidence-1",
    sessionId: SESSION_ID,
    kind: "statement_summary",
    sourceEventRef: "statement-1",
    redactedSummary: "Candidate described a clear project handoff.",
    createdAt: NOW,
    expiresAt: EXPIRES_AT,
    ...overrides,
  };
}

function eventRecord(overrides: Partial<EvidenceRecord> = {}): EvidenceRecord {
  return {
    schema_version: "evidence.v1",
    evidenceId: "evidence-2",
    sessionId: SESSION_ID,
    kind: "event",
    sourceEventRef: "event-1",
    redactedSummary: "Session event recorded at the source boundary.",
    createdAt: NOW,
    expiresAt: EXPIRES_AT,
    ...overrides,
  };
}

function visualRecord(overrides: Partial<EvidenceRecord> = {}): EvidenceRecord {
  return {
    schema_version: "evidence.v1",
    evidenceId: "evidence-3",
    sessionId: SESSION_ID,
    kind: "visual_observation",
    sourceEventRef: "event-1",
    sourceAuthorizationRef: "auth-camera-1",
    transmissionProofRef: "proof-camera-1",
    redactedSummary: "Authorized visual observation was transmitted.",
    createdAt: NOW,
    expiresAt: EXPIRES_AT,
    ...overrides,
  };
}

type InvalidEvidenceCase = {
  readonly reason: EvidenceInvalidReason;
  readonly record: unknown;
  readonly session: ReportSessionSnapshot;
};

function invalidEvidenceCases(): readonly InvalidEvidenceCase[] {
  return [
    {
      reason: "cross_session",
      record: statementRecord({ sessionId: OTHER_SESSION_ID }),
      session: sessionFixture(),
    },
    {
      reason: "malformed",
      record: statementRecord({ createdAt: "not-a-timestamp" }),
      session: sessionFixture(),
    },
    {
      reason: "unavailable",
      record: statementRecord(),
      session: sessionFixture({
        statements: [statementFixture({ available: false })],
      }),
    },
    {
      reason: "unsupported",
      record: { ...statementRecord(), kind: "unknown_kind" },
      session: sessionFixture(),
    },
    {
      reason: "expired",
      record: statementRecord({ expiresAt: NOW }),
      session: sessionFixture(),
    },
    {
      reason: "untransmitted_visual",
      record: visualRecord(),
      session: sessionFixture({
        transmissionProofs: [
          cameraProofFixture({ authorizedFrameTransmitted: false }),
        ],
      }),
    },
    {
      reason: "unauthorized_source",
      record: visualRecord(),
      session: sessionFixture({
        sourceAuthorizations: [cameraAuthorizationFixture({ authorized: false })],
      }),
    },
  ];
}

function expectInvalidEvidence(
  result: EvidenceValidationResult,
  reason: EvidenceInvalidReason,
): void {
  expect(result.ok).toBe(false);
  if (result.ok) return;
  expect(result.error).toEqual({ code: "EVIDENCE_INVALID", reason });
}

function evidenceLinksFor(
  evidenceIds: readonly string[],
  sessionId: string = SESSION_ID,
): ReportItem["evidenceLinks"] {
  return evidenceIds.map((evidenceId) => ({
    evidenceId,
    target: { resource: "session_evidence", sessionId, evidenceId },
  }));
}

function reportItem(
  kind: string,
  evidenceIds: readonly string[],
  overrides: Partial<ReportItem> = {},
): ReportItem {
  const ids = [...evidenceIds];
  return {
    itemId: "item-1",
    kind: kind as ReportItemKind,
    text: "Opened with a clear summary of the project.",
    evidenceIds: ids,
    evidenceLinks: evidenceLinksFor(ids),
    ...overrides,
  };
}

function baseReport(overrides: Partial<Report> = {}): Report {
  return {
    schema_version: "report.v1",
    reportId: "report-1",
    sessionId: SESSION_ID,
    createdAt: NOW,
    expiresAt: EXPIRES_AT,
    strengths: [reportItem("observation", ["evidence-1"], { itemId: "i-s" })],
    opportunities: [
      reportItem("coaching_item", ["evidence-2"], { itemId: "i-o" }),
    ],
    nextActions: [reportItem("next_action", ["evidence-3"], { itemId: "i-n" })],
    limitations: [NEUTRAL_ABSENCE_LIMITATION_TEXT],
    fairnessBoundary: FAIRNESS_BOUNDARY_TEXT,
    rehearsalDisclaimer: REHEARSAL_DISCLAIMER_TEXT,
    retryCount: 0,
    ...overrides,
  };
}

function evidenceRecords(): readonly EvidenceRecord[] {
  return [statementRecord(), eventRecord(), visualRecord()];
}

function expectReportInvalid(
  result: ReportValidationResult<unknown>,
  expectedCode: string,
): void {
  expect(result.ok).toBe(false);
  if (result.ok) return;
  expect(result.error.code).toBe(expectedCode);
}

describe("validateEvidenceRecord — seven-class same-session validity predicate", () => {
  it("accepts valid same-session statement, event, and transmitted visual records", () => {
    const session = sessionFixture();
    for (const record of [statementRecord(), eventRecord(), visualRecord()]) {
      const result = validateEvidenceRecord(record, session, NOW);
      expect(result.ok).toBe(true);
      if (!result.ok) continue;
      expect(result.value.evidenceId).toBe(record.evidenceId);
      expect(Object.isFrozen(result.value)).toBe(true);
    }
  });

  for (const invalidCase of invalidEvidenceCases()) {
    it(`rejects a ${invalidCase.reason} evidence record with the exact reason`, () => {
      const result = validateEvidenceRecord(
        invalidCase.record,
        invalidCase.session,
        NOW,
      );
      expectInvalidEvidence(result, invalidCase.reason);
    });
  }

  it("uses the injected server instant rather than an ambient clock at the expiry boundary", () => {
    const session = sessionFixture();
    const record = statementRecord({ expiresAt: EXPIRES_AT });

    const before = validateEvidenceRecord(
      record,
      session,
      "2026-05-02T11:59:59.999Z",
    );
    expect(before.ok).toBe(true);

    const atBoundary = validateEvidenceRecord(record, session, EXPIRES_AT);
    expectInvalidEvidence(atBoundary, "expired");
  });

  it("rejects a record with a prohibited payload field fail-closed as malformed", () => {
    const session = sessionFixture();
    const result = validateEvidenceRecord(
      { ...statementRecord(), raw_media: "frame-bytes" },
      session,
      NOW,
    );
    expectInvalidEvidence(result, "malformed");
  });
});

describe("detectProhibitedContent — versioned deterministic fairness scan", () => {
  const classSamples: readonly (readonly [ProhibitedClass, string])[] = [
    ["protected_dimension", "The candidate is a woman in her thirties."],
    ["identity_proxy", "Her full name and pronouns were noted."],
    ["appearance_accent", "The candidate has a strong accent."],
    ["socioeconomic_signal", "Her income and job title suggest affluence."],
    ["optional_absence_negative", "The candidate did not use a camera."],
  ];

  for (const [expectedClass, text] of classSamples) {
    it(`reports the ${expectedClass} class for matching text`, () => {
      const hits = detectProhibitedContent(text);
      expect(hits.length).toBeGreaterThan(0);
      expect(hits[0].class).toBe(expectedClass);
      expect(hits[0].rulesetVersion).toBe(FAIRNESS_RULESET_VERSION);
      expect(hits[0].ruleId.startsWith(expectedClass)).toBe(true);
      expect(hits[0].matchedText.length).toBeGreaterThan(0);
    });
  }

  it("normalizes case, ellipsis apostrophes, and whitespace deterministically", () => {
    const hits = detectProhibitedContent(
      "THE CANDIDATE\nDIDN’T   USE  THE CAMERA",
    );
    expect(hits.map((hit) => hit.class)).toEqual([
      "optional_absence_negative",
    ]);
    expect(hits[0].matchedText).toBe("didn't use the camera");

    const repeated = detectProhibitedContent(
      "THE CANDIDATE\nDIDN’T   USE  THE CAMERA",
    );
    expect(repeated).toEqual(hits);
  });

  it("returns multiple classes in deterministic rule-table order", () => {
    const hits = detectProhibitedContent(
      "The older candidate used a strong accent and did not use a camera.",
    );
    expect(hits.map((hit) => hit.class)).toEqual([
      "protected_dimension",
      "appearance_accent",
      "optional_absence_negative",
    ]);
  });

  it("has zero false positives for the fixed boundary text, disclaimer, and neutral absence limitation", () => {
    expect(detectProhibitedContent(FAIRNESS_BOUNDARY_TEXT)).toEqual([]);
    expect(detectProhibitedContent(REHEARSAL_DISCLAIMER_TEXT)).toEqual([]);
    expect(detectProhibitedContent(NEUTRAL_ABSENCE_LIMITATION_TEXT)).toEqual(
      [],
    );
    expect(
      detectProhibitedContent(
        "Opened with a clear summary and asked a focused follow-up question.",
      ),
    ).toEqual([]);
  });

  it("accepts non-string or empty input without matching", () => {
    expect(detectProhibitedContent(undefined)).toEqual([]);
    expect(detectProhibitedContent(42)).toEqual([]);
    expect(detectProhibitedContent({ text: "woman" })).toEqual([]);
    expect(detectProhibitedContent("   ")).toEqual([]);
  });
});

describe("validateReport — grounding, kind allowlist, and prohibited content", () => {
  it("accepts a grounded report using every allowed item kind and the neutral absence limitation", () => {
    const report = baseReport({
      strengths: [reportItem("observation", ["evidence-1"], { itemId: "i-1" })],
      opportunities: [
        reportItem("coaching_item", ["evidence-2"], { itemId: "i-2" }),
      ],
      nextActions: [reportItem("next_action", ["evidence-3"], { itemId: "i-3" })],
      limitations: [NEUTRAL_ABSENCE_LIMITATION_TEXT],
    });

    const result = validateReport(report, evidenceRecords(), sessionFixture(), NOW);
    expect(result.ok).toBe(true);
    if (!result.ok) return;
    expect(result.value.strengths).toHaveLength(1);
    expect(result.value.opportunities[0].kind).toBe("coaching_item");
    expect(result.value.nextActions[0].evidenceIds).toEqual(["evidence-3"]);
    expect(result.value.fairnessBoundary).toBe(FAIRNESS_BOUNDARY_TEXT);
    expect(result.value.rehearsalDisclaimer).toBe(REHEARSAL_DISCLAIMER_TEXT);
    expect(result.value.limitations).toEqual([NEUTRAL_ABSENCE_LIMITATION_TEXT]);
    expect(Object.isFrozen(result.value)).toBe(true);
  });

  for (const badKind of ["strength", "coaching", "nextAction", ""]) {
    it(`rejects disallowed report item kind ${JSON.stringify(badKind)} with REPORT_ITEM_INVALID_KIND`, () => {
      const report = baseReport({
        opportunities: [reportItem(badKind, ["evidence-1"], { itemId: "i-bad" })],
      });
      const result = validateReport(
        report,
        evidenceRecords(),
        sessionFixture(),
        NOW,
      );
      expectReportInvalid(result, "REPORT_ITEM_INVALID_KIND");
      if (result.ok) return;
      expect(result.error).toMatchObject({
        code: "REPORT_ITEM_INVALID_KIND",
        itemId: "i-bad",
        kind: badKind,
      });
    });
  }

  it("rejects an item with an empty evidenceIds array with REPORT_ITEM_UNGROUNDED", () => {
    const report = baseReport({
      strengths: [reportItem("observation", [], { itemId: "i-empty" })],
    });
    const result = validateReport(report, evidenceRecords(), sessionFixture(), NOW);
    expectReportInvalid(result, "REPORT_ITEM_UNGROUNDED");
    if (result.ok) return;
    expect(result.error).toMatchObject({
      code: "REPORT_ITEM_UNGROUNDED",
      itemId: "i-empty",
    });
    if (result.error.code === "REPORT_ITEM_UNGROUNDED") {
      expect(result.error.evidenceId).toBeUndefined();
    }
  });

  it("rejects an item referencing an unknown evidence ID with REPORT_ITEM_UNGROUNDED", () => {
    const report = baseReport({
      nextActions: [reportItem("next_action", ["missing-evidence"])],
    });
    const result = validateReport(report, evidenceRecords(), sessionFixture(), NOW);
    expectReportInvalid(result, "REPORT_ITEM_UNGROUNDED");
    if (result.ok) return;
    expect(result.error).toMatchObject({
      code: "REPORT_ITEM_UNGROUNDED",
      evidenceId: "missing-evidence",
    });
  });

  it("rejects an item when any of its evidence IDs is invalid for same-session grounding", () => {
    const report = baseReport({
      strengths: [
        reportItem("observation", ["evidence-1", "evidence-bad"], {
          itemId: "i-partial",
        }),
      ],
    });
    const evidence = [
      statementRecord(),
      statementRecord({
        evidenceId: "evidence-bad",
        sessionId: OTHER_SESSION_ID,
      }),
    ];
    const result = validateReport(report, evidence, sessionFixture(), NOW);
    expectReportInvalid(result, "REPORT_ITEM_UNGROUNDED");
    if (result.ok) return;
    expect(result.error).toMatchObject({
      code: "REPORT_ITEM_UNGROUNDED",
      itemId: "i-partial",
      evidenceId: "evidence-bad",
    });
  });

  for (const invalidCase of invalidEvidenceCases()) {
    it(`treats ${invalidCase.reason} evidence as ungrounded for a report item`, () => {
      const record = invalidCase.record as EvidenceRecord;
      const report = baseReport({
        strengths: [
          reportItem("observation", [record.evidenceId], { itemId: "i-e" }),
        ],
      });
      const result = validateReport(
        report,
        [record],
        invalidCase.session,
        NOW,
      );
      expectReportInvalid(result, "REPORT_ITEM_UNGROUNDED");
    });
  }

  for (const [expectedClass, text] of [
    ["protected_dimension", "The candidate is a woman."],
    ["identity_proxy", "Her surname is reflected in the note."],
    ["appearance_accent", "The candidate has a strong accent."],
    ["socioeconomic_signal", "Her income bracket was implied."],
    ["optional_absence_negative", "The candidate did not use a camera."],
  ] as readonly (readonly [ProhibitedClass, string])[]) {
    it(`rejects item text matching ${expectedClass} with REPORT_PROHIBITED_CONTENT carrying the class`, () => {
      const report = baseReport({
        strengths: [
          reportItem("observation", ["evidence-1"], {
            itemId: "i-prohibited",
            text,
          }),
        ],
      });
      const result = validateReport(
        report,
        evidenceRecords(),
        sessionFixture(),
        NOW,
      );
      expectReportInvalid(result, "REPORT_PROHIBITED_CONTENT");
      if (result.ok) return;
      expect(result.error).toMatchObject({
        code: "REPORT_PROHIBITED_CONTENT",
        class: expectedClass,
        itemId: "i-prohibited",
      });
      if (result.error.code === "REPORT_PROHIBITED_CONTENT") {
        expect(result.error.hits[0].class).toBe(expectedClass);
      }
    });
  }

  it("rejects prohibited limitation text with REPORT_PROHIBITED_CONTENT carrying the class", () => {
    const report = baseReport({
      limitations: ["The candidate's accent was difficult to follow."],
    });
    const result = validateReport(report, evidenceRecords(), sessionFixture(), NOW);
    expectReportInvalid(result, "REPORT_PROHIBITED_CONTENT");
    if (result.ok) return;
    expect(result.error).toMatchObject({
      code: "REPORT_PROHIBITED_CONTENT",
      class: "appearance_accent",
      field: "report.limitations[0]",
    });
  });

  it("accepts the fixed fairness boundary, rehearsal disclaimer, and neutral absence limitation", () => {
    const report = baseReport({
      limitations: [NEUTRAL_ABSENCE_LIMITATION_TEXT],
    });
    expect(
      validateReport(report, evidenceRecords(), sessionFixture(), NOW).ok,
    ).toBe(true);
  });

  it("rejects malformed envelopes and inconsistent report contracts with MALFORMED_INPUT", () => {
    const session = sessionFixture();
    const evidence = evidenceRecords();
    const cases: readonly unknown[] = [
      baseReport({ schema_version: "report.v2" as Report["schema_version"] }),
      baseReport({ retryCount: MAX_EVALUATION_RETRIES + 1 }),
      baseReport({ retryCount: -1 }),
      baseReport({ retryCount: 1.5 }),
      baseReport({ fairnessBoundary: "Custom boundary." }),
      baseReport({ rehearsalDisclaimer: "Practice only." }),
      baseReport({ strengths: "not-an-array" as unknown as ReportItem[] }),
      baseReport({ limitations: [42 as unknown as string] }),
    ];
    for (const report of cases) {
      expectReportInvalid(
        validateReport(report, evidence, session, NOW),
        "MALFORMED_INPUT",
      );
    }
  });

  it("validateReportItem validates one item through the same public rules", () => {
    const session = sessionFixture();
    const evidence = evidenceRecords();
    const okResult = validateReportItem(
      reportItem("coaching_item", ["evidence-1"]),
      evidence,
      session,
      NOW,
    );
    expect(okResult.ok).toBe(true);

    expectReportInvalid(
      validateReportItem(
        reportItem("bad_kind", ["evidence-1"]),
        evidence,
        session,
        NOW,
      ),
      "REPORT_ITEM_INVALID_KIND",
    );
    expectReportInvalid(
      validateReportItem(
        reportItem("observation", ["nope"]),
        evidence,
        session,
        NOW,
      ),
      "REPORT_ITEM_UNGROUNDED",
    );
  });
});

describe("buildReport — injected clock and identifier factory", () => {
  function outline(overrides: Partial<GeneratorOutput> = {}): GeneratorOutput {
    return {
      sessionId: SESSION_ID,
      strengths: [
        {
          kind: "observation",
          text: "Opened with a clear summary of the project.",
          evidenceIds: ["evidence-1"],
        },
      ],
      opportunities: [
        {
          itemId: "provided-item-id",
          kind: "coaching_item",
          text: "Ask a focused follow-up question after the summary.",
          evidenceIds: ["evidence-2"],
        },
      ],
      nextActions: [
        {
          kind: "next_action",
          text: "Rehearse a two-minute project status update.",
          evidenceIds: ["evidence-3"],
        },
      ],
      limitations: [NEUTRAL_ABSENCE_LIMITATION_TEXT],
      retryCount: 1,
      ...overrides,
    };
  }

  it("builds a complete validated report using injected clock and deterministic ids", () => {
    const generatedIds = ["report-1", "item-generated-1", "item-generated-2"];
    let nextId = 0;
    const newId = vi.fn(() => {
      const id = generatedIds[nextId];
      nextId += 1;
      if (id === undefined) throw new Error("id factory exhausted");
      return id;
    });
    const now = vi.fn(() => NOW);

    const result = buildReport(outline(), {
      session: sessionFixture(),
      resolveEvidence: evidenceResolver(evidenceRecords()),
      now,
      newId,
    });

    expect(result.ok).toBe(true);
    if (!result.ok) return;
    expect(now).toHaveBeenCalled();
    expect(newId).toHaveBeenCalledTimes(3);
    expect(result.value).toMatchObject({
      schema_version: "report.v1",
      reportId: "report-1",
      sessionId: SESSION_ID,
      createdAt: NOW,
      expiresAt: EXPIRES_AT,
      fairnessBoundary: FAIRNESS_BOUNDARY_TEXT,
      rehearsalDisclaimer: REHEARSAL_DISCLAIMER_TEXT,
      retryCount: 1,
      limitations: [NEUTRAL_ABSENCE_LIMITATION_TEXT],
    });
    expect(result.value.strengths[0].itemId).toBe("item-generated-1");
    expect(result.value.opportunities[0].itemId).toBe("provided-item-id");
    expect(result.value.nextActions[0].itemId).toBe("item-generated-2");
    expect(result.value.strengths[0].evidenceIds).toEqual(["evidence-1"]);
    expect(result.value.opportunities[0].evidenceIds).toEqual(["evidence-2"]);
    expect(result.value.nextActions[0].evidenceIds).toEqual(["evidence-3"]);
  });

  it("rejects ungrounded, invalid-kind, and prohibited outline content through report validation", () => {
    let generated = 0;
    const dependencies = {
      session: sessionFixture(),
      resolveEvidence: evidenceResolver(evidenceRecords()),
      now: () => NOW,
      newId: () => `generated-${(generated += 1)}`,
    };
    const ungrounded = buildReport(
      outline({
        strengths: [
          { kind: "observation", text: "Grounded claim.", evidenceIds: [] },
        ],
      }),
      dependencies,
    );
    expectReportInvalid(ungrounded, "REPORT_ITEM_UNGROUNDED");

    const invalidKind = buildReport(
      outline({
        opportunities: [
          {
            kind: "strength",
            text: "Grounded claim.",
            evidenceIds: ["evidence-1"],
          },
        ],
      }),
      dependencies,
    );
    expectReportInvalid(invalidKind, "REPORT_ITEM_INVALID_KIND");

    const prohibited = buildReport(
      outline({
        nextActions: [
          {
            kind: "next_action",
            text: "The candidate did not use a camera.",
            evidenceIds: ["evidence-1"],
          },
        ],
      }),
      dependencies,
    );
    expectReportInvalid(prohibited, "REPORT_PROHIBITED_CONTENT");
  });

  it("fails closed on throwing or malformed injected clock and id factory dependencies", () => {
    const baseDeps = {
      session: sessionFixture(),
      resolveEvidence: evidenceResolver(evidenceRecords()),
      now: () => NOW,
      newId: () => "report-x",
    };

    expectReportInvalid(
      buildReport(outline(), {
        ...baseDeps,
        now: () => {
          throw new Error("clock failure");
        },
      }),
      "MALFORMED_INPUT",
    );
    expectReportInvalid(
      buildReport(outline(), { ...baseDeps, now: () => "not-a-timestamp" }),
      "MALFORMED_INPUT",
    );
    expectReportInvalid(
      buildReport(outline(), {
        ...baseDeps,
        newId: () => {
          throw new Error("id failure");
        },
      }),
      "MALFORMED_INPUT",
    );
  });

  it("rejects outlines with malformed groups or accessor properties", () => {
    const deps = {
      session: sessionFixture(),
      resolveEvidence: evidenceResolver(evidenceRecords()),
      now: () => NOW,
      newId: () => "report-x",
    };
    expectReportInvalid(
      buildReport(
        outline({ strengths: "not-an-array" as unknown as GeneratorOutput["strengths"] }),
        deps,
      ),
      "MALFORMED_INPUT",
    );

    const accessorItem: Record<string, unknown> = {
      kind: "observation",
      evidenceIds: ["evidence-1"],
    };
    Object.defineProperty(accessorItem, "text", {
      enumerable: true,
      get: () => "Opened with a clear summary.",
    });
    expectReportInvalid(
      buildReport(
        outline({
          strengths: [accessorItem as unknown as GeneratorOutput["strengths"][number]],
        }),
        deps,
      ),
      "MALFORMED_INPUT",
    );
  });
});

function validGeneratorOutput(
  overrides: Partial<GeneratorOutput> = {},
): GeneratorOutput {
  return {
    sessionId: SESSION_ID,
    strengths: [
      {
        kind: "observation",
        text: "Opened with a clear summary of the project.",
        evidenceIds: ["evidence-1"],
      },
    ],
    opportunities: [
      {
        itemId: "provided-item-id",
        kind: "coaching_item",
        text: "Ask a focused follow-up question after the summary.",
        evidenceIds: ["evidence-2"],
      },
    ],
    nextActions: [
      {
        kind: "next_action",
        text: "Rehearse a two-minute project status update.",
        evidenceIds: ["evidence-3"],
      },
    ],
    ...overrides,
  };
}

function deterministicIdFactory(): () => string {
  let next = 0;
  return () => `generated-${(next += 1)}`;
}

function buildDependencies(
  session: ReportSessionSnapshot = sessionFixture(),
  evidence: readonly EvidenceRecord[] = evidenceRecords(),
) {
  return {
    session,
    resolveEvidence: evidenceResolver(evidence),
    now: () => NOW,
    newId: deterministicIdFactory(),
  };
}

function expectNoReportValue(result: ReportValidationResult<unknown>): void {
  expect("value" in result).toBe(false);
}

describe("REPORT_MAX_AGE_MS and expiry ceiling", () => {
  it("caps expiresAt at createdAt + 24 hours when the session outlives the ceiling", () => {
    expect(REPORT_MAX_AGE_MS).toBe(24 * 60 * 60 * 1000);
    const session = sessionFixture({
      expiresAt: "2026-05-05T12:00:00.000Z",
    });
    const result = buildReport(validGeneratorOutput(), buildDependencies(session));
    expect(result.ok).toBe(true);
    if (!result.ok) return;
    expect(result.value.createdAt).toBe(NOW);
    expect(result.value.expiresAt).toBe(EXPIRES_AT);
  });

  it("caps expiresAt at the authoritative session expiresAt when that is earlier than 24 hours", () => {
    const sessionExpiresAt = "2026-05-01T18:00:00.000Z";
    const session = sessionFixture({ expiresAt: sessionExpiresAt });
    const result = buildReport(validGeneratorOutput(), buildDependencies(session));
    expect(result.ok).toBe(true);
    if (!result.ok) return;
    expect(result.value.expiresAt).toBe(sessionExpiresAt);
  });

  it("rejects a report past the 24-hour ceiling with REPORT_EXPIRY_INVALID", () => {
    const report = baseReport({ expiresAt: "2026-05-02T12:00:00.001Z" });
    const result = validateReport(
      report,
      evidenceRecords(),
      sessionFixture(),
      NOW,
    );
    expectReportInvalid(result, "REPORT_EXPIRY_INVALID");
    expectNoReportValue(result);
  });

  it("rejects a report past the authoritative session expiresAt with REPORT_EXPIRY_INVALID", () => {
    const session = sessionFixture({
      expiresAt: "2026-05-01T18:00:00.000Z",
    });
    const result = validateReport(
      baseReport(),
      evidenceRecords(),
      session,
      NOW,
    );
    expectReportInvalid(result, "REPORT_EXPIRY_INVALID");
    expectNoReportValue(result);
  });

  it("rejects a report whose expiry is not after its creation with REPORT_EXPIRY_INVALID", () => {
    const result = validateReport(
      baseReport({ expiresAt: NOW }),
      evidenceRecords(),
      sessionFixture(),
      NOW,
    );
    expectReportInvalid(result, "REPORT_EXPIRY_INVALID");
    expectNoReportValue(result);
  });

  it("never recomputes or extends expiresAt on validation or retry", () => {
    const session = sessionFixture({
      expiresAt: "2026-05-01T18:00:00.000Z",
    });
    const retryZero = buildReport(
      validGeneratorOutput({ retryCount: 0 }),
      buildDependencies(session),
    );
    const retryTwo = buildReport(
      validGeneratorOutput({ retryCount: 2 }),
      buildDependencies(session),
    );
    expect(retryZero.ok).toBe(true);
    expect(retryTwo.ok).toBe(true);
    if (!retryZero.ok || !retryTwo.ok) return;
    expect(retryTwo.value.expiresAt).toBe(retryZero.value.expiresAt);
    expect(retryTwo.value.expiresAt).toBe("2026-05-01T18:00:00.000Z");

    const later = "2026-05-01T13:00:00.000Z";
    const validated = validateReport(
      retryTwo.value,
      evidenceRecords(),
      session,
      later,
    );
    expect(validated.ok).toBe(true);
    if (!validated.ok) return;
    expect(validated.value.expiresAt).toBe(retryTwo.value.expiresAt);
  });
});

describe("validateReport — section completeness and identity errors", () => {
  for (const section of [
    "strengths",
    "opportunities",
    "nextActions",
  ] as const) {
    it(`rejects an empty ${section} section with REPORT_INCOMPLETE and no partial report`, () => {
      const report = baseReport({ [section]: [] } as Partial<Report>);
      const result = validateReport(
        report,
        evidenceRecords(),
        sessionFixture(),
        NOW,
      );
      expectReportInvalid(result, "REPORT_INCOMPLETE");
      if (result.ok) return;
      expect(result.error).toMatchObject({
        code: "REPORT_INCOMPLETE",
        section,
        field: `report.${section}`,
      });
      expectNoReportValue(result);
    });

    it(`buildReport rejects an empty generator ${section} section with REPORT_INCOMPLETE`, () => {
      const result = buildReport(
        validGeneratorOutput({ [section]: [] } as Partial<GeneratorOutput>),
        buildDependencies(),
      );
      expectReportInvalid(result, "REPORT_INCOMPLETE");
      expectNoReportValue(result);
    });
  }

  it("rejects a report/session identity mismatch with REPORT_SESSION_MISMATCH", () => {
    const result = validateReport(
      { ...baseReport(), sessionId: OTHER_SESSION_ID },
      evidenceRecords(),
      sessionFixture(),
      NOW,
    );
    expectReportInvalid(result, "REPORT_SESSION_MISMATCH");
    expectNoReportValue(result);
  });

  it("rejects a generator session mismatch before composition with REPORT_SESSION_MISMATCH", () => {
    const now = vi.fn(() => NOW);
    const newId = vi.fn(() => "report-x");
    const result = buildReport(
      validGeneratorOutput({ sessionId: OTHER_SESSION_ID }),
      {
        session: sessionFixture(),
        resolveEvidence: evidenceResolver(evidenceRecords()),
        now,
        newId,
      },
    );
    expectReportInvalid(result, "REPORT_SESSION_MISMATCH");
    expectNoReportValue(result);
    expect(now).not.toHaveBeenCalled();
    expect(newId).not.toHaveBeenCalled();
  });

  it("accepts retryCount within the epic range and rejects values outside it", () => {
    for (const retryCount of [0, 1, MAX_EVALUATION_RETRIES]) {
      expect(
        validateReport(
          baseReport({ retryCount }),
          evidenceRecords(),
          sessionFixture(),
          NOW,
        ).ok,
      ).toBe(true);
    }
    for (const retryCount of [-1, MAX_EVALUATION_RETRIES + 1, 1.5]) {
      expectReportInvalid(
        validateReport(
          baseReport({ retryCount }),
          evidenceRecords(),
          sessionFixture(),
          NOW,
        ),
        "MALFORMED_INPUT",
      );
    }
  });

  it("rejects malformed session snapshot expiry and optional-source state", () => {
    expectReportInvalid(
      validateReport(
        baseReport(),
        evidenceRecords(),
        sessionFixture({ expiresAt: "not-a-timestamp" }),
        NOW,
      ),
      "MALFORMED_INPUT",
    );
    expectReportInvalid(
      validateReport(
        baseReport(),
        evidenceRecords(),
        sessionFixture({
          optionalSources: { camera: "bogus" as unknown as "active" },
        }),
        NOW,
      ),
      "MALFORMED_INPUT",
    );
  });
});

describe("evidenceLinks — exact derivation from item evidenceIds", () => {
  it("composes per-item links with session_evidence target metadata and no route path", () => {
    const result = buildReport(validGeneratorOutput(), buildDependencies());
    expect(result.ok).toBe(true);
    if (!result.ok) return;

    const items = [
      ...result.value.strengths,
      ...result.value.opportunities,
      ...result.value.nextActions,
    ];
    expect(items).toHaveLength(3);
    for (const item of items) {
      expect(item.evidenceIds).toHaveLength(1);
      const evidenceId = item.evidenceIds[0];
      expect(item.evidenceLinks).toEqual([
        {
          evidenceId,
          target: {
            resource: "session_evidence",
            sessionId: SESSION_ID,
            evidenceId,
          },
        },
      ]);
      expect(Object.keys(item.evidenceLinks[0]).sort()).toEqual([
        "evidenceId",
        "target",
      ]);
      expect(Object.keys(item.evidenceLinks[0].target).sort()).toEqual([
        "evidenceId",
        "resource",
        "sessionId",
      ]);
    }
    const serialized = JSON.stringify(result.value);
    expect(serialized).not.toContain("href");
    expect(serialized).not.toContain("/api/");
  });

  const badLinkCases: readonly (readonly [string, unknown])[] = [
    [
      "missing evidenceLinks",
      (() => {
        const item = reportItem("observation", ["evidence-1"]);
        return { ...item, evidenceLinks: undefined };
      })(),
    ],
    [
      "extra evidenceLink entry",
      reportItem("observation", ["evidence-1"], {
        evidenceLinks: [
          ...evidenceLinksFor(["evidence-1"]),
          {
            evidenceId: "evidence-1",
            target: {
              resource: "session_evidence",
              sessionId: SESSION_ID,
              evidenceId: "evidence-1",
            },
          },
        ],
      }),
    ],
    [
      "mismatched link evidenceId",
      reportItem("observation", ["evidence-1"], {
        evidenceLinks: evidenceLinksFor(["evidence-2"]),
      }),
    ],
    [
      "wrong target resource",
      reportItem("observation", ["evidence-1"], {
        evidenceLinks: [
          {
            evidenceId: "evidence-1",
            target: {
              resource: "session_report" as "session_evidence",
              sessionId: SESSION_ID,
              evidenceId: "evidence-1",
            },
          },
        ],
      }),
    ],
    [
      "wrong target sessionId",
      reportItem("observation", ["evidence-1"], {
        evidenceLinks: evidenceLinksFor(["evidence-1"], OTHER_SESSION_ID),
      }),
    ],
    [
      "wrong target evidenceId",
      reportItem("observation", ["evidence-1"], {
        evidenceLinks: [
          {
            evidenceId: "evidence-1",
            target: {
              resource: "session_evidence",
              sessionId: SESSION_ID,
              evidenceId: "evidence-2",
            },
          },
        ],
      }),
    ],
    [
      "invented route href on link",
      reportItem("observation", ["evidence-1"], {
        evidenceLinks: [
          {
            ...evidenceLinksFor(["evidence-1"])[0],
            href: "/api/sessions/session-1/evidence/evidence-1",
          } as unknown as ReportItem["evidenceLinks"][number],
        ],
      }),
    ],
    [
      "extra field on target",
      reportItem("observation", ["evidence-1"], {
        evidenceLinks: [
          {
            evidenceId: "evidence-1",
            target: {
              resource: "session_evidence",
              sessionId: SESSION_ID,
              evidenceId: "evidence-1",
              href: "/evidence/evidence-1",
            } as unknown as ReportItem["evidenceLinks"][number]["target"],
          },
        ],
      }),
    ],
  ];

  for (const [label, item] of badLinkCases) {
    it(`rejects ${label} with MALFORMED_INPUT`, () => {
      const report = baseReport({
        strengths: [item as ReportItem],
      });
      const result = validateReport(
        report,
        evidenceRecords(),
        sessionFixture(),
        NOW,
      );
      expectReportInvalid(result, "MALFORMED_INPUT");
      expectNoReportValue(result);
    });
  }

  it("validateReportItem enforces exact evidence link derivation through the same seam", () => {
    const valid = validateReportItem(
      reportItem("observation", ["evidence-1"]),
      evidenceResolver(evidenceRecords()),
      sessionFixture(),
      NOW,
    );
    expect(valid.ok).toBe(true);
    expectReportInvalid(
      validateReportItem(
        {
          itemId: "item-1",
          kind: "observation",
          text: "Opened with a clear summary of the project.",
          evidenceIds: ["evidence-1"],
        },
        evidenceResolver(evidenceRecords()),
        sessionFixture(),
        NOW,
      ),
      "MALFORMED_INPUT",
    );
  });
});

describe("generator output shape validation before composition", () => {
  const malformedCases: readonly (readonly [string, unknown])[] = [
    ["non-object output", null],
    ["array output", []],
    ["non-array strengths", validGeneratorOutput({
      strengths: "not-an-array" as unknown as GeneratorOutput["strengths"],
    })],
    ["non-array opportunities", validGeneratorOutput({
      opportunities: 7 as unknown as GeneratorOutput["opportunities"],
    })],
    ["non-array nextActions", validGeneratorOutput({
      nextActions: {} as unknown as GeneratorOutput["nextActions"],
    })],
    ["non-array item list entry", validGeneratorOutput({
      strengths: [42 as unknown as GeneratorOutput["strengths"][number]],
    })],
    ["non-string item text", validGeneratorOutput({
      strengths: [
        {
          kind: "observation",
          text: 42 as unknown as string,
          evidenceIds: ["evidence-1"],
        },
      ],
    })],
    ["missing item text", validGeneratorOutput({
      strengths: [
        {
          kind: "observation",
          evidenceIds: ["evidence-1"],
        } as unknown as GeneratorOutput["strengths"][number],
      ],
    })],
    ["non-array evidenceIds", validGeneratorOutput({
      strengths: [
        {
          kind: "observation",
          text: "Grounded claim.",
          evidenceIds: "evidence-1" as unknown as string[],
        },
      ],
    })],
    ["non-string evidenceId entry", validGeneratorOutput({
      strengths: [
        {
          kind: "observation",
          text: "Grounded claim.",
          evidenceIds: [42 as unknown as string],
        },
      ],
    })],
    ["non-array limitations", validGeneratorOutput({
      limitations: "none" as unknown as string[],
    })],
    ["non-string limitation", validGeneratorOutput({
      limitations: [42 as unknown as string],
    })],
    ["non-integer retryCount", validGeneratorOutput({
      retryCount: 1.5,
    })],
    ["generator-supplied evidenceLinks", validGeneratorOutput({
      strengths: [
        {
          kind: "observation",
          text: "Grounded claim.",
          evidenceIds: ["evidence-1"],
          evidenceLinks: evidenceLinksFor(["evidence-1"]),
        } as unknown as GeneratorOutput["strengths"][number],
      ],
    })],
    ["unknown generator field", {
      ...validGeneratorOutput(),
      routePath: "/api/sessions/session-1/report",
    }],
  ];

  for (const [label, generatorOutput] of malformedCases) {
    it(`rejects ${label} before composition with MALFORMED_INPUT and no report object`, () => {
      const now = vi.fn(() => NOW);
      const newId = vi.fn(() => "generated-1");
      const result = buildReport(generatorOutput, {
        session: sessionFixture(),
        resolveEvidence: evidenceResolver(evidenceRecords()),
        now,
        newId,
      });
      expectReportInvalid(result, "MALFORMED_INPUT");
      expectNoReportValue(result);
      expect(now).not.toHaveBeenCalled();
      expect(newId).not.toHaveBeenCalled();
    });
  }
});

describe("neutral optional-absence limitation derivation", () => {
  for (const absentState of [
    "not_requested",
    "denied",
    "unavailable",
    "blocked",
  ] as const) {
    it(`derives the neutral absence limitation when a camera state is ${absentState}`, () => {
      const session = sessionFixture({
        optionalSources: { camera: absentState, screen: "active" },
      });
      const result = buildReport(validGeneratorOutput(), buildDependencies(session));
      expect(result.ok).toBe(true);
      if (!result.ok) return;
      expect(result.value.limitations).toEqual([
        NEUTRAL_ABSENCE_LIMITATION_TEXT,
      ]);
    });
  }

  it("derives one neutral limitation when both optional sources are absent", () => {
    const session = sessionFixture({
      optionalSources: { camera: "denied", screen: "unavailable" },
    });
    const result = buildReport(validGeneratorOutput(), buildDependencies(session));
    expect(result.ok).toBe(true);
    if (!result.ok) return;
    expect(result.value.limitations).toEqual([
      NEUTRAL_ABSENCE_LIMITATION_TEXT,
    ]);
  });

  for (const [label, session] of [
    [
      "both optional sources active",
      sessionFixture({
        optionalSources: { camera: "active", screen: "active" },
      }),
    ],
    [
      "optional source states missing",
      sessionFixture({ optionalSources: {} }),
    ],
    [
      "optional source snapshot absent",
      sessionFixture({ optionalSources: undefined }),
    ],
    [
      "active and ended sources",
      sessionFixture({
        optionalSources: { camera: "ended", screen: "requesting" },
      }),
    ],
  ] as readonly (readonly [string, ReportSessionSnapshot])[]) {
    it(`invents no absence limitation when ${label}`, () => {
      const result = buildReport(
        validGeneratorOutput(),
        buildDependencies(session),
      );
      expect(result.ok).toBe(true);
      if (!result.ok) return;
      expect(result.value.limitations).toEqual([]);
      const serialized = JSON.stringify(result.value.limitations);
      expect(serialized).not.toContain("not used");
    });
  }

  it("accepts a generator-provided neutral absence phrase without duplicating the derived phrase", () => {
    const session = sessionFixture({
      optionalSources: { camera: "not_requested", screen: "active" },
    });
    const result = buildReport(
      validGeneratorOutput({
        limitations: [NEUTRAL_ABSENCE_LIMITATION_TEXT],
      }),
      buildDependencies(session),
    );
    expect(result.ok).toBe(true);
    if (!result.ok) return;
    expect(result.value.limitations).toEqual([
      NEUTRAL_ABSENCE_LIMITATION_TEXT,
    ]);
  });

  it("appends the derived neutral limitation deterministically after generator limitations", () => {
    const session = sessionFixture({
      optionalSources: { camera: "active", screen: "unavailable" },
    });
    const generatorLimitations = [
      "Assessment is limited to observable rehearsal content.",
    ];
    const result = buildReport(
      validGeneratorOutput({ limitations: generatorLimitations }),
      buildDependencies(session),
    );
    expect(result.ok).toBe(true);
    if (!result.ok) return;
    expect(result.value.limitations).toEqual([
      ...generatorLimitations,
      NEUTRAL_ABSENCE_LIMITATION_TEXT,
    ]);
  });

  it("rejects generator negative absence claims as prohibited limitation content", () => {
    const session = sessionFixture({
      optionalSources: { camera: "not_requested", screen: "active" },
    });
    const result = buildReport(
      validGeneratorOutput({
        limitations: ["The candidate did not use a camera."],
      }),
      buildDependencies(session),
    );
    expectReportInvalid(result, "REPORT_PROHIBITED_CONTENT");
    expectNoReportValue(result);
  });
});

describe("prohibited-content scan of every section and deterministic composition", () => {
  for (const section of [
    "strengths",
    "opportunities",
    "nextActions",
  ] as const) {
    it(`scans ${section} item text and rejects prohibited content`, () => {
      const report = baseReport({
        [section]: [
          reportItem("observation", ["evidence-1"], {
            itemId: "i-prohibited",
            text: "The candidate has a strong accent.",
          }),
        ],
      } as Partial<Report>);
      const result = validateReport(
        report,
        evidenceRecords(),
        sessionFixture(),
        NOW,
      );
      expectReportInvalid(result, "REPORT_PROHIBITED_CONTENT");
      expectNoReportValue(result);
    });
  }

  it("produces byte-identical report JSON across repeated runs with identical inputs", () => {
    const session = sessionFixture({
      optionalSources: { camera: "not_requested", screen: "active" },
    });
    const first = buildReport(
      validGeneratorOutput({
        limitations: ["Assessment is limited to observable rehearsal content."],
      }),
      buildDependencies(session),
    );
    const second = buildReport(
      validGeneratorOutput({
        limitations: ["Assessment is limited to observable rehearsal content."],
      }),
      buildDependencies(session),
    );
    expect(first.ok).toBe(true);
    expect(second.ok).toBe(true);
    if (!first.ok || !second.ok) return;
    expect(JSON.stringify(first.value)).toBe(JSON.stringify(second.value));
  });

  it("consumes the injected evidence resolver and fails closed when it throws or resolves nothing", () => {
    const requested: string[] = [];
    const records = evidenceRecords();
    const resolver: EvidenceResolver = (evidenceId) => {
      requested.push(evidenceId);
      return records.find((record) => record.evidenceId === evidenceId);
    };
    const ok = validateReport(
      baseReport(),
      resolver,
      sessionFixture(),
      NOW,
    );
    expect(ok.ok).toBe(true);
    expect(requested).toEqual(
      expect.arrayContaining(["evidence-1", "evidence-2", "evidence-3"]),
    );

    const throwing: EvidenceResolver = () => {
      throw new Error("resolver failure");
    };
    expectReportInvalid(
      validateReport(baseReport(), throwing, sessionFixture(), NOW),
      "REPORT_ITEM_UNGROUNDED",
    );
  });
});

describe("execution sandbox — spy counters and source dependency scan", () => {
  it("runs with zero network calls, zero credential reads, zero device access, and under 20 seconds", () => {
    const fetchSpy = vi.fn(() => {
      throw new Error("network call forbidden");
    });
    const mediaSpies = {
      getUserMedia: vi.fn(),
      getDisplayMedia: vi.fn(),
      enumerateDevices: vi.fn(),
    };
    const credentialSpies = {
      get: vi.fn(),
      store: vi.fn(),
      create: vi.fn(),
    };
    const originalFetch = globalThis.fetch;
    const originalEnvDescriptor = Object.getOwnPropertyDescriptor(
      process,
      "env",
    );
    const originalEnv = process.env;
    let envReads = 0;
    const envProxy = new Proxy(originalEnv, {
      get(target, property, receiver) {
        envReads += 1;
        return Reflect.get(target, property, receiver);
      },
      has(target, property) {
        envReads += 1;
        return Reflect.has(target, property);
      },
    });

    let fetchCalls = 0;
    let mediaCalls = 0;
    let credentialCalls = 0;
    let elapsedMs = 0;

    try {
      globalThis.fetch = fetchSpy as unknown as typeof fetch;
      vi.stubGlobal("navigator", {
        mediaDevices: mediaSpies,
        credentials: credentialSpies,
        bluetooth: { requestDevice: vi.fn() },
        geolocation: { getCurrentPosition: vi.fn() },
      });
      Object.defineProperty(process, "env", {
        value: envProxy,
        configurable: true,
        writable: true,
        enumerable: true,
      });

      const started = Date.now();
      const session = sessionFixture();
      const evidence = evidenceRecords();

      validateEvidenceRecord(statementRecord(), session, NOW);
      validateEvidenceRecord(
        statementRecord({ sessionId: OTHER_SESSION_ID }),
        session,
        NOW,
      );
      detectProhibitedContent("The candidate has a strong accent.");
      detectProhibitedContent(FAIRNESS_BOUNDARY_TEXT);
      validateReport(baseReport(), evidence, session, NOW);
      validateReport(
        baseReport({
          strengths: [reportItem("observation", ["missing-evidence"])],
        }),
        evidence,
        session,
        NOW,
      );
      buildReport(
        {
          sessionId: SESSION_ID,
          strengths: [
            {
              kind: "observation",
              text: "Opened with a clear summary of the project.",
              evidenceIds: ["evidence-1"],
            },
          ],
          opportunities: [
            {
              kind: "coaching_item",
              text: "Ask a focused follow-up question after the summary.",
              evidenceIds: ["evidence-2"],
            },
          ],
          nextActions: [
            {
              kind: "next_action",
              text: "Rehearse a two-minute project status update.",
              evidenceIds: ["evidence-3"],
            },
          ],
          limitations: [NEUTRAL_ABSENCE_LIMITATION_TEXT],
        },
        {
          session,
          resolveEvidence: evidenceResolver(evidence),
          now: () => NOW,
          newId: () => "report-sandbox",
        },
      );
      elapsedMs = Date.now() - started;

      fetchCalls = fetchSpy.mock.calls.length;
      mediaCalls =
        mediaSpies.getUserMedia.mock.calls.length +
        mediaSpies.getDisplayMedia.mock.calls.length +
        mediaSpies.enumerateDevices.mock.calls.length;
      credentialCalls =
        credentialSpies.get.mock.calls.length +
        credentialSpies.store.mock.calls.length +
        credentialSpies.create.mock.calls.length;
    } finally {
      globalThis.fetch = originalFetch;
      vi.unstubAllGlobals();
      if (originalEnvDescriptor !== undefined) {
        Object.defineProperty(process, "env", originalEnvDescriptor);
      } else {
        process.env = originalEnv;
      }
    }

    expect(fetchCalls).toBe(0);
    expect(mediaCalls).toBe(0);
    expect(credentialCalls).toBe(0);
    expect(envReads).toBe(0);
    expect(elapsedMs).toBeLessThan(20_000);
  });

  it("imports only verified product modules and contains no network, credential, device, or ambient-clock APIs", () => {
    const source = readFileSync(resolve(HERE, "reportBuilder.ts"), "utf8");

    const importSpecifiers = [
      ...source.matchAll(/\bfrom\s+["']([^"']+)["']/g),
    ].map((match) => match[1]);
    expect([...new Set(importSpecifiers)].sort()).toEqual(
      ["../contracts", "../evidence/validity", "../session/lifecycle"].sort(),
    );
    expect(source).not.toMatch(/\brequire\s*\(/);
    expect(source).not.toMatch(/\bimport\s*\(/);

    const code = source
      .replace(/\/\*[\s\S]*?\*\//g, "")
      .replace(/\/\/.*$/gm, "");

    const forbiddenSourcePatterns: readonly RegExp[] = [
      /\bnode:(?:fs|http|https|net|tls|child_process|worker_threads)\b/,
      /\bfetch\s*\(/,
      /\bXMLHttpRequest\b/,
      /\bWebSocket\b/,
      /\bprocess\.env\b/,
      /\bnavigator\b/,
      /\bmediaDevices\b/,
      /\bgetUserMedia\b/,
      /\bgetDisplayMedia\b/,
      /\bcredentials\b/,
      /\bdocument\.cookie\b/,
      /\blocalStorage\b/,
      /\bsessionStorage\b/,
      /\bDate\.now\s*\(/,
      /\bMath\.random\b/,
      /\brandomUUID\b/,
      /\bnew\s+Date\s*\(\s*\)/,
      /\bconsole\./,
    ];
    for (const pattern of forbiddenSourcePatterns) {
      expect(code, `forbidden source pattern ${pattern}`).not.toMatch(pattern);
    }
  });
});
