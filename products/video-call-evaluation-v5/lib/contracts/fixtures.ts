/**
 * Rehearsal v5 — canonical golden fixtures (MAMBO-57569-01-F3).
 *
 * `lib/contracts/fixtures.ts` publishes the canonical golden fixture objects
 * that every lane consumes verbatim. Parallel lanes import them instead of
 * rebuilding their own sample payloads, so one canonical example of each
 * cross-lane seam shape exists in the product.
 *
 * Rules for this module:
 * - Data only: no behavioral implementation, no runtime imports beyond the
 *   `./index` contract kernel, no secrets, and no API routes.
 * - Every fixture object is bound to its contract type in `./index` with
 *   `satisfies`, so contract drift fails compilation rather than producing a
 *   silent mismatch at a lane boundary.
 * - Every value is a short, low-entropy synthetic placeholder: no real
 *   credentials, capabilities, cookies, high-entropy values, raw media,
 *   transcript text, topic text, or report text. The populated topic field
 *   carries the fixed placeholder `placeholder-topic`.
 * - All timestamps share one fixed synthetic server-clock day
 *   (`2026-01-01T00:00:00.000Z` origin) and one canonical session so the
 *   fixtures reconcile with each other.
 */

import {
  CENTS_PER_DOLLAR,
  DEFAULT_DURATION_MINUTES,
  DEFAULT_SPEND_CAP_DOLLARS,
  SETTLEMENT_GRACE_SECONDS,
} from "./index";
import type {
  ApiFailure,
  EvidenceRecord,
  ReadinessDecision,
  RecoveryResponse,
  RelayEnvelope,
  ReportRecord,
  SessionBounds,
  SessionCommandResponse,
  SessionCreationRequest,
  SessionCreationResponse,
  SnapshotResponse,
  SourceSelections,
} from "./index";

/* -------------------------------------------------------------------------- */
/* Readiness decisions                                                        */
/* -------------------------------------------------------------------------- */

/** Every readiness predicate passes: capture is permitted, valid for the full window. */
export const READINESS_SUPPORTED_FIXTURE = {
  capturePermitted: true,
  reason: "supported",
  checkedAtServer: "2026-01-01T00:00:00.000Z",
  validUntilServer: "2026-01-01T00:15:00.000Z",
  operatingWindowSeconds:
    DEFAULT_DURATION_MINUTES * 60 + SETTLEMENT_GRACE_SECONDS,
} satisfies ReadinessDecision;

/** At least one readiness predicate fails: capture is refused and no window is granted. */
export const READINESS_BLOCKED_FIXTURE = {
  capturePermitted: false,
  reason: "attestation_too_old",
  checkedAtServer: "2026-01-01T00:00:00.000Z",
  validUntilServer: "2026-01-01T00:00:00.000Z",
  operatingWindowSeconds: 0,
} satisfies ReadinessDecision;

export const READINESS_FIXTURES = [
  READINESS_SUPPORTED_FIXTURE,
  READINESS_BLOCKED_FIXTURE,
] satisfies ReadinessDecision[];

/* -------------------------------------------------------------------------- */
/* Session lifecycle                                                          */
/* -------------------------------------------------------------------------- */

/** Bounds reserve exactly the selected spend cap in integer cents. */
export const SESSION_BOUNDS_FIXTURE = {
  durationMinutes: DEFAULT_DURATION_MINUTES,
  spendCapCents: DEFAULT_SPEND_CAP_DOLLARS * CENTS_PER_DOLLAR,
  reservationCents: DEFAULT_SPEND_CAP_DOLLARS * CENTS_PER_DOLLAR,
} satisfies SessionBounds;

/** Microphone is required; camera is selected; screen is not. */
export const SOURCE_SELECTIONS_FIXTURE = {
  microphone: true,
  camera: true,
  screen: false,
} satisfies SourceSelections;

/** Transient creation context; `topic` carries the fixed low-entropy placeholder. */
export const SESSION_CREATION_REQUEST_FIXTURE = {
  topic: "placeholder-topic",
  preset: "placeholder-preset",
  durationMinutes: DEFAULT_DURATION_MINUTES,
  spendCapDollars: DEFAULT_SPEND_CAP_DOLLARS,
  cameraSelected: true,
  screenSelected: false,
} satisfies SessionCreationRequest;

/** `POST /api/sessions` success payload for the canonical fixture session. */
export const SESSION_CREATION_RESPONSE_FIXTURE = {
  sessionId: "session-fixture-1",
  bounds: SESSION_BOUNDS_FIXTURE,
  phase: "active",
  spendCapDollars: DEFAULT_SPEND_CAP_DOLLARS,
  sourceSelections: SOURCE_SELECTIONS_FIXTURE,
  capability: "capability-fixture-1",
  authorizationGeneration: 1,
} satisfies SessionCreationResponse;

/** `POST /api/sessions/{id}/commands` success payload: one successor capability. */
export const SESSION_COMMAND_RESPONSE_FIXTURE = {
  successorCapability: "capability-fixture-2",
  phase: "active",
  state: {
    phase: "active",
    bounds: SESSION_BOUNDS_FIXTURE,
    elapsedSecondsServer: 30,
    trustedAccruedCents: 20,
    attributableInFlightCents: 10,
    spendCapCents: DEFAULT_SPEND_CAP_DOLLARS * CENTS_PER_DOLLAR,
    warningReason: "none",
    limitState: "none",
    sourceSelections: SOURCE_SELECTIONS_FIXTURE,
    authorizationGeneration: 2,
    reservationState: "reserved",
    settlementState: "not_started",
    retryCount: 0,
  },
  authorizationGeneration: 2,
} satisfies SessionCommandResponse;

/** `GET /api/sessions/{id}/recovery` success payload: read-only, hash-only chain head. */
export const RECOVERY_RESPONSE_FIXTURE = {
  phase: "active",
  capabilityChainHead: "capability-hash-fixture-2",
} satisfies RecoveryResponse;

/** `GET /api/sessions/{id}/snapshot` success payload: authoritative reconciliation. */
export const SNAPSHOT_RESPONSE_FIXTURE = {
  phase: "active",
  connectionStateHint: "connected",
  bounds: SESSION_BOUNDS_FIXTURE,
  elapsedSecondsServer: 30,
  trustedAccruedCents: 20,
  attributableInFlightCents: 10,
  spendCapCents: DEFAULT_SPEND_CAP_DOLLARS * CENTS_PER_DOLLAR,
  warningReason: "none",
  limitState: "none",
  sourceSelections: SOURCE_SELECTIONS_FIXTURE,
  authorizationGeneration: 2,
  capabilityChainHead: "capability-hash-fixture-2",
  settlementState: "not_started",
} satisfies SnapshotResponse;

/* -------------------------------------------------------------------------- */
/* Relay envelopes                                                            */
/* -------------------------------------------------------------------------- */

/** Audio envelope from the required microphone source on the current generation. */
export const AUDIO_RELAY_ENVELOPE_FIXTURE = {
  kind: "audio",
  sourceKind: "microphone",
  authorizationGeneration: 2,
  sequence: 1,
  payload: {
    mimeType: "audio/webm",
    data: "Zml4dHVyZQ==",
  },
} satisfies RelayEnvelope;

/** Visual envelope from the selected camera source on the current generation. */
export const VISUAL_RELAY_ENVELOPE_FIXTURE = {
  kind: "visual",
  sourceKind: "camera",
  authorizationGeneration: 2,
  sequence: 2,
  payload: {
    mimeType: "image/webp",
    data: "dmlzdWFs",
  },
} satisfies RelayEnvelope;

export const RELAY_ENVELOPE_FIXTURES = [
  AUDIO_RELAY_ENVELOPE_FIXTURE,
  VISUAL_RELAY_ENVELOPE_FIXTURE,
] satisfies RelayEnvelope[];

/* -------------------------------------------------------------------------- */
/* Evidence and report                                                        */
/* -------------------------------------------------------------------------- */

/** Statement-summary evidence for the canonical fixture session. */
export const STATEMENT_SUMMARY_EVIDENCE_FIXTURE = {
  evidenceId: "evidence-fixture-1",
  sessionId: "session-fixture-1",
  kind: "statement_summary",
  statementSummary: "placeholder-statement-summary",
  recordedAtServer: "2026-01-01T00:00:20.000Z",
  expiresAtServer: "2026-01-02T00:00:20.000Z",
} satisfies EvidenceRecord;

/** Lifecycle-event evidence bound to the microphone source state. */
export const LIFECYCLE_EVENT_EVIDENCE_FIXTURE = {
  evidenceId: "evidence-fixture-2",
  sessionId: "session-fixture-1",
  kind: "lifecycle_event",
  event: "placeholder-lifecycle-event",
  recordedAtServer: "2026-01-01T00:00:10.000Z",
  expiresAtServer: "2026-01-02T00:00:10.000Z",
  sourceKind: "microphone",
  sourceState: "active",
} satisfies EvidenceRecord;

/** Interview-event evidence bound to the microphone source state. */
export const INTERVIEW_EVENT_EVIDENCE_FIXTURE = {
  evidenceId: "evidence-fixture-3",
  sessionId: "session-fixture-1",
  kind: "interview_event",
  event: "placeholder-interview-event",
  recordedAtServer: "2026-01-01T00:00:25.000Z",
  expiresAtServer: "2026-01-02T00:00:25.000Z",
  sourceKind: "microphone",
  sourceState: "active",
} satisfies EvidenceRecord;

/** Transmitted visual observation evidence; carries its transmission proof id. */
export const VISUAL_OBSERVATION_EVIDENCE_FIXTURE = {
  evidenceId: "evidence-fixture-4",
  sessionId: "session-fixture-1",
  kind: "transmitted_visual_observation",
  observation: "placeholder-visual-observation",
  recordedAtServer: "2026-01-01T00:00:30.000Z",
  expiresAtServer: "2026-01-02T00:00:30.000Z",
  sourceKind: "camera",
  sourceState: "active",
  transmissionProofId: "transmission-proof-fixture-1",
} satisfies EvidenceRecord;

export const EVIDENCE_FIXTURES = [
  STATEMENT_SUMMARY_EVIDENCE_FIXTURE,
  LIFECYCLE_EVENT_EVIDENCE_FIXTURE,
  INTERVIEW_EVENT_EVIDENCE_FIXTURE,
  VISUAL_OBSERVATION_EVIDENCE_FIXTURE,
] satisfies EvidenceRecord[];

/** Completed, fairness-bounded report; every item links same-session evidence. */
export const COMPLETED_REPORT_FIXTURE = {
  reportId: "report-fixture-1",
  sessionId: "session-fixture-1",
  createdAtServer: "2026-01-01T00:20:00.000Z",
  expiresAtServer: "2026-01-02T00:20:00.000Z",
  strengths: [
    {
      itemId: "report-item-fixture-1",
      kind: "observation",
      text: "placeholder-strength-observation",
      evidenceIds: ["evidence-fixture-1", "evidence-fixture-2"],
    },
  ],
  opportunities: [
    {
      itemId: "report-item-fixture-2",
      kind: "coaching",
      text: "placeholder-opportunity-coaching",
      evidenceIds: ["evidence-fixture-3", "evidence-fixture-4"],
    },
  ],
  nextActions: [
    {
      itemId: "report-item-fixture-3",
      kind: "next_action",
      text: "placeholder-next-action",
      evidenceIds: ["evidence-fixture-1"],
    },
  ],
  limitations: ["placeholder-limitation"],
  fairnessBoundary: "placeholder-fairness-boundary",
  rehearsalOnlyDisclaimer: "placeholder-disclaimer",
} satisfies ReportRecord;

/* -------------------------------------------------------------------------- */
/* API failure envelopes                                                      */
/* -------------------------------------------------------------------------- */

/** Authorization class: the submitted capability is not valid. */
export const API_FAILURE_AUTHORIZATION_FIXTURE = {
  ok: false,
  error: {
    code: "invalid_capability",
    retryable: false,
    nextActions: ["recover_session", "return_to_setup"],
    message: "placeholder-authorization-failure",
  },
} satisfies ApiFailure;

/** Cap/readiness class: capture admission is blocked. */
export const API_FAILURE_CAP_READINESS_FIXTURE = {
  ok: false,
  error: {
    code: "readiness_blocked",
    retryable: false,
    nextActions: ["recheck_readiness"],
    message: "placeholder-readiness-failure",
  },
} satisfies ApiFailure;

/** Expiry class: the session is past its lifetime. */
export const API_FAILURE_EXPIRY_FIXTURE = {
  ok: false,
  error: {
    code: "session_expired",
    retryable: false,
    nextActions: ["return_to_setup"],
    message: "placeholder-expiry-failure",
  },
} satisfies ApiFailure;

export const API_FAILURE_FIXTURES = [
  API_FAILURE_AUTHORIZATION_FIXTURE,
  API_FAILURE_CAP_READINESS_FIXTURE,
  API_FAILURE_EXPIRY_FIXTURE,
] satisfies ApiFailure[];
