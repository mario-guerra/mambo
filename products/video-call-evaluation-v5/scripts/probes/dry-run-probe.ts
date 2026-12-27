/**
 * Credential-free dry-run probe (MAMBO-57569-04-C1VALIDATION).
 *
 * Exercises the real C1 pipeline end to end over the canonical golden
 * fixtures: mocked provider/browser boundaries supply fixture samples,
 * `EvidenceStore.validateAndAppend` validates and appends the four evidence
 * kinds, `Evaluator.evaluate` produces a grounded report, and
 * `RetentionScheduler.sweep` expires records deterministically through the
 * C1 retention stores.
 *
 * The probe performs no network access and requests no capture hardware. The
 * default boundaries are deterministic mocks; a caller may inject failing
 * boundaries to prove the probe uses the injected seam.
 */

import {
  EVIDENCE_TTL_HOURS,
  OPERATIONAL_RECORD_TTL_DAYS,
  REPORT_TTL_HOURS,
} from "../../lib/contracts";
import type {
  EvidenceDraft,
  EvidenceId,
  EvidenceRecord,
  OperationalRecord,
  ReportId,
  RetentionSweepResult,
  SessionId,
  SessionState,
  SettledOrReleasedSession,
  SourceKind,
  SourceState,
} from "../../lib/contracts";
import {
  EVIDENCE_FIXTURES,
  INTERVIEW_EVENT_EVIDENCE_FIXTURE,
  LIFECYCLE_EVENT_EVIDENCE_FIXTURE,
  RECOVERY_RESPONSE_FIXTURE,
  SESSION_COMMAND_RESPONSE_FIXTURE,
  SESSION_CREATION_RESPONSE_FIXTURE,
  SNAPSHOT_RESPONSE_FIXTURE,
  STATEMENT_SUMMARY_EVIDENCE_FIXTURE,
  VISUAL_OBSERVATION_EVIDENCE_FIXTURE,
} from "../../lib/contracts/fixtures";
import {
  InMemoryTransmissionProofRegistry,
  createInMemoryEvidenceStore,
} from "../../lib/evidence";
import {
  createEvaluator,
  createInMemoryReportStore,
} from "../../lib/evaluation";
import {
  createEvidenceRetentionStore,
  createOperationalRecordRetentionStore,
  createReportRetentionStore,
  createRetentionScheduler,
} from "../../lib/retention";

const HOUR_MS = 60 * 60 * 1000;
const DAY_MS = 24 * HOUR_MS;

/** Fixed deterministic server clock origin shared by the golden fixtures. */
export const DRY_RUN_NOW = "2026-01-01T00:00:40.000Z";

const SESSION_ID: SessionId = SESSION_CREATION_RESPONSE_FIXTURE.sessionId;

/** Session projection for the evidence store's active-session facts. */
const ACTIVE_SESSION: SessionState = {
  phase: SNAPSHOT_RESPONSE_FIXTURE.phase,
  bounds: SNAPSHOT_RESPONSE_FIXTURE.bounds,
  elapsedSecondsServer: SNAPSHOT_RESPONSE_FIXTURE.elapsedSecondsServer,
  trustedAccruedCents: SNAPSHOT_RESPONSE_FIXTURE.trustedAccruedCents,
  attributableInFlightCents:
    SNAPSHOT_RESPONSE_FIXTURE.attributableInFlightCents,
  spendCapCents: SNAPSHOT_RESPONSE_FIXTURE.spendCapCents,
  warningReason: SNAPSHOT_RESPONSE_FIXTURE.warningReason,
  limitState: SNAPSHOT_RESPONSE_FIXTURE.limitState,
  sourceSelections: SNAPSHOT_RESPONSE_FIXTURE.sourceSelections,
  authorizationGeneration:
    SNAPSHOT_RESPONSE_FIXTURE.authorizationGeneration,
  reservationState: SESSION_COMMAND_RESPONSE_FIXTURE.state.reservationState,
  settlementState: SNAPSHOT_RESPONSE_FIXTURE.settlementState,
  retryCount: SESSION_COMMAND_RESPONSE_FIXTURE.state.retryCount,
};

/** Settled session projection handed to the evaluator. */
const EVALUATION_SESSION: SettledOrReleasedSession = {
  sessionId: SESSION_ID,
  recoveryCookieHash: "recovery-cookie-hash-fixture-1",
  capabilityChainHeadHash: RECOVERY_RESPONSE_FIXTURE.capabilityChainHead,
  capabilityChainHeadIssuedAtServer: "2026-01-01T00:00:00.000Z",
  phase: "settled",
  bounds: SESSION_CREATION_RESPONSE_FIXTURE.bounds,
  sourceSelections: SESSION_CREATION_RESPONSE_FIXTURE.sourceSelections,
  authorizationGeneration:
    SNAPSHOT_RESPONSE_FIXTURE.authorizationGeneration,
  warningReason: SNAPSHOT_RESPONSE_FIXTURE.warningReason,
  limitState: SNAPSHOT_RESPONSE_FIXTURE.limitState,
  reservationState: "settled",
  settlementState: "settled",
  ledgerEntryIds: ["ledger-entry-fixture-1"],
  retryCount: 0,
  reportId: null,
  createdAtServer: "2026-01-01T00:00:00.000Z",
  expiresAtServer: "2026-01-02T00:00:00.000Z",
};

const OPERATIONAL_RECORD: OperationalRecord = {
  recordId: "operational-fixture-1",
  kind: "usage",
  sessionId: SESSION_ID,
  recordedAtServer: DRY_RUN_NOW,
  expiresAtServer: new Date(
    Date.parse(DRY_RUN_NOW) + OPERATIONAL_RECORD_TTL_DAYS * DAY_MS,
  ).toISOString(),
};

/** Boundary sample returned by the mocked provider. */
export interface DryRunStatementSample {
  readonly statementSummary: string;
}

/** Boundary sample returned by the mocked provider for session events. */
export interface DryRunEventSample {
  readonly event: string;
  readonly sourceKind: SourceKind;
  readonly sourceState: SourceState;
}

/** Boundary sample returned by the mocked browser boundary. */
export interface DryRunVisualSample {
  readonly observation: string;
  readonly sourceKind: SourceKind;
  readonly sourceState: SourceState;
  readonly transmissionProofId: string;
}

/** Mocked provider boundary: supplies provider-side fixture context. */
export interface DryRunProviderBoundary {
  readStatementSummary(): Promise<DryRunStatementSample>;
  readLifecycleEvent(): Promise<DryRunEventSample>;
  readInterviewEvent(): Promise<DryRunEventSample>;
}

/** Mocked browser boundary: supplies observed visual context. */
export interface DryRunBrowserBoundary {
  readVisualObservation(): Promise<DryRunVisualSample>;
}

export interface DryRunBoundaries {
  readonly provider: DryRunProviderBoundary;
  readonly browser: DryRunBrowserBoundary;
}

export interface DryRunProbeOptions {
  readonly boundaries?: DryRunBoundaries;
}

export interface DryRunRetentionOutcome {
  readonly atEvaluationTime: RetentionSweepResult;
  readonly afterEvidenceAndReportExpiry: RetentionSweepResult;
  readonly afterOperationalExpiry: RetentionSweepResult;
  readonly repeatedAfterOperationalExpiry: RetentionSweepResult;
}

export interface DryRunProbeOutcome {
  readonly probe: "dry-run";
  readonly credentialFree: true;
  readonly offline: true;
  readonly sessionId: SessionId;
  readonly evidenceIds: EvidenceId[];
  readonly reportId: ReportId;
  readonly reportItemCount: number;
  readonly reportEvidenceLinkCount: number;
  readonly retention: DryRunRetentionOutcome;
}

/** Deterministic mock boundaries backed by the golden fixtures. */
export function createMockDryRunBoundaries(): DryRunBoundaries {
  return {
    provider: {
      async readStatementSummary() {
        return {
          statementSummary:
            STATEMENT_SUMMARY_EVIDENCE_FIXTURE.statementSummary,
        };
      },
      async readLifecycleEvent() {
        return {
          event: LIFECYCLE_EVENT_EVIDENCE_FIXTURE.event,
          sourceKind: LIFECYCLE_EVENT_EVIDENCE_FIXTURE.sourceKind,
          sourceState: LIFECYCLE_EVENT_EVIDENCE_FIXTURE.sourceState,
        };
      },
      async readInterviewEvent() {
        return {
          event: INTERVIEW_EVENT_EVIDENCE_FIXTURE.event,
          sourceKind: INTERVIEW_EVENT_EVIDENCE_FIXTURE.sourceKind,
          sourceState: INTERVIEW_EVENT_EVIDENCE_FIXTURE.sourceState,
        };
      },
    },
    browser: {
      async readVisualObservation() {
        return {
          observation: VISUAL_OBSERVATION_EVIDENCE_FIXTURE.observation,
          sourceKind: VISUAL_OBSERVATION_EVIDENCE_FIXTURE.sourceKind,
          sourceState: VISUAL_OBSERVATION_EVIDENCE_FIXTURE.sourceState,
          transmissionProofId:
            VISUAL_OBSERVATION_EVIDENCE_FIXTURE.transmissionProofId,
        };
      },
    },
  };
}

function fixtureEvidenceIds(): EvidenceId[] {
  const ids = EVIDENCE_FIXTURES.map((record) => record.evidenceId);
  if (ids.length !== 4) {
    throw new Error("dry-run probe expects four golden evidence fixtures");
  }
  return ids;
}

function reportLinkCount(
  sections: readonly { evidenceIds: readonly EvidenceId[] }[],
): number {
  return sections.reduce((total, item) => total + item.evidenceIds.length, 0);
}

/**
 * Runs the offline C1 pipeline once and returns a deterministic summary.
 * Fails if any evidence append, evaluation, or retention invariant breaks.
 */
export async function runDryRunProbe(
  options: DryRunProbeOptions = {},
): Promise<DryRunProbeOutcome> {
  const boundaries = options.boundaries ?? createMockDryRunBoundaries();
  const serverNow = new Date(DRY_RUN_NOW);

  const statement = await boundaries.provider.readStatementSummary();
  const lifecycle = await boundaries.provider.readLifecycleEvent();
  const interview = await boundaries.provider.readInterviewEvent();
  const visual = await boundaries.browser.readVisualObservation();

  const transmissionProofs = new InMemoryTransmissionProofRegistry();
  transmissionProofs.register({
    transmissionProofId: visual.transmissionProofId,
    sessionId: SESSION_ID,
    sourceKind: visual.sourceKind,
    authorizationGeneration: ACTIVE_SESSION.authorizationGeneration,
    transmitted: true,
    transmittedAtServer: VISUAL_OBSERVATION_EVIDENCE_FIXTURE.recordedAtServer,
  });

  const remainingIds = fixtureEvidenceIds();
  const nextEvidenceId = (): EvidenceId => {
    const next = remainingIds.shift();
    if (next === undefined) {
      throw new Error("dry-run probe exhausted golden evidence ids");
    }
    return next;
  };

  const evidenceStore = createInMemoryEvidenceStore({
    sessions: {
      readSessionProjection(sessionId) {
        return sessionId === SESSION_ID ? ACTIVE_SESSION : null;
      },
    },
    transmissionProofs,
    generateEvidenceId: nextEvidenceId,
  });

  const drafts: EvidenceDraft[] = [
    {
      kind: "statement_summary",
      statementSummary: statement.statementSummary,
    },
    {
      kind: "lifecycle_event",
      event: lifecycle.event,
      sourceKind: lifecycle.sourceKind,
      sourceState: lifecycle.sourceState,
    },
    {
      kind: "interview_event",
      event: interview.event,
      sourceKind: interview.sourceKind,
      sourceState: interview.sourceState,
    },
    {
      kind: "transmitted_visual_observation",
      observation: visual.observation,
      sourceKind: visual.sourceKind,
      sourceState: visual.sourceState,
      transmissionProofId: visual.transmissionProofId,
    },
  ];

  const evidenceRecords: EvidenceRecord[] = [];
  for (const draft of drafts) {
    evidenceRecords.push(
      await evidenceStore.validateAndAppend({
        sessionId: SESSION_ID,
        draft,
        serverNow,
      }),
    );
  }

  const reportStore = createInMemoryReportStore();
  const evaluator = createEvaluator({
    clock: { nowServer: () => new Date(DRY_RUN_NOW) },
    reportStore,
    generateReportId: () => "report-fixture-dry-run",
  });
  const report = await evaluator.evaluate(EVALUATION_SESSION, evidenceRecords);

  const evidenceRetentionStore = createEvidenceRetentionStore();
  for (const record of evidenceRecords) {
    evidenceRetentionStore.add(record);
  }
  const reportRetentionStore = createReportRetentionStore();
  reportRetentionStore.add(report);
  const operationalRetentionStore = createOperationalRecordRetentionStore();
  operationalRetentionStore.add(OPERATIONAL_RECORD);

  const scheduler = createRetentionScheduler({
    evidenceStore: evidenceRetentionStore,
    reportStore: reportRetentionStore,
    operationalRecordStore: operationalRetentionStore,
  });

  const atEvaluationTime = await scheduler.sweep(new Date(DRY_RUN_NOW));
  const evidenceDeadlineMs =
    Date.parse(DRY_RUN_NOW) + EVIDENCE_TTL_HOURS * HOUR_MS;
  const reportDeadlineMs =
    Date.parse(DRY_RUN_NOW) + REPORT_TTL_HOURS * HOUR_MS;
  const afterEvidenceAndReportExpiry = await scheduler.sweep(
    new Date(Math.max(evidenceDeadlineMs, reportDeadlineMs)),
  );
  const afterOperationalExpiry = await scheduler.sweep(
    new Date(OPERATIONAL_RECORD.expiresAtServer),
  );
  const repeatedAfterOperationalExpiry = await scheduler.sweep(
    new Date(OPERATIONAL_RECORD.expiresAtServer),
  );

  const reportItems = [
    ...report.strengths,
    ...report.opportunities,
    ...report.nextActions,
  ];

  return {
    probe: "dry-run",
    credentialFree: true,
    offline: true,
    sessionId: report.sessionId,
    evidenceIds: evidenceRecords.map((record) => record.evidenceId),
    reportId: report.reportId,
    reportItemCount: reportItems.length,
    reportEvidenceLinkCount: reportLinkCount(reportItems),
    retention: {
      atEvaluationTime,
      afterEvidenceAndReportExpiry,
      afterOperationalExpiry,
      repeatedAfterOperationalExpiry,
    },
  };
}
