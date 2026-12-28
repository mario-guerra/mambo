/**
 * Rehearsal v5 — typed browser transport for the live participant API
 * (MAMBO-57569-05-INTEGRATION).
 *
 * Each method maps exactly one frozen route contract from `lib/contracts` to
 * `fetch` and validates the response boundary before returning it to the
 * orchestration shell. No route URL, body construction, or envelope parsing is
 * duplicated in `components/RehearsalApp.tsx`, and no domain rule (provider,
 * media, evaluation, spend, retention) lives here: the transport only calls
 * the existing routes and fails closed on non-closed or malformed payloads.
 */

import {
  CONNECTION_STATES,
  ERROR_CODES,
  LIMIT_STATES,
  NEXT_ACTIONS,
  PHASES,
  READINESS_REASONS,
  REPORT_ITEM_KINDS,
  SETTLEMENT_STATES,
  SOURCE_KINDS,
  SUPPORTED_DURATION_MINUTES,
  SUPPORTED_SPEND_CAP_DOLLARS,
  WARNING_REASONS,
} from "../contracts";
import type {
  ApiFailure,
  DurationMinutes,
  NextAction,
  ReadinessDecision,
  RecoveryResponse,
  RelayAcceptedResponse,
  RelayEnvelope,
  ReportRecord,
  SessionBounds,
  SessionCommandRequest,
  SessionCommandResponse,
  SessionCreationRequest,
  SessionCreationResponse,
  SessionId,
  SessionState,
  SourceSelections,
  SnapshotResponse,
  SpendCapDollars,
} from "../contracts";

/** Closed transport failure classes surfaced to the orchestration shell. */
export type RehearsalTransportFailureKind = "api" | "network" | "malformed";

/** Typed transport rejection carrying a closed, safe API failure. */
export class RehearsalTransportError extends Error {
  readonly failure: ApiFailure;
  readonly kind: RehearsalTransportFailureKind;

  constructor(kind: RehearsalTransportFailureKind, failure: ApiFailure) {
    super(failure.error.message);
    this.name = "RehearsalTransportError";
    this.kind = kind;
    this.failure = failure;
  }
}

export function isRehearsalTransportError(
  value: unknown,
): value is RehearsalTransportError {
  return value instanceof RehearsalTransportError;
}

/** Minimal fetch signature so tests inject deterministic responses. */
export type RehearsalFetch = typeof fetch;

/** The live participant route surface consumed by the orchestration shell. */
export interface RehearsalTransport {
  requestReadiness(durationMinutes: DurationMinutes): Promise<ReadinessDecision>;
  createSession(request: SessionCreationRequest): Promise<SessionCreationResponse>;
  sendCommand(
    sessionId: SessionId,
    request: SessionCommandRequest,
  ): Promise<SessionCommandResponse>;
  getRecovery(sessionId: SessionId): Promise<RecoveryResponse>;
  getSnapshot(sessionId: SessionId): Promise<SnapshotResponse>;
  sendRelay(
    sessionId: SessionId,
    envelope: RelayEnvelope,
  ): Promise<RelayAcceptedResponse>;
  getReport(sessionId: SessionId): Promise<ReportRecord>;
}

const ERROR_CODE_SET: ReadonlySet<string> = new Set<string>(ERROR_CODES);
const NEXT_ACTION_SET: ReadonlySet<string> = new Set<string>(NEXT_ACTIONS);
const PHASE_SET: ReadonlySet<string> = new Set<string>(PHASES);
const READINESS_REASON_SET: ReadonlySet<string> = new Set<string>(
  READINESS_REASONS,
);
const CONNECTION_STATE_SET: ReadonlySet<string> = new Set<string>(
  CONNECTION_STATES,
);
const LIMIT_STATE_SET: ReadonlySet<string> = new Set<string>(LIMIT_STATES);
const WARNING_REASON_SET: ReadonlySet<string> = new Set<string>(WARNING_REASONS);
const SETTLEMENT_STATE_SET: ReadonlySet<string> = new Set<string>(
  SETTLEMENT_STATES,
);
const REPORT_ITEM_KIND_SET: ReadonlySet<string> = new Set<string>(
  REPORT_ITEM_KINDS,
);
const DURATION_SET: ReadonlySet<number> = new Set<number>(
  SUPPORTED_DURATION_MINUTES,
);
const SPEND_CAP_SET: ReadonlySet<number> = new Set<number>(
  SUPPORTED_SPEND_CAP_DOLLARS,
);

function isPlainRecord(value: unknown): value is Record<string, unknown> {
  if (typeof value !== "object" || value === null || Array.isArray(value)) {
    return false;
  }
  const prototype = Object.getPrototypeOf(value);
  return prototype === Object.prototype || prototype === null;
}

function isClosedNextAction(value: unknown): value is NextAction {
  return typeof value === "string" && NEXT_ACTION_SET.has(value);
}

function isClosedFailure(value: unknown): value is ApiFailure {
  if (!isPlainRecord(value) || value.ok !== false) {
    return false;
  }
  const error = value.error;
  if (!isPlainRecord(error)) {
    return false;
  }
  if (
    typeof error.code !== "string" ||
    !ERROR_CODE_SET.has(error.code) ||
    typeof error.retryable !== "boolean"
  ) {
    return false;
  }
  if (typeof error.message !== "string" || error.message.length === 0) {
    return false;
  }
  return (
    Array.isArray(error.nextActions) &&
    error.nextActions.length > 0 &&
    error.nextActions.every(isClosedNextAction)
  );
}

function safeFailure(
  code: ApiFailure["error"]["code"],
  retryable: boolean,
  nextActions: readonly NextAction[],
  message: string,
): ApiFailure {
  return {
    ok: false,
    error: { code, retryable, nextActions: [...nextActions], message },
  };
}

function malformedFailure(message: string): RehearsalTransportError {
  return new RehearsalTransportError(
    "malformed",
    safeFailure("internal_error", true, ["none"], message),
  );
}

function networkFailure(): RehearsalTransportError {
  return new RehearsalTransportError(
    "network",
    safeFailure(
      "internal_error",
      true,
      ["none"],
      "The server could not be reached. No success is implied.",
    ),
  );
}

function isSafeNonNegativeInteger(value: unknown): value is number {
  return (
    typeof value === "number" && Number.isSafeInteger(value) && value >= 0
  );
}

function isSourceSelections(value: unknown): value is SourceSelections {
  if (!isPlainRecord(value)) {
    return false;
  }
  for (const kind of SOURCE_KINDS) {
    if (typeof value[kind] !== "boolean") {
      return false;
    }
  }
  return true;
}

function isSessionBounds(value: unknown): value is SessionBounds {
  if (!isPlainRecord(value)) {
    return false;
  }
  return (
    typeof value.durationMinutes === "number" &&
    DURATION_SET.has(value.durationMinutes) &&
    isSafeNonNegativeInteger(value.spendCapCents) &&
    isSafeNonNegativeInteger(value.reservationCents)
  );
}

function isSessionState(value: unknown): value is SessionState {
  if (!isPlainRecord(value)) {
    return false;
  }
  return (
    typeof value.phase === "string" &&
    PHASE_SET.has(value.phase) &&
    isSessionBounds(value.bounds) &&
    isSafeNonNegativeInteger(value.elapsedSecondsServer) &&
    isSafeNonNegativeInteger(value.trustedAccruedCents) &&
    isSafeNonNegativeInteger(value.attributableInFlightCents) &&
    isSafeNonNegativeInteger(value.spendCapCents) &&
    typeof value.warningReason === "string" &&
    WARNING_REASON_SET.has(value.warningReason) &&
    typeof value.limitState === "string" &&
    LIMIT_STATE_SET.has(value.limitState) &&
    isSourceSelections(value.sourceSelections) &&
    isSafeNonNegativeInteger(value.authorizationGeneration) &&
    typeof value.reservationState === "string" &&
    typeof value.settlementState === "string" &&
    SETTLEMENT_STATE_SET.has(value.settlementState) &&
    isSafeNonNegativeInteger(value.retryCount)
  );
}

function isReadinessDecision(value: unknown): value is ReadinessDecision {
  if (!isPlainRecord(value)) {
    return false;
  }
  if (typeof value.capturePermitted !== "boolean") {
    return false;
  }
  if (
    typeof value.reason !== "string" ||
    !READINESS_REASON_SET.has(value.reason) ||
    typeof value.checkedAtServer !== "string" ||
    typeof value.validUntilServer !== "string" ||
    !isSafeNonNegativeInteger(value.operatingWindowSeconds)
  ) {
    return false;
  }
  if (
    value.capturePermitted &&
    (value.reason !== "supported" || value.operatingWindowSeconds === 0)
  ) {
    return false;
  }
  return true;
}

function isSnapshotResponse(value: unknown): value is SnapshotResponse {
  if (!isPlainRecord(value)) {
    return false;
  }
  return (
    typeof value.phase === "string" &&
    PHASE_SET.has(value.phase) &&
    typeof value.connectionStateHint === "string" &&
    CONNECTION_STATE_SET.has(value.connectionStateHint) &&
    isSessionBounds(value.bounds) &&
    isSafeNonNegativeInteger(value.elapsedSecondsServer) &&
    isSafeNonNegativeInteger(value.trustedAccruedCents) &&
    isSafeNonNegativeInteger(value.attributableInFlightCents) &&
    isSafeNonNegativeInteger(value.spendCapCents) &&
    typeof value.warningReason === "string" &&
    WARNING_REASON_SET.has(value.warningReason) &&
    typeof value.limitState === "string" &&
    LIMIT_STATE_SET.has(value.limitState) &&
    isSourceSelections(value.sourceSelections) &&
    isSafeNonNegativeInteger(value.authorizationGeneration) &&
    typeof value.capabilityChainHead === "string" &&
    value.capabilityChainHead.length > 0 &&
    typeof value.settlementState === "string" &&
    SETTLEMENT_STATE_SET.has(value.settlementState)
  );
}

function isReportItem(value: unknown): boolean {
  if (!isPlainRecord(value)) {
    return false;
  }
  return (
    typeof value.itemId === "string" &&
    value.itemId.length > 0 &&
    typeof value.kind === "string" &&
    REPORT_ITEM_KIND_SET.has(value.kind) &&
    typeof value.text === "string" &&
    Array.isArray(value.evidenceIds) &&
    value.evidenceIds.every(
      (evidenceId) => typeof evidenceId === "string" && evidenceId.length > 0,
    )
  );
}

function isReportRecordForSession(
  value: unknown,
  sessionId: SessionId,
): value is ReportRecord {
  if (!isPlainRecord(value)) {
    return false;
  }
  return (
    value.sessionId === sessionId &&
    typeof value.reportId === "string" &&
    value.reportId.length > 0 &&
    typeof value.createdAtServer === "string" &&
    typeof value.expiresAtServer === "string" &&
    Array.isArray(value.strengths) &&
    value.strengths.every(isReportItem) &&
    Array.isArray(value.opportunities) &&
    value.opportunities.every(isReportItem) &&
    Array.isArray(value.nextActions) &&
    value.nextActions.every(isReportItem) &&
    Array.isArray(value.limitations) &&
    value.limitations.every((entry) => typeof entry === "string") &&
    typeof value.fairnessBoundary === "string" &&
    typeof value.rehearsalOnlyDisclaimer === "string"
  );
}

function sessionPath(sessionId: SessionId, suffix: string): string {
  return `/api/sessions/${encodeURIComponent(sessionId)}/${suffix}`;
}

async function requestJson(
  fetchImpl: RehearsalFetch,
  path: string,
  init: RequestInit,
): Promise<{ readonly response: Response; readonly payload: unknown }> {
  let response: Response;
  try {
    response = await fetchImpl(path, {
      credentials: "same-origin",
      ...init,
      headers: {
        Accept: "application/json",
        ...(init.body === undefined
          ? {}
          : { "Content-Type": "application/json" }),
      },
    });
  } catch {
    throw networkFailure();
  }
  let payload: unknown;
  try {
    payload = await response.json();
  } catch {
    throw malformedFailure("The server returned an unreadable response.");
  }
  return { response, payload };
}

async function requestEnvelope<T>(
  fetchImpl: RehearsalFetch,
  path: string,
  init: RequestInit,
): Promise<T> {
  const { response, payload } = await requestJson(fetchImpl, path, init);
  if (
    isPlainRecord(payload) &&
    payload.ok === false &&
    isClosedFailure(payload)
  ) {
    throw new RehearsalTransportError("api", payload);
  }
  if (!response.ok || !isPlainRecord(payload) || payload.ok !== true) {
    throw malformedFailure("The server returned an unexpected response.");
  }
  return payload.data as T;
}

/** Builds the live HTTP transport; tests may inject a deterministic fetch. */
export function createHttpRehearsalTransport(
  fetchImpl?: RehearsalFetch,
): RehearsalTransport {
  const doFetch: RehearsalFetch =
    fetchImpl ?? ((input, init) => globalThis.fetch(input, init));

  return {
    async requestReadiness(
      durationMinutes: DurationMinutes,
    ): Promise<ReadinessDecision> {
      const { response, payload } = await requestJson(
        doFetch,
        "/api/readiness",
        {
          method: "POST",
          body: JSON.stringify({ durationMinutes }),
        },
      );
      if (!response.ok || !isReadinessDecision(payload)) {
        throw malformedFailure(
          "The readiness response did not match the contract.",
        );
      }
      return payload;
    },

    async createSession(
      request: SessionCreationRequest,
    ): Promise<SessionCreationResponse> {
      const data = await requestEnvelope<unknown>(doFetch, "/api/sessions", {
        method: "POST",
        body: JSON.stringify(request),
      });
      if (!isPlainRecord(data)) {
        throw malformedFailure("The session response was malformed.");
      }
      const valid =
        typeof data.sessionId === "string" &&
        data.sessionId.length > 0 &&
        isSessionBounds(data.bounds) &&
        (data.phase === "created" || data.phase === "active") &&
        typeof data.spendCapDollars === "number" &&
        SPEND_CAP_SET.has(data.spendCapDollars) &&
        isSourceSelections(data.sourceSelections) &&
        typeof data.capability === "string" &&
        data.capability.length > 0 &&
        isSafeNonNegativeInteger(data.authorizationGeneration);
      if (!valid) {
        throw malformedFailure("The session response was malformed.");
      }
      return data as unknown as SessionCreationResponse;
    },

    async sendCommand(
      sessionId: SessionId,
      request: SessionCommandRequest,
    ): Promise<SessionCommandResponse> {
      const data = await requestEnvelope<unknown>(
        doFetch,
        sessionPath(sessionId, "commands"),
        { method: "POST", body: JSON.stringify(request) },
      );
      if (!isPlainRecord(data)) {
        throw malformedFailure("The command response was malformed.");
      }
      const valid =
        typeof data.successorCapability === "string" &&
        data.successorCapability.length > 0 &&
        typeof data.phase === "string" &&
        PHASE_SET.has(data.phase) &&
        isSessionState(data.state) &&
        isSafeNonNegativeInteger(data.authorizationGeneration);
      if (!valid) {
        throw malformedFailure("The command response was malformed.");
      }
      return data as unknown as SessionCommandResponse;
    },

    async getRecovery(sessionId: SessionId): Promise<RecoveryResponse> {
      const data = await requestEnvelope<unknown>(
        doFetch,
        sessionPath(sessionId, "recovery"),
        { method: "GET" },
      );
      if (
        !isPlainRecord(data) ||
        typeof data.phase !== "string" ||
        !PHASE_SET.has(data.phase) ||
        typeof data.capabilityChainHead !== "string" ||
        data.capabilityChainHead.length === 0
      ) {
        throw malformedFailure("The recovery response was malformed.");
      }
      return data as unknown as RecoveryResponse;
    },

    async getSnapshot(sessionId: SessionId): Promise<SnapshotResponse> {
      const data = await requestEnvelope<unknown>(
        doFetch,
        sessionPath(sessionId, "snapshot"),
        { method: "GET" },
      );
      if (!isSnapshotResponse(data)) {
        throw malformedFailure("The snapshot response was malformed.");
      }
      return data;
    },

    async sendRelay(
      sessionId: SessionId,
      envelope: RelayEnvelope,
    ): Promise<RelayAcceptedResponse> {
      const data = await requestEnvelope<unknown>(
        doFetch,
        sessionPath(sessionId, "relay"),
        { method: "POST", body: JSON.stringify(envelope) },
      );
      if (!isPlainRecord(data) || data.accepted !== true) {
        throw malformedFailure("The relay acknowledgement was malformed.");
      }
      return data as unknown as RelayAcceptedResponse;
    },

    async getReport(sessionId: SessionId): Promise<ReportRecord> {
      const data = await requestEnvelope<unknown>(
        doFetch,
        sessionPath(sessionId, "report"),
        { method: "GET" },
      );
      if (!isReportRecordForSession(data, sessionId)) {
        throw malformedFailure("The report response was malformed.");
      }
      return data;
    },
  };
}

/**
 * Builds the session creation request, omitting an empty optional preset so
 * the server never receives a blank string the contract rejects.
 */
export function buildSessionCreationRequest(input: {
  readonly topic: string;
  readonly preset: string;
  readonly durationMinutes: DurationMinutes;
  readonly spendCapDollars: SpendCapDollars;
  readonly sourceSelections: SourceSelections;
}): SessionCreationRequest {
  const topic = input.topic.trim();
  const preset = input.preset.trim();
  return {
    topic,
    ...(preset.length === 0 ? {} : { preset }),
    durationMinutes: input.durationMinutes,
    spendCapDollars: input.spendCapDollars,
    cameraSelected: input.sourceSelections.camera,
    screenSelected: input.sourceSelections.screen,
  };
}
