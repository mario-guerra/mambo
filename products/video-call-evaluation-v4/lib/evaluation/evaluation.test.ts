/**
 * MAMBO-4752-14-VALIDATIONCORE — evidence grounding, fairness guard, and
 * report builder deterministic suite.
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
  validateEvidenceRecord,
  validateReport,
  validateReportItem,
} from "./reportBuilder";
import type {
  EvidenceInvalidReason,
  EvidenceValidationResult,
  ProhibitedClass,
  ReportOutline,
  ReportValidationResult,
} from "./reportBuilder";
import type {
  EventFixture,
  EvidenceRecord,
  EvidenceSessionFixture,
  SourceAuthorizationFixture,
  StatementFixture,
  TransmissionProofFixture,
} from "../evidence/validity";
import type { Report, ReportItem, ReportItemKind } from "../contracts";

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
  overrides: Partial<EvidenceSessionFixture> = {},
): EvidenceSessionFixture {
  return deepFreeze({
    sessionId: SESSION_ID,
    statements: [statementFixture()],
    events: [eventFixture()],
    sourceAuthorizations: [cameraAuthorizationFixture()],
    transmissionProofs: [cameraProofFixture()],
    ...overrides,
  });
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
  readonly session: EvidenceSessionFixture;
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

function reportItem(
  kind: string,
  evidenceIds: readonly string[],
  overrides: Partial<ReportItem> = {},
): ReportItem {
  return {
    itemId: "item-1",
    kind: kind as ReportItemKind,
    text: "Opened with a clear summary of the project.",
    evidenceIds: [...evidenceIds],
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
    strengths: [reportItem("observation", ["evidence-1"])],
    opportunities: [],
    nextActions: [],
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
      baseReport({ expiresAt: "2026-05-02T12:00:00.001Z" }),
      baseReport({ retryCount: MAX_EVALUATION_RETRIES + 1 }),
      baseReport({ fairnessBoundary: "Custom boundary." }),
      baseReport({ rehearsalDisclaimer: "Practice only." }),
      baseReport({ strengths: "not-an-array" as unknown as ReportItem[] }),
      baseReport({ limitations: [42 as unknown as string] }),
      { ...baseReport(), sessionId: OTHER_SESSION_ID },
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
  function outline(overrides: Partial<ReportOutline> = {}): ReportOutline {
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
      evidence: evidenceRecords(),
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
      evidence: evidenceRecords(),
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
      evidence: evidenceRecords(),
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
      evidence: evidenceRecords(),
      now: () => NOW,
      newId: () => "report-x",
    };
    expectReportInvalid(
      buildReport(
        outline({ strengths: "not-an-array" as unknown as ReportOutline["strengths"] }),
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
          strengths: [accessorItem as unknown as ReportOutline["strengths"][number]],
        }),
        deps,
      ),
      "MALFORMED_INPUT",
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
          opportunities: [],
          nextActions: [],
          limitations: [NEUTRAL_ABSENCE_LIMITATION_TEXT],
        },
        {
          session,
          evidence,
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
