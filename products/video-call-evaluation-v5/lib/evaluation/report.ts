/**
 * Report structure, grounding, and immutability helpers (C1).
 *
 * Every substantive report item must carry an allowed `ReportItemKind` and at
 * least one valid same-session evidence identifier. A report also has to be
 * complete (strengths, opportunities, next actions, limitations, fairness
 * boundary, and rehearsal-only disclaimer) and may expire no later than 24
 * hours after creation.
 */

import { REPORT_ITEM_KINDS, REPORT_TTL_HOURS } from "../contracts";
import type {
  EvidenceId,
  EvidenceRecord,
  ReportItem,
  ReportItemKind,
  ReportRecord,
  SessionId,
} from "../contracts";
import { EvaluationError } from "./errors";
import { validateEvidenceForSession } from "./evidence";

const HOUR_MS = 60 * 60 * 1000;
const REPORT_TTL_MS = REPORT_TTL_HOURS * HOUR_MS;

const ITEM_SECTIONS = [
  "strengths",
  "opportunities",
  "nextActions",
] as const;

function isPlainObject(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

function fail(
  reason:
    | "malformed"
    | "ungrounded_item"
    | "invalid_item_kind"
    | "evidence_cross_session",
  message: string,
  sessionId: SessionId | null,
): never {
  throw new EvaluationError(reason, message, { sessionId });
}

function requireString(
  value: unknown,
  field: string,
  sessionId: SessionId | null,
): string {
  if (typeof value !== "string" || value.trim().length === 0) {
    fail("malformed", `${field} must be a non-empty string`, sessionId);
  }
  return value;
}

function parseTimestamp(
  value: unknown,
  field: string,
  sessionId: SessionId | null,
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

function isReportItemKind(value: unknown): value is ReportItemKind {
  return (
    typeof value === "string" &&
    (REPORT_ITEM_KINDS as readonly string[]).includes(value)
  );
}

function validateReportItem(
  raw: unknown,
  index: number,
  seenItemIds: Set<string>,
  sessionId: SessionId,
): void {
  if (!isPlainObject(raw)) {
    fail("malformed", `report item ${index} must be an object`, sessionId);
  }
  const itemId = requireString(raw.itemId, "itemId", sessionId);
  if (seenItemIds.has(itemId)) {
    fail("malformed", "report item ids must be unique", sessionId);
  }
  seenItemIds.add(itemId);
  if (!isReportItemKind(raw.kind)) {
    fail(
      "invalid_item_kind",
      "report item kind is not an allowed ReportItemKind",
      sessionId,
    );
  }
  requireString(raw.text, "text", sessionId);
  if (!Array.isArray(raw.evidenceIds) || raw.evidenceIds.length === 0) {
    fail(
      "ungrounded_item",
      "report item must cite at least one evidence id",
      sessionId,
    );
  }
  for (const evidenceId of raw.evidenceIds) {
    requireString(evidenceId, "evidenceIds entry", sessionId);
  }
}

/**
 * Validates the structural completeness and item invariants of a report:
 * allowed item kinds, unique item ids, at least one evidence id per item,
 * required report sections, and a retention ceiling of 24 hours.
 */
export function validateReportContent(report: unknown): ReportRecord {
  if (!isPlainObject(report)) {
    fail("malformed", "report must be an object", null);
  }
  const sessionId = requireString(report.sessionId, "sessionId", null);
  requireString(report.reportId, "reportId", sessionId);
  const createdAt = parseTimestamp(
    report.createdAtServer,
    "createdAtServer",
    sessionId,
  );
  const expiresAt = parseTimestamp(
    report.expiresAtServer,
    "expiresAtServer",
    sessionId,
  );
  const ttl = expiresAt - createdAt;
  if (ttl <= 0) {
    fail(
      "malformed",
      "expiresAtServer must be after createdAtServer",
      sessionId,
    );
  }
  if (ttl > REPORT_TTL_MS) {
    fail(
      "malformed",
      "expiresAtServer exceeds 24 hours after createdAtServer",
      sessionId,
    );
  }

  const seenItemIds = new Set<string>();
  for (const section of ITEM_SECTIONS) {
    const items = report[section];
    if (!Array.isArray(items) || items.length === 0) {
      fail(
        "malformed",
        `report ${section} must contain at least one item`,
        sessionId,
      );
    }
    items.forEach((item, index) =>
      validateReportItem(item, index, seenItemIds, sessionId),
    );
  }

  if (!Array.isArray(report.limitations) || report.limitations.length === 0) {
    fail(
      "malformed",
      "report limitations must contain at least one entry",
      sessionId,
    );
  }
  for (const limitation of report.limitations) {
    requireString(limitation, "limitations entry", sessionId);
  }
  requireString(report.fairnessBoundary, "fairnessBoundary", sessionId);
  requireString(
    report.rehearsalOnlyDisclaimer,
    "rehearsalOnlyDisclaimer",
    sessionId,
  );

  return report as unknown as ReportRecord;
}

/**
 * Validates that every report item cites at least one evidence identifier
 * that resolves to a valid same-session evidence record.
 */
export function validateReportGrounding(
  report: ReportRecord,
  evidence: unknown,
  serverNow: Date,
): ReportRecord {
  validateReportContent(report);
  const validatedEvidence = validateEvidenceForSession(
    evidence,
    report.sessionId,
    serverNow,
  );
  const evidenceById = new Map<EvidenceId, EvidenceRecord>();
  for (const record of validatedEvidence) {
    evidenceById.set(record.evidenceId, record);
  }
  const items: ReportItem[] = [
    ...report.strengths,
    ...report.opportunities,
    ...report.nextActions,
  ];
  for (const item of items) {
    for (const evidenceId of item.evidenceIds) {
      const record = evidenceById.get(evidenceId);
      if (record === undefined) {
        fail(
          "ungrounded_item",
          "report item cites an unknown evidence id",
          report.sessionId,
        );
      }
      if (record.sessionId !== report.sessionId) {
        fail(
          "evidence_cross_session",
          "report item cites evidence from another session",
          report.sessionId,
        );
      }
    }
  }
  return report;
}

/** True once the report has reached its fixed expiry instant. */
export function isReportExpired(report: ReportRecord, serverNow: Date): boolean {
  return serverNow.getTime() >= Date.parse(report.expiresAtServer);
}

function deepFreeze<T>(value: T): T {
  if (value !== null && typeof value === "object") {
    Object.freeze(value);
    for (const child of Object.values(value as Record<string, unknown>)) {
      deepFreeze(child);
    }
  }
  return value;
}

function cloneItem(item: ReportItem): ReportItem {
  return {
    itemId: item.itemId,
    kind: item.kind,
    text: item.text,
    evidenceIds: [...item.evidenceIds],
  };
}

/**
 * Returns a deep frozen copy of a report so callers cannot mutate a stored
 * creation or expiry timestamp through a shared reference.
 */
export function freezeReport(report: ReportRecord): ReportRecord {
  const copy: ReportRecord = {
    reportId: report.reportId,
    sessionId: report.sessionId,
    createdAtServer: report.createdAtServer,
    expiresAtServer: report.expiresAtServer,
    strengths: report.strengths.map(cloneItem),
    opportunities: report.opportunities.map(cloneItem),
    nextActions: report.nextActions.map(cloneItem),
    limitations: [...report.limitations],
    fairnessBoundary: report.fairnessBoundary,
    rehearsalOnlyDisclaimer: report.rehearsalOnlyDisclaimer,
  };
  return deepFreeze(copy);
}
