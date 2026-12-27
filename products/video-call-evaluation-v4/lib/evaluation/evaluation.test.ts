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
import { CapabilityChain } from "../capability/chain";
import type { ConsumeResult } from "../capability/chain";
import {
  ALLOWLISTED_LOG_FIELDS,
  createInMemoryLogSink,
  createLogger,
} from "../observability/logger";
import { createMetricsRegistry } from "../observability/metrics";
import type { MetricsRegistry } from "../observability/metrics";
import { SessionRepository } from "../session/repository";
import {
  SpendAuthority,
  STUCK_RESERVATION_THRESHOLD_MS,
} from "../spend/authority";
import type {
  ProviderUsageEvent,
  TariffEntry,
  TariffLookup,
} from "../spend/authority";
import { parseSessionInstantMs } from "../session/lifecycle";
import type {
  LifecycleAction,
  SessionRecord,
  TransitionOutcome,
} from "../session/lifecycle";
import {
  DEFAULT_GENERATION_TIMEOUT_MS,
  EVALUATION_LOG_EVENT_NAME,
  EVALUATION_SCHEMA_VERSION,
  EvaluationError,
  requestEvaluation,
} from "./engine";
import type {
  EvaluationAttemptRecord,
  EvaluationCommand,
  EvaluationDependencies,
  EvaluationResponse,
  EvaluationSessionSnapshot,
  GeneratorInput,
  Report as EngineReport,
} from "./engine";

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

// ---------------------------------------------------------------------------
// MAMBO-4752-14-ENGINE — evaluation authorization, successor verification,
// retry cap, generation pipeline, and report-completion suite.
// ---------------------------------------------------------------------------

const ENGINE_CAPABILITY = "CAPABILITY-SECRET-VALUE-4f9a2c";
const ENGINE_NOW = NOW;

function engineSnapshot(
  overrides: Partial<EvaluationSessionSnapshot> = {},
): EvaluationSessionSnapshot {
  return {
    sessionId: SESSION_ID,
    phase: "settled",
    settlementState: "settled",
    retryCount: 0,
    expiresAt: EXPIRES_AT,
    ...overrides,
  };
}

function engineCommand(
  overrides: Partial<EvaluationCommand> = {},
): EvaluationCommand {
  return {
    schema_version: EVALUATION_SCHEMA_VERSION,
    sessionId: SESSION_ID,
    capability: ENGINE_CAPABILITY,
    kind: "initial",
    ...overrides,
  };
}

type EngineHarnessOptions = {
  readonly snapshot?: EvaluationSessionSnapshot | null;
  readonly getSessionSnapshot?: (
    sessionId: string,
  ) =>
    | EvaluationSessionSnapshot
    | null
    | Promise<EvaluationSessionSnapshot | null>;
  readonly verifyCurrentSuccessor?: (
    sessionId: string,
    capability: string,
  ) => boolean | Promise<boolean>;
  readonly session?: ReportSessionSnapshot;
  readonly evidence?: readonly unknown[];
  readonly generate?: (input: GeneratorInput) => unknown;
  readonly now?: () => string;
  readonly newId?: () => string;
  readonly persistAttempt?: (attempt: EvaluationAttemptRecord) => void;
  readonly generationTimeoutMs?: number;
};

function createEngineHarness(options: EngineHarnessOptions = {}) {
  const sink = createInMemoryLogSink({ capacity: 256 });
  const metrics = createMetricsRegistry();
  const now = options.now ?? (() => ENGINE_NOW);
  const logger = createLogger({ sink, metrics, now });
  const verifyCalls: Array<{ sessionId: string; capability: string }> = [];
  const generateCalls: GeneratorInput[] = [];
  const persistCalls: EvaluationAttemptRecord[] = [];
  const snapshot =
    options.snapshot === undefined ? engineSnapshot() : options.snapshot;
  const session = options.session ?? sessionFixture();
  const evidence = options.evidence ?? evidenceRecords();
  const generateImpl = options.generate ?? (() => validGeneratorOutput());

  const dependencies: EvaluationDependencies = {
    getSessionSnapshot: async (sessionId) => {
      if (options.getSessionSnapshot !== undefined) {
        return options.getSessionSnapshot(sessionId);
      }
      if (snapshot === null) return null;
      return snapshot.sessionId === sessionId ? snapshot : null;
    },
    verifyCurrentSuccessor: (sessionId, capability) => {
      verifyCalls.push({ sessionId, capability });
      if (options.verifyCurrentSuccessor !== undefined) {
        return options.verifyCurrentSuccessor(sessionId, capability);
      }
      return capability === ENGINE_CAPABILITY;
    },
    evidenceSession: session,
    evidenceRecords: evidence,
    generate: async (input) => {
      generateCalls.push(input);
      return (await generateImpl(input)) as GeneratorOutput;
    },
    now,
    newId: options.newId ?? deterministicIdFactory(),
    logger,
    metrics,
    ...(options.persistAttempt === undefined
      ? {}
      : {
          persistAttempt: (attempt: EvaluationAttemptRecord) => {
            persistCalls.push(attempt);
            options.persistAttempt?.(attempt);
          },
        }),
    ...(options.generationTimeoutMs === undefined
      ? {}
      : { generationTimeoutMs: options.generationTimeoutMs }),
  };

  return {
    dependencies,
    sink,
    metrics,
    logger,
    verifyCalls,
    generateCalls,
    persistCalls,
    snapshot,
  };
}

function engineMetricSeries(
  metrics: MetricsRegistry,
  name:
    | "evaluation_retries_total"
    | "invalid_evidence_total"
    | "redaction_rejections_total",
): readonly { labels: Record<string, string>; value: number }[] {
  const snapshot = metrics.snapshot();
  const metric = snapshot.metrics.find((entry) => entry.name === name);
  if (metric === undefined || !("series" in metric)) return [];
  return metric.series.map((series) => ({
    labels: { ...series.labels } as Record<string, string>,
    value: "value" in series ? series.value : 0,
  }));
}

function expectRejected(
  response: EvaluationResponse,
  code: string,
): EvaluationError {
  expect(response.outcome).toBe("rejected");
  if (response.outcome !== "rejected") {
    throw new Error(`expected rejected, received ${response.outcome}`);
  }
  expect(response.error).toBeInstanceOf(EvaluationError);
  expect(response.error.code).toBe(code);
  expect("report" in response).toBe(false);
  return response.error;
}

function expectEvaluationFailed(
  response: EvaluationResponse,
  code: string,
): EvaluationError {
  expect(response.outcome).toBe("evaluation_failed");
  if (response.outcome !== "evaluation_failed") {
    throw new Error(`expected evaluation_failed, received ${response.outcome}`);
  }
  expect(response.error).toBeInstanceOf(EvaluationError);
  expect(response.error.code).toBe(code);
  expect("report" in response).toBe(false);
  return response.error;
}

function expectReportReady(response: EvaluationResponse): Report {
  expect(response.outcome).toBe("report_ready");
  if (response.outcome !== "report_ready") {
    throw new Error(`expected report_ready, received ${response.outcome}`);
  }
  return response.report;
}

describe("requestEvaluation — settlement prerequisite and evaluation authorization", () => {
  it("accepts a trusted-settled session and returns a grounded report_ready report", async () => {
    const harness = createEngineHarness();
    const response = await requestEvaluation(
      engineCommand(),
      harness.dependencies,
    );
    const report = expectReportReady(response);
    expect(response.retryCount).toBe(0);
    expect(response.retryAllowed).toBe(false);
    expect(report).toMatchObject({
      schema_version: "report.v1",
      sessionId: SESSION_ID,
      createdAt: ENGINE_NOW,
      expiresAt: EXPIRES_AT,
      fairnessBoundary: FAIRNESS_BOUNDARY_TEXT,
      rehearsalDisclaimer: REHEARSAL_DISCLAIMER_TEXT,
      retryCount: 0,
    });
    expect(report.strengths.length).toBeGreaterThan(0);
    expect(report.opportunities.length).toBeGreaterThan(0);
    expect(report.nextActions.length).toBeGreaterThan(0);
    for (const item of [
      ...report.strengths,
      ...report.opportunities,
      ...report.nextActions,
    ]) {
      expect(["observation", "coaching_item", "next_action"]).toContain(
        item.kind,
      );
      expect(item.evidenceIds.length).toBeGreaterThan(0);
      expect(item.evidenceLinks).toEqual(
        item.evidenceIds.map((evidenceId) => ({
          evidenceId,
          target: {
            resource: "session_evidence",
            sessionId: SESSION_ID,
            evidenceId,
          },
        })),
      );
    }

    expect(harness.verifyCalls).toEqual([
      { sessionId: SESSION_ID, capability: ENGINE_CAPABILITY },
    ]);
    expect(harness.generateCalls).toHaveLength(1);
    const generatorInput = harness.generateCalls[0]!;
    expect(generatorInput).toMatchObject({
      schema_version: "evaluation.v1",
      sessionId: SESSION_ID,
      kind: "initial",
      retryCount: 0,
      expiresAt: EXPIRES_AT,
    });
    expect(generatorInput.evidence.map((record) => record.evidenceId)).toEqual([
      "evidence-1",
      "evidence-2",
      "evidence-3",
    ]);
    for (const record of generatorInput.evidence) {
      expect(JSON.stringify(record)).not.toContain(ENGINE_CAPABILITY);
    }
  });

  it("accepts an explicitly released session and completes the report", async () => {
    const harness = createEngineHarness({
      snapshot: engineSnapshot({ phase: "released", settlementState: "released" }),
    });
    const response = await requestEvaluation(
      engineCommand(),
      harness.dependencies,
    );
    expectReportReady(response);
    expect(harness.generateCalls).toHaveLength(1);
  });

  const rejectedPrerequisiteCases: Array<{
    readonly label: string;
    readonly snapshot: EvaluationSessionSnapshot;
  }> = [
    {
      label: "stuck reservation (settling/pending)",
      snapshot: engineSnapshot({ phase: "settling", settlementState: "pending" }),
    },
    {
      label: "pending settlement with settled phase mismatch",
      snapshot: engineSnapshot({ phase: "settled", settlementState: "pending" }),
    },
    {
      label: "unsettled terminal phase",
      snapshot: engineSnapshot({
        phase: "unsettled",
        settlementState: "blocked_unsettled",
      }),
    },
    {
      label: "blocked_unsettled on settled phase",
      snapshot: engineSnapshot({
        phase: "settled",
        settlementState: "blocked_unsettled",
      }),
    },
    {
      label: "blocked_unsettled on released phase",
      snapshot: engineSnapshot({
        phase: "released",
        settlementState: "blocked_unsettled",
      }),
    },
    {
      label: "none settlement state",
      snapshot: engineSnapshot({ phase: "settled", settlementState: "none" }),
    },
    {
      label: "settled phase with released state mismatch",
      snapshot: engineSnapshot({
        phase: "settled",
        settlementState: "released",
      }),
    },
    {
      label: "released phase with settled state mismatch",
      snapshot: engineSnapshot({
        phase: "released",
        settlementState: "settled",
      }),
    },
    {
      label: "admitted phase",
      snapshot: engineSnapshot({ phase: "admitted", settlementState: "settled" }),
    },
    {
      label: "active phase",
      snapshot: engineSnapshot({ phase: "active", settlementState: "settled" }),
    },
    {
      label: "ending phase",
      snapshot: engineSnapshot({ phase: "ending", settlementState: "pending" }),
    },
    {
      label: "evaluating phase",
      snapshot: engineSnapshot({
        phase: "evaluating",
        settlementState: "settled",
      }),
    },
    {
      label: "report_ready phase",
      snapshot: engineSnapshot({
        phase: "report_ready",
        settlementState: "settled",
      }),
    },
    {
      label: "expired phase",
      snapshot: engineSnapshot({ phase: "expired", settlementState: "settled" }),
    },
    {
      label: "lost phase",
      snapshot: engineSnapshot({ phase: "lost", settlementState: "settled" }),
    },
  ];

  for (const testCase of rejectedPrerequisiteCases) {
    it(`rejects ${testCase.label} with EVALUATION_PREREQ_UNSETTLED before successor or retry checks`, async () => {
      const harness = createEngineHarness({ snapshot: testCase.snapshot });
      const response = await requestEvaluation(
        engineCommand(),
        harness.dependencies,
      );
      const error = expectRejected(response, "EVALUATION_PREREQ_UNSETTLED");
      expect(error).toBeInstanceOf(EvaluationError);
      expect(response.retryCount).toBe(testCase.snapshot.retryCount);
      expect(response.retryAllowed).toBe(false);
      expect(harness.verifyCalls).toHaveLength(0);
      expect(harness.generateCalls).toHaveLength(0);
      expect(harness.persistCalls).toHaveLength(0);
    });
  }

  it("checks the settlement prerequisite before the successor and retry cap for retry requests", async () => {
    const harness = createEngineHarness({
      snapshot: engineSnapshot({
        phase: "unsettled",
        settlementState: "blocked_unsettled",
        retryCount: 2,
      }),
      verifyCurrentSuccessor: () => false,
    });
    const response = await requestEvaluation(
      engineCommand({ kind: "retry", capability: "not-current" }),
      harness.dependencies,
    );
    expectRejected(response, "EVALUATION_PREREQ_UNSETTLED");
    expect(harness.verifyCalls).toHaveLength(0);
    expect(harness.generateCalls).toHaveLength(0);
    expect(engineMetricSeries(harness.metrics, "evaluation_retries_total")).toEqual(
      [],
    );
  });

  it("rejects a missing authoritative snapshot as EVALUATION_PREREQ_UNSETTLED", async () => {
    const harness = createEngineHarness({ snapshot: null });
    const response = await requestEvaluation(
      engineCommand(),
      harness.dependencies,
    );
    expectRejected(response, "EVALUATION_PREREQ_UNSETTLED");
    expect(response.retryCount).toBe(0);
    expect(harness.verifyCalls).toHaveLength(0);
    expect(harness.generateCalls).toHaveLength(0);
  });
});

describe("requestEvaluation — successor verification and capability hygiene", () => {
  it("rejects a non-matching successor with EVALUATION_SUCCESSION_REQUIRED and no generation", async () => {
    const harness = createEngineHarness();
    const staleCapability = "STALE-CAPABILITY-VALUE-123";
    const response = await requestEvaluation(
      engineCommand({ capability: staleCapability }),
      harness.dependencies,
    );
    const error = expectRejected(response, "EVALUATION_SUCCESSION_REQUIRED");
    expect(response.retryCount).toBe(0);
    expect(response.retryAllowed).toBe(false);
    expect(harness.verifyCalls).toEqual([
      { sessionId: SESSION_ID, capability: staleCapability },
    ]);
    expect(harness.generateCalls).toHaveLength(0);
    expect(harness.persistCalls).toHaveLength(0);
    expect(error.message).not.toContain(staleCapability);
    expect(JSON.stringify(response)).not.toContain(staleCapability);
  });

  it("fails closed when the successor verifier throws, rejects, or returns a non-boolean", async () => {
    const verifiers: Array<(sessionId: string, capability: string) => boolean | Promise<boolean>> = [
      () => {
        throw new Error("verifier exploded");
      },
      async () => {
        throw new Error("verifier rejected");
      },
      () => "yes" as unknown as boolean,
      () => 1 as unknown as boolean,
    ];
    for (const verifyCurrentSuccessor of verifiers) {
      const harness = createEngineHarness({ verifyCurrentSuccessor });
      const response = await requestEvaluation(
        engineCommand(),
        harness.dependencies,
      );
      expectRejected(response, "EVALUATION_SUCCESSION_REQUIRED");
      expect(harness.generateCalls).toHaveLength(0);
    }
  });

  it("never echoes, logs, hashes, stores, or serializes the submitted capability", async () => {
    const capability = "CAPABILITY-VALUE-UNIQUE-9c1d7e";
    for (const verifyResult of [true, false]) {
      const harness = createEngineHarness({
        verifyCurrentSuccessor: () => verifyResult,
      });
      const response = await requestEvaluation(
        engineCommand({ capability }),
        harness.dependencies,
      );
      expect(response.outcome).toBe(verifyResult ? "report_ready" : "rejected");
      expect(JSON.stringify(response)).not.toContain(capability);
      expect(response).not.toHaveProperty("capability");
      for (const record of harness.sink.records) {
        expect(JSON.stringify(record)).not.toContain(capability);
      }
    }

    const source = readFileSync(resolve(HERE, "engine.ts"), "utf8");
    const code = source
      .replace(/\/\*[\s\S]*?\*\//g, "")
      .replace(/\/\/.*$/gm, "");
    expect(code).not.toMatch(/\bcreateHash\b/);
    expect(code).not.toMatch(/\bsha256\b/i);
    expect(code).not.toMatch(/\bcrypto\b/);
    expect(code).not.toMatch(/\btimingSafeEqual\b/);
  });
});

describe("requestEvaluation — retry cap and authoritative retryCount", () => {
  it("allows a retry at retryCount 1 and completes the report at the authoritative count", async () => {
    const harness = createEngineHarness({
      snapshot: engineSnapshot({
        phase: "evaluation_failed",
        settlementState: "settled",
        retryCount: 1,
      }),
    });
    const response = await requestEvaluation(
      engineCommand({ kind: "retry" }),
      harness.dependencies,
    );
    const report = expectReportReady(response);
    expect(response.retryCount).toBe(1);
    expect(response.retryAllowed).toBe(false);
    expect(report.retryCount).toBe(1);
    expect(harness.generateCalls[0]!.kind).toBe("retry");
    expect(harness.generateCalls[0]!.retryCount).toBe(1);
    expect(
      engineMetricSeries(harness.metrics, "evaluation_retries_total"),
    ).toEqual([{ labels: { result: "allowed" }, value: 1 }]);
  });

  it("rejects a retry with retryCount above 2 as EVALUATION_RETRY_EXHAUSTED with a bounded response count", async () => {
    const harness = createEngineHarness({
      snapshot: engineSnapshot({
        phase: "evaluation_failed",
        settlementState: "settled",
        retryCount: 5,
      }),
    });
    const response = await requestEvaluation(
      engineCommand({ kind: "retry" }),
      harness.dependencies,
    );
    expectRejected(response, "EVALUATION_RETRY_EXHAUSTED");
    expect(response.retryCount).toBe(2);
    expect(response.retryAllowed).toBe(false);
    expect(harness.generateCalls).toHaveLength(0);
  });

  it("rejects the retry at retryCount 2 with EVALUATION_RETRY_EXHAUSTED and zero state mutation", async () => {
    const snapshot = engineSnapshot({
      phase: "evaluation_failed",
      settlementState: "settled",
      retryCount: 2,
    });
    const frozenSnapshot = deepFreeze(snapshot);
    const harness = createEngineHarness({ snapshot: frozenSnapshot });
    const response = await requestEvaluation(
      engineCommand({ kind: "retry" }),
      harness.dependencies,
    );
    const error = expectRejected(response, "EVALUATION_RETRY_EXHAUSTED");
    expect(error.code).toBe("EVALUATION_RETRY_EXHAUSTED");
    expect(response.retryCount).toBe(2);
    expect(response.retryAllowed).toBe(false);
    expect(harness.generateCalls).toHaveLength(0);
    expect(harness.persistCalls).toHaveLength(0);
    expect(harness.snapshot).toEqual(frozenSnapshot);
    expect(
      engineMetricSeries(harness.metrics, "evaluation_retries_total"),
    ).toEqual([{ labels: { result: "exhausted" }, value: 1 }]);
  });

  it("keeps retryCount within 0..2 and returns it on every response outcome", async () => {
    const scenarios: Array<{
      readonly label: string;
      readonly options: EngineHarnessOptions;
      readonly command?: Partial<EvaluationCommand>;
      readonly expectedOutcome: string;
    }> = [
      {
        label: "initial report_ready",
        options: {},
        expectedOutcome: "report_ready",
      },
      {
        label: "retry report_ready at 1",
        options: {
          snapshot: engineSnapshot({
            phase: "evaluation_failed",
            retryCount: 1,
          }),
        },
        command: { kind: "retry" },
        expectedOutcome: "report_ready",
      },
      {
        label: "initial evaluation_failed",
        options: {
          generate: () => {
            throw new Error("fail");
          },
        },
        expectedOutcome: "evaluation_failed",
      },
      {
        label: "retry evaluation_failed at 1",
        options: {
          snapshot: engineSnapshot({
            phase: "evaluation_failed",
            retryCount: 1,
          }),
          generate: () => {
            throw new Error("fail");
          },
        },
        command: { kind: "retry" },
        expectedOutcome: "evaluation_failed",
      },
      {
        label: "excess retry rejected",
        options: {
          snapshot: engineSnapshot({
            phase: "evaluation_failed",
            retryCount: 2,
          }),
        },
        command: { kind: "retry" },
        expectedOutcome: "rejected",
      },
      {
        label: "prereq rejected",
        options: {
          snapshot: engineSnapshot({
            phase: "settling",
            settlementState: "pending",
          }),
        },
        expectedOutcome: "rejected",
      },
      {
        label: "succession rejected",
        options: { verifyCurrentSuccessor: () => false },
        expectedOutcome: "rejected",
      },
      {
        label: "evidence rejected",
        options: {
          evidence: [statementRecord({ sessionId: OTHER_SESSION_ID })],
        },
        expectedOutcome: "rejected",
      },
      {
        label: "builder rejected",
        options: {
          generate: () => validGeneratorOutput({ opportunities: [] }),
        },
        expectedOutcome: "rejected",
      },
      {
        label: "malformed command rejected",
        options: {},
        command: { kind: "manual" as unknown as EvaluationCommand["kind"] },
        expectedOutcome: "rejected",
      },
    ];

    for (const scenario of scenarios) {
      const harness = createEngineHarness(scenario.options);
      const response = await requestEvaluation(
        engineCommand(scenario.command ?? {}),
        harness.dependencies,
      );
      expect(response.outcome, scenario.label).toBe(scenario.expectedOutcome);
      expect(Number.isInteger(response.retryCount), scenario.label).toBe(true);
      expect(response.retryCount, scenario.label).toBeGreaterThanOrEqual(0);
      expect(response.retryCount, scenario.label).toBeLessThanOrEqual(2);
      expect(typeof response.retryAllowed, scenario.label).toBe("boolean");
    }
  });

  it("keeps no shadow retry counter: every response derives retryCount from the snapshot", async () => {
    let current = engineSnapshot({
      phase: "evaluation_failed",
      settlementState: "settled",
      retryCount: 1,
    });
    let failGeneration = true;
    const harness = createEngineHarness({
      getSessionSnapshot: () => current,
      generate: () => {
        if (failGeneration) throw new Error("provider down");
        return validGeneratorOutput();
      },
    });
    const first = await requestEvaluation(
      engineCommand({ kind: "retry" }),
      harness.dependencies,
    );
    const second = await requestEvaluation(
      engineCommand({ kind: "retry" }),
      harness.dependencies,
    );
    expect(first.outcome).toBe("evaluation_failed");
    expect(second.outcome).toBe("evaluation_failed");
    expect(first.retryCount).toBe(2);
    expect(second.retryCount).toBe(2);
    expect(first.retryAllowed).toBe(false);
    expect(second.retryAllowed).toBe(false);
    expect(harness.generateCalls).toHaveLength(2);

    failGeneration = false;
    current = engineSnapshot({ retryCount: 0 });
    const third = await requestEvaluation(
      engineCommand(),
      harness.dependencies,
    );
    expect(third.outcome).toBe("report_ready");
    expect(third.retryCount).toBe(0);
  });
});

describe("requestEvaluation — attempt persistence and retry responses", () => {
  it("calls an exposed attempt-persistence API with the response retryCount and no payloads", async () => {
    const harness = createEngineHarness({ persistAttempt: () => {} });
    const response = await requestEvaluation(
      engineCommand(),
      harness.dependencies,
    );
    expectReportReady(response);
    expect(harness.persistCalls).toHaveLength(1);
    expect(harness.persistCalls[0]).toMatchObject({
      sessionId: SESSION_ID,
      kind: "initial",
      outcome: "report_ready",
      retryCount: 0,
      retryAllowed: false,
      reportId: "generated-1",
    });
    const attempt = harness.persistCalls[0]!;
    expect(JSON.stringify(attempt)).not.toContain(ENGINE_CAPABILITY);
    expect(attempt).not.toHaveProperty("report");
    expect(attempt).not.toHaveProperty("evidence");
  });

  it("calls attempt persistence on evaluation_failed with the next retryCount", async () => {
    const harness = createEngineHarness({
      persistAttempt: () => {},
      generate: () => {
        throw new Error("provider unavailable");
      },
    });
    const response = await requestEvaluation(
      engineCommand(),
      harness.dependencies,
    );
    expectEvaluationFailed(response, "EVALUATION_GENERATION_FAILED");
    expect(response.retryCount).toBe(1);
    expect(response.retryAllowed).toBe(true);
    expect(harness.persistCalls).toHaveLength(1);
    expect(harness.persistCalls[0]).toMatchObject({
      kind: "initial",
      outcome: "evaluation_failed",
      retryCount: 1,
      retryAllowed: true,
    });
  });

  it("does not invent an attempt-persistence API when none is exposed", async () => {
    const harness = createEngineHarness();
    expect(harness.dependencies).not.toHaveProperty("persistAttempt");
    const response = await requestEvaluation(
      engineCommand(),
      harness.dependencies,
    );
    expectReportReady(response);
    expect(harness.persistCalls).toHaveLength(0);
  });

  it("fails closed without returning report_ready when attempt persistence throws", async () => {
    const harness = createEngineHarness({
      persistAttempt: () => {
        throw new Error("persistence failure");
      },
    });
    const response = await requestEvaluation(
      engineCommand(),
      harness.dependencies,
    );
    const error = expectRejected(response, "MALFORMED_INPUT");
    expect(error.field).toBe("persistAttempt");
    expect("report" in response).toBe(false);
  });

  it("does not call attempt persistence for retry exhaustion or pre-generation rejections", async () => {
    const exhausted = createEngineHarness({
      snapshot: engineSnapshot({ phase: "evaluation_failed", retryCount: 2 }),
      persistAttempt: () => {},
    });
    await requestEvaluation(
      engineCommand({ kind: "retry" }),
      exhausted.dependencies,
    );
    expect(exhausted.persistCalls).toHaveLength(0);

    const prerequisite = createEngineHarness({
      snapshot: engineSnapshot({ phase: "settling", settlementState: "pending" }),
      persistAttempt: () => {},
    });
    await requestEvaluation(
      engineCommand(),
      prerequisite.dependencies,
    );
    expect(prerequisite.persistCalls).toHaveLength(0);

    const evidenceHarness = createEngineHarness({
      evidence: [statementRecord({ sessionId: OTHER_SESSION_ID })],
      persistAttempt: () => {},
    });
    await requestEvaluation(
      engineCommand(),
      evidenceHarness.dependencies,
    );
    expect(evidenceHarness.persistCalls).toHaveLength(0);
  });
});

describe("requestEvaluation — evidence validity before generation", () => {
  it("validates same-session evidence before generation and forwards validated records", async () => {
    const harness = createEngineHarness();
    const response = await requestEvaluation(
      engineCommand(),
      harness.dependencies,
    );
    expectReportReady(response);
    expect(harness.generateCalls).toHaveLength(1);
    expect(
      harness.generateCalls[0]!.evidence.every(
        (record) => record.schema_version === "evidence.v1",
      ),
    ).toBe(true);
    expect(
      engineMetricSeries(harness.metrics, "invalid_evidence_total"),
    ).toEqual([]);
  });

  for (const invalidCase of invalidEvidenceCases()) {
    it(`rejects ${invalidCase.reason} evidence before generation and increments invalid_evidence_total`, async () => {
      const harness = createEngineHarness({
        session: invalidCase.session,
        evidence: [invalidCase.record],
      });
      const response = await requestEvaluation(
        engineCommand(),
        harness.dependencies,
      );
      const error = expectRejected(response, "EVIDENCE_INVALID");
      expect(error.reason).toBe(invalidCase.reason);
      expect(response.retryCount).toBe(0);
      expect(harness.generateCalls).toHaveLength(0);
      expect(
        engineMetricSeries(harness.metrics, "invalid_evidence_total"),
      ).toEqual([{ labels: { reason: invalidCase.reason }, value: 1 }]);
    });
  }

  it("rejects protected-dimension evidence and keeps evidence text out of responses and logs", async () => {
    const evidenceText =
      "Candidate is a woman and the summary must never be logged.";
    const record = statementRecord({ redactedSummary: evidenceText });
    const harness = createEngineHarness({ evidence: [record] });
    const response = await requestEvaluation(
      engineCommand(),
      harness.dependencies,
    );
    const error = expectRejected(response, "EVIDENCE_INVALID");
    expect(error.reason).toBe("protected_dimension");
    expect(harness.generateCalls).toHaveLength(0);
    expect(
      engineMetricSeries(harness.metrics, "invalid_evidence_total"),
    ).toEqual([{ labels: { reason: "protected_dimension" }, value: 1 }]);
    expect(JSON.stringify(response)).not.toContain(evidenceText);
    for (const logRecord of harness.sink.records) {
      expect(JSON.stringify(logRecord)).not.toContain(evidenceText);
    }
  });

  it("rejects malformed evidence fixtures and evidence containers with MALFORMED_INPUT", async () => {
    const malformedSession = createEngineHarness({
      session: {
        ...sessionFixture(),
        statements: "not-an-array",
      } as unknown as ReportSessionSnapshot,
    });
    expectRejected(
      await requestEvaluation(engineCommand(), malformedSession.dependencies),
      "MALFORMED_INPUT",
    );
    expect(malformedSession.generateCalls).toHaveLength(0);

    const malformedRecords = createEngineHarness({
      evidence: "not-an-array" as unknown as readonly unknown[],
    });
    expectRejected(
      await requestEvaluation(engineCommand(), malformedRecords.dependencies),
      "MALFORMED_INPUT",
    );
    expect(malformedRecords.generateCalls).toHaveLength(0);
  });
});

describe("requestEvaluation — generation failure mapping", () => {
  it("maps a throwing generator to EVALUATION_GENERATION_FAILED with no internal retry loop", async () => {
    const harness = createEngineHarness({
      generate: () => {
        throw new Error(`provider rejected ${ENGINE_CAPABILITY}`);
      },
    });
    const response = await requestEvaluation(
      engineCommand(),
      harness.dependencies,
    );
    const error = expectEvaluationFailed(
      response,
      "EVALUATION_GENERATION_FAILED",
    );
    expect(response.retryCount).toBe(1);
    expect(response.retryAllowed).toBe(true);
    expect(harness.generateCalls).toHaveLength(1);
    expect("report" in response).toBe(false);
    expect(error.message).not.toContain(ENGINE_CAPABILITY);
    expect(JSON.stringify(response)).not.toContain(ENGINE_CAPABILITY);
    for (const logRecord of harness.sink.records) {
      expect(JSON.stringify(logRecord)).not.toContain(ENGINE_CAPABILITY);
    }
    expect(
      engineMetricSeries(harness.metrics, "evaluation_retries_total"),
    ).toEqual([{ labels: { result: "failed" }, value: 1 }]);
  });

  it("maps an asynchronous generator rejection to EVALUATION_GENERATION_FAILED", async () => {
    const harness = createEngineHarness({
      generate: () => Promise.reject(new Error("provider network failure")),
    });
    const response = await requestEvaluation(
      engineCommand(),
      harness.dependencies,
    );
    expectEvaluationFailed(response, "EVALUATION_GENERATION_FAILED");
    expect(harness.generateCalls).toHaveLength(1);
    expect("report" in response).toBe(false);
  });

  it("maps a generator timeout to EVALUATION_GENERATION_FAILED with retryAllowed from nextRetryCount", async () => {
    vi.useFakeTimers();
    try {
      const harness = createEngineHarness({
        generationTimeoutMs: 5,
        generate: () => new Promise(() => {}),
      });
      const pending = requestEvaluation(engineCommand(), harness.dependencies);
      await vi.advanceTimersByTimeAsync(5);
      const response = await pending;
      expectEvaluationFailed(response, "EVALUATION_GENERATION_FAILED");
      expect(response.retryCount).toBe(1);
      expect(response.retryAllowed).toBe(true);
      expect(harness.generateCalls).toHaveLength(1);
    } finally {
      vi.useRealTimers();
    }
  });

  it("maps a timeout on the second retry attempt to retryCount 2 with retryAllowed false", async () => {
    vi.useFakeTimers();
    try {
      const harness = createEngineHarness({
        snapshot: engineSnapshot({
          phase: "evaluation_failed",
          settlementState: "settled",
          retryCount: 1,
        }),
        generationTimeoutMs: 5,
        generate: () => new Promise(() => {}),
      });
      const pending = requestEvaluation(
        engineCommand({ kind: "retry" }),
        harness.dependencies,
      );
      await vi.advanceTimersByTimeAsync(5);
      const response = await pending;
      expectEvaluationFailed(response, "EVALUATION_GENERATION_FAILED");
      expect(response.retryCount).toBe(2);
      expect(response.retryAllowed).toBe(false);
      expect(harness.generateCalls).toHaveLength(1);
    } finally {
      vi.useRealTimers();
    }
  });

  it("observes a late rejection after timeout without an unhandled rejection", async () => {
    vi.useFakeTimers();
    try {
      let rejectLate!: (reason: unknown) => void;
      const harness = createEngineHarness({
        generationTimeoutMs: 5,
        generate: () =>
          new Promise((_, reject) => {
            rejectLate = reject;
          }),
      });
      const pending = requestEvaluation(engineCommand(), harness.dependencies);
      await vi.advanceTimersByTimeAsync(5);
      const response = await pending;
      expectEvaluationFailed(response, "EVALUATION_GENERATION_FAILED");
      rejectLate(new Error("late failure"));
      await vi.advanceTimersByTimeAsync(0);
    } finally {
      vi.useRealTimers();
    }
  });

  const malformedOutputs: Array<{ label: string; output: unknown }> = [
    { label: "null output", output: null },
    { label: "missing sections", output: { sessionId: SESSION_ID } },
    {
      label: "non-array strengths",
      output: { ...validGeneratorOutput(), strengths: "none" },
    },
    {
      label: "non-string item text",
      output: {
        ...validGeneratorOutput(),
        strengths: [
          { kind: "observation", text: 7, evidenceIds: ["evidence-1"] },
        ],
      },
    },
    {
      label: "unknown output field",
      output: { ...validGeneratorOutput(), extra: "not-allowed" },
    },
    {
      label: "wrong session output",
      output: validGeneratorOutput({ sessionId: OTHER_SESSION_ID }),
    },
  ];

  for (const malformed of malformedOutputs) {
    it(`maps malformed generator output (${malformed.label}) to EVALUATION_GENERATION_FAILED`, async () => {
      const harness = createEngineHarness({
        generate: () => malformed.output,
      });
      const response = await requestEvaluation(
        engineCommand(),
        harness.dependencies,
      );
      expectEvaluationFailed(response, "EVALUATION_GENERATION_FAILED");
      expect(response.retryCount).toBe(1);
      expect(response.retryAllowed).toBe(true);
      expect(harness.generateCalls).toHaveLength(1);
      expect("report" in response).toBe(false);
    });
  }

  it("maps generator output with an accessor property to EVALUATION_GENERATION_FAILED", async () => {
    const output: Record<string, unknown> = { ...validGeneratorOutput() };
    Object.defineProperty(output, "strengths", {
      enumerable: true,
      get: () => validGeneratorOutput().strengths,
    });
    const harness = createEngineHarness({ generate: () => output });
    const response = await requestEvaluation(
      engineCommand(),
      harness.dependencies,
    );
    expectEvaluationFailed(response, "EVALUATION_GENERATION_FAILED");
  });

  it("clamps nextRetryCount to 2 when a failure arrives at an already-exhausted counter", async () => {
    const harness = createEngineHarness({
      snapshot: engineSnapshot({ retryCount: 2 }),
      generate: () => {
        throw new Error("fail");
      },
    });
    const response = await requestEvaluation(
      engineCommand(),
      harness.dependencies,
    );
    expectEvaluationFailed(response, "EVALUATION_GENERATION_FAILED");
    expect(response.retryCount).toBe(2);
    expect(response.retryAllowed).toBe(false);
  });
});

describe("requestEvaluation — report composition and forwarded builder rejections", () => {
  it("includes strengths, opportunities, next actions, limitations, fairness boundary, disclaimer, and evidence links", async () => {
    const session = sessionFixture({
      optionalSources: { camera: "not_requested", screen: "active" },
    });
    const harness = createEngineHarness({ session });
    const response = await requestEvaluation(
      engineCommand(),
      harness.dependencies,
    );
    const report = expectReportReady(response);
    expect(report.limitations).toContain(NEUTRAL_ABSENCE_LIMITATION_TEXT);
    expect(report.fairnessBoundary).toBe(FAIRNESS_BOUNDARY_TEXT);
    expect(report.rehearsalDisclaimer).toBe(REHEARSAL_DISCLAIMER_TEXT);
    expect(report.strengths.length).toBeGreaterThan(0);
    expect(report.opportunities.length).toBeGreaterThan(0);
    expect(report.nextActions.length).toBeGreaterThan(0);
    for (const item of [
      ...report.strengths,
      ...report.opportunities,
      ...report.nextActions,
    ]) {
      expect(item.evidenceIds.length).toBeGreaterThanOrEqual(1);
      expect(item.evidenceLinks).toHaveLength(item.evidenceIds.length);
      item.evidenceLinks.forEach((link, index) => {
        expect(link).toEqual({
          evidenceId: item.evidenceIds[index],
          target: {
            resource: "session_evidence",
            sessionId: SESSION_ID,
            evidenceId: item.evidenceIds[index],
          },
        });
      });
    }
  });

  it("uses the authoritative session retryCount rather than a generator-supplied value", async () => {
    const harness = createEngineHarness({
      snapshot: engineSnapshot({
        phase: "evaluation_failed",
        retryCount: 1,
      }),
      generate: () => validGeneratorOutput({ retryCount: 99 }),
    });
    const response = await requestEvaluation(
      engineCommand({ kind: "retry" }),
      harness.dependencies,
    );
    const report = expectReportReady(response);
    expect(response.retryCount).toBe(1);
    expect(report.retryCount).toBe(1);
  });

  it("runs successor verification, generation, and report composition in order", async () => {
    const order: string[] = [];
    const harness = createEngineHarness({
      verifyCurrentSuccessor: () => {
        order.push("verify");
        return true;
      },
      generate: () => {
        order.push("generate");
        return validGeneratorOutput();
      },
      newId: () => {
        order.push("newId");
        return `id-${order.length}`;
      },
    });
    const response = await requestEvaluation(
      engineCommand(),
      harness.dependencies,
    );
    expectReportReady(response);
    expect(order[0]).toBe("verify");
    expect(order.indexOf("generate")).toBeGreaterThan(order.indexOf("verify"));
    expect(order.indexOf("newId")).toBeGreaterThan(order.indexOf("generate"));
  });

  it("forwards builder codes for ungrounded items, invalid kinds, and incomplete sections", async () => {
    const cases = [
      {
        label: "empty evidenceIds",
        output: validGeneratorOutput({
          opportunities: [
            { kind: "coaching_item", text: "Grounded claim.", evidenceIds: [] },
          ],
        }),
        code: "REPORT_ITEM_UNGROUNDED",
      },
      {
        label: "unknown evidence id",
        output: validGeneratorOutput({
          strengths: [
            {
              kind: "observation",
              text: "Grounded claim.",
              evidenceIds: ["evidence-404"],
            },
          ],
        }),
        code: "REPORT_ITEM_UNGROUNDED",
      },
      {
        label: "invalid kind",
        output: validGeneratorOutput({
          opportunities: [
            {
              kind: "strength",
              text: "Grounded claim.",
              evidenceIds: ["evidence-1"],
            },
          ],
        }),
        code: "REPORT_ITEM_INVALID_KIND",
      },
      {
        label: "empty section",
        output: validGeneratorOutput({ nextActions: [] }),
        code: "REPORT_INCOMPLETE",
      },
    ];
    for (const testCase of cases) {
      const harness = createEngineHarness({
        generate: () => testCase.output,
      });
      const response = await requestEvaluation(
        engineCommand(),
        harness.dependencies,
      );
      expectRejected(response, testCase.code);
      expect(response.retryCount).toBe(0);
      expect(response.retryAllowed).toBe(false);
      expect("report" in response).toBe(false);
    }
  });

  const prohibitedTexts: Array<{
    readonly label: string;
    readonly className: string;
    readonly text: string;
  }> = [
    {
      label: "protected dimension",
      className: "protected_dimension",
      text: "The candidate is older than typical applicants.",
    },
    {
      label: "identity proxy",
      className: "identity_proxy",
      text: "The candidate's name suggests a background.",
    },
    {
      label: "appearance/accent judgment",
      className: "appearance_accent",
      text: "The candidate has a strong accent.",
    },
    {
      label: "socioeconomic signal",
      className: "socioeconomic_signal",
      text: "The candidate's income level is relevant.",
    },
    {
      label: "optional absence negative",
      className: "optional_absence_negative",
      text: "The candidate did not use a camera.",
    },
  ];

  for (const prohibited of prohibitedTexts) {
    it(`rejects ${prohibited.label} report text with forwarded REPORT_PROHIBITED_CONTENT and drops the matched text`, async () => {
      const harness = createEngineHarness({
        generate: () =>
          validGeneratorOutput({
            strengths: [
              {
                kind: "observation",
                text: prohibited.text,
                evidenceIds: ["evidence-1"],
              },
            ],
          }),
      });
      const response = await requestEvaluation(
        engineCommand(),
        harness.dependencies,
      );
      const error = expectRejected(response, "REPORT_PROHIBITED_CONTENT");
      expect(error.prohibitedClass).toBe(prohibited.className);
      expect(error).not.toHaveProperty("hits");
      expect(JSON.stringify(response)).not.toContain(prohibited.text);
      expect(JSON.stringify(error)).not.toContain(prohibited.text);
      for (const logRecord of harness.sink.records) {
        expect(JSON.stringify(logRecord)).not.toContain(prohibited.text);
      }
      expect(
        engineMetricSeries(harness.metrics, "redaction_rejections_total"),
      ).toEqual([{ labels: {}, value: 1 }]);
    });
  }

  it("rejects prohibited limitation text forwarded from the builder", async () => {
    const harness = createEngineHarness({
      generate: () =>
        validGeneratorOutput({
          limitations: ["The candidate did not use a camera."],
        }),
    });
    const response = await requestEvaluation(
      engineCommand(),
      harness.dependencies,
    );
    const error = expectRejected(response, "REPORT_PROHIBITED_CONTENT");
    expect(error.prohibitedClass).toBe("optional_absence_negative");
    expect(
      engineMetricSeries(harness.metrics, "redaction_rejections_total"),
    ).toEqual([{ labels: {}, value: 1 }]);
  });
});

describe("requestEvaluation — expiry preservation and nominal accepted-end lifecycle", () => {
  it("leaves session, evidence, capability, and report expiresAt byte-identical across retry and failure paths", async () => {
    const sessionExpiresAt = "2026-05-01T18:00:00.000Z";
    const session = sessionFixture({
      expiresAt: sessionExpiresAt,
      events: [eventFixture({ expiresAt: sessionExpiresAt })],
    });
    const records: EvidenceRecord[] = [
      statementRecord({ expiresAt: sessionExpiresAt }),
      eventRecord({ expiresAt: sessionExpiresAt }),
      visualRecord({ expiresAt: sessionExpiresAt }),
    ];
    const recordSnapshots = records.map((record) => ({ ...record }));

    const chain = new CapabilityChain({ now: () => ENGINE_NOW });
    const issued = chain.issueInitial(SESSION_ID, {
      expiresAt: sessionExpiresAt,
    });
    expect(issued.ok).toBe(true);
    if (!issued.ok) return;
    const consumed = await chain.consume(SESSION_ID, issued.capability, () => ({
      ok: true,
    }));
    expect(consumed.ok).toBe(true);
    if (!consumed.ok) return;
    const headBefore = await chain.readHeadForRecovery(SESSION_ID);
    expect(headBefore.ok).toBe(true);
    if (!headBefore.ok) return;
    expect(headBefore.headCapability).toBe(consumed.successor);
    expect(headBefore.expiresAt).toBe(sessionExpiresAt);
    const chainEpochBefore = headBefore.chainEpoch;

    const verify = async (
      sessionId: string,
      capability: string,
    ): Promise<boolean> => {
      const head = await chain.readHeadForRecovery(sessionId);
      return (
        head.ok &&
        head.headCapability !== null &&
        head.headCapability === capability
      );
    };

    const retrySnapshot = engineSnapshot({
      phase: "evaluation_failed",
      settlementState: "settled",
      retryCount: 1,
      expiresAt: sessionExpiresAt,
    });
    const successHarness = createEngineHarness({
      snapshot: retrySnapshot,
      session,
      evidence: records,
      verifyCurrentSuccessor: verify,
    });
    const retryResponse = await requestEvaluation(
      engineCommand({ kind: "retry", capability: consumed.successor }),
      successHarness.dependencies,
    );
    const retryReport = expectReportReady(retryResponse);
    expect(retryReport.expiresAt).toBe(sessionExpiresAt);

    const failureHarness = createEngineHarness({
      snapshot: retrySnapshot,
      session,
      evidence: records,
      verifyCurrentSuccessor: verify,
      generate: () => {
        throw new Error("provider down");
      },
    });
    const failureResponse = await requestEvaluation(
      engineCommand({ kind: "retry", capability: consumed.successor }),
      failureHarness.dependencies,
    );
    expectEvaluationFailed(failureResponse, "EVALUATION_GENERATION_FAILED");
    expect(failureResponse.retryCount).toBe(2);

    const headAfter = await chain.readHeadForRecovery(SESSION_ID);
    expect(headAfter.ok).toBe(true);
    if (!headAfter.ok) return;
    expect(headAfter.headCapability).toBe(consumed.successor);
    expect(headAfter.expiresAt).toBe(sessionExpiresAt);
    expect(headAfter.chainEpoch).toBe(chainEpochBefore);

    records.forEach((record, index) => {
      expect(record).toEqual(recordSnapshots[index]);
      expect(record.expiresAt).toBe(sessionExpiresAt);
    });
    expect(successHarness.snapshot?.expiresAt).toBe(sessionExpiresAt);
    expect(failureHarness.snapshot?.expiresAt).toBe(sessionExpiresAt);
  });

  it("completes the nominal accepted-end path through settling, trusted settlement, evaluation authorization, and report completion", async () => {
    const repository = new SessionRepository({ now: () => ENGINE_NOW });
    const chain = new CapabilityChain({ now: () => ENGINE_NOW });
    const sessionId = "session-accepted-end";
    const created = repository.createSession({
      sessionId,
      bounds: { durationMinutes: 10, spendCapDollars: 3 },
    });
    expect(created.ok).toBe(true);
    if (!created.ok) return;
    const initialCapability = chain.issueInitial(sessionId, {
      expiresAt: created.session.expiresAt,
    });
    expect(initialCapability.ok).toBe(true);
    if (!initialCapability.ok) return;

    let capability = initialCapability.capability;
    const actions = [
      "start",
      "end",
      "provider_stop_confirmed",
      "settle",
    ] as const;
    for (const action of actions) {
      const consumed = await chain.consume(sessionId, capability, () => {
        const transition = repository.transition(sessionId, action);
        if (!transition.ok) return { ok: false, error: transition.error };
        return { ok: true };
      });
      expect(consumed.ok).toBe(true);
      if (!consumed.ok) return;
      capability = consumed.successor;
    }

    const sessionRead = repository.getSession(sessionId);
    expect(sessionRead.ok).toBe(true);
    if (!sessionRead.ok) return;
    expect(sessionRead.session.phase).toBe("settled");
    expect(sessionRead.session.settlementState).toBe("settled");

    const verify = async (
      targetSessionId: string,
      submitted: string,
    ): Promise<boolean> => {
      const head = await chain.readHeadForRecovery(targetSessionId);
      return (
        head.ok &&
        head.headCapability !== null &&
        head.headCapability === submitted
      );
    };

    const sessionSnapshot: EvaluationSessionSnapshot = {
      sessionId,
      phase: sessionRead.session.phase,
      settlementState: sessionRead.session.settlementState,
      retryCount: sessionRead.session.retryCount,
      expiresAt: sessionRead.session.expiresAt,
    };
    const targetSession = sessionFixture({
      sessionId,
      statements: [statementFixture({ sessionId })],
      events: [eventFixture({ sessionId })],
      sourceAuthorizations: [cameraAuthorizationFixture({ sessionId })],
      transmissionProofs: [cameraProofFixture({ sessionId })],
    });
    const targetEvidence: EvidenceRecord[] = [
      statementRecord({ sessionId }),
      eventRecord({ sessionId }),
      visualRecord({ sessionId }),
    ];
    const harness = createEngineHarness({
      snapshot: sessionSnapshot,
      session: targetSession,
      evidence: targetEvidence,
      verifyCurrentSuccessor: verify,
      generate: () => validGeneratorOutput({ sessionId }),
    });
    const response = await requestEvaluation(
      engineCommand({ sessionId, capability }),
      harness.dependencies,
    );
    const report = expectReportReady(response);
    expect(report.sessionId).toBe(sessionId);
    expect(report.expiresAt).toBe(created.session.expiresAt);

    const evaluating = repository.transition(sessionId, "request_evaluation");
    expect(evaluating.ok).toBe(true);
    if (!evaluating.ok) return;
    expect(evaluating.session.phase).toBe("evaluating");
    const reportReady = repository.transition(
      sessionId,
      "evaluation_succeeded",
    );
    expect(reportReady.ok).toBe(true);
    if (!reportReady.ok) return;
    expect(reportReady.session.phase).toBe("report_ready");
  });
});

describe("requestEvaluation — observability allowlist and metrics", () => {
  it("emits only allowlisted log fields and excludes capability, report, and evidence text", async () => {
    const evidenceText = "Evidence summary phrase-not-for-logs-55bb";
    const prohibitedReportText =
      "The candidate is older and this report phrase must not be logged.";
    const evidence = [
      statementRecord({ redactedSummary: evidenceText }),
      eventRecord(),
      visualRecord(),
    ];
    const harness = createEngineHarness({ evidence });

    await requestEvaluation(engineCommand(), harness.dependencies);
    await requestEvaluation(
      engineCommand({ capability: "WRONG-CAPABILITY-88cc" }),
      harness.dependencies,
    );

    const prohibitedHarness = createEngineHarness({
      generate: () =>
        validGeneratorOutput({
          strengths: [
            {
              kind: "observation",
              text: prohibitedReportText,
              evidenceIds: ["evidence-1"],
            },
          ],
        }),
    });
    await requestEvaluation(
      engineCommand(),
      prohibitedHarness.dependencies,
    );

    const allRecords = [
      ...harness.sink.records,
      ...prohibitedHarness.sink.records,
    ];
    expect(allRecords.length).toBeGreaterThanOrEqual(3);
    const forbiddenValues = [
      ENGINE_CAPABILITY,
      "WRONG-CAPABILITY-88cc",
      evidenceText,
      prohibitedReportText,
      "Opened with a clear summary of the project.",
    ];
    for (const record of allRecords) {
      for (const key of Object.keys(record)) {
        expect(ALLOWLISTED_LOG_FIELDS as readonly string[]).toContain(key);
      }
      expect(record.event_name).toBe(EVALUATION_LOG_EVENT_NAME);
      expect(record.server_timestamp).toBe(ENGINE_NOW);
      const serialized = JSON.stringify(record);
      for (const value of forbiddenValues) {
        expect(serialized).not.toContain(value);
      }
    }
    expect(allRecords.some((record) => record.outcome === "report_ready")).toBe(
      true,
    );
    expect(
      allRecords.some(
        (record) =>
          record.redacted_failure_class === "EVALUATION_SUCCESSION_REQUIRED",
      ),
    ).toBe(true);
    expect(
      allRecords.some(
        (record) =>
          record.redacted_failure_class === "REPORT_PROHIBITED_CONTENT",
      ),
    ).toBe(true);
  });

  it("increments evaluation_retries_total, invalid_evidence_total, and redaction_rejections_total with closed labels", async () => {
    const retryHarness = createEngineHarness({
      snapshot: engineSnapshot({
        phase: "evaluation_failed",
        retryCount: 1,
      }),
      generate: () => {
        throw new Error("provider failed");
      },
    });
    const failed = await requestEvaluation(
      engineCommand({ kind: "retry" }),
      retryHarness.dependencies,
    );
    expect(failed.outcome).toBe("evaluation_failed");
    expect(
      engineMetricSeries(retryHarness.metrics, "evaluation_retries_total"),
    ).toEqual([
      { labels: { result: "allowed" }, value: 1 },
      { labels: { result: "failed" }, value: 1 },
    ]);

    const exhaustedHarness = createEngineHarness({
      snapshot: engineSnapshot({ phase: "evaluation_failed", retryCount: 2 }),
    });
    await requestEvaluation(
      engineCommand({ kind: "retry" }),
      exhaustedHarness.dependencies,
    );
    expect(
      engineMetricSeries(exhaustedHarness.metrics, "evaluation_retries_total"),
    ).toEqual([{ labels: { result: "exhausted" }, value: 1 }]);

    const evidenceHarness = createEngineHarness({
      evidence: [statementRecord({ sessionId: OTHER_SESSION_ID })],
    });
    await requestEvaluation(
      engineCommand(),
      evidenceHarness.dependencies,
    );
    expect(
      engineMetricSeries(evidenceHarness.metrics, "invalid_evidence_total"),
    ).toEqual([{ labels: { reason: "cross_session" }, value: 1 }]);

    const redactionHarness = createEngineHarness({
      generate: () =>
        validGeneratorOutput({
          nextActions: [
            {
              kind: "next_action",
              text: "The candidate has a strong accent.",
              evidenceIds: ["evidence-3"],
            },
          ],
        }),
    });
    await requestEvaluation(
      engineCommand(),
      redactionHarness.dependencies,
    );
    expect(
      engineMetricSeries(redactionHarness.metrics, "redaction_rejections_total"),
    ).toEqual([{ labels: {}, value: 1 }]);
  });
});

describe("requestEvaluation — malformed inputs and fail-closed guards", () => {
  it("rejects malformed commands with MALFORMED_INPUT before touching authority or generation", async () => {
    const badCommands: unknown[] = [
      null,
      {},
      { ...engineCommand(), schema_version: "evaluation.v2" },
      { ...engineCommand(), sessionId: "" },
      { ...engineCommand(), sessionId: " session-with-space" },
      { ...engineCommand(), capability: "" },
      { ...engineCommand(), capability: 7 },
      { ...engineCommand(), kind: "manual" },
      { ...engineCommand(), extra: true },
    ];
    for (const badCommand of badCommands) {
      const harness = createEngineHarness();
      const response = await requestEvaluation(
        badCommand as EvaluationCommand,
        harness.dependencies,
      );
      expectRejected(response, "MALFORMED_INPUT");
      expect(response.retryCount).toBe(0);
      expect(response.retryAllowed).toBe(false);
      expect(harness.verifyCalls).toHaveLength(0);
      expect(harness.generateCalls).toHaveLength(0);
    }

    const accessorCommand: Record<string, unknown> = { ...engineCommand() };
    Object.defineProperty(accessorCommand, "capability", {
      enumerable: true,
      get: () => ENGINE_CAPABILITY,
    });
    const harness = createEngineHarness();
    const response = await requestEvaluation(
      accessorCommand as unknown as EvaluationCommand,
      harness.dependencies,
    );
    expectRejected(response, "MALFORMED_INPUT");
    expect(harness.verifyCalls).toHaveLength(0);
  });

  it("rejects malformed session snapshots with MALFORMED_INPUT", async () => {
    const badSnapshots: unknown[] = [
      "not-a-snapshot",
      { ...engineSnapshot(), phase: "unknown" },
      { ...engineSnapshot(), settlementState: "unpaid" },
      { ...engineSnapshot(), retryCount: -1 },
      { ...engineSnapshot(), retryCount: 1.5 },
      { ...engineSnapshot(), retryCount: "2" },
      { ...engineSnapshot(), expiresAt: "not-a-time" },
      { ...engineSnapshot(), sessionId: OTHER_SESSION_ID },
    ];
    for (const badSnapshot of badSnapshots) {
      const harness = createEngineHarness({
        getSessionSnapshot: () =>
          badSnapshot as EvaluationSessionSnapshot,
      });
      const response = await requestEvaluation(
        engineCommand(),
        harness.dependencies,
      );
      expectRejected(response, "MALFORMED_INPUT");
      expect(response.retryCount).toBe(0);
      expect(harness.verifyCalls).toHaveLength(0);
    }
  });

  it("fails closed when the snapshot accessor throws", async () => {
    const harness = createEngineHarness({
      getSessionSnapshot: () => {
        throw new Error("repository unavailable");
      },
    });
    const response = await requestEvaluation(
      engineCommand(),
      harness.dependencies,
    );
    expectRejected(response, "EVALUATION_PREREQ_UNSETTLED");
    expect(harness.verifyCalls).toHaveLength(0);
  });

  it("rejects an already-expired session before successor verification or generation", async () => {
    const harness = createEngineHarness({
      snapshot: engineSnapshot({ expiresAt: ENGINE_NOW }),
    });
    const response = await requestEvaluation(
      engineCommand(),
      harness.dependencies,
    );
    expectRejected(response, "REPORT_EXPIRY_INVALID");
    expect(response.retryCount).toBe(0);
    expect(harness.verifyCalls).toHaveLength(0);
    expect(harness.generateCalls).toHaveLength(0);
  });

  it("fails closed on malformed dependencies and invalid clocks without generation", async () => {
    const harness = createEngineHarness();
    const malformedDependencies = {
      ...harness.dependencies,
      generate: undefined,
    } as unknown as EvaluationDependencies;
    const malformed = await requestEvaluation(
      engineCommand(),
      malformedDependencies,
    );
    expectRejected(malformed, "MALFORMED_INPUT");
    expect(harness.generateCalls).toHaveLength(0);

    const clocks: Array<() => string> = [
      () => {
        throw new Error("clock failure");
      },
      () => "not-a-timestamp",
    ];
    for (const now of clocks) {
      const clockHarness = createEngineHarness({ now });
      const response = await requestEvaluation(
        engineCommand(),
        clockHarness.dependencies,
      );
      expectRejected(response, "MALFORMED_INPUT");
      expect(clockHarness.verifyCalls).toHaveLength(0);
      expect(clockHarness.generateCalls).toHaveLength(0);
    }

    const timeoutHarness = createEngineHarness({ generationTimeoutMs: 0 });
    const timeoutResponse = await requestEvaluation(
      engineCommand(),
      timeoutHarness.dependencies,
    );
    expectRejected(timeoutResponse, "MALFORMED_INPUT");
  });
});

describe("evaluation module entry point — exported contract and no HTTP surface", () => {
  it("exports requestEvaluation and the Report contract as the in-process module entry point", async () => {
    expect(typeof requestEvaluation).toBe("function");
    expect(DEFAULT_GENERATION_TIMEOUT_MS).toBeGreaterThan(0);
    expect(EVALUATION_SCHEMA_VERSION).toBe("evaluation.v1");
    const harness = createEngineHarness();
    const response = await requestEvaluation(
      engineCommand(),
      harness.dependencies,
    );
    const report: EngineReport | null =
      response.outcome === "report_ready" ? response.report : null;
    expect(report).not.toBeNull();
    if (report !== null) {
      expect(report.schema_version).toBe("report.v1");
    }
  });

  it("adds no HTTP path or method and imports only verified product modules", () => {
    const source = readFileSync(resolve(HERE, "engine.ts"), "utf8");
    const importSpecifiers = [
      ...source.matchAll(/\bfrom\s+["']([^"']+)["']/g),
    ].map((match) => match[1]);
    expect([...new Set(importSpecifiers)].sort()).toEqual(
      [
        "../contracts",
        "../evidence/validity",
        "../observability/logger",
        "../observability/metrics",
        "../session/lifecycle",
        "./reportBuilder",
      ].sort(),
    );
    expect(source).not.toMatch(
      /\bexport\s+(?:async\s+)?(?:const\s+)?(?:GET|POST|PUT|PATCH|DELETE|HEAD|OPTIONS)\b/,
    );
    expect(source).not.toMatch(/next\/server/);
    expect(source).not.toMatch(/\bapp\/api\b/);

    const code = source
      .replace(/\/\*[\s\S]*?\*\//g, "")
      .replace(/\/\/.*$/gm, "");
    const forbiddenSourcePatterns: readonly RegExp[] = [
      /\bnode:(?:fs|http|https|net|tls|child_process|worker_threads|crypto)\b/,
      /\bfetch\s*\(/,
      /\bXMLHttpRequest\b/,
      /\bWebSocket\b/,
      /\bprocess\.env\b/,
      /\bnavigator\b/,
      /\bmediaDevices\b/,
      /\bgetUserMedia\b/,
      /\bdocument\.cookie\b/,
      /\blocalStorage\b/,
      /\bsessionStorage\b/,
      /\bDate\.now\s*\(/,
      /\bMath\.random\b/,
      /\brandomUUID\b/,
      /\bnew\s+Date\s*\(\s*\)/,
      /\bconsole\./,
      /\bcreateHash\b|\bsha256\b|\btimingSafeEqual\b/,
    ];
    for (const pattern of forbiddenSourcePatterns) {
      expect(code, `forbidden source pattern ${pattern}`).not.toMatch(pattern);
    }
  });
});

// ---------------------------------------------------------------------------
// MAMBO-4752-14-NOMINALROUTE — nominal accepted-end route matrix.
//
// Drives the production session repository, capability chain, lifecycle
// machine, spend/settlement authority, evaluation engine, and report builder
// through both accepted-end branches (trusted settlement and explicit
// release) to report_ready, plus the SC6 blocking assertions (stuck and
// unsettled blocking, both authorization branches, retry maximum, blocked
// excess retry, and nominal completion). Every instant comes from an injected
// clock, every capability and report id comes from an injected deterministic
// factory, the generator seam is an offline stub, and no real timer or sleep
// is used by this matrix.
// ---------------------------------------------------------------------------

const NOMINAL_ROUTE_SESSION_ID = "session-nominal-route";
const NOMINAL_ROUTE_EXPIRES_AT = EXPIRES_AT;

const NOMINAL_ROUTE_TARIFF: TariffEntry = Object.freeze({
  tariffId: "tariff_audio_in",
  modality: "audio_in",
  unit: "second",
  tariffDecimal: "0.07",
  effectiveFrom: "2026-05-01",
  sourceRef: "fixture://tariffs/audio_in",
});

const NOMINAL_ROUTE_TARIFF_LOOKUP: TariffLookup = (
  { tariffId, modality, at },
) =>
  tariffId === NOMINAL_ROUTE_TARIFF.tariffId &&
  modality === NOMINAL_ROUTE_TARIFF.modality &&
  NOMINAL_ROUTE_TARIFF.effectiveFrom <= at
    ? NOMINAL_ROUTE_TARIFF
    : undefined;

function deterministicRouteCapabilityFactory(): () => string {
  let next = 0;
  return () => `route-capability-${String((next += 1)).padStart(26, "0")}`;
}

function nominalRouteUsageEvent(
  sessionId: string,
  observedAt: string,
): ProviderUsageEvent {
  return {
    schema_version: "usage.v1",
    providerEventId: "route-usage-1",
    sessionId,
    modality: "audio_in",
    quantity: 10,
    tariffId: NOMINAL_ROUTE_TARIFF.tariffId,
    observedAt,
  };
}

function snapshotFromSessionRecord(
  session: SessionRecord,
): EvaluationSessionSnapshot {
  return {
    sessionId: session.sessionId,
    phase: session.phase,
    settlementState: session.settlementState,
    retryCount: session.retryCount,
    expiresAt: session.expiresAt,
  };
}

async function verifyNominalSuccessor(
  chain: CapabilityChain,
  sessionId: string,
  capability: string,
): Promise<boolean> {
  const head = await chain.readHeadForRecovery(sessionId);
  return (
    head.ok &&
    head.headCapability !== null &&
    head.headCapability === capability
  );
}

type NominalRouteHarnessOptions = {
  readonly sessionId?: string;
  readonly expiresAt?: string;
  readonly evidence?: readonly EvidenceRecord[];
  readonly generator?: (input: GeneratorInput) => unknown;
};

function createNominalRouteHarness(options: NominalRouteHarnessOptions = {}) {
  const sessionId = options.sessionId ?? NOMINAL_ROUTE_SESSION_ID;
  const expiresAt = options.expiresAt ?? NOMINAL_ROUTE_EXPIRES_AT;
  const initialClockMs = parseSessionInstantMs(NOW);
  if (initialClockMs === null) {
    throw new Error("nominal route fixed clock is invalid");
  }
  let clockMs = initialClockMs;
  const currentNow = (): string => new Date(clockMs).toISOString();

  const repository = new SessionRepository({ now: currentNow });
  const chain = new CapabilityChain({
    now: currentNow,
    generateCapability: deterministicRouteCapabilityFactory(),
  });

  const created = repository.createSession({
    sessionId,
    bounds: { durationMinutes: 10, spendCapDollars: 3 },
    expiresAt,
  });
  if (!created.ok) {
    throw new Error(
      `nominal route session creation failed: ${created.error}`,
    );
  }

  const issued = chain.issueInitial(sessionId, { expiresAt });
  if (!issued.ok) {
    throw new Error(`nominal route capability issuance failed: ${issued.error}`);
  }

  const spend = new SpendAuthority({
    sessionId,
    durationMinutes: 10,
    spendCapDollars: 3,
    startedAt: new Date(initialClockMs),
    tariffLookup: NOMINAL_ROUTE_TARIFF_LOOKUP,
  });

  const evidence: readonly EvidenceRecord[] =
    options.evidence ??
    [
      statementRecord({ sessionId, createdAt: NOW, expiresAt }),
      eventRecord({ sessionId, createdAt: NOW, expiresAt }),
      visualRecord({ sessionId, createdAt: NOW, expiresAt }),
    ];

  const evidenceSession: ReportSessionSnapshot = sessionFixture({
    sessionId,
    expiresAt,
    statements: [statementFixture({ sessionId })],
    events: [eventFixture({ sessionId, expiresAt })],
    sourceAuthorizations: [
      cameraAuthorizationFixture({ sessionId, expiresAt }),
    ],
    transmissionProofs: [cameraProofFixture({ sessionId })],
  });

  const sink = createInMemoryLogSink({ capacity: 256 });
  const metrics = createMetricsRegistry();
  const logger = createLogger({ sink, metrics, now: currentNow });
  const generateCalls: GeneratorInput[] = [];
  const verifyCalls: Array<{ sessionId: string; capability: string }> = [];
  const persistedAttempts: EvaluationAttemptRecord[] = [];

  let generator =
    options.generator ??
    ((input: GeneratorInput) => validGeneratorOutput({ sessionId: input.sessionId }));

  const dependencies: EvaluationDependencies = {
    getSessionSnapshot: async (targetSessionId) => {
      const result = repository.getSession(targetSessionId);
      return result.ok ? snapshotFromSessionRecord(result.session) : null;
    },
    verifyCurrentSuccessor: (targetSessionId, submitted) => {
      verifyCalls.push({ sessionId: targetSessionId, capability: submitted });
      return verifyNominalSuccessor(chain, targetSessionId, submitted);
    },
    evidenceSession,
    evidenceRecords: evidence,
    generate: async (input) => {
      generateCalls.push(input);
      return (await generator(input)) as GeneratorOutput;
    },
    now: currentNow,
    newId: deterministicIdFactory(),
    logger,
    metrics,
    persistAttempt: (attempt) => {
      persistedAttempts.push(attempt);
    },
  };

  let capability = issued.capability;
  const capabilityHistory: string[] = [capability];
  const phaseHistory: string[] = [created.session.phase];

  const session = (): SessionRecord => {
    const result = repository.getSession(sessionId);
    if (!result.ok) {
      throw new Error(`nominal route session read failed: ${result.error}`);
    }
    return result.session;
  };

  const transition = async (
    action: LifecycleAction,
  ): Promise<{
    readonly consume: ConsumeResult;
    readonly outcome: TransitionOutcome | null;
  }> => {
    const committed: { outcome: TransitionOutcome | null } = { outcome: null };
    const consume = await chain.consume(sessionId, capability, () => {
      const applied = repository.transition(sessionId, action);
      committed.outcome = applied;
      if (!applied.ok) return { ok: false, error: applied.error };
      return { ok: true };
    });
    if (consume.ok) {
      capability = consume.successor;
      capabilityHistory.push(consume.successor);
      phaseHistory.push(session().phase);
    }
    return { consume, outcome: committed.outcome };
  };

  const request = (
    kind: EvaluationCommand["kind"],
    capabilityOverride?: string,
  ): Promise<EvaluationResponse> =>
    requestEvaluation(
      {
        schema_version: EVALUATION_SCHEMA_VERSION,
        sessionId,
        capability: capabilityOverride ?? capability,
        kind,
      },
      dependencies,
    );

  return {
    sessionId,
    repository,
    chain,
    spend,
    evidence,
    evidenceSession,
    dependencies,
    sink,
    metrics,
    generateCalls,
    verifyCalls,
    persistedAttempts,
    get capability(): string {
      return capability;
    },
    get capabilityHistory(): readonly string[] {
      return capabilityHistory;
    },
    get phaseHistory(): readonly string[] {
      return phaseHistory;
    },
    get nowIso(): string {
      return currentNow();
    },
    advanceClockMs(ms: number): void {
      clockMs += ms;
    },
    setGenerator(next: (input: GeneratorInput) => unknown): void {
      generator = next;
    },
    session,
    snapshot(): EvaluationSessionSnapshot {
      return snapshotFromSessionRecord(session());
    },
    transition,
    request,
  };
}

type NominalRouteHarness = ReturnType<typeof createNominalRouteHarness>;

async function expectNominalTransition(
  route: NominalRouteHarness,
  action: LifecycleAction,
): Promise<void> {
  const previous = route.capability;
  const result = await route.transition(action);
  expect(result.consume.ok, `lifecycle ${action} must be accepted`).toBe(true);
  expect(result.outcome?.ok).toBe(true);
  if (result.consume.ok) {
    expect(result.consume.successor).not.toBe(previous);
    expect(result.consume.successor).toBe(route.capability);
  }
  if (result.outcome !== null && result.outcome.ok) {
    expect(result.outcome.toPhase).toBe(route.session().phase);
  }
}

async function expectNominalTransitionRejected(
  route: NominalRouteHarness,
  action: LifecycleAction,
  code: string,
): Promise<void> {
  const previous = route.capability;
  const result = await route.transition(action);
  expect(result.consume.ok).toBe(false);
  if (!result.consume.ok) {
    expect(result.consume.error).toBe(code);
  }
  if (result.outcome !== null) {
    expect(result.outcome.ok).toBe(false);
    if (!result.outcome.ok) expect(result.outcome.error).toBe(code);
  }
  expect(route.capability).toBe(previous);
}

async function driveToSettling(route: NominalRouteHarness): Promise<void> {
  await expectNominalTransition(route, "start");
  expect(route.session()).toMatchObject({
    phase: "active",
    settlementState: "none",
    relayAuthorized: true,
  });
  await expectNominalTransition(route, "end");
  expect(route.session()).toMatchObject({ phase: "ending" });
  await expectNominalTransition(route, "provider_stop_confirmed");
  expect(route.session()).toMatchObject({
    phase: "settling",
    settlementState: "pending",
  });
}

async function driveToTrustedSettlement(
  route: NominalRouteHarness,
): Promise<void> {
  await driveToSettling(route);
  const began = route.spend.beginSettlement(new Date(route.nowIso));
  expect(began).toMatchObject({
    ok: true,
    state: "pending",
    reason: "pending_started",
  });
  route.advanceClockMs(10_000);
  const usage = route.spend.applyUsageEvent(
    nominalRouteUsageEvent(route.sessionId, route.nowIso),
  );
  expect(usage.accepted).toBe(true);
  if (usage.accepted) expect(usage.entry.chargeCents).toBe(70);
  const decided = route.spend.settle(new Date(route.nowIso), {
    usageComplete: true,
  });
  expect(decided).toMatchObject({
    ok: true,
    state: "settled",
    reason: "trusted_usage",
  });
  expect(route.spend.isEvaluationAuthorized()).toBe(true);
  expect(
    route.spend.deriveLimits(new Date(route.nowIso)).evaluationAuthorized,
  ).toBe(true);
  await expectNominalTransition(route, "settle");
  expect(route.session()).toMatchObject({
    phase: "settled",
    settlementState: "settled",
  });
}

async function driveToExplicitRelease(
  route: NominalRouteHarness,
): Promise<void> {
  await driveToSettling(route);
  const began = route.spend.beginSettlement(new Date(route.nowIso));
  expect(began).toMatchObject({
    ok: true,
    state: "pending",
    reason: "pending_started",
  });
  const released = route.spend.releaseExplicitly(new Date(route.nowIso), {
    usageComplete: true,
  });
  expect(released).toMatchObject({
    ok: true,
    state: "released",
    reason: "zero_trusted_usage",
  });
  expect(route.spend.isEvaluationAuthorized()).toBe(true);
  expect(
    route.spend.deriveLimits(new Date(route.nowIso)).evaluationAuthorized,
  ).toBe(true);
  await expectNominalTransition(route, "release");
  expect(route.session()).toMatchObject({
    phase: "released",
    settlementState: "released",
  });
}

function expectNominalReportValid(
  route: NominalRouteHarness,
  report: Report,
): void {
  expect(report.schema_version).toBe("report.v1");
  expect(report.sessionId).toBe(route.sessionId);
  expect(report.createdAt).toBe(route.nowIso);
  expect(report.expiresAt).toBe(route.session().expiresAt);
  expect(report.fairnessBoundary).toBe(FAIRNESS_BOUNDARY_TEXT);
  expect(report.rehearsalDisclaimer).toBe(REHEARSAL_DISCLAIMER_TEXT);
  expect(Array.isArray(report.limitations)).toBe(true);
  expect(report.strengths.length).toBeGreaterThan(0);
  expect(report.opportunities.length).toBeGreaterThan(0);
  expect(report.nextActions.length).toBeGreaterThan(0);
  for (const item of [
    ...report.strengths,
    ...report.opportunities,
    ...report.nextActions,
  ]) {
    expect(["observation", "coaching_item", "next_action"]).toContain(
      item.kind,
    );
    expect(item.evidenceIds.length).toBeGreaterThan(0);
    expect(item.evidenceLinks).toEqual(
      evidenceLinksFor(item.evidenceIds, route.sessionId),
    );
  }
  for (const record of route.evidence) {
    expect(
      validateEvidenceRecord(record, route.evidenceSession, route.nowIso).ok,
    ).toBe(true);
  }
  const validated = validateReport(
    report,
    route.evidence,
    route.evidenceSession,
    route.nowIso,
  );
  expect(validated.ok).toBe(true);
  if (validated.ok) expect(validated.value).toEqual(report);
}

function recordNominalExpiryTrace(
  route: NominalRouteHarness,
  trace: string[],
): void {
  const session = route.session();
  trace.push(
    JSON.stringify({
      sessionExpiresAt: session.expiresAt,
      evidenceExpiresAt: route.evidence.map((record) => record.expiresAt),
    }),
  );
}

function expectNominalExpiryTrace(
  route: NominalRouteHarness,
  trace: readonly string[],
  expectedSessionExpiresAt: string,
): void {
  const evidenceExpiresAt = route.evidence.map((record) => record.expiresAt);
  for (const expiresAt of evidenceExpiresAt) {
    expect(expiresAt).toBe(expectedSessionExpiresAt);
  }
  expect(route.session().expiresAt).toBe(expectedSessionExpiresAt);
  const expected = JSON.stringify({
    sessionExpiresAt: expectedSessionExpiresAt,
    evidenceExpiresAt,
  });
  expect(trace.length).toBeGreaterThan(1);
  for (const entry of trace) {
    expect(entry).toBe(expected);
  }
  for (const input of route.generateCalls) {
    expect(input.expiresAt).toBe(expectedSessionExpiresAt);
    for (const record of input.evidence) {
      expect(record.expiresAt).toBe(expectedSessionExpiresAt);
    }
  }
}

describe("SC6 nominal accepted-end route — production session, lifecycle, settlement, evaluation, and report path", () => {
  const acceptedEndBranches = [
    {
      label: "trusted settlement",
      finalPhase: "settled",
      finalSettlementState: "settled",
      drive: driveToTrustedSettlement,
    },
    {
      label: "explicit release",
      finalPhase: "released",
      finalSettlementState: "released",
      drive: driveToExplicitRelease,
    },
  ] as const;

  for (const branch of acceptedEndBranches) {
    it(`reaches report_ready through settling to ${branch.label} with all validations passing`, async () => {
      const route = createNominalRouteHarness();
      const expiryTrace: string[] = [];
      recordNominalExpiryTrace(route, expiryTrace);

      await branch.drive(route);
      expect(route.session()).toMatchObject({
        phase: branch.finalPhase,
        settlementState: branch.finalSettlementState,
        retryCount: 0,
      });
      recordNominalExpiryTrace(route, expiryTrace);

      const response = await route.request("initial");
      const report = expectReportReady(response);
      expect(response.retryCount).toBe(0);
      expect(response.retryAllowed).toBe(false);
      expectNominalReportValid(route, report);

      // The engine reports readiness but never fabricates the lifecycle
      // completion transition: the session is still settled/released.
      expect(route.session()).toMatchObject({
        phase: branch.finalPhase,
        settlementState: branch.finalSettlementState,
        retryCount: 0,
      });
      await expectNominalTransitionRejected(
        route,
        "evaluation_succeeded",
        "ILLEGAL_TRANSITION",
      );
      recordNominalExpiryTrace(route, expiryTrace);

      await expectNominalTransition(route, "request_evaluation");
      expect(route.session()).toMatchObject({
        phase: "evaluating",
        settlementState: branch.finalSettlementState,
        retryCount: 0,
      });
      await expectNominalTransition(route, "evaluation_succeeded");
      expect(route.session()).toMatchObject({
        phase: "report_ready",
        settlementState: branch.finalSettlementState,
        retryCount: 0,
      });
      recordNominalExpiryTrace(route, expiryTrace);
      expectNominalExpiryTrace(route, expiryTrace, NOMINAL_ROUTE_EXPIRES_AT);
    });
  }

  it("blocks a stuck reservation with EVALUATION_PREREQ_UNSETTLED before verification or generation", async () => {
    const route = createNominalRouteHarness();
    await driveToSettling(route);
    const began = route.spend.beginSettlement(new Date(route.nowIso));
    expect(began).toMatchObject({
      ok: true,
      state: "pending",
      reason: "pending_started",
    });
    expect(
      route.spend.deriveLimits(new Date(route.nowIso)).stuckReservation,
    ).toBe(false);

    route.advanceClockMs(STUCK_RESERVATION_THRESHOLD_MS - 1);
    expect(route.spend.detectStuckReservation(new Date(route.nowIso))).toBe(
      false,
    );
    expect(
      route.spend.deriveLimits(new Date(route.nowIso)).stuckReservation,
    ).toBe(false);

    route.advanceClockMs(1);
    expect(route.spend.detectStuckReservation(new Date(route.nowIso))).toBe(
      true,
    );
    expect(
      route.spend.deriveLimits(new Date(route.nowIso)).stuckReservation,
    ).toBe(true);
    expect(
      route.spend.deriveLimits(new Date(route.nowIso)).evaluationAuthorized,
    ).toBe(false);
    expect(route.session()).toMatchObject({
      phase: "settling",
      settlementState: "pending",
    });

    const response = await route.request("initial");
    const error = expectRejected(response, "EVALUATION_PREREQ_UNSETTLED");
    expect(error).toBeInstanceOf(EvaluationError);
    expect(response.retryCount).toBe(0);
    expect(response.retryAllowed).toBe(false);
    expect(route.verifyCalls).toHaveLength(0);
    expect(route.generateCalls).toHaveLength(0);
    expect(route.persistedAttempts).toHaveLength(0);
  });

  it("blocks an unsettled session with EVALUATION_PREREQ_UNSETTLED before verification or generation", async () => {
    const route = createNominalRouteHarness();
    await driveToSettling(route);
    const began = route.spend.beginSettlement(new Date(route.nowIso));
    expect(began.ok).toBe(true);

    const defective = route.spend.applyUsageEvent({
      ...nominalRouteUsageEvent(route.sessionId, route.nowIso),
      modality: "video_in",
    } as unknown as ProviderUsageEvent);
    expect(defective.accepted).toBe(false);
    if (!defective.accepted) {
      expect(defective.error).toBe("USAGE_UNSUPPORTED");
    }

    const decided = route.spend.settle(new Date(route.nowIso), {
      usageComplete: true,
    });
    expect(decided).toMatchObject({
      ok: true,
      state: "blocked_unsettled",
      reason: "usage_defect",
    });
    expect(route.spend.isEvaluationAuthorized()).toBe(false);

    await expectNominalTransition(route, "unsettle");
    expect(route.session()).toMatchObject({
      phase: "unsettled",
      settlementState: "blocked_unsettled",
    });

    const response = await route.request("initial");
    expectRejected(response, "EVALUATION_PREREQ_UNSETTLED");
    expect(response.retryCount).toBe(0);
    expect(response.retryAllowed).toBe(false);
    expect(route.verifyCalls).toHaveLength(0);
    expect(route.generateCalls).toHaveLength(0);
    expect(route.persistedAttempts).toHaveLength(0);
    await expectNominalTransitionRejected(
      route,
      "request_evaluation",
      "ILLEGAL_TRANSITION",
    );
    expect(route.session().phase).toBe("unsettled");
  });

  it("rejects a stale or missing successor with EVALUATION_SUCCESSION_REQUIRED before any generation call", async () => {
    const route = createNominalRouteHarness();
    await driveToTrustedSettlement(route);
    const current = route.capability;
    const stale = route.capabilityHistory.at(-2);
    expect(stale).toBeDefined();
    if (stale === undefined) return;

    const staleResponse = await route.request("initial", stale);
    const staleError = expectRejected(
      staleResponse,
      "EVALUATION_SUCCESSION_REQUIRED",
    );
    expect(staleError).toBeInstanceOf(EvaluationError);
    expect(staleResponse.retryCount).toBe(0);
    expect(staleResponse.retryAllowed).toBe(false);
    expect(route.verifyCalls).toHaveLength(1);
    expect(route.generateCalls).toHaveLength(0);
    expect(route.persistedAttempts).toHaveLength(0);

    const revoked = await route.chain.revokeSession(route.sessionId);
    expect(revoked.ok).toBe(true);
    const missingHeadResponse = await route.request("initial", current);
    expectRejected(missingHeadResponse, "EVALUATION_SUCCESSION_REQUIRED");
    expect(route.verifyCalls).toHaveLength(2);
    expect(route.generateCalls).toHaveLength(0);
    expect(route.persistedAttempts).toHaveLength(0);

    const unissuedResponse = await route.request(
      "initial",
      "CAPABILITY-NEVER-ISSUED-BY-THIS-CHAIN-000000001",
    );
    expectRejected(unissuedResponse, "EVALUATION_SUCCESSION_REQUIRED");
    expect(route.generateCalls).toHaveLength(0);
    expect(route.session()).toMatchObject({
      phase: "settled",
      settlementState: "settled",
      retryCount: 0,
    });
  });

  it("allows the first retry at retryCount 1 and completes the accepted retry route", async () => {
    const route = createNominalRouteHarness();
    await driveToTrustedSettlement(route);
    route.setGenerator(() => {
      throw new Error("provider unavailable");
    });
    const initialFailure = await route.request("initial");
    expectEvaluationFailed(initialFailure, "EVALUATION_GENERATION_FAILED");
    expect(initialFailure.retryCount).toBe(1);
    expect(initialFailure.retryAllowed).toBe(true);

    await expectNominalTransition(route, "request_evaluation");
    await expectNominalTransition(route, "evaluation_failed");
    expect(route.session()).toMatchObject({
      phase: "evaluation_failed",
      settlementState: "settled",
      retryCount: 1,
    });

    route.setGenerator((input) =>
      validGeneratorOutput({ sessionId: input.sessionId }),
    );
    const retryResponse = await route.request("retry");
    const report = expectReportReady(retryResponse);
    expect(retryResponse.retryCount).toBe(1);
    expect(retryResponse.retryAllowed).toBe(false);
    expect(report.retryCount).toBe(1);
    expect(report.expiresAt).toBe(route.session().expiresAt);
    expectNominalReportValid(route, report);
    const retryInput = route.generateCalls.at(-1);
    expect(retryInput).toMatchObject({
      sessionId: route.sessionId,
      kind: "retry",
      retryCount: 1,
      expiresAt: route.session().expiresAt,
    });

    // A report_ready response must not fabricate the report_ready phase.
    expect(route.session()).toMatchObject({
      phase: "evaluation_failed",
      retryCount: 1,
    });
    await expectNominalTransition(route, "retry_evaluation");
    expect(route.session()).toMatchObject({
      phase: "evaluating",
      retryCount: 1,
    });
    await expectNominalTransition(route, "evaluation_succeeded");
    expect(route.session()).toMatchObject({
      phase: "report_ready",
      settlementState: "settled",
      retryCount: 1,
    });
  });

  it("blocks the excess retry at retryCount 2 with EVALUATION_RETRY_EXHAUSTED before any generation call", async () => {
    const route = createNominalRouteHarness();
    await driveToTrustedSettlement(route);
    route.setGenerator(() => {
      throw new Error("provider unavailable");
    });

    const initialFailure = await route.request("initial");
    expectEvaluationFailed(initialFailure, "EVALUATION_GENERATION_FAILED");
    expect(initialFailure.retryCount).toBe(1);
    expect(initialFailure.retryAllowed).toBe(true);
    await expectNominalTransition(route, "request_evaluation");
    await expectNominalTransition(route, "evaluation_failed");
    expect(route.session().retryCount).toBe(1);

    const retryFailure = await route.request("retry");
    expectEvaluationFailed(retryFailure, "EVALUATION_GENERATION_FAILED");
    expect(retryFailure.retryCount).toBe(2);
    expect(retryFailure.retryAllowed).toBe(false);
    await expectNominalTransition(route, "retry_evaluation");
    await expectNominalTransition(route, "evaluation_failed");
    expect(route.session()).toMatchObject({
      phase: "evaluation_failed",
      settlementState: "settled",
      retryCount: 2,
    });

    await expectNominalTransitionRejected(
      route,
      "retry_evaluation",
      "EVALUATION_RETRY_EXHAUSTED",
    );
    expect(route.session().retryCount).toBe(2);

    const generateCallsBefore = route.generateCalls.length;
    const verifyCallsBefore = route.verifyCalls.length;
    const persistedBefore = route.persistedAttempts.length;
    const blockedResponse = await route.request("retry");
    const blockedError = expectRejected(
      blockedResponse,
      "EVALUATION_RETRY_EXHAUSTED",
    );
    expect(blockedError).toBeInstanceOf(EvaluationError);
    expect(blockedResponse.retryCount).toBe(2);
    expect(blockedResponse.retryAllowed).toBe(false);
    expect("report" in blockedResponse).toBe(false);
    expect(route.verifyCalls).toHaveLength(verifyCallsBefore + 1);
    expect(route.generateCalls).toHaveLength(generateCallsBefore);
    expect(route.persistedAttempts).toHaveLength(persistedBefore);
    expect(route.session()).toMatchObject({
      phase: "evaluation_failed",
      retryCount: 2,
    });
  });

  const generationFailureCases: Array<{
    readonly label: string;
    readonly generator: (input: GeneratorInput) => unknown;
  }> = [
    {
      label: "a generator failure",
      generator: () => {
        throw new Error("provider offline");
      },
    },
    {
      label: "malformed generator output",
      generator: (input) => ({
        sessionId: input.sessionId,
        strengths: "not-an-array",
      }),
    },
  ];

  for (const failureCase of generationFailureCases) {
    it(`maps ${failureCase.label} to evaluation_failed with no report-durable artifact and no success status`, async () => {
      const route = createNominalRouteHarness({
        generator: failureCase.generator,
      });
      await driveToTrustedSettlement(route);

      const response = await route.request("initial");
      const error = expectEvaluationFailed(
        response,
        "EVALUATION_GENERATION_FAILED",
      );
      expect(error).toBeInstanceOf(EvaluationError);
      expect(response.retryCount).toBe(1);
      expect(response.retryAllowed).toBe(true);
      expect("report" in response).toBe(false);
      expect(route.generateCalls).toHaveLength(1);

      expect(route.persistedAttempts).toHaveLength(1);
      const attempt = route.persistedAttempts[0]!;
      expect(attempt).toEqual({
        sessionId: route.sessionId,
        kind: "initial",
        outcome: "evaluation_failed",
        retryCount: 1,
        retryAllowed: true,
      });
      expect(Object.keys(attempt).sort()).toEqual(
        ["sessionId", "kind", "outcome", "retryCount", "retryAllowed"].sort(),
      );
      expect("reportId" in attempt).toBe(false);
      expect("report" in attempt).toBe(false);
      expect(JSON.stringify(response)).not.toContain("reportId");

      expect(route.session()).toMatchObject({
        phase: "settled",
        settlementState: "settled",
        retryCount: 0,
      });
      await expectNominalTransitionRejected(
        route,
        "evaluation_succeeded",
        "ILLEGAL_TRANSITION",
      );
      expect(route.session()).toMatchObject({
        phase: "settled",
        settlementState: "settled",
        retryCount: 0,
      });
    });
  }

  it("leaves session.expiresAt and every evidence expiresAt byte-identical across the failure and exhausted-retry route trace", async () => {
    const expiresAt = "2026-05-01T18:00:00.000Z";
    const route = createNominalRouteHarness({ expiresAt });
    const expireTrace: string[] = [];
    recordNominalExpiryTrace(route, expireTrace);

    await expectNominalTransition(route, "start");
    recordNominalExpiryTrace(route, expireTrace);
    await expectNominalTransition(route, "end");
    recordNominalExpiryTrace(route, expireTrace);
    await expectNominalTransition(route, "provider_stop_confirmed");
    recordNominalExpiryTrace(route, expireTrace);

    const began = route.spend.beginSettlement(new Date(route.nowIso));
    expect(began.ok).toBe(true);
    route.advanceClockMs(10_000);
    const usage = route.spend.applyUsageEvent(
      nominalRouteUsageEvent(route.sessionId, route.nowIso),
    );
    expect(usage.accepted).toBe(true);
    const decided = route.spend.settle(new Date(route.nowIso), {
      usageComplete: true,
    });
    expect(decided.state).toBe("settled");
    await expectNominalTransition(route, "settle");
    recordNominalExpiryTrace(route, expireTrace);

    route.setGenerator(() => {
      throw new Error("provider unavailable");
    });
    const initialFailure = await route.request("initial");
    expectEvaluationFailed(initialFailure, "EVALUATION_GENERATION_FAILED");
    recordNominalExpiryTrace(route, expireTrace);

    await expectNominalTransition(route, "request_evaluation");
    recordNominalExpiryTrace(route, expireTrace);
    await expectNominalTransition(route, "evaluation_failed");
    recordNominalExpiryTrace(route, expireTrace);

    const retryFailure = await route.request("retry");
    expectEvaluationFailed(retryFailure, "EVALUATION_GENERATION_FAILED");
    recordNominalExpiryTrace(route, expireTrace);

    await expectNominalTransition(route, "retry_evaluation");
    recordNominalExpiryTrace(route, expireTrace);
    await expectNominalTransition(route, "evaluation_failed");
    recordNominalExpiryTrace(route, expireTrace);

    const blockedResponse = await route.request("retry");
    expectRejected(blockedResponse, "EVALUATION_RETRY_EXHAUSTED");
    recordNominalExpiryTrace(route, expireTrace);
    expect(route.session()).toMatchObject({
      phase: "evaluation_failed",
      retryCount: 2,
    });
    expectNominalExpiryTrace(route, expireTrace, expiresAt);
  });

  it("leaves session.expiresAt and every evidence expiresAt byte-identical across the accepted retry route trace", async () => {
    const expiresAt = "2026-05-01T18:00:00.000Z";
    const route = createNominalRouteHarness({ expiresAt });
    const expireTrace: string[] = [];
    recordNominalExpiryTrace(route, expireTrace);

    await driveToTrustedSettlement(route);
    recordNominalExpiryTrace(route, expireTrace);

    route.setGenerator(() => {
      throw new Error("provider unavailable");
    });
    const initialFailure = await route.request("initial");
    expectEvaluationFailed(initialFailure, "EVALUATION_GENERATION_FAILED");
    recordNominalExpiryTrace(route, expireTrace);
    await expectNominalTransition(route, "request_evaluation");
    recordNominalExpiryTrace(route, expireTrace);
    await expectNominalTransition(route, "evaluation_failed");
    recordNominalExpiryTrace(route, expireTrace);

    route.setGenerator((input) =>
      validGeneratorOutput({ sessionId: input.sessionId }),
    );
    const retryResponse = await route.request("retry");
    const report = expectReportReady(retryResponse);
    expect(report.expiresAt).toBe(expiresAt);
    expect(retryResponse.retryCount).toBe(1);
    expectNominalReportValid(route, report);
    recordNominalExpiryTrace(route, expireTrace);

    await expectNominalTransition(route, "retry_evaluation");
    recordNominalExpiryTrace(route, expireTrace);
    await expectNominalTransition(route, "evaluation_succeeded");
    recordNominalExpiryTrace(route, expireTrace);
    expect(route.session()).toMatchObject({
      phase: "report_ready",
      retryCount: 1,
    });
    expectNominalExpiryTrace(route, expireTrace, expiresAt);
  });

  async function captureNominalAcceptedEnd(
    branch: "trusted_settlement" | "explicit_release",
  ): Promise<string> {
    const route = createNominalRouteHarness();
    if (branch === "trusted_settlement") {
      await driveToTrustedSettlement(route);
    } else {
      await driveToExplicitRelease(route);
    }
    const response = await route.request("initial");
    expectReportReady(response);
    await expectNominalTransition(route, "request_evaluation");
    await expectNominalTransition(route, "evaluation_succeeded");
    return JSON.stringify({
      phaseHistory: route.phaseHistory,
      response,
      persistedAttempts: route.persistedAttempts,
      generatorInputs: route.generateCalls,
      session: route.session(),
    });
  }

  it("produces byte-identical accepted-end trace and report JSON across repeated deterministic runs", async () => {
    for (const branch of [
      "trusted_settlement",
      "explicit_release",
    ] as const) {
      const first = await captureNominalAcceptedEnd(branch);
      const second = await captureNominalAcceptedEnd(branch);
      expect(second).toBe(first);
    }
  });
});
