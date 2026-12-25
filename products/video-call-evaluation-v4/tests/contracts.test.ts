import { describe, expect, expectTypeOf, it } from "vitest";

import * as contracts from "../lib/contracts";
import type {
  AllowlistedMetricLabels,
  CreateSessionRequest,
  CreateSessionResponse,
  ErrorCode,
  EvidenceKind,
  EvidenceRecord,
  LedgerEntry,
  LifecycleAction,
  LifecycleMutationRequest,
  LifecycleMutationResponse,
  LimitView,
  MetricName,
  MetricUnit,
  Phase,
  ProviderUsageEvent,
  ReadinessDecision,
  ReadinessReason,
  ReadinessRequest,
  ReadinessSchemaVersion,
  ReadinessState,
  RecoveryView,
  RelayEnvelope,
  RelayKind,
  RelaySchemaVersion,
  RelaySource,
  Report,
  ReportItem,
  ReportItemKind,
  SessionSchemaVersion,
  SessionSnapshot,
  SettlementState,
  SourceState,
  UsageSchemaVersion,
  EvidenceSchemaVersion,
  ReportSchemaVersion,
} from "../lib/contracts";

describe("shared contracts", () => {
  it("exports the required schema_version literals", () => {
    expectTypeOf<ReadinessSchemaVersion>().toEqualTypeOf<"readiness.v1">();
    expectTypeOf<SessionSchemaVersion>().toEqualTypeOf<"session.v1">();
    expectTypeOf<RelaySchemaVersion>().toEqualTypeOf<"relay.v1">();
    expectTypeOf<UsageSchemaVersion>().toEqualTypeOf<"usage.v1">();
    expectTypeOf<EvidenceSchemaVersion>().toEqualTypeOf<"evidence.v1">();
    expectTypeOf<ReportSchemaVersion>().toEqualTypeOf<"report.v1">();
  });

  it("compiles a valid representative for every contract family", () => {
    const limitView = {
      elapsedSeconds: 0,
      durationSeconds: 600,
      trustedSpendDollars: "$0.00",
      spendCapDollars: "$3",
      inFlightAttributableDollars: "$0.00",
      warning: "none",
      cutoffReached: false,
    } satisfies LimitView;

    const readinessRequest = {
      schema_version: "readiness.v1",
      durationMinutes: 10,
    } satisfies ReadinessRequest;

    const readinessDecision = {
      schema_version: "readiness.v1",
      decisionId: "decision-1",
      state: "supported",
      capturePermitted: true,
      reasonCodes: ["READINESS_SUPPORTED"],
      evaluatedAt: "2026-12-25T00:00:00.000Z",
      validUntil: "2026-12-25T00:15:00.000Z",
      window: { durationMinutes: 10, settlementGraceMinutes: 5 },
      binding: {
        org: "org-1",
        project: "project-1",
        model: "model-1",
        transportContract: "http-envelope.v1",
      },
      providerPosture: { summary: "Redacted provider posture summary." },
      policyVersion: "policy-1",
    } satisfies ReadinessDecision;

    const createSessionRequest = {
      schema_version: "session.v1",
      durationMinutes: 10,
      spendCapDollars: 3,
      presetId: "preset-1",
      topic: "Practice interview",
      sourceSelection: { camera: true, screen: false },
    } satisfies CreateSessionRequest;

    const createSessionResponse = {
      schema_version: "session.v1",
      sessionId: "session-1",
      phase: "admitted",
      bounds: { durationMinutes: 10, spendCapDollars: 3 },
      capability: "capability-1",
      capabilityExpiresAt: "2026-12-25T00:15:00.000Z",
      readiness: readinessDecision,
      limits: limitView,
    } satisfies CreateSessionResponse;

    const lifecycleMutationRequest = {
      schema_version: "session.v1",
      capability: "capability-1",
      action: "start",
      sourceReport: {
        microphone: "active",
        camera: "active",
        screen: "not_requested",
      },
    } satisfies LifecycleMutationRequest;

    const lifecycleMutationResponse = {
      schema_version: "session.v1",
      phase: "active",
      successor: "capability-2",
      limits: limitView,
      settlementState: "none",
      allowedNextActions: ["end", "request_evaluation"],
    } satisfies LifecycleMutationResponse;

    const recoveryView = {
      schema_version: "session.v1",
      phase: "active",
      headCapability: "capability-2",
      chainEpoch: 2,
      bounds: { durationMinutes: 10, spendCapDollars: 3 },
      limits: limitView,
      settlementState: "none",
      readinessState: "supported",
      retryCount: 0,
      expiresAt: "2026-12-25T01:00:00.000Z",
      allowedNextActions: ["end"],
    } satisfies RecoveryView;

    const sessionSnapshot = {
      schema_version: "session.v1",
      phase: "active",
      chainEpoch: 2,
      bounds: { durationMinutes: 10, spendCapDollars: 3 },
      limits: limitView,
      settlementState: "none",
      readinessState: "supported",
      retryCount: 0,
      expiresAt: "2026-12-25T01:00:00.000Z",
      allowedNextActions: ["end"],
    } satisfies SessionSnapshot;

    const relayEnvelope = {
      schema_version: "relay.v1",
      authorizationGeneration: 2,
      kind: "audio",
      source: "microphone",
      sequence: 1,
      payload: new Uint8Array([1, 2, 3]),
    } satisfies RelayEnvelope;

    const providerUsageEvent = {
      schema_version: "usage.v1",
      providerEventId: "provider-event-1",
      sessionId: "session-1",
      modality: "audio_in",
      quantity: 12.5,
      tariffId: "tariff-1",
      observedAt: "2026-12-25T00:00:01.000Z",
    } satisfies ProviderUsageEvent;

    const ledgerEntry = {
      entryId: "entry-1",
      sessionId: "session-1",
      modality: "audio_in",
      tariffId: "tariff-1",
      tariffDate: "2026-12-25",
      quantity: 12.5,
      chargeCents: 13,
      sourceEventId: "provider-event-1",
      createdAt: "2026-12-25T00:00:01.000Z",
    } satisfies LedgerEntry;

    const evidenceRecord = {
      schema_version: "evidence.v1",
      evidenceId: "evidence-1",
      sessionId: "session-1",
      kind: "visual_observation",
      sourceEventRef: "event-1",
      sourceAuthorizationRef: "authorization-1",
      transmissionProofRef: "transmission-proof-1",
      redactedSummary: "Redacted observation summary.",
      createdAt: "2026-12-25T00:00:02.000Z",
      expiresAt: "2026-12-26T00:00:02.000Z",
    } satisfies EvidenceRecord;

    const reportItem = {
      itemId: "item-1",
      kind: "observation",
      text: "Opened with a clear summary of the project.",
      evidenceIds: ["evidence-1"],
    } satisfies ReportItem;

    const report = {
      schema_version: "report.v1",
      reportId: "report-1",
      sessionId: "session-1",
      createdAt: "2026-12-25T00:00:03.000Z",
      expiresAt: "2026-12-26T00:00:03.000Z",
      strengths: [reportItem],
      opportunities: [],
      nextActions: [],
      limitations: [
        "Camera/screen not used — limitation, not a negative signal.",
      ],
      fairnessBoundary: "Assessment is limited to observable rehearsal content.",
      rehearsalDisclaimer: "This rehearsal report is for practice only.",
      retryCount: 0,
    } satisfies Report;

    const readinessState = "supported" satisfies ReadinessState;
    const readinessReason = "READINESS_SUPPORTED" satisfies ReadinessReason;
    const lifecycleAction = "start" satisfies LifecycleAction;
    const phase = "active" satisfies Phase;
    const settlementState = "none" satisfies SettlementState;
    const sourceState = "active" satisfies SourceState;
    const relayKind = "audio" satisfies RelayKind;
    const relaySource = "microphone" satisfies RelaySource;
    const evidenceKind = "visual_observation" satisfies EvidenceKind;
    const reportItemKind = "observation" satisfies ReportItemKind;
    const errorCode = "READINESS_BLOCKED" satisfies ErrorCode;
    const metricName = "readiness_blocks_total" satisfies MetricName;
    const metricUnit = "count" satisfies MetricUnit;
    const metricLabels = {
      reason: "REVOKED",
      trigger: "time",
      cause: "generation_stale",
      outcome: "AUTH_INVALID",
      result: "retry",
      class: "report",
    } satisfies AllowlistedMetricLabels;

    expect([
      limitView,
      readinessRequest,
      readinessDecision,
      createSessionRequest,
      createSessionResponse,
      lifecycleMutationRequest,
      lifecycleMutationResponse,
      recoveryView,
      sessionSnapshot,
      relayEnvelope,
      providerUsageEvent,
      ledgerEntry,
      evidenceRecord,
      reportItem,
      report,
      readinessState,
      readinessReason,
      lifecycleAction,
      phase,
      settlementState,
      sourceState,
      relayKind,
      relaySource,
      evidenceKind,
      reportItemKind,
      errorCode,
      metricName,
      metricUnit,
      metricLabels,
    ]).toHaveLength(29);
  });

  it("omits headCapability from SessionSnapshot while RecoveryView carries it", () => {
    expectTypeOf<RecoveryView>().toHaveProperty("headCapability");
    expectTypeOf<SessionSnapshot>().not.toHaveProperty("headCapability");
  });

  it("rejects invalid contract samples at compile time", () => {
    const invalidDuration: ReadinessRequest = {
      schema_version: "readiness.v1",
      // @ts-expect-error -- durationMinutes is limited to 5 | 10 | 15
      durationMinutes: 20,
    };
    const invalidSpendCap: CreateSessionRequest = {
      schema_version: "session.v1",
      durationMinutes: 10,
      // @ts-expect-error -- spendCapDollars is limited to 1 | 2 | 3 | 4 | 5
      spendCapDollars: 6,
      topic: "Practice interview",
      sourceSelection: { camera: false, screen: false },
    };
    const invalidSchemaVersion: ReadinessRequest = {
      // @ts-expect-error -- readiness envelopes are pinned to readiness.v1
      schema_version: "readiness.v2",
      durationMinutes: 10,
    };
    const invalidRelayHint: RelayEnvelope = {
      schema_version: "relay.v1",
      authorizationGeneration: 1,
      kind: "visual",
      source: "camera",
      sequence: 1,
      // @ts-expect-error -- client clocks are never authoritative on relay envelopes
      capturedAtServerMonotonicHint: 42,
      payload: new Uint8Array(),
    };
    const snapshotWithHead = {
      schema_version: "session.v1",
      phase: "active",
      // @ts-expect-error -- SessionSnapshot omits headCapability
      headCapability: "capability-2",
      chainEpoch: 2,
      bounds: { durationMinutes: 10, spendCapDollars: 3 },
      limits: {
        elapsedSeconds: 0,
        durationSeconds: 600,
        trustedSpendDollars: "$0.00",
        spendCapDollars: "$3",
        inFlightAttributableDollars: "$0.00",
        warning: "none",
        cutoffReached: false,
      },
      settlementState: "none",
      readinessState: "supported",
      retryCount: 0,
      expiresAt: "2026-12-25T01:00:00.000Z",
      allowedNextActions: [],
    } satisfies SessionSnapshot;

    expect([
      invalidDuration,
      invalidSpendCap,
      invalidSchemaVersion,
      invalidRelayHint,
      snapshotWithHead,
    ]).toHaveLength(5);
  });

  it("exposes no runtime domain implementation beyond the no-op log seam", () => {
    expect(Object.keys(contracts)).toEqual(["noopLog"]);
  });
});
