/**
 * Rehearsal v5 — dated tariff registry port (MAMBO-57569-03-F2).
 *
 * Deployment-specific per-modality tariff rates are not published in public
 * primary sources, so the tariff must come from a dated deployment tariff
 * record at runtime (see `docs/provider-facts/openai-realtime-gpt-realtime.md`,
 * claim C6). This module defines the injected `TariffRegistry` port and a
 * deterministic in-memory implementation.
 *
 * Fail-closed rule: a usage event whose `tariffId`, `tariffEffectiveDate`,
 * event date, or modality is not covered by a dated tariff record is
 * unsupported. Unknown or unsupported tariff dates block settlement — there
 * is no permissive fallback and no fabricated tariff.
 */

import { MODALITIES } from "../contracts";
import type { IsoTimestamp, Modality } from "../contracts";

/** Strict ISO calendar date: `YYYY-MM-DD`. */
const ISO_CALENDAR_DATE_PATTERN = /^(\d{4})-(\d{2})-(\d{2})$/;

/** One dated deployment tariff record: identity, validity window, modalities. */
export interface TariffRecord {
  readonly tariffId: string;
  /** ISO calendar date on which this tariff takes effect (inclusive). */
  readonly effectiveDate: string;
  /**
   * ISO calendar date on which this tariff stops applying (exclusive);
   * `null` means the record is open-ended.
   */
  readonly supersededOn: string | null;
  /** Modalities this dated tariff record prices. */
  readonly modalities: readonly Modality[];
}

/** Lookup key for one provider usage event. */
export interface TariffLookup {
  readonly tariffId: string;
  readonly tariffEffectiveDate: string;
  readonly modality: Modality;
  /** Server-observed time of the provider usage event. */
  readonly occurredAtServer: Date | IsoTimestamp;
}

/** Dated tariff configuration port; consumers never invent tariff values. */
export interface TariffRegistry {
  /**
   * Returns the dated tariff record that prices `lookup`, or `null` when the
   * tariff is unknown, the date is unsupported, the event falls outside the
   * record's validity window, or the modality is not priced by that record.
   */
  resolve(lookup: TariffLookup): TariffRecord | null;
}

/** True only for a real `YYYY-MM-DD` calendar date. */
export function isIsoCalendarDate(value: unknown): value is string {
  if (typeof value !== "string") {
    return false;
  }
  const match = ISO_CALENDAR_DATE_PATTERN.exec(value);
  if (match === null) {
    return false;
  }
  const year = Number(match[1]);
  const month = Number(match[2]);
  const day = Number(match[3]);
  if (month < 1 || month > 12 || day < 1 || day > 31) {
    return false;
  }
  const ms = Date.UTC(year, month - 1, day);
  if (!Number.isFinite(ms)) {
    return false;
  }
  const date = new Date(ms);
  return (
    date.getUTCFullYear() === year &&
    date.getUTCMonth() === month - 1 &&
    date.getUTCDate() === day
  );
}

/** UTC midnight epoch milliseconds for a validated `YYYY-MM-DD` date. */
function calendarDateMs(value: string): number {
  const match = ISO_CALENDAR_DATE_PATTERN.exec(value);
  if (match === null) {
    return Number.NaN;
  }
  return Date.UTC(Number(match[1]), Number(match[2]) - 1, Number(match[3]));
}

function eventDateMs(occurredAtServer: Date | IsoTimestamp): number | null {
  if (occurredAtServer instanceof Date) {
    return Number.isNaN(occurredAtServer.getTime())
      ? null
      : occurredAtServer.getTime();
  }
  if (typeof occurredAtServer !== "string") {
    return null;
  }
  const ms = Date.parse(occurredAtServer);
  return Number.isFinite(ms) ? ms : null;
}

function validateTariffRecord(record: TariffRecord): TariffRecord {
  if (typeof record !== "object" || record === null) {
    throw new TypeError("Tariff record must be an object");
  }
  if (typeof record.tariffId !== "string" || record.tariffId.trim().length === 0) {
    throw new TypeError("Tariff record `tariffId` must be a non-empty string");
  }
  if (!isIsoCalendarDate(record.effectiveDate)) {
    throw new RangeError(
      "Tariff record `effectiveDate` must be a YYYY-MM-DD calendar date",
    );
  }
  if (record.supersededOn !== null) {
    if (!isIsoCalendarDate(record.supersededOn)) {
      throw new RangeError(
        "Tariff record `supersededOn` must be null or a YYYY-MM-DD calendar date",
      );
    }
    if (
      calendarDateMs(record.supersededOn) <= calendarDateMs(record.effectiveDate)
    ) {
      throw new RangeError(
        "Tariff record `supersededOn` must be after `effectiveDate`",
      );
    }
  }
  if (!Array.isArray(record.modalities) || record.modalities.length === 0) {
    throw new TypeError(
      "Tariff record `modalities` must list at least one supported modality",
    );
  }
  const seen = new Set<string>();
  for (const modality of record.modalities) {
    if (!(MODALITIES as readonly string[]).includes(modality)) {
      throw new RangeError(
        "Tariff record `modalities` must contain only audio or visual",
      );
    }
    if (seen.has(modality)) {
      throw new RangeError(
        "Tariff record `modalities` must not repeat a modality",
      );
    }
    seen.add(modality);
  }
  return {
    tariffId: record.tariffId,
    effectiveDate: record.effectiveDate,
    supersededOn: record.supersededOn,
    modalities: Object.freeze([...record.modalities]),
  };
}

/**
 * Deterministic dated tariff registry built from deployment tariff records.
 * Each `(tariffId, effectiveDate)` pair identifies exactly one dated record.
 */
export class InMemoryTariffRegistry implements TariffRegistry {
  readonly #records = new Map<string, TariffRecord>();

  constructor(records: readonly TariffRecord[]) {
    if (!Array.isArray(records)) {
      throw new TypeError("Tariff records must be an array");
    }
    for (const record of records) {
      const validated = validateTariffRecord(record);
      const key = `${validated.tariffId}\u0000${validated.effectiveDate}`;
      if (this.#records.has(key)) {
        throw new Error(
          `Duplicate tariff record for ${validated.tariffId} effective ${validated.effectiveDate}`,
        );
      }
      this.#records.set(key, validated);
    }
  }

  get size(): number {
    return this.#records.size;
  }

  resolve(lookup: TariffLookup): TariffRecord | null {
    if (typeof lookup !== "object" || lookup === null) {
      return null;
    }
    const { tariffId, tariffEffectiveDate, modality } = lookup;
    if (typeof tariffId !== "string" || tariffId.trim().length === 0) {
      return null;
    }
    if (!isIsoCalendarDate(tariffEffectiveDate)) {
      return null;
    }
    if (!(MODALITIES as readonly string[]).includes(modality)) {
      return null;
    }
    const record = this.#records.get(
      `${tariffId}\u0000${tariffEffectiveDate}`,
    );
    if (record === undefined) {
      return null;
    }
    if (!record.modalities.includes(modality)) {
      return null;
    }
    const occurredAtMs = eventDateMs(lookup.occurredAtServer);
    if (occurredAtMs === null) {
      return null;
    }
    const fromMs = calendarDateMs(record.effectiveDate);
    const untilMs =
      record.supersededOn === null
        ? Number.POSITIVE_INFINITY
        : calendarDateMs(record.supersededOn);
    if (occurredAtMs < fromMs || occurredAtMs >= untilMs) {
      return null;
    }
    return record;
  }
}
