/**
 * Evaluation-side evidence validation (C1).
 *
 * `Evaluator.evaluate` receives the session's already-appended evidence
 * records. Before any report item may cite them, every record is revalidated
 * for the evaluation boundary: supported kind, same-session ownership,
 * well-formed timestamps, a 24-hour retention ceiling, source availability,
 * and non-empty redacted content. Rejected evidence fails closed and the
 * evaluator never mutates a record or extends its expiry.
 */

import {
  EVIDENCE_KINDS,
  EVIDENCE_TTL_HOURS,
  SOURCE_KINDS,
  SOURCE_STATES,
} from "../contracts";
import type {
  EvidenceKind,
  EvidenceRecord,
  SessionId,
  SourceKind,
  SourceState,
} from "../contracts";
import { EvaluationError } from "./errors";

const HOUR_MS = 60 * 60 * 1000;
const EVIDENCE_TTL_MS = EVIDENCE_TTL_HOURS * HOUR_MS;

function isPlainObject(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

function fail(
  reason:
    | "malformed"
    | "invalid_evidence_kind"
    | "evidence_cross_session"
    | "evidence_expired",
  message: string,
  sessionId: SessionId | null,
): never {
  throw new EvaluationError(reason, message, { sessionId });
}

function requireText(
  value: unknown,
  field: string,
  sessionId: SessionId,
): string {
  if (typeof value !== "string" || value.trim().length === 0) {
    fail("malformed", `${field} must be a non-empty string`, sessionId);
  }
  if (/^data:/i.test(value.trim())) {
    fail("malformed", `${field} must not carry raw media`, sessionId);
  }
  return value;
}

function requireIdentifier(
  value: unknown,
  field: string,
  sessionId: SessionId | null,
): string {
  if (typeof value !== "string" || value.trim().length === 0) {
    fail("malformed", `${field} must be a non-empty string`, sessionId);
  }
  return value;
}

function requireTimestamp(
  value: unknown,
  field: string,
  sessionId: SessionId,
): number {
  if (typeof value !== "string" || value.trim().length === 0) {
    fail("malformed", `${field} must be an ISO timestamp`, sessionId);
  }
  const parsed = Date.parse(value);
  if (!Number.isFinite(parsed)) {
    fail("malformed", `${field} must be an ISO timestamp`, sessionId);
  }
  return parsed;
}

function parseKind(
  value: unknown,
  sessionId: SessionId,
): EvidenceKind {
  if (typeof value !== "string") {
    fail("malformed", "evidence kind must be a string", sessionId);
  }
  if (!(EVIDENCE_KINDS as readonly string[]).includes(value)) {
    fail("invalid_evidence_kind", "unsupported evidence kind", sessionId);
  }
  return value as EvidenceKind;
}

function parseSourceKind(
  value: unknown,
  field: string,
  sessionId: SessionId,
): SourceKind {
  if (typeof value !== "string") {
    fail("malformed", `${field} must be a string`, sessionId);
  }
  if (!(SOURCE_KINDS as readonly string[]).includes(value)) {
    fail("malformed", `${field} is not a supported source kind`, sessionId);
  }
  return value as SourceKind;
}

function parseSourceState(
  value: unknown,
  field: string,
  sessionId: SessionId,
): SourceState {
  if (typeof value !== "string") {
    fail("malformed", `${field} must be a string`, sessionId);
  }
  if (!(SOURCE_STATES as readonly string[]).includes(value)) {
    fail("malformed", `${field} is not a supported source state`, sessionId);
  }
  return value as SourceState;
}

function validateOptionalEventSource(
  raw: Record<string, unknown>,
  sessionId: SessionId,
): void {
  const hasSourceKind = raw.sourceKind !== undefined && raw.sourceKind !== null;
  const hasSourceState =
    raw.sourceState !== undefined && raw.sourceState !== null;
  if (!hasSourceKind && !hasSourceState) {
    return;
  }
  if (!hasSourceKind || !hasSourceState) {
    fail(
      "malformed",
      "sourceKind and sourceState must be provided together",
      sessionId,
    );
  }
  parseSourceKind(raw.sourceKind, "sourceKind", sessionId);
  const sourceState = parseSourceState(
    raw.sourceState,
    "sourceState",
    sessionId,
  );
  if (sourceState !== "active") {
    fail("malformed", "evidence source state must be active", sessionId);
  }
}

function validateKindSpecificContent(
  raw: Record<string, unknown>,
  kind: EvidenceKind,
  sessionId: SessionId,
): void {
  switch (kind) {
    case "statement_summary":
      requireText(raw.statementSummary, "statementSummary", sessionId);
      return;
    case "lifecycle_event":
    case "interview_event":
      requireText(raw.event, "event", sessionId);
      validateOptionalEventSource(raw, sessionId);
      return;
    case "transmitted_visual_observation": {
      requireText(raw.observation, "observation", sessionId);
      if (raw.sourceKind === undefined || raw.sourceKind === null) {
        fail("malformed", "visual observation requires sourceKind", sessionId);
      }
      if (raw.sourceState === undefined || raw.sourceState === null) {
        fail("malformed", "visual observation requires sourceState", sessionId);
      }
      const sourceKind = parseSourceKind(
        raw.sourceKind,
        "sourceKind",
        sessionId,
      );
      if (sourceKind === "microphone") {
        fail(
          "malformed",
          "microphone cannot ground a visual observation",
          sessionId,
        );
      }
      const sourceState = parseSourceState(
        raw.sourceState,
        "sourceState",
        sessionId,
      );
      if (sourceState !== "active") {
        fail("malformed", "visual observation source must be active", sessionId);
      }
      requireText(
        raw.transmissionProofId,
        "transmissionProofId",
        sessionId,
      );
      return;
    }
  }
}

/**
 * Validates every evidence record supplied to an evaluation and returns the
 * same records unchanged. Throws `EvaluationError` on malformed, unsupported,
 * cross-session, or expired evidence.
 */
export function validateEvidenceForSession(
  evidence: unknown,
  sessionId: SessionId,
  serverNow: Date,
): EvidenceRecord[] {
  if (!Array.isArray(evidence)) {
    fail("malformed", "evidence must be an array", sessionId);
  }
  if (evidence.length === 0) {
    fail("malformed", "evaluation requires at least one evidence record", sessionId);
  }
  const nowMs = serverNow.getTime();
  const seenIds = new Set<string>();
  const validated: EvidenceRecord[] = [];

  for (const raw of evidence) {
    if (!isPlainObject(raw)) {
      fail("malformed", "evidence record must be an object", sessionId);
    }
    const kind = parseKind(raw.kind, sessionId);
    const evidenceId = requireIdentifier(raw.evidenceId, "evidenceId", sessionId);
    if (seenIds.has(evidenceId)) {
      fail("malformed", "evidence ids must be unique", sessionId);
    }
    seenIds.add(evidenceId);

    const recordSessionId = requireIdentifier(
      raw.sessionId,
      "sessionId",
      sessionId,
    );
    if (recordSessionId !== sessionId) {
      fail(
        "evidence_cross_session",
        "evidence belongs to a different session",
        sessionId,
      );
    }

    const recordedAt = requireTimestamp(
      raw.recordedAtServer,
      "recordedAtServer",
      sessionId,
    );
    const expiresAt = requireTimestamp(
      raw.expiresAtServer,
      "expiresAtServer",
      sessionId,
    );
    const ttl = expiresAt - recordedAt;
    if (ttl <= 0) {
      fail(
        "malformed",
        "expiresAtServer must be after recordedAtServer",
        sessionId,
      );
    }
    if (ttl > EVIDENCE_TTL_MS) {
      fail(
        "malformed",
        "expiresAtServer exceeds 24 hours after recordedAtServer",
        sessionId,
      );
    }
    if (nowMs >= expiresAt) {
      fail(
        "evidence_expired",
        "evidence is older than its retention window",
        sessionId,
      );
    }

    validateKindSpecificContent(raw, kind, sessionId);
    validated.push(raw as unknown as EvidenceRecord);
  }
  return validated;
}

/** Returns the redacted text payload of a validated evidence record. */
export function evidenceText(record: EvidenceRecord): string {
  switch (record.kind) {
    case "statement_summary":
      return record.statementSummary;
    case "lifecycle_event":
    case "interview_event":
      return record.event;
    case "transmitted_visual_observation":
      return record.observation;
  }
}
