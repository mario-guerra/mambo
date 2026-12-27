/**
 * Retention deadlines for evidence, reports, and operational records (C1).
 *
 * The TTL ceilings are imported verbatim from `lib/contracts/index.ts`:
 * evidence and reports may not outlive 24 hours after creation, and redacted
 * operational records may not outlive 90 days after creation. A record's own
 * `expiresAtServer` may bring expiry earlier, but never later than the class
 * ceiling, and a record at the exact deadline is already expired.
 */

import {
  EVIDENCE_TTL_HOURS,
  OPERATIONAL_RECORD_TTL_DAYS,
  REPORT_TTL_HOURS,
} from "../contracts";
import type {
  EvidenceRecord,
  OperationalRecord,
  ReportRecord,
} from "../contracts";
import { RetentionError } from "./errors";

const SECOND_MS = 1000;
const MINUTE_MS = 60 * SECOND_MS;
const HOUR_MS = 60 * MINUTE_MS;
const DAY_MS = 24 * HOUR_MS;

export const EVIDENCE_TTL_MS = EVIDENCE_TTL_HOURS * HOUR_MS;
export const REPORT_TTL_MS = REPORT_TTL_HOURS * HOUR_MS;
export const OPERATIONAL_RECORD_TTL_MS =
  OPERATIONAL_RECORD_TTL_DAYS * DAY_MS;

function isPlainObject(
  value: unknown,
): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

/** Validates the single authoritative sweep clock input. */
export function parseRetentionServerNow(serverNow: unknown): Date {
  if (!(serverNow instanceof Date) || !Number.isFinite(serverNow.getTime())) {
    throw new RetentionError(
      "malformed_server_now",
      "serverNow must be a valid Date",
    );
  }
  return serverNow;
}

function parseTimestamp(
  value: unknown,
  field: string,
  recordLabel: string,
): number {
  if (typeof value !== "string" || value.trim().length === 0) {
    throw new RetentionError(
      "malformed_record",
      `${recordLabel}.${field} must be an ISO timestamp`,
    );
  }
  const parsed = Date.parse(value);
  if (!Number.isFinite(parsed)) {
    throw new RetentionError(
      "malformed_record",
      `${recordLabel}.${field} must be an ISO timestamp`,
    );
  }
  return parsed;
}

function demandRecord(
  value: unknown,
  recordLabel: string,
): Record<string, unknown> {
  if (!isPlainObject(value)) {
    throw new RetentionError(
      "malformed_record",
      `${recordLabel} must be an object`,
    );
  }
  return value;
}

/**
 * Inclusive retention deadline in epoch milliseconds: the earlier of the
 * record's explicit expiry and its class ceiling (`createdAt + ttlMs`).
 */
function retentionDeadlineMs(
  createdAt: unknown,
  expiresAt: unknown,
  ttlMs: number,
  createdField: string,
  recordLabel: string,
): number {
  const createdAtMs = parseTimestamp(createdAt, createdField, recordLabel);
  const expiresAtMs = parseTimestamp(
    expiresAt,
    "expiresAtServer",
    recordLabel,
  );
  return Math.min(expiresAtMs, createdAtMs + ttlMs);
}

/** True once evidence has reached its fixed 24-hour retention deadline. */
export function isEvidenceExpired(
  record: EvidenceRecord,
  serverNow: Date,
): boolean {
  const raw = demandRecord(record, "evidence record");
  const nowMs = parseRetentionServerNow(serverNow).getTime();
  const deadlineMs = retentionDeadlineMs(
    raw.recordedAtServer,
    raw.expiresAtServer,
    EVIDENCE_TTL_MS,
    "recordedAtServer",
    "evidence record",
  );
  return nowMs >= deadlineMs;
}

/** True once a report has reached its fixed 24-hour retention deadline. */
export function isReportExpired(
  record: ReportRecord,
  serverNow: Date,
): boolean {
  const raw = demandRecord(record, "report record");
  const nowMs = parseRetentionServerNow(serverNow).getTime();
  const deadlineMs = retentionDeadlineMs(
    raw.createdAtServer,
    raw.expiresAtServer,
    REPORT_TTL_MS,
    "createdAtServer",
    "report record",
  );
  return nowMs >= deadlineMs;
}

/** True once an operational record has reached its fixed 90-day deadline. */
export function isOperationalRecordExpired(
  record: OperationalRecord,
  serverNow: Date,
): boolean {
  const raw = demandRecord(record, "operational record");
  const nowMs = parseRetentionServerNow(serverNow).getTime();
  const deadlineMs = retentionDeadlineMs(
    raw.recordedAtServer,
    raw.expiresAtServer,
    OPERATIONAL_RECORD_TTL_MS,
    "recordedAtServer",
    "operational record",
  );
  return nowMs >= deadlineMs;
}
