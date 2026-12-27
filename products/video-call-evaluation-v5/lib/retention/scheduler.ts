/**
 * Deterministic retention sweep (C1, MAMBO-57569-04-C1RETENTION).
 *
 * `DefaultRetentionScheduler` implements `RetentionScheduler.sweep(serverNow)`.
 * Selection is a pure function of the injected stores' records and the
 * supplied `serverNow`: it never consults an ambient or browser clock, and it
 * never mutates a record's creation or expiry timestamps.
 *
 * A sweep lists each store once, selects expired record ids in a stable
 * order, and asks the owning store to remove them. Removal counts come from
 * the stores, so repeating a sweep, or retrying after an injected partial
 * removal failure, converges without double-counting a record that has
 * already been removed.
 */

import type {
  EvidenceRecord,
  OperationalRecord,
  ReportRecord,
  RetentionScheduler,
  RetentionSweepResult,
} from "../contracts";
import { RetentionError } from "./errors";
import {
  isEvidenceExpired,
  isOperationalRecordExpired,
  isReportExpired,
  parseRetentionServerNow,
} from "./expiry";
import type { RetentionRecordStore } from "./store";

export interface RetentionSchedulerDependencies {
  readonly evidenceStore: RetentionRecordStore<EvidenceRecord>;
  readonly reportStore: RetentionRecordStore<ReportRecord>;
  readonly operationalRecordStore: RetentionRecordStore<OperationalRecord>;
}

function assertStore(store: unknown, name: string): void {
  if (
    typeof store !== "object" ||
    store === null ||
    typeof (store as { list?: unknown }).list !== "function" ||
    typeof (store as { remove?: unknown }).remove !== "function"
  ) {
    throw new TypeError(
      `RetentionScheduler requires ${name} to implement list() and remove()`,
    );
  }
}

function compareRecordIds(left: string, right: string): number {
  return left < right ? -1 : left > right ? 1 : 0;
}

function demandRecord(
  value: unknown,
  recordLabel: string,
): Record<string, unknown> {
  if (typeof value !== "object" || value === null || Array.isArray(value)) {
    throw new RetentionError(
      "malformed_record",
      `${recordLabel} must be an object`,
    );
  }
  return value as Record<string, unknown>;
}

/**
 * Pure selection of the expired record ids for one store. The returned ids
 * are de-duplicated and sorted with a locale-independent comparison so the
 * removal order is stable for identical inputs.
 */
export function selectExpiredRecordIds<TRecord>(
  records: readonly TRecord[],
  recordIdOf: (record: TRecord) => string,
  isExpired: (record: TRecord, serverNow: Date) => boolean,
  serverNow: Date,
): string[] {
  if (!Array.isArray(records)) {
    throw new RetentionError(
      "malformed_store",
      "retention store list() must return an array",
    );
  }
  const expired = new Set<string>();
  for (const record of records) {
    demandRecord(record, "retention record");
    const id = recordIdOf(record);
    if (typeof id !== "string" || id.trim().length === 0) {
      throw new RetentionError(
        "malformed_record",
        "retention record id must be a non-empty string",
      );
    }
    if (isExpired(record, serverNow)) {
      expired.add(id);
    }
  }
  return [...expired].sort(compareRecordIds);
}

/** Default implementation of `RetentionScheduler.sweep(serverNow)`. */
export class DefaultRetentionScheduler implements RetentionScheduler {
  readonly #deps: RetentionSchedulerDependencies;

  constructor(deps: RetentionSchedulerDependencies) {
    if (typeof deps !== "object" || deps === null) {
      throw new TypeError(
        "RetentionScheduler requires injected record stores",
      );
    }
    assertStore(deps.evidenceStore, "evidenceStore");
    assertStore(deps.reportStore, "reportStore");
    assertStore(deps.operationalRecordStore, "operationalRecordStore");
    this.#deps = deps;
  }

  async sweep(serverNow: Date): Promise<RetentionSweepResult> {
    const now = parseRetentionServerNow(serverNow);

    const evidenceRecords = await this.#deps.evidenceStore.list();
    const reportRecords = await this.#deps.reportStore.list();
    const operationalRecords = await this.#deps.operationalRecordStore.list();

    const expiredEvidenceIds = selectExpiredRecordIds(
      evidenceRecords,
      (record) => record.evidenceId,
      isEvidenceExpired,
      now,
    );
    const expiredReportIds = selectExpiredRecordIds(
      reportRecords,
      (record) => record.reportId,
      isReportExpired,
      now,
    );
    const expiredOperationalRecordIds = selectExpiredRecordIds(
      operationalRecords,
      (record) => record.recordId,
      isOperationalRecordExpired,
      now,
    );

    const expiredEvidence = await this.#removeExpired(
      this.#deps.evidenceStore,
      expiredEvidenceIds,
    );
    const expiredReports = await this.#removeExpired(
      this.#deps.reportStore,
      expiredReportIds,
    );
    const expiredOperationalRecords = await this.#removeExpired(
      this.#deps.operationalRecordStore,
      expiredOperationalRecordIds,
    );

    return { expiredEvidence, expiredReports, expiredOperationalRecords };
  }

  async #removeExpired<TRecord>(
    store: RetentionRecordStore<TRecord>,
    recordIds: readonly string[],
  ): Promise<number> {
    if (recordIds.length === 0) {
      return 0;
    }
    const removed = await store.remove(recordIds);
    if (
      typeof removed !== "number" ||
      !Number.isInteger(removed) ||
      removed < 0 ||
      removed > recordIds.length
    ) {
      throw new RetentionError(
        "malformed_store",
        "retention store remove() must return a non-negative integer count",
      );
    }
    return removed;
  }
}

/** Constructs the deterministic retention scheduler over injected stores. */
export function createRetentionScheduler(
  deps: RetentionSchedulerDependencies,
): RetentionScheduler {
  return new DefaultRetentionScheduler(deps);
}
