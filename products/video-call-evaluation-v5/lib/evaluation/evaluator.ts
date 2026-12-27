/**
 * Deterministic rehearsal evaluator (C1, MAMBO-57569-04-C1EVALUATION).
 *
 * `InMemoryEvaluator` implements the contract `Evaluator` seam:
 * `evaluate(session, evidence)` evaluates a settled or explicitly released
 * session against validated same-session evidence and returns a grounded,
 * fairness-bounded `ReportRecord`.
 *
 * Preconditions and accounting enforced before a report is produced:
 * - the session projection must be `settled` or `released`
 *   (`evaluation_not_authorized` otherwise);
 * - `retryCount` in `0..2` is honored and exhausted retries reject with
 *   `retry_limit_reached`;
 * - every evidence record must be same-session, unexpired, well formed, and
 *   free of prohibited fairness content;
 * - every report item cites at least one valid same-session evidence id.
 *
 * Evaluation never mutates evidence, session, or a stored report, and the
 * report's creation and expiry timestamps are fixed at evaluation time.
 */

import {
  EVALUATION_RETRY_MAXIMUM,
  PHASES,
  REPORT_TTL_HOURS,
  SOURCE_KINDS,
} from "../contracts";
import type {
  Clock,
  EvaluationRetryCount,
  Evaluator,
  EvidenceId,
  EvidenceRecord,
  FairnessGuard,
  ReportItem,
  ReportItemKind,
  ReportRecord,
  SessionId,
  SettledOrReleasedSession,
  SourceKind,
} from "../contracts";
import { EvaluationError } from "./errors";
import { evidenceText, validateEvidenceForSession } from "./evidence";
import {
  FAIRNESS_FAILURE_CLASSES,
  RuleBasedFairnessGuard,
  classifyFairnessText,
} from "./fairness";
import type { FairnessFailureClass } from "./fairness";
import { freezeReport, isReportExpired, validateReportContent, validateReportGrounding } from "./report";
import type { ReportStore } from "./report-store";

const HOUR_MS = 60 * 60 * 1000;
const REPORT_TTL_MS = REPORT_TTL_HOURS * HOUR_MS;

export interface EvaluatorDependencies {
  /** Injected deterministic server clock; browser clocks are never used. */
  clock: Clock;
  /** Optional fairness guard; defaults to the deterministic rule-based guard. */
  fairnessGuard?: FairnessGuard;
  /** Optional immutable report store; when present a retry reuses the stored report. */
  reportStore?: ReportStore;
  /** Optional deterministic report-id factory. */
  generateReportId?: (
    sessionId: SessionId,
    retryCount: EvaluationRetryCount,
  ) => string;
}

function isPlainObject(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

function requireString(
  value: unknown,
  field: string,
  sessionId: SessionId | null,
): string {
  if (typeof value !== "string" || value.trim().length === 0) {
    throw new EvaluationError(
      "malformed",
      `${field} must be a non-empty string`,
      { sessionId },
    );
  }
  return value;
}

function parseTimestamp(
  value: unknown,
  field: string,
  sessionId: SessionId,
): number {
  if (typeof value !== "string" || value.trim().length === 0) {
    throw new EvaluationError("malformed", `${field} must be an ISO timestamp`, {
      sessionId,
    });
  }
  const parsed = Date.parse(value);
  if (!Number.isFinite(parsed)) {
    throw new EvaluationError("malformed", `${field} must be an ISO timestamp`, {
      sessionId,
    });
  }
  return parsed;
}

interface ValidatedSession {
  session: SettledOrReleasedSession;
  retryCount: EvaluationRetryCount;
  sessionId: SessionId;
}

function validateSessionProjection(raw: unknown, now: Date): ValidatedSession {
  if (!isPlainObject(raw)) {
    throw new EvaluationError(
      "malformed",
      "session projection must be an object",
    );
  }
  const sessionId = requireString(raw.sessionId, "sessionId", null);

  if (raw.settlementState !== "settled" && raw.settlementState !== "released") {
    throw new EvaluationError(
      "not_settled",
      "evaluation requires a settled or released session",
      { sessionId },
    );
  }

  if (
    typeof raw.phase !== "string" ||
    !(PHASES as readonly string[]).includes(raw.phase)
  ) {
    throw new EvaluationError("malformed", "session phase is invalid", {
      sessionId,
    });
  }
  if (raw.phase === "expired") {
    throw new EvaluationError("session_expired", "session is expired", {
      sessionId,
    });
  }

  const expiresAt = parseTimestamp(
    raw.expiresAtServer,
    "expiresAtServer",
    sessionId,
  );
  if (now.getTime() >= expiresAt) {
    throw new EvaluationError("session_expired", "session is expired", {
      sessionId,
    });
  }

  if (
    typeof raw.retryCount !== "number" ||
    !Number.isInteger(raw.retryCount) ||
    raw.retryCount < 0
  ) {
    throw new EvaluationError(
      "malformed",
      "session retryCount must be a non-negative integer",
      { sessionId },
    );
  }
  if (raw.retryCount > EVALUATION_RETRY_MAXIMUM) {
    throw new EvaluationError(
      "retry_limit_reached",
      "evaluation retry limit reached",
      { sessionId },
    );
  }

  if (!isPlainObject(raw.sourceSelections)) {
    throw new EvaluationError(
      "malformed",
      "session sourceSelections must be an object",
      { sessionId },
    );
  }
  for (const sourceKind of SOURCE_KINDS) {
    if (typeof raw.sourceSelections[sourceKind] !== "boolean") {
      throw new EvaluationError(
        "malformed",
        "session sourceSelections is incomplete",
        { sessionId },
      );
    }
  }

  return {
    session: raw as unknown as SettledOrReleasedSession,
    retryCount: raw.retryCount as EvaluationRetryCount,
    sessionId,
  };
}

interface ReportBuilder {
  readonly nextItem: (
    kind: ReportItemKind,
    text: string,
    evidenceIds: EvidenceId[],
  ) => ReportItem;
}

function createReportBuilder(): ReportBuilder {
  let sequence = 0;
  return {
    nextItem(kind, text, evidenceIds) {
      sequence += 1;
      return {
        itemId: `report-item-${sequence}`,
        kind,
        text,
        evidenceIds: [...evidenceIds],
      };
    },
  };
}

function idsOfKind(
  evidence: EvidenceRecord[],
  kind: EvidenceRecord["kind"],
): EvidenceId[] {
  return evidence
    .filter((record) => record.kind === kind)
    .map((record) => record.evidenceId);
}

function hasVisualEvidence(
  evidence: EvidenceRecord[],
  sourceKind: SourceKind,
): boolean {
  return evidence.some(
    (record) =>
      record.kind === "transmitted_visual_observation" &&
      record.sourceKind === sourceKind,
  );
}

function buildReport(
  session: SettledOrReleasedSession,
  evidence: EvidenceRecord[],
  createdAt: Date,
  reportId: string,
): ReportRecord {
  const statementIds = idsOfKind(evidence, "statement_summary");
  const lifecycleIds = idsOfKind(evidence, "lifecycle_event");
  const interviewIds = idsOfKind(evidence, "interview_event");
  const visualIds = idsOfKind(evidence, "transmitted_visual_observation");
  const eventIds = [...lifecycleIds, ...interviewIds];
  const allIds = evidence.map((record) => record.evidenceId);
  const { nextItem } = createReportBuilder();

  const strengths: ReportItem[] = [];
  if (statementIds.length > 0) {
    strengths.push(
      nextItem(
        "observation",
        "The session recorded a statement summary for review.",
        statementIds,
      ),
    );
  }
  if (interviewIds.length > 0) {
    strengths.push(
      nextItem(
        "observation",
        "The session recorded interview event evidence from the active session.",
        interviewIds,
      ),
    );
  }
  if (lifecycleIds.length > 0) {
    strengths.push(
      nextItem(
        "observation",
        "The session recorded lifecycle event evidence from the active session.",
        lifecycleIds,
      ),
    );
  }
  if (visualIds.length > 0) {
    strengths.push(
      nextItem(
        "observation",
        "The session recorded a transmitted visual observation from an authorized source.",
        visualIds,
      ),
    );
  }
  if (strengths.length === 0) {
    strengths.push(
      nextItem(
        "observation",
        "The session recorded evidence for this rehearsal.",
        allIds,
      ),
    );
  }

  const opportunities: ReportItem[] = [];
  if (eventIds.length > 0) {
    opportunities.push(
      nextItem(
        "coaching",
        "Expand the recorded event evidence with a concrete example in the next rehearsal.",
        eventIds,
      ),
    );
  }
  if (statementIds.length > 0) {
    opportunities.push(
      nextItem(
        "coaching",
        "Add a concrete example to the statement summary in the next rehearsal.",
        statementIds,
      ),
    );
  }
  if (visualIds.length > 0) {
    opportunities.push(
      nextItem(
        "coaching",
        "Review the transmitted visual observation and refine the next rehearsal response.",
        visualIds,
      ),
    );
  }
  if (opportunities.length === 0) {
    opportunities.push(
      nextItem(
        "coaching",
        "Refine the next rehearsal using the recorded evidence.",
        allIds,
      ),
    );
  }

  const nextActions: ReportItem[] = [];
  if (interviewIds.length > 0) {
    nextActions.push(
      nextItem(
        "next_action",
        "Review the linked interview evidence and repeat the rehearsal.",
        interviewIds,
      ),
    );
  }
  if (lifecycleIds.length > 0) {
    nextActions.push(
      nextItem(
        "next_action",
        "Review the linked lifecycle evidence and confirm the session state.",
        lifecycleIds,
      ),
    );
  }
  if (statementIds.length > 0) {
    nextActions.push(
      nextItem(
        "next_action",
        "Review the linked statement summary and return to setup.",
        statementIds,
      ),
    );
  }
  if (visualIds.length > 0) {
    nextActions.push(
      nextItem(
        "next_action",
        "Review the linked visual observation and return to setup.",
        visualIds,
      ),
    );
  }
  if (nextActions.length === 0) {
    nextActions.push(
      nextItem(
        "next_action",
        "Return to setup and run a fresh rehearsal after reviewing the linked evidence.",
        allIds,
      ),
    );
  }

  const limitations: string[] = [
    "Only evidence recorded in this session is considered.",
  ];
  const cameraSelected = session.sourceSelections.camera === true;
  const screenSelected = session.sourceSelections.screen === true;
  if (!cameraSelected) {
    limitations.push(
      "Optional camera context was not selected; no conclusion is drawn from it.",
    );
  } else if (!hasVisualEvidence(evidence, "camera")) {
    limitations.push(
      "Optional camera context was not recorded; no conclusion is drawn from it.",
    );
  }
  if (!screenSelected) {
    limitations.push(
      "Optional screen context was not selected; no conclusion is drawn from it.",
    );
  } else if (!hasVisualEvidence(evidence, "screen")) {
    limitations.push(
      "Optional screen context was not recorded; no conclusion is drawn from it.",
    );
  }

  const expiresAt = new Date(createdAt.getTime() + REPORT_TTL_MS);
  return {
    reportId,
    sessionId: session.sessionId,
    createdAtServer: createdAt.toISOString(),
    expiresAtServer: expiresAt.toISOString(),
    strengths,
    opportunities,
    nextActions,
    limitations,
    fairnessBoundary:
      "This report is limited to the session's recorded evidence and does not assess or infer personal characteristics.",
    rehearsalOnlyDisclaimer:
      "This rehearsal is for practice only and is not a hiring, assessment, or performance decision.",
  };
}

function fairnessFailureClass(
  violations: readonly string[],
): FairnessFailureClass | null {
  for (const violation of violations) {
    if ((FAIRNESS_FAILURE_CLASSES as readonly string[]).includes(violation)) {
      return violation as FairnessFailureClass;
    }
  }
  return null;
}

/** In-memory `Evaluator` over a fixed deterministic projection. */
export class InMemoryEvaluator implements Evaluator {
  readonly #clock: Clock;
  readonly #fairnessGuard: FairnessGuard;
  readonly #reportStore: ReportStore | null;
  readonly #generateReportId: (
    sessionId: SessionId,
    retryCount: EvaluationRetryCount,
  ) => string;

  constructor(dependencies: EvaluatorDependencies) {
    if (
      typeof dependencies !== "object" ||
      dependencies === null ||
      typeof dependencies.clock?.nowServer !== "function"
    ) {
      throw new TypeError("InMemoryEvaluator requires a clock");
    }
    this.#clock = dependencies.clock;
    this.#fairnessGuard =
      dependencies.fairnessGuard ?? new RuleBasedFairnessGuard();
    this.#reportStore = dependencies.reportStore ?? null;
    this.#generateReportId =
      dependencies.generateReportId ??
      ((sessionId, retryCount) => `report-${sessionId}-${retryCount}`);
  }

  async evaluate(
    session: SettledOrReleasedSession,
    evidence: EvidenceRecord[],
  ): Promise<ReportRecord> {
    const now = this.#clock.nowServer();
    if (!(now instanceof Date) || Number.isNaN(now.getTime())) {
      throw new EvaluationError(
        "malformed",
        "server clock returned an invalid date",
      );
    }

    const { session: validatedSession, retryCount, sessionId } =
      validateSessionProjection(session, now);
    const validatedEvidence = validateEvidenceForSession(
      evidence,
      sessionId,
      now,
    );

    for (const record of validatedEvidence) {
      const failures = classifyFairnessText(evidenceText(record));
      if (failures.length > 0) {
        throw new EvaluationError(
          "fairness_violation",
          "evaluation rejected prohibited fairness content",
          { sessionId, failureClass: failures[0] },
        );
      }
    }

    if (this.#reportStore !== null) {
      const stored = this.#reportStore.findStored(sessionId);
      if (stored !== null) {
        if (isReportExpired(stored, now)) {
          throw new EvaluationError("report_expired", "report is expired", {
            sessionId,
          });
        }
        return stored;
      }
    }

    const report = buildReport(
      validatedSession,
      validatedEvidence,
      now,
      this.#generateReportId(sessionId, retryCount),
    );
    validateReportContent(report);
    validateReportGrounding(report, validatedEvidence, now);

    const fairness = this.#fairnessGuard.validate(report);
    if (!fairness.valid) {
      throw new EvaluationError(
        "fairness_violation",
        "evaluation report failed the fairness boundary",
        {
          sessionId,
          failureClass: fairnessFailureClass(fairness.violations),
        },
      );
    }

    const frozen = freezeReport(report);
    if (this.#reportStore !== null) {
      return this.#reportStore.save(frozen);
    }
    return frozen;
  }
}

/** Constructs the deterministic in-memory evaluator. */
export function createEvaluator(
  dependencies: EvaluatorDependencies,
): InMemoryEvaluator {
  return new InMemoryEvaluator(dependencies);
}
