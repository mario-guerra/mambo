/**
 * Injection seams and in-memory stores for the retention sweep (C1).
 *
 * `RetentionScheduler.sweep(serverNow)` never owns record storage. It receives
 * one record store per retention class through its constructor, asks each
 * store for its records, removes only the records selected by the pure expiry
 * rules, and counts what the store actually removed. A store may be
 * synchronous or asynchronous; removals are idempotent and return the number
 * of records that were actually present and removed.
 */

import type {
  EvidenceRecord,
  OperationalRecord,
  ReportRecord,
} from "../contracts";
import { RetentionError } from "./errors";
import {
  isEvidenceExpired,
  isOperationalRecordExpired,
  isReportExpired,
} from "./expiry";

/** Minimal storage seam consumed by `RetentionScheduler.sweep`. */
export interface RetentionRecordStore<TRecord> {
  /** Returns every currently stored record, including expired ones. */
  list(): readonly TRecord[] | Promise<readonly TRecord[]>;
  /**
   * Removes the named records. Ids that are already absent are ignored.
   * Returns the number of records actually removed.
   */
  remove(recordIds: readonly string[]): number | Promise<number>;
}

export type EvidenceRetentionStore = RetentionRecordStore<EvidenceRecord>;
export type ReportRetentionStore = RetentionRecordStore<ReportRecord>;
export type OperationalRecordRetentionStore =
  RetentionRecordStore<OperationalRecord>;

export interface InMemoryRetentionRecordStoreOptions<TRecord> {
  readonly idOf: (record: TRecord) => string;
  readonly isExpired: (record: TRecord, serverNow: Date) => boolean;
}

/**
 * Boring process-local record store used by tests and the in-memory product.
 * Retrieval returns `null` once a record is expired, and never mutates the
 * record's creation or expiry timestamps.
 */
export class InMemoryRetentionRecordStore<TRecord>
  implements RetentionRecordStore<TRecord>
{
  readonly #records = new Map<string, TRecord>();
  readonly #idOf: (record: TRecord) => string;
  readonly #isExpired: (record: TRecord, serverNow: Date) => boolean;

  constructor(options: InMemoryRetentionRecordStoreOptions<TRecord>) {
    if (
      typeof options !== "object" ||
      options === null ||
      typeof options.idOf !== "function" ||
      typeof options.isExpired !== "function"
    ) {
      throw new TypeError(
        "InMemoryRetentionRecordStore requires idOf and isExpired functions",
      );
    }
    this.#idOf = options.idOf;
    this.#isExpired = options.isExpired;
  }

  add(record: TRecord): void {
    const id = this.#idOf(record);
    if (typeof id !== "string" || id.trim().length === 0) {
      throw new RetentionError(
        "malformed_record",
        "retention record id must be a non-empty string",
      );
    }
    this.#records.set(id, record);
  }

  list(): readonly TRecord[] {
    return [...this.#records.values()];
  }

  /**
   * Returns the record only while it is within retention. An expired record
   * is unavailable immediately and cannot be revived by retrieval.
   */
  retrieve(recordId: string, serverNow: Date): TRecord | null {
    const record = this.#records.get(recordId);
    if (record === undefined) {
      return null;
    }
    return this.#isExpired(record, serverNow) ? null : record;
  }

  remove(recordIds: readonly string[]): number {
    let removed = 0;
    for (const recordId of recordIds) {
      if (this.#records.delete(recordId)) {
        removed += 1;
      }
    }
    return removed;
  }
}

export function createEvidenceRetentionStore(): InMemoryRetentionRecordStore<EvidenceRecord> {
  return new InMemoryRetentionRecordStore({
    idOf: (record) => record.evidenceId,
    isExpired: isEvidenceExpired,
  });
}

export function createReportRetentionStore(): InMemoryRetentionRecordStore<ReportRecord> {
  return new InMemoryRetentionRecordStore({
    idOf: (record) => record.reportId,
    isExpired: isReportExpired,
  });
}

export function createOperationalRecordRetentionStore(): InMemoryRetentionRecordStore<OperationalRecord> {
  return new InMemoryRetentionRecordStore({
    idOf: (record) => record.recordId,
    isExpired: isOperationalRecordExpired,
  });
}
