import { describe, expect, it } from "vitest";

import {
  ERROR_CODES,
  EVALUATION_RETRY_MAXIMUM,
  REPORT_ITEM_KINDS,
  REPORT_TTL_HOURS,
} from "../lib/contracts";
import type {
  Clock,
  EvidenceRecord,
  ReportItem,
  ReportRecord,
  SessionRecord,
  SettledOrReleasedSession,
} from "../lib/contracts";
import {
  COMPLETED_REPORT_FIXTURE,
  EVIDENCE_FIXTURES,
  SESSION_BOUNDS_FIXTURE,
  SESSION_CREATION_RESPONSE_FIXTURE,
  SOURCE_SELECTIONS_FIXTURE,
  STATEMENT_SUMMARY_EVIDENCE_FIXTURE,
} from "../lib/contracts/fixtures";
import {
  EVALUATION_FAILURE_REASONS,
  EVALUATION_REASON_ERROR_CODES,
  EvaluationError,
  FAIRNESS_FAILURE_CLASSES,
  RuleBasedFairnessGuard,
  createEvaluator,
  createInMemoryReportStore,
  isEvaluationError,
  validateReportContent,
  validateReportGrounding,
} from "../lib/evaluation";
import type { FairnessFailureClass } from "../lib/evaluation";

const SESSION_ID = SESSION_CREATION_RESPONSE_FIXTURE.sessionId;
const EVALUATION_NOW = "2026-01-01T00:00:40.000Z";
const EVIDENCE: EvidenceRecord[] = [...EVIDENCE_FIXTURES];

function fixedClock(now = EVALUATION_NOW): Clock {
  return { nowServer: () => new Date(now) };
}

function makeSession(overrides: Partial<SessionRecord> = {}): SessionRecord {
  return {
    sessionId: SESSION_ID,
    recoveryCookieHash: "recovery-cookie-hash-fixture-1",
    capabilityChainHeadHash: "capability-hash-fixture-2",
    capabilityChainHeadIssuedAtServer: "2026-01-01T00:00:00.000Z",
    phase: "settled",
    bounds: SESSION_BOUNDS_FIXTURE,
    sourceSelections: { ...SOURCE_SELECTIONS_FIXTURE },
    authorizationGeneration: 2,
    warningReason: "none",
    limitState: "none",
    reservationState: "settled",
    settlementState: "settled",
    ledgerEntryIds: ["ledger-entry-fixture-1"],
    retryCount: 0,
    reportId: null,
    createdAtServer: "2026-01-01T00:00:00.000Z",
    expiresAtServer: "2026-01-02T00:00:00.000Z",
    ...overrides,
  };
}

function settledSession(
  overrides: Partial<SessionRecord> = {},
): SettledOrReleasedSession {
  return makeSession(overrides) as SettledOrReleasedSession;
}

function cloneReport(report: ReportRecord): ReportRecord {
  return structuredClone(report);
}

function reportWithItemText(text: string): ReportRecord {
  const report = cloneReport(COMPLETED_REPORT_FIXTURE);
  report.strengths[0] = { ...report.strengths[0], text };
  return report;
}

function reportWithSectionText(
  section: "strengths" | "opportunities" | "nextActions",
  text: string,
): ReportRecord {
  const report = cloneReport(COMPLETED_REPORT_FIXTURE);
  report[section][0] = { ...report[section][0], text };
  return report;
}

function captureEvaluationError(fn: () => unknown): EvaluationError {
  let caught: unknown;
  try {
    fn();
  } catch (error) {
    caught = error;
  }
  expect(caught).toBeInstanceOf(EvaluationError);
  return caught as EvaluationError;
}

function crossSessionEvidence(
  overrides: Partial<EvidenceRecord> = {},
): EvidenceRecord {
  return {
    ...STATEMENT_SUMMARY_EVIDENCE_FIXTURE,
    evidenceId: "evidence-fixture-cross",
    sessionId: "session-fixture-other",
    ...overrides,
  } as EvidenceRecord;
}

function expiredEvidence(): EvidenceRecord {
  return {
    ...STATEMENT_SUMMARY_EVIDENCE_FIXTURE,
    evidenceId: "evidence-fixture-expired",
    recordedAtServer: "2025-12-31T23:59:00.000Z",
    expiresAtServer: "2026-01-01T00:00:00.000Z",
  } as EvidenceRecord;
}

describe("evaluator report content", () => {
  it("returns a complete, grounded report for a settled session", async () => {
    const evaluator = createEvaluator({ clock: fixedClock() });
    const report = await evaluator.evaluate(settledSession(), EVIDENCE);

    expect(report.sessionId).toBe(SESSION_ID);
    expect(report.reportId.length).toBeGreaterThan(0);
    expect(report.createdAtServer).toBe(EVALUATION_NOW);
    expect(
      (Date.parse(report.expiresAtServer) -
        Date.parse(report.createdAtServer)) /
        3600000,
    ).toBe(REPORT_TTL_HOURS);
    expect(report.strengths.length).toBeGreaterThan(0);
    expect(report.opportunities.length).toBeGreaterThan(0);
    expect(report.nextActions.length).toBeGreaterThan(0);
    expect(report.limitations.length).toBeGreaterThan(0);
    expect(report.fairnessBoundary.trim().length).toBeGreaterThan(0);
    expect(report.rehearsalOnlyDisclaimer.trim().length).toBeGreaterThan(0);

    const evidenceIds = new Set(EVIDENCE.map((record) => record.evidenceId));
    const items = [
      ...report.strengths,
      ...report.opportunities,
      ...report.nextActions,
    ];
    for (const item of items) {
      expect(REPORT_ITEM_KINDS).toContain(item.kind);
      expect(item.itemId.length).toBeGreaterThan(0);
      expect(item.text.trim().length).toBeGreaterThan(0);
      expect(item.evidenceIds.length).toBeGreaterThan(0);
      for (const evidenceId of item.evidenceIds) {
        expect(evidenceIds.has(evidenceId)).toBe(true);
      }
    }
    expect(new Set(items.map((item) => item.itemId)).size).toBe(items.length);
    expect(new RuleBasedFairnessGuard().validate(report)).toEqual({
      valid: true,
      violations: [],
    });
  });

  it("accepts a released session", async () => {
    const evaluator = createEvaluator({ clock: fixedClock() });
    const session = settledSession({
      phase: "released",
      settlementState: "released",
      reservationState: "released",
    });

    const report = await evaluator.evaluate(session, EVIDENCE);
    expect(report.sessionId).toBe(SESSION_ID);
  });

  it("does not mutate the session or evidence records", async () => {
    const session = settledSession();
    const evidence = structuredClone(EVIDENCE);
    const sessionSnapshot = JSON.stringify(session);
    const evidenceSnapshot = JSON.stringify(evidence);
    const evaluator = createEvaluator({ clock: fixedClock() });

    await evaluator.evaluate(session, evidence);

    expect(JSON.stringify(session)).toBe(sessionSnapshot);
    expect(JSON.stringify(evidence)).toBe(evidenceSnapshot);
  });

  it("returns frozen report content", async () => {
    const evaluator = createEvaluator({ clock: fixedClock() });
    const report = await evaluator.evaluate(settledSession(), EVIDENCE);

    expect(Object.isFrozen(report)).toBe(true);
    expect(Object.isFrozen(report.strengths)).toBe(true);
    expect(Object.isFrozen(report.strengths[0].evidenceIds)).toBe(true);
  });
});

describe("settlement prerequisite", () => {
  for (const settlementState of [
    "not_started",
    "settling",
    "blocked_unsettled",
  ] as const) {
    it(`rejects a ${settlementState} session with evaluation_not_authorized`, async () => {
      const evaluator = createEvaluator({ clock: fixedClock() });
      const session = makeSession({
        settlementState,
      }) as unknown as SettledOrReleasedSession;

      await expect(evaluator.evaluate(session, EVIDENCE)).rejects.toMatchObject({
        reason: "not_settled",
        code: "evaluation_not_authorized",
      });
    });
  }

  it("maps the settlement rejection to a closed contract error code", () => {
    expect(EVALUATION_REASON_ERROR_CODES.not_settled).toBe(
      "evaluation_not_authorized",
    );
    expect(ERROR_CODES).toContain(
      EVALUATION_REASON_ERROR_CODES.not_settled,
    );
  });
});

describe("retry accounting", () => {
  it("honors retry counts 0, 1, and 2", async () => {
    for (const retryCount of [0, 1, 2] as const) {
      const evaluator = createEvaluator({ clock: fixedClock() });
      const report = await evaluator.evaluate(
        settledSession({ retryCount }),
        EVIDENCE,
      );
      expect(report.sessionId).toBe(SESSION_ID);
    }
  });

  it("rejects an exhausted retry with retry_limit_reached", async () => {
    const evaluator = createEvaluator({ clock: fixedClock() });
    const session = settledSession({
      retryCount: (EVALUATION_RETRY_MAXIMUM + 1) as 0,
    });

    await expect(evaluator.evaluate(session, EVIDENCE)).rejects.toMatchObject({
      reason: "retry_limit_reached",
      code: "retry_limit_reached",
    });
  });

  it("rejects malformed retry counts", async () => {
    const evaluator = createEvaluator({ clock: fixedClock() });
    for (const retryCount of [-1, 1.5]) {
      const session = makeSession({
        retryCount: retryCount as 0,
      }) as unknown as SettledOrReleasedSession;
      await expect(
        evaluator.evaluate(session, EVIDENCE),
      ).rejects.toMatchObject({
        reason: "malformed",
        code: "malformed_request",
      });
    }
  });
});

describe("report grounding", () => {
  it("accepts a grounded fixture report", () => {
    const validated = validateReportGrounding(
      COMPLETED_REPORT_FIXTURE,
      EVIDENCE,
      new Date(EVALUATION_NOW),
    );
    expect(validated).toBe(COMPLETED_REPORT_FIXTURE);
  });

  it("rejects an item with a disallowed item kind", () => {
    const report = cloneReport(COMPLETED_REPORT_FIXTURE);
    report.strengths[0] = {
      ...report.strengths[0],
      kind: "score" as ReportItem["kind"],
    };

    const error = captureEvaluationError(() =>
      validateReportGrounding(report, EVIDENCE, new Date(EVALUATION_NOW)),
    );
    expect(error.reason).toBe("invalid_item_kind");
    expect(error.code).toBe("malformed_request");
  });

  it("rejects an item with no evidence ids", () => {
    const report = cloneReport(COMPLETED_REPORT_FIXTURE);
    report.strengths[0] = { ...report.strengths[0], evidenceIds: [] };

    const error = captureEvaluationError(() =>
      validateReportGrounding(report, EVIDENCE, new Date(EVALUATION_NOW)),
    );
    expect(error.reason).toBe("ungrounded_item");
    expect(error.code).toBe("malformed_request");
  });

  it("rejects an item citing an unknown evidence id", () => {
    const report = cloneReport(COMPLETED_REPORT_FIXTURE);
    report.strengths[0] = {
      ...report.strengths[0],
      evidenceIds: ["evidence-fixture-unknown"],
    };

    const error = captureEvaluationError(() =>
      validateReportGrounding(report, EVIDENCE, new Date(EVALUATION_NOW)),
    );
    expect(error.reason).toBe("ungrounded_item");
    expect(error.code).toBe("malformed_request");
  });

  it("rejects an item citing cross-session evidence", () => {
    const report = cloneReport(COMPLETED_REPORT_FIXTURE);
    const foreign = crossSessionEvidence();
    report.strengths[0] = {
      ...report.strengths[0],
      evidenceIds: [foreign.evidenceId],
    };

    const error = captureEvaluationError(() =>
      validateReportGrounding(
        report,
        [...EVIDENCE, foreign],
        new Date(EVALUATION_NOW),
      ),
    );
    expect(error.reason).toBe("evidence_cross_session");
    expect(error.code).toBe("invalid_capability");
  });

  it("rejects an item citing expired evidence", () => {
    const report = cloneReport(COMPLETED_REPORT_FIXTURE);
    const expired = expiredEvidence();
    report.strengths[0] = {
      ...report.strengths[0],
      evidenceIds: [expired.evidenceId],
    };

    const error = captureEvaluationError(() =>
      validateReportGrounding(
        report,
        [...EVIDENCE, expired],
        new Date(EVALUATION_NOW),
      ),
    );
    expect(error.reason).toBe("evidence_expired");
    expect(error.code).toBe("session_expired");
  });

  it("rejects an incomplete report missing a required section", () => {
    const report = cloneReport(COMPLETED_REPORT_FIXTURE);
    report.nextActions = [];

    const error = captureEvaluationError(() =>
      validateReportContent(report),
    );
    expect(error.reason).toBe("malformed");
    expect(error.code).toBe("malformed_request");
  });

  it("rejects an item with a duplicate item id", () => {
    const report = cloneReport(COMPLETED_REPORT_FIXTURE);
    report.opportunities[0] = {
      ...report.opportunities[0],
      itemId: report.strengths[0].itemId,
    };

    const error = captureEvaluationError(() =>
      validateReportContent(report),
    );
    expect(error.reason).toBe("malformed");
  });
});

describe("evaluator evidence rejection", () => {
  it("rejects an empty evidence list", async () => {
    const evaluator = createEvaluator({ clock: fixedClock() });
    await expect(evaluator.evaluate(settledSession(), [])).rejects.toMatchObject(
      {
        reason: "malformed",
        code: "malformed_request",
      },
    );
  });

  it("rejects cross-session evidence", async () => {
    const evaluator = createEvaluator({ clock: fixedClock() });
    await expect(
      evaluator.evaluate(settledSession(), [
        ...EVIDENCE,
        crossSessionEvidence(),
      ]),
    ).rejects.toMatchObject({
      reason: "evidence_cross_session",
      code: "invalid_capability",
    });
  });

  it("rejects expired evidence", async () => {
    const evaluator = createEvaluator({ clock: fixedClock() });
    await expect(
      evaluator.evaluate(settledSession(), [...EVIDENCE, expiredEvidence()]),
    ).rejects.toMatchObject({
      reason: "evidence_expired",
      code: "session_expired",
    });
  });

  it("rejects unsupported evidence kinds", async () => {
    const evaluator = createEvaluator({ clock: fixedClock() });
    const unsupported = {
      ...STATEMENT_SUMMARY_EVIDENCE_FIXTURE,
      evidenceId: "evidence-fixture-unsupported",
      kind: "unsupported_kind",
    } as unknown as EvidenceRecord;
    await expect(
      evaluator.evaluate(settledSession(), [unsupported]),
    ).rejects.toMatchObject({
      reason: "invalid_evidence_kind",
      code: "malformed_request",
    });
  });

  it("rejects an expired session", async () => {
    const evaluator = createEvaluator({
      clock: fixedClock("2026-01-02T00:00:00.000Z"),
    });
    await expect(
      evaluator.evaluate(settledSession(), EVIDENCE),
    ).rejects.toMatchObject({
      reason: "session_expired",
      code: "session_expired",
    });
  });
});

describe("fairness guard", () => {
  const guard = new RuleBasedFairnessGuard();

  const prohibitedCases: Array<{
    name: string;
    text: string;
    failureClass: FairnessFailureClass;
  }> = [
    {
      name: "a protected trait statement",
      text: "The candidate is a woman and her age is a concern.",
      failureClass: "protected_trait",
    },
    {
      name: "a protected trait mention in a limitation",
      text: "The participant's disability affected the response.",
      failureClass: "protected_trait",
    },
    {
      name: "an identity proxy inference",
      text: "The candidate's surname suggests they are foreign.",
      failureClass: "identity_proxy",
    },
    {
      name: "an appearance judgment",
      text: "The candidate appeared well-groomed and attractive.",
      failureClass: "appearance_accent",
    },
    {
      name: "an accent judgment",
      text: "The candidate has a strong accent.",
      failureClass: "appearance_accent",
    },
    {
      name: "a socioeconomic signal",
      text: "The candidate comes from a low-income background.",
      failureClass: "socioeconomic",
    },
    {
      name: "negative treatment of absent camera context",
      text: "The camera was off, so the participant is weak.",
      failureClass: "optional_context_negative",
    },
    {
      name: "negative treatment of absent screen context",
      text: "The participant did not share the screen, so the evaluation is incomplete.",
      failureClass: "optional_context_negative",
    },
  ];

  for (const { name, text, failureClass } of prohibitedCases) {
    it(`rejects ${name} with a redacted failure class`, () => {
      const offendingText = `${text} secret-marker-123`;
      const result = guard.validate(reportWithItemText(offendingText));

      expect(result.valid).toBe(false);
      expect(result.violations).toContain(failureClass);
      expect(FAIRNESS_FAILURE_CLASSES).toContain(failureClass);
      expect(JSON.stringify(result)).not.toContain("secret-marker-123");
      expect(JSON.stringify(result)).not.toContain(text);
    });
  }

  it("scans every report section, not only strengths", () => {
    expect(
      guard.validate(
        reportWithSectionText(
          "opportunities",
          "The candidate comes from a low-income background.",
        ),
      ).valid,
    ).toBe(false);
    expect(
      guard.validate(
        reportWithSectionText(
          "nextActions",
          "The candidate has a strong accent.",
        ),
      ).valid,
    ).toBe(false);

    const limitationReport = cloneReport(COMPLETED_REPORT_FIXTURE);
    limitationReport.limitations = [
      ...limitationReport.limitations,
      "The candidate is a man.",
    ];
    expect(guard.validate(limitationReport).valid).toBe(false);

    const boundaryReport = cloneReport(COMPLETED_REPORT_FIXTURE);
    boundaryReport.fairnessBoundary = "The candidate is a woman.";
    expect(guard.validate(boundaryReport).valid).toBe(false);
  });

  it("allows the canonical completed report fixture", () => {
    expect(guard.validate(COMPLETED_REPORT_FIXTURE)).toEqual({
      valid: true,
      violations: [],
    });
  });

  it("allows neutral optional-context limitations", () => {
    const report = cloneReport(COMPLETED_REPORT_FIXTURE);
    report.limitations = [
      "Optional camera context was not selected; no conclusion is drawn from it.",
      "Optional screen context was not recorded; no conclusion is drawn from it.",
    ];

    expect(guard.validate(report)).toEqual({ valid: true, violations: [] });
  });

  it("rejects a non-report value with a redacted structural class", () => {
    const result = guard.validate(null as unknown as ReportRecord);
    expect(result.valid).toBe(false);
    expect(result.violations).toEqual(["malformed_report"]);
  });

  it("rejects prohibited evidence content during evaluation without echoing it", async () => {
    const evaluator = createEvaluator({ clock: fixedClock() });
    const unfair: EvidenceRecord = {
      ...STATEMENT_SUMMARY_EVIDENCE_FIXTURE,
      evidenceId: "evidence-fixture-unfair",
      statementSummary: "The candidate is a woman. secret-marker-123",
    } as EvidenceRecord;

    let caught: unknown;
    try {
      await evaluator.evaluate(settledSession(), [...EVIDENCE, unfair]);
    } catch (error) {
      caught = error;
    }
    expect(isEvaluationError(caught)).toBe(true);
    const error = caught as EvaluationError;
    expect(error.reason).toBe("fairness_violation");
    expect(error.failureClass).toBe("protected_trait");
    expect(error.message).not.toContain("secret-marker-123");
    expect(error.message).not.toContain("woman");
    expect(error.code).toBe("malformed_request");
  });
});

describe("optional context limitations", () => {
  it("records absent optional camera and screen context as limitations, never negatives", async () => {
    const evaluator = createEvaluator({ clock: fixedClock() });
    const session = settledSession({
      sourceSelections: { microphone: true, camera: false, screen: false },
    });
    const report = await evaluator.evaluate(session, [
      STATEMENT_SUMMARY_EVIDENCE_FIXTURE,
    ]);

    expect(
      report.limitations.some((limitation) => /camera/i.test(limitation)),
    ).toBe(true);
    expect(
      report.limitations.some((limitation) => /screen/i.test(limitation)),
    ).toBe(true);
    expect(new RuleBasedFairnessGuard().validate(report).valid).toBe(true);
    for (const item of [
      ...report.strengths,
      ...report.opportunities,
      ...report.nextActions,
    ]) {
      expect(item.text).not.toMatch(/\b(camera|screen)\b/i);
    }
  });

  it("records a selected but unrecorded optional source as a limitation", async () => {
    const evaluator = createEvaluator({ clock: fixedClock() });
    const session = settledSession({
      sourceSelections: { microphone: true, camera: true, screen: true },
    });
    const report = await evaluator.evaluate(session, [
      STATEMENT_SUMMARY_EVIDENCE_FIXTURE,
    ]);

    expect(
      report.limitations.some(
        (limitation) =>
          /camera/i.test(limitation) && /not recorded/i.test(limitation),
      ),
    ).toBe(true);
    expect(
      report.limitations.some(
        (limitation) =>
          /screen/i.test(limitation) && /not recorded/i.test(limitation),
      ),
    ).toBe(true);
    expect(new RuleBasedFairnessGuard().validate(report).valid).toBe(true);
  });

  it("does not add a camera limitation when camera context was recorded", async () => {
    const evaluator = createEvaluator({ clock: fixedClock() });
    const report = await evaluator.evaluate(settledSession(), EVIDENCE);

    expect(
      report.limitations.some((limitation) => /camera/i.test(limitation)),
    ).toBe(false);
  });
});

describe("immutable report store", () => {
  function storeReport(
    overrides: Partial<ReportRecord> = {},
  ): ReportRecord {
    return { ...cloneReport(COMPLETED_REPORT_FIXTURE), ...overrides };
  }

  it("stores a frozen report and never extends its timestamps on retrieval", () => {
    const store = createInMemoryReportStore();
    const report = storeReport();
    const saved = store.save(report);

    expect(saved).toEqual(report);
    expect(Object.isFrozen(saved)).toBe(true);
    expect(Object.isFrozen(saved.strengths[0].evidenceIds)).toBe(true);

    const beforeExpiry = new Date(Date.parse(report.expiresAtServer) - 1000);
    const retrieved = store.retrieve(SESSION_ID, beforeExpiry);
    expect(retrieved?.createdAtServer).toBe(report.createdAtServer);
    expect(retrieved?.expiresAtServer).toBe(report.expiresAtServer);

    const atExpiry = new Date(Date.parse(report.expiresAtServer));
    expect(store.retrieve(SESSION_ID, atExpiry)).toBeNull();
    expect(store.retrieveById(report.reportId, atExpiry)).toBeNull();
    expect(store.findStored(SESSION_ID)?.createdAtServer).toBe(
      report.createdAtServer,
    );
    expect(store.findStored(SESSION_ID)?.expiresAtServer).toBe(
      report.expiresAtServer,
    );
  });

  it("rejects a retry that attempts to extend a stored report expiry", () => {
    const store = createInMemoryReportStore();
    const createdAt = Date.parse(COMPLETED_REPORT_FIXTURE.createdAtServer);
    const original = store.save(
      storeReport({
        expiresAtServer: new Date(createdAt + 20 * 3600_000).toISOString(),
      }),
    );
    const extended = storeReport({
      expiresAtServer: new Date(createdAt + 21 * 3600_000).toISOString(),
    });

    const error = captureEvaluationError(() => store.save(extended));
    expect(error.reason).toBe("report_immutable");
    expect(error.code).toBe("malformed_request");
    expect(store.findStored(SESSION_ID)?.expiresAtServer).toBe(
      original.expiresAtServer,
    );
  });

  it("rejects a second report for the same session or report id", () => {
    const store = createInMemoryReportStore();
    const original = store.save(storeReport());
    const conflicting = storeReport({ reportId: "report-fixture-2" });

    expect(() => store.save(conflicting)).toThrow(EvaluationError);
    expect(store.findStored(SESSION_ID)?.reportId).toBe(original.reportId);

    const duplicateId = storeReport({
      sessionId: "session-fixture-other",
    });
    const error = captureEvaluationError(() => store.save(duplicateId));
    expect(error.reason).toBe("report_immutable");
  });

  it("treats an identical save as idempotent", () => {
    const store = createInMemoryReportStore();
    const report = storeReport();
    const first = store.save(report);
    const second = store.save(report);

    expect(second).toBe(first);
    expect(store.list()).toHaveLength(1);
  });

  it("rejects a report whose expiry exceeds the 24 hour ceiling", () => {
    const store = createInMemoryReportStore();
    const report = storeReport({
      expiresAtServer: new Date(
        Date.parse(COMPLETED_REPORT_FIXTURE.createdAtServer) +
          (REPORT_TTL_HOURS + 1) * 3600_000,
      ).toISOString(),
    });

    const error = captureEvaluationError(() => store.save(report));
    expect(error.reason).toBe("malformed");
  });

  it("rejects a report containing an ungrounded item", () => {
    const store = createInMemoryReportStore();
    const report = cloneReport(COMPLETED_REPORT_FIXTURE);
    report.strengths[0] = { ...report.strengths[0], evidenceIds: [] };

    const error = captureEvaluationError(() => store.save(report));
    expect(error.reason).toBe("ungrounded_item");
  });
});

describe("evaluation retry with a report store", () => {
  it("reuses the stored report without extending createdAt or expiry", async () => {
    let now = new Date(EVALUATION_NOW);
    const clock: Clock = { nowServer: () => new Date(now.getTime()) };
    const store = createInMemoryReportStore();
    const evaluator = createEvaluator({ clock, reportStore: store });

    const first = await evaluator.evaluate(settledSession(), EVIDENCE);
    now = new Date(now.getTime() + 2 * 3600 * 1000);
    const retried = await evaluator.evaluate(
      settledSession({ retryCount: 1 }),
      EVIDENCE,
    );

    expect(retried.createdAtServer).toBe(first.createdAtServer);
    expect(retried.expiresAtServer).toBe(first.expiresAtServer);
    expect(store.retrieve(SESSION_ID, now)).toEqual(first);
  });
});

describe("evaluation failure code mapping", () => {
  it("maps every evaluation failure reason to a closed contract code", () => {
    for (const reason of EVALUATION_FAILURE_REASONS) {
      expect(ERROR_CODES).toContain(EVALUATION_REASON_ERROR_CODES[reason]);
    }
  });
});
