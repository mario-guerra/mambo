/**
 * Rehearsal v5 — tariff-dated spend ledger (MAMBO-57569-03-F2).
 *
 * Every accepted provider usage event is normalized into one tariff-dated,
 * modality-specific `LedgerEntry` whose amount is integer US cents. Money
 * arithmetic is exact: a provider-reported decimal dollar charge is converted
 * to an exact `BigInt` rational number of cents and only then ceiling-rounded
 * to integer cents. The ceiling is applied independently per provider charge
 * and per resulting modality ledger entry before any summation; fractional
 * amounts are never summed and then rounded.
 *
 * Fail-closed ingestion rules:
 * - only server-observed supported provider events are ingested: malformed
 *   events, events dated in the future, and events whose dated tariff is
 *   unknown or whose modality the dated tariff does not price are rejected;
 * - ingestion is idempotent by provider event id: a repeated event returns the
 *   already-recorded entry without adding a second charge;
 * - a rejected or unsupported event is recorded as an accounting failure for
 *   its session so settlement cannot silently succeed.
 */

import { randomUUID } from "node:crypto";

import { MODALITIES } from "../contracts";
import type {
  Clock,
  IntegerCents,
  IsoTimestamp,
  LedgerEntry,
  LedgerEntryId,
  ProviderUsageEvent,
  SessionId,
} from "../contracts";
import { isIsoCalendarDate } from "./tariff";
import type { TariffRecord, TariffRegistry } from "./tariff";

/** Closed set of spend-ledger ingestion rejection reasons. */
export const SPEND_LEDGER_REJECTION_REASONS = [
  "malformed_usage_event",
  "future_usage_event",
  "unsupported_tariff",
  "unattributable_usage",
] as const;
export type SpendLedgerRejectionReason =
  (typeof SPEND_LEDGER_REJECTION_REASONS)[number];

/** Raised when a provider usage event cannot be ingested into the ledger. */
export class SpendLedgerError extends Error {
  readonly reason: SpendLedgerRejectionReason;
  /** Session the rejected event was attributed to, when it carried one. */
  readonly sessionId: SessionId | null;

  constructor(
    reason: SpendLedgerRejectionReason,
    message: string,
    sessionId: SessionId | null,
  ) {
    super(message);
    this.name = "SpendLedgerError";
    this.reason = reason;
    this.sessionId = sessionId;
  }
}

export function isSpendLedgerError(value: unknown): value is SpendLedgerError {
  return value instanceof SpendLedgerError;
}

/** Exact rational number with a strictly positive denominator. */
export interface ExactRational {
  readonly numerator: bigint;
  readonly denominator: bigint;
}

const DECIMAL_PATTERN = /^([+-])?(\d+)(?:\.(\d+))?(?:[eE]([+-]?\d+))?$/;

function assertNonNegativeFiniteCharge(value: unknown): asserts value is number {
  if (typeof value !== "number" || !Number.isFinite(value)) {
    throw new TypeError("Provider charge must be a finite number of US dollars");
  }
  if (value < 0) {
    throw new RangeError("Provider charge must not be negative");
  }
}

/**
 * Converts a provider-reported decimal dollar charge to an exact rational
 * number of US cents. The number's shortest round-trip decimal form is used,
 * so `0.011` USD is exactly `11/10` cents and never a binary approximation.
 */
export function usdChargeToExactCents(chargeUsd: number): ExactRational {
  assertNonNegativeFiniteCharge(chargeUsd);
  const text = String(chargeUsd);
  const match = DECIMAL_PATTERN.exec(text);
  if (match === null) {
    throw new RangeError("Provider charge is not a decimal number");
  }
  const fractionDigits = match[3] ?? "";
  const exponent = match[4] === undefined ? 0 : Number(match[4]);
  if (!Number.isSafeInteger(exponent)) {
    throw new RangeError("Provider charge exponent is out of range");
  }
  let digits = BigInt(`${match[2]}${fractionDigits}`);
  // value = digits / 10^scale dollars, so cents = digits * 100 / 10^scale.
  let scale = fractionDigits.length - exponent;
  if (scale < 0) {
    digits *= 10n ** BigInt(-scale);
    scale = 0;
  }
  const cents = digits * 100n;
  if (scale <= 2) {
    return {
      numerator: cents / 10n ** BigInt(scale),
      denominator: 1n,
    };
  }
  const denominator = 10n ** BigInt(scale);
  const divisor = greatestCommonDivisor(cents, denominator);
  return {
    numerator: cents / divisor,
    denominator: denominator / divisor,
  };
}

function greatestCommonDivisor(left: bigint, right: bigint): bigint {
  let a = left < 0n ? -left : left;
  let b = right;
  while (b !== 0n) {
    const remainder = a % b;
    a = b;
    b = remainder;
  }
  return a === 0n ? 1n : a;
}

/** Ceiling of a non-negative exact rational to a `bigint`. */
export function ceilRational(value: ExactRational): bigint {
  if (
    typeof value !== "object" ||
    value === null ||
    typeof value.numerator !== "bigint" ||
    typeof value.denominator !== "bigint"
  ) {
    throw new TypeError("Exact rational must carry bigint numerator and denominator");
  }
  if (value.denominator <= 0n) {
    throw new RangeError("Exact rational denominator must be positive");
  }
  if (value.numerator < 0n) {
    throw new RangeError("Exact rational must not be negative");
  }
  return (value.numerator + value.denominator - 1n) / value.denominator;
}

/**
 * Ceiling of a provider-reported decimal USD charge to integer cents. The
 * ceiling is applied to this provider charge alone, before any summation.
 */
export function ceilChargeToIntegerCents(chargeUsd: number): IntegerCents {
  const cents = ceilRational(usdChargeToExactCents(chargeUsd));
  if (cents > BigInt(Number.MAX_SAFE_INTEGER)) {
    throw new RangeError("Provider charge exceeds the supported integer-cent range");
  }
  return Number(cents);
}

/** Integer-cent totals derived from the ledger for one session. */
export interface SpendTotals {
  /** Sum of independently ceiled ledger entries in `accrued` or `settled` state. */
  readonly trustedAccruedCents: IntegerCents;
  /** Sum of independently ceiled ledger entries in `in_flight` state. */
  readonly attributableInFlightCents: IntegerCents;
}

export interface SpendLedgerOptions {
  readonly tariffRegistry: TariffRegistry;
  readonly clock: Clock;
  /** Optional deterministic ledger-entry id factory; defaults to a random id. */
  readonly generateLedgerEntryId?: () => LedgerEntryId;
}

function isPlainRecord(value: unknown): value is Record<string, unknown> {
  if (typeof value !== "object" || value === null || Array.isArray(value)) {
    return false;
  }
  const prototype = Object.getPrototypeOf(value);
  return prototype === Object.prototype || prototype === null;
}

function isNonEmptyString(value: unknown): value is string {
  return typeof value === "string" && value.trim().length > 0;
}

function isValidIsoTimestamp(value: unknown): value is IsoTimestamp {
  if (typeof value !== "string") {
    return false;
  }
  return Number.isFinite(Date.parse(value));
}

/**
 * Authoritative tariff-dated spend ledger. Entries are held in process memory
 * only; no raw media, transcript, or credential ever enters the ledger.
 */
export class SpendLedger {
  readonly #tariffRegistry: TariffRegistry;
  readonly #clock: Clock;
  readonly #generateLedgerEntryId: () => LedgerEntryId;
  readonly #entries = new Map<LedgerEntryId, LedgerEntry>();
  readonly #entriesByProviderEventId = new Map<string, LedgerEntryId>();
  readonly #sessionEntryIds = new Map<SessionId, LedgerEntryId[]>();
  readonly #sessionsWithRejectedUsage = new Set<SessionId>();

  constructor(options: SpendLedgerOptions) {
    if (typeof options !== "object" || options === null) {
      throw new TypeError("SpendLedger options must be an object");
    }
    if (
      typeof options.tariffRegistry !== "object" ||
      options.tariffRegistry === null ||
      typeof options.tariffRegistry.resolve !== "function"
    ) {
      throw new TypeError("SpendLedger requires a TariffRegistry");
    }
    if (
      typeof options.clock !== "object" ||
      options.clock === null ||
      typeof options.clock.nowServer !== "function"
    ) {
      throw new TypeError("SpendLedger requires a Clock");
    }
    this.#tariffRegistry = options.tariffRegistry;
    this.#clock = options.clock;
    this.#generateLedgerEntryId =
      options.generateLedgerEntryId ?? (() => randomUUID());
  }

  /**
   * Ingests one server-observed provider usage event. Rejected inputs throw a
   * `SpendLedgerError` and leave no ledger entry; the rejection is recorded
   * against the session so settlement is blocked rather than guessed.
   */
  accept(event: ProviderUsageEvent): LedgerEntry {
    const sessionId =
      isPlainRecord(event) && isNonEmptyString(event.sessionId)
        ? event.sessionId
        : null;

    this.#assertEvent(event, sessionId);
    const validEvent = event as ProviderUsageEvent;
    const now = this.#requireServerNow();

    // Idempotency by provider event id: a repeated event never adds a second
    // charge while the existing entry is unsettled (or after it has settled).
    const existingId = this.#entriesByProviderEventId.get(
      validEvent.providerEventId,
    );
    if (existingId !== undefined) {
      const existing = this.#entries.get(existingId);
      if (existing !== undefined) {
        if (existing.sessionId !== validEvent.sessionId) {
          this.#reject(
            "unattributable_usage",
            "Provider usage event id is already bound to another session",
            validEvent.sessionId,
          );
        }
        return { ...existing };
      }
    }

    const occurredAtMs = Date.parse(validEvent.occurredAtServer);
    if (occurredAtMs > now.getTime()) {
      this.#reject(
        "future_usage_event",
        "Provider usage event is dated in the future of server time",
        validEvent.sessionId,
      );
    }

    const tariff = this.#resolveTariff(validEvent);
    if (tariff === null) {
      this.#reject(
        "unsupported_tariff",
        "Provider usage event has no supported dated tariff for its modality",
        validEvent.sessionId,
      );
    }

    let amountCents: IntegerCents;
    try {
      // Independent ceiling per provider charge, applied to the exact rational
      // cents value before the entry is created or summed.
      amountCents = ceilChargeToIntegerCents(validEvent.chargeUsd);
    } catch {
      this.#reject(
        "malformed_usage_event",
        "Provider usage event charge cannot be represented in integer cents",
        validEvent.sessionId,
      );
    }

    const entry: LedgerEntry = {
      ledgerEntryId: this.#generateLedgerEntryId(),
      sessionId: validEvent.sessionId,
      tariffId: tariff.tariffId,
      tariffEffectiveDate: tariff.effectiveDate,
      modality: validEvent.modality,
      providerEventId: validEvent.providerEventId,
      amountCents,
      // Server-observed usage that is attributable to this session is in
      // flight until final supported provider accounting trusts it.
      state: "in_flight",
      recordedAtServer: now.toISOString(),
    };
    if (this.#entries.has(entry.ledgerEntryId)) {
      throw new Error(`Ledger entry ${entry.ledgerEntryId} already exists`);
    }
    this.#entries.set(entry.ledgerEntryId, entry);
    this.#entriesByProviderEventId.set(
      entry.providerEventId,
      entry.ledgerEntryId,
    );
    const sessionEntries = this.#sessionEntryIds.get(entry.sessionId);
    if (sessionEntries === undefined) {
      this.#sessionEntryIds.set(entry.sessionId, [entry.ledgerEntryId]);
    } else {
      sessionEntries.push(entry.ledgerEntryId);
    }
    return { ...entry };
  }

  /** Returns a copy of one ledger entry, or null when it does not exist. */
  getEntry(ledgerEntryId: LedgerEntryId): LedgerEntry | null {
    const entry = this.#entries.get(ledgerEntryId);
    return entry === undefined ? null : { ...entry };
  }

  /** Returns a copy of the entry recorded for a provider event id. */
  getEntryByProviderEventId(providerEventId: string): LedgerEntry | null {
    const entryId = this.#entriesByProviderEventId.get(providerEventId);
    if (entryId === undefined) {
      return null;
    }
    return this.getEntry(entryId);
  }

  /** Returns copies of every accepted ledger entry for one session, in order. */
  listSessionEntries(sessionId: SessionId): LedgerEntry[] {
    const entryIds = this.#sessionEntryIds.get(sessionId) ?? [];
    return entryIds.map((entryId) => ({ ...(this.#entries.get(entryId) as LedgerEntry) }));
  }

  /** Number of accepted (supported, attributable) usage entries for a session. */
  usageEntryCount(sessionId: SessionId): number {
    return (this.#sessionEntryIds.get(sessionId) ?? []).length;
  }

  /** True when any supported usage entry exists for the session. */
  hasAcceptedUsage(sessionId: SessionId): boolean {
    return this.usageEntryCount(sessionId) > 0;
  }

  /** True when any provider usage was observed, accepted or rejected. */
  hasObservedUsage(sessionId: SessionId): boolean {
    return (
      this.usageEntryCount(sessionId) > 0 ||
      this.#sessionsWithRejectedUsage.has(sessionId)
    );
  }

  /** True when an unsupported, malformed, or unattributable usage was observed. */
  hasUnsupportedUsage(sessionId: SessionId): boolean {
    return this.#sessionsWithRejectedUsage.has(sessionId);
  }

  /**
   * Integer-cent totals for limit evaluation. Only already-ceiled integer
   * entry amounts are summed; rejected entries contribute nothing.
   */
  totals(sessionId: SessionId): SpendTotals {
    let trusted = 0n;
    let inFlight = 0n;
    for (const entryId of this.#sessionEntryIds.get(sessionId) ?? []) {
      const entry = this.#entries.get(entryId);
      if (entry === undefined) {
        continue;
      }
      if (entry.state === "accrued" || entry.state === "settled") {
        trusted += BigInt(entry.amountCents);
      } else if (entry.state === "in_flight") {
        inFlight += BigInt(entry.amountCents);
      }
    }
    return {
      trustedAccruedCents: this.#toIntegerCents(trusted),
      attributableInFlightCents: this.#toIntegerCents(inFlight),
    };
  }

  /**
   * Promotes in-flight entries to trusted accrued entries once final supported
   * provider accounting is observed. Returns the promoted entries.
   */
  markAccrued(sessionId: SessionId): LedgerEntry[] {
    return this.#promote(sessionId, "in_flight", "accrued");
  }

  /**
   * Marks trusted accrued entries settled once the reservation settles.
   * Returns the settled entries.
   */
  markSettled(sessionId: SessionId): LedgerEntry[] {
    return this.#promote(sessionId, "accrued", "settled");
  }

  #promote(
    sessionId: SessionId,
    from: LedgerEntry["state"],
    to: LedgerEntry["state"],
  ): LedgerEntry[] {
    const promoted: LedgerEntry[] = [];
    for (const entryId of this.#sessionEntryIds.get(sessionId) ?? []) {
      const entry = this.#entries.get(entryId);
      if (entry !== undefined && entry.state === from) {
        entry.state = to;
        promoted.push({ ...entry });
      }
    }
    return promoted;
  }

  #assertEvent(event: unknown, sessionId: SessionId | null): void {
    if (!isPlainRecord(event)) {
      throw new SpendLedgerError(
        "malformed_usage_event",
        "Provider usage event must be an object",
        sessionId,
      );
    }
    if (sessionId === null) {
      throw new SpendLedgerError(
        "unattributable_usage",
        "Provider usage event must carry a non-empty session id",
        null,
      );
    }
    if (!isNonEmptyString(event.providerEventId)) {
      this.#reject(
        "unattributable_usage",
        "Provider usage event must carry a non-empty provider event id",
        sessionId,
      );
    }
    if (
      typeof event.modality !== "string" ||
      !(MODALITIES as readonly string[]).includes(event.modality)
    ) {
      this.#reject(
        "malformed_usage_event",
        "Provider usage event modality must be audio or visual",
        sessionId,
      );
    }
    if (!isNonEmptyString(event.tariffId)) {
      this.#reject(
        "malformed_usage_event",
        "Provider usage event must carry a non-empty tariff id",
        sessionId,
      );
    }
    if (!isIsoCalendarDate(event.tariffEffectiveDate)) {
      this.#reject(
        "malformed_usage_event",
        "Provider usage event tariff effective date must be a YYYY-MM-DD date",
        sessionId,
      );
    }
    if (!isValidIsoTimestamp(event.occurredAtServer)) {
      this.#reject(
        "malformed_usage_event",
        "Provider usage event occurred-at timestamp must be ISO",
        sessionId,
      );
    }
    if (
      typeof event.chargeUsd !== "number" ||
      !Number.isFinite(event.chargeUsd) ||
      event.chargeUsd < 0
    ) {
      this.#reject(
        "malformed_usage_event",
        "Provider usage event charge must be a non-negative finite decimal USD value",
        sessionId,
      );
    }
  }

  #resolveTariff(event: ProviderUsageEvent): TariffRecord | null {
    return this.#tariffRegistry.resolve({
      tariffId: event.tariffId,
      tariffEffectiveDate: event.tariffEffectiveDate,
      modality: event.modality,
      occurredAtServer: event.occurredAtServer,
    });
  }

  #reject(
    reason: SpendLedgerRejectionReason,
    message: string,
    sessionId: SessionId | null,
  ): never {
    if (sessionId !== null) {
      this.#sessionsWithRejectedUsage.add(sessionId);
    }
    throw new SpendLedgerError(reason, message, sessionId);
  }

  #requireServerNow(): Date {
    const now = this.#clock.nowServer();
    if (!(now instanceof Date) || Number.isNaN(now.getTime())) {
      throw new TypeError("Clock.nowServer() must return a valid Date");
    }
    return now;
  }

  #toIntegerCents(value: bigint): IntegerCents {
    if (value > BigInt(Number.MAX_SAFE_INTEGER)) {
      throw new RangeError("Ledger total exceeds the supported integer-cent range");
    }
    return Number(value);
  }
}
