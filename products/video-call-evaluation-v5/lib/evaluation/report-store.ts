/**
 * Immutable in-memory report store (C1).
 *
 * A stored report is a deep-frozen snapshot: its `createdAtServer` and
 * `expiresAtServer` are fixed at creation. Retrieval returns the frozen
 * report without mutating it, and a retry cannot replace or extend an
 * existing report — duplicate or conflicting saves fail closed.
 */

import type { ReportId, ReportRecord, SessionId } from "../contracts";
import { EvaluationError } from "./errors";
import { freezeReport, isReportExpired, validateReportContent } from "./report";

export interface ReportStore {
  /**
   * Stores a newly created report and returns the immutable stored copy.
   * Saving an identical report is idempotent; any conflicting report for the
   * same report id or session fails without changing the stored record.
   */
  save(report: ReportRecord): ReportRecord;
  /** Returns the session's unexpired report, or `null`; never extends expiry. */
  retrieve(sessionId: SessionId, serverNow: Date): ReportRecord | null;
  /** Returns the unexpired report for a report id, or `null`; never extends expiry. */
  retrieveById(reportId: ReportId, serverNow: Date): ReportRecord | null;
  /** Returns the stored report for a session including an expired one, or `null`. */
  findStored(sessionId: SessionId): ReportRecord | null;
  /** Returns every stored report, including expired reports, as immutable values. */
  list(): ReportRecord[];
}

function sameReport(left: ReportRecord, right: ReportRecord): boolean {
  return JSON.stringify(left) === JSON.stringify(right);
}

function immutableConflict(sessionId: SessionId | null): never {
  throw new EvaluationError(
    "report_immutable",
    "a stored report cannot be replaced or have its expiry extended",
    { sessionId },
  );
}

/** In-memory `ReportStore` with immutable creation and expiry timestamps. */
export class InMemoryReportStore implements ReportStore {
  readonly #bySession = new Map<SessionId, ReportRecord>();
  readonly #byReportId = new Map<ReportId, ReportRecord>();

  save(report: ReportRecord): ReportRecord {
    const validated = validateReportContent(report);
    const existingById = this.#byReportId.get(validated.reportId);
    if (existingById !== undefined) {
      if (sameReport(existingById, validated)) {
        return existingById;
      }
      immutableConflict(validated.sessionId);
    }
    const existingBySession = this.#bySession.get(validated.sessionId);
    if (existingBySession !== undefined) {
      immutableConflict(validated.sessionId);
    }
    const frozen = freezeReport(validated);
    this.#bySession.set(frozen.sessionId, frozen);
    this.#byReportId.set(frozen.reportId, frozen);
    return frozen;
  }

  retrieve(sessionId: SessionId, serverNow: Date): ReportRecord | null {
    const stored = this.#bySession.get(sessionId);
    if (stored === undefined) {
      return null;
    }
    if (isReportExpired(stored, serverNow)) {
      return null;
    }
    return stored;
  }

  retrieveById(reportId: ReportId, serverNow: Date): ReportRecord | null {
    const stored = this.#byReportId.get(reportId);
    if (stored === undefined) {
      return null;
    }
    if (isReportExpired(stored, serverNow)) {
      return null;
    }
    return stored;
  }

  findStored(sessionId: SessionId): ReportRecord | null {
    return this.#bySession.get(sessionId) ?? null;
  }

  list(): ReportRecord[] {
    return [...this.#bySession.values()];
  }
}

/** Constructs the immutable in-memory `ReportStore`. */
export function createInMemoryReportStore(): InMemoryReportStore {
  return new InMemoryReportStore();
}
