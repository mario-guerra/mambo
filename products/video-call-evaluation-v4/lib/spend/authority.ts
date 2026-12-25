/**
 * Spend and time authority — component C6 (MAMBO-4752-07-01).
 *
 * One `SpendAuthority` owns one session's integer-cent reservation, tariff-
 * dated modality ledger, warning/cutoff limit view, settlement state,
 * stuck-reservation detection, and evaluation gate. It performs no I/O, reads
 * no ambient clock, touches no network or provider transport, and never stops
 * a relay or mutates a session phase; it returns authoritative state for
 * those layers.
 *
 * Contract basis (architecture spec,
 * `docs/tickets/01a2a98d-6aac-7612-868b-8798da0bc650/spec.md`):
 * - `SettlementState` and warning literals: `:324-335`.
 * - `ProviderUsageEvent` / `LedgerEntry` shapes and per-charge ceiling:
 *   `:399-413`.
 * - Per-charge rounding, in-flight warning-only spend, trusted-only cutoff,
 *   and blocked settlement: `:416`, `:515`.
 * - Stuck-reservation threshold (60 s pending): `:515`.
 *
 * All time-dependent methods take an injected server `Date`; no method reads
 * `Date.now()`. All money amounts are integer cents internally. Participant-
 * facing amount strings are dollar-only (`$1.42`, `$3`).
 *
 * Tariffs are consumed through the structural `TariffLookup` port matching the
 * spec `TariffEntry` shape; this module does not import the C1 registry.
 */

import type {
  LedgerEntry as ContractLedgerEntry,
  ProviderUsageEvent as ContractProviderUsageEvent,
  SettlementState,
} from "../contracts";
import { parseSessionInstantMs } from "../session/lifecycle";

export type { SettlementState } from "../contracts";

/** Supported session durations in minutes: exactly 5, 10 or 15. */
export type DurationMinutes = 5 | 10 | 15;

/** Supported spend caps in whole dollars: exactly $1 through $5. */
export type SpendCapDollars = 1 | 2 | 3 | 4 | 5;

/** Closed provider usage modality vocabulary. */
export type Modality = "audio_in" | "audio_out" | "visual_in";

/** Limit warning surface state. */
export type WarningState = "none" | "time" | "spend" | "both";

/** Reason a limit cutoff is reached; never used to mutate session state here. */
export type CutoffReason = "time" | "spend";

/** Spec `LedgerEntry` shape (`spec.md:408-413`); entries are immutable. */
export type LedgerEntry = ContractLedgerEntry;

/** Spec `ProviderUsageEvent` shape (`spec.md:399-407`); server-observed only. */
export type ProviderUsageEvent = ContractProviderUsageEvent;

/**
 * Tariff entry shape from the architecture spec (`spec.md:217`):
 * `{tariffId, modality, unit, tariffDecimal, effectiveFrom, sourceRef}`.
 * `tariffDecimal` is a canonical non-negative decimal USD amount per provider
 * unit; `effectiveFrom` is a canonical calendar date (`YYYY-MM-DD`).
 */
export type TariffEntry = {
  readonly tariffId: string;
  readonly modality: Modality;
  readonly unit: string;
  readonly tariffDecimal: string;
  readonly effectiveFrom: string;
  readonly sourceRef: string;
};

/** Arguments passed to the injected tariff lookup port. */
export type TariffLookupArgs = {
  readonly tariffId: string;
  readonly modality: Modality;
  /** Canonical `YYYY-MM-DD` tariff date derived from the event `observedAt`. */
  readonly at: string;
};

/**
 * Injected structural tariff port: returns the effective tariff for the
 * requested tariff id and modality on the requested tariff date, or
 * `undefined` when no tariff is available. `active` in the C6 sense means the
 * returned entry's `effectiveFrom` is on or before `at`.
 */
export type TariffLookup = (args: TariffLookupArgs) => TariffEntry | undefined;

/** Closed usage-intake error vocabulary. */
export type UsageErrorCode =
  | "USAGE_MALFORMED"
  | "USAGE_UNSUPPORTED"
  | "USAGE_UNATTRIBUTABLE"
  | "SETTLEMENT_TERMINAL";

/** Recorded usage defect: a rejected event that pins settlement blocked. */
export type UsageDefect = {
  readonly providerEventId: string | null;
  readonly error: Exclude<UsageErrorCode, "SETTLEMENT_TERMINAL">;
  readonly reason: string;
};

/** Result of validating and applying one server-observed usage event. */
export type UsageResult =
  | { readonly accepted: true; readonly entry: LedgerEntry }
  | {
      readonly accepted: false;
      readonly error: UsageErrorCode;
      readonly reason: string;
    };

/** Authoritative limit view returned by `deriveLimits(now)`. */
export type LimitState = {
  readonly elapsedSeconds: number;
  readonly durationSeconds: number;
  readonly reservationCents: number;
  readonly spendCapCents: number;
  readonly spendCapDollars: string;
  readonly trustedSpendCents: number;
  readonly trustedSpendDollars: string;
  readonly inFlightAttributableCents: number;
  readonly inFlightAttributableDollars: string;
  readonly warning: WarningState;
  readonly cutoffReached: boolean;
  readonly cutoffReasons: readonly CutoffReason[];
  readonly settlementState: SettlementState;
  readonly stuckReservation: boolean;
  readonly evaluationAuthorized: boolean;
};

export type SettlementDecisionReason =
  | "pending_started"
  | "incomplete_usage"
  | "zero_trusted_usage"
  | "trusted_usage"
  | "usage_defect"
  | "terminal"
  | "release_ineligible"
  | "not_pending"
  | "invalid_input";

export type SettlementError =
  | "SETTLEMENT_NOT_PENDING"
  | "SETTLEMENT_TERMINAL"
  | "RELEASE_NOT_ELIGIBLE"
  | "MALFORMED_INPUT";

/** Result of `beginSettlement`, `settle`, or `releaseExplicitly`. */
export type SettlementDecision = {
  readonly ok: boolean;
  readonly state: SettlementState;
  readonly reason: SettlementDecisionReason;
  readonly error: SettlementError | null;
  readonly settlementStartedAt: string | null;
  readonly decidedAt: string | null;
  readonly trustedSpendCents: number;
  readonly defectCount: number;
  readonly defects: readonly UsageDefect[];
};

export type SettlementRequest = {
  readonly usageComplete: boolean;
};

/** Construction options for one session's spend authority. */
export type SpendAuthorityOptions = {
  readonly sessionId: string;
  readonly durationMinutes: DurationMinutes;
  readonly spendCapDollars: SpendCapDollars;
  /** Session start instant (server clock); baseline for elapsed time. */
  readonly startedAt: Date;
  /** Injected tariff lookup port (no direct C1 import). */
  readonly tariffLookup: TariffLookup;
  /**
   * Attributable in-flight spend estimate in integer cents. Warning-only:
   * never written to the ledger, never settled, never a cutoff trigger.
   */
  readonly inFlightAttributableCents?: number;
};

/** Stuck-reservation threshold: 60 seconds of `pending` settlement. */
export const STUCK_RESERVATION_THRESHOLD_MS = 60_000;

const DURATION_MINUTES: readonly DurationMinutes[] = Object.freeze([5, 10, 15]);
const SPEND_CAP_DOLLARS: readonly SpendCapDollars[] = Object.freeze([
  1, 2, 3, 4, 5,
]);
const MODALITIES: readonly Modality[] = Object.freeze([
  "audio_in",
  "audio_out",
  "visual_in",
]);
const USAGE_SCHEMA_VERSION = "usage.v1";
const EVENT_KEYS: ReadonlySet<string> = new Set([
  "schema_version",
  "providerEventId",
  "sessionId",
  "modality",
  "quantity",
  "tariffId",
  "observedAt",
]);
const TERMINAL_SETTLEMENT_STATES: ReadonlySet<SettlementState> = new Set([
  "settled",
  "released",
  "blocked_unsettled",
]);
const CANONICAL_DECIMAL_PATTERN = /^(0|[1-9]\d*)(?:\.(\d+))?$/;
const CALENDAR_DATE_PATTERN = /^(\d{4})-(\d{2})-(\d{2})$/;

type UnknownRecord = Record<string, unknown>;

function isUnknownRecord(value: unknown): value is UnknownRecord {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

function readDateMs(value: unknown): number | null {
  if (!(value instanceof Date)) return null;
  const ms = value.getTime();
  return Number.isFinite(ms) ? ms : null;
}

function isValidCalendarDate(value: unknown): value is string {
  if (typeof value !== "string") return false;
  const match = CALENDAR_DATE_PATTERN.exec(value);
  if (match === null) return false;
  const year = Number(match[1]);
  const month = Number(match[2]);
  const day = Number(match[3]);
  if (year < 1000) return false;
  const date = new Date(Date.UTC(year, month - 1, day));
  return (
    date.getUTCFullYear() === year &&
    date.getUTCMonth() === month - 1 &&
    date.getUTCDate() === day
  );
}

type ScaledDecimal = {
  readonly coefficient: bigint;
  readonly scale: number;
};

/**
 * Parse a canonical non-negative decimal string into an exact scaled integer:
 * value = coefficient / 10^scale. Rejects signs, whitespace, exponents,
 * leading zeros, and bare/trailing decimal points.
 */
function parseCanonicalDecimal(value: unknown): ScaledDecimal | null {
  if (typeof value !== "string") return null;
  const match = CANONICAL_DECIMAL_PATTERN.exec(value);
  if (match === null) return null;
  const fraction = match[2] ?? "";
  const digits = `${match[1]}${fraction}`;
  return { coefficient: BigInt(digits), scale: fraction.length };
}

/**
 * Convert a positive finite JS number to its exact canonical decimal string
 * (expanding scientific notation when the runtime uses it). The conversion
 * never performs floating-point multiplication or a floating-point rounding
 * decision; downstream arithmetic is integer-only.
 */
function numberToCanonicalDecimalString(value: unknown): string | null {
  if (typeof value !== "number" || !Number.isFinite(value) || value <= 0) {
    return null;
  }
  const raw = String(value);
  const exponentMatch =
    /^(\d+)(?:\.(\d+))?[eE]([+-]?\d+)$/.exec(raw);
  let expanded = raw;
  if (exponentMatch !== null) {
    const whole = exponentMatch[1];
    const fraction = exponentMatch[2] ?? "";
    const exponent = Number(exponentMatch[3]);
    if (!Number.isSafeInteger(exponent)) return null;
    const digits = `${whole}${fraction}`;
    const pointIndex = whole.length + exponent;
    if (pointIndex <= 0) {
      expanded = `0.${"0".repeat(-pointIndex)}${digits}`;
    } else if (pointIndex >= digits.length) {
      expanded = `${digits}${"0".repeat(pointIndex - digits.length)}`;
    } else {
      expanded = `${digits.slice(0, pointIndex)}.${digits.slice(pointIndex)}`;
    }
  }
  if (expanded.endsWith(".")) expanded = expanded.slice(0, -1);
  return parseCanonicalDecimal(expanded) === null ? null : expanded;
}

function ceilDivide(numerator: bigint, denominator: bigint): bigint {
  return (numerator + denominator - 1n) / denominator;
}

/**
 * Compute one charge in integer cents as
 * `ceil(quantity * tariffDecimal * 100)` using exact scaled-integer
 * arithmetic. Returns null when quantity is invalid, the tariff decimal is
 * non-canonical/non-positive, or the result would exceed safe integer cents.
 */
function computeChargeCents(
  quantity: unknown,
  tariffDecimal: unknown,
): number | null {
  const quantityString = numberToCanonicalDecimalString(quantity);
  if (quantityString === null) return null;
  const quantityDecimal = parseCanonicalDecimal(quantityString);
  const tariff = parseCanonicalDecimal(tariffDecimal);
  if (quantityDecimal === null || tariff === null) return null;
  if (tariff.coefficient <= 0n) return null;
  const numerator = quantityDecimal.coefficient * tariff.coefficient * 100n;
  const denominator = 10n ** BigInt(quantityDecimal.scale + tariff.scale);
  const cents = ceilDivide(numerator, denominator);
  if (cents > BigInt(Number.MAX_SAFE_INTEGER)) return null;
  return Number(cents);
}

/** Format integer cents as a participant-facing dollar-only string. */
function formatDollars(cents: number): string {
  const whole = Math.floor(cents / 100);
  const remainder = cents % 100;
  if (remainder === 0) return `$${whole}`;
  return `$${whole}.${remainder.toString().padStart(2, "0")}`;
}

function copyDefects(defects: readonly UsageDefect[]): readonly UsageDefect[] {
  return Object.freeze(defects.map((defect) => Object.freeze({ ...defect })));
}

type SpendAuthorityState = {
  settlementState: SettlementState;
  settlementStartedAt: string | null;
  settlementStartedAtMs: number | null;
  terminalDecision: SettlementDecision | null;
};

export class SpendAuthority {
  private readonly sessionId: string;
  private readonly durationMinutes: DurationMinutes;
  private readonly spendCapDollars: SpendCapDollars;
  private readonly startedAtMs: number;
  private readonly tariffLookup: TariffLookup;
  private readonly inFlightAttributableCents: number;
  private readonly reservationCents: number;
  private readonly ledger: LedgerEntry[] = [];
  private readonly acceptedEventIds = new Set<string>();
  private readonly defects: UsageDefect[] = [];
  private readonly state: SpendAuthorityState = {
    settlementState: "none",
    settlementStartedAt: null,
    settlementStartedAtMs: null,
    terminalDecision: null,
  };

  constructor(options: SpendAuthorityOptions) {
    const settings: unknown = options;
    if (!isUnknownRecord(settings)) {
      throw new TypeError("SpendAuthority options must be an object");
    }
    const { sessionId, durationMinutes, spendCapDollars, startedAt } = settings;
    if (typeof sessionId !== "string" || sessionId.trim().length === 0) {
      throw new TypeError(
        "SpendAuthority option `sessionId` must be a non-empty string",
      );
    }
    if (
      typeof durationMinutes !== "number" ||
      !DURATION_MINUTES.includes(durationMinutes as DurationMinutes)
    ) {
      throw new RangeError(
        "SpendAuthority option `durationMinutes` must be 5, 10 or 15",
      );
    }
    if (
      typeof spendCapDollars !== "number" ||
      !SPEND_CAP_DOLLARS.includes(spendCapDollars as SpendCapDollars)
    ) {
      throw new RangeError(
        "SpendAuthority option `spendCapDollars` must be 1, 2, 3, 4 or 5",
      );
    }
    const startedAtMs = readDateMs(startedAt);
    if (startedAtMs === null) {
      throw new RangeError(
        "SpendAuthority option `startedAt` must be a valid Date",
      );
    }
    if (typeof settings.tariffLookup !== "function") {
      throw new TypeError(
        "SpendAuthority option `tariffLookup` must be a function",
      );
    }
    const rawInFlight = settings.inFlightAttributableCents ?? 0;
    if (
      typeof rawInFlight !== "number" ||
      !Number.isSafeInteger(rawInFlight) ||
      rawInFlight < 0
    ) {
      throw new RangeError(
        "SpendAuthority option `inFlightAttributableCents` must be a non-negative integer",
      );
    }

    this.sessionId = sessionId;
    this.durationMinutes = durationMinutes as DurationMinutes;
    this.spendCapDollars = spendCapDollars as SpendCapDollars;
    this.startedAtMs = startedAtMs;
    this.tariffLookup = settings.tariffLookup as TariffLookup;
    this.inFlightAttributableCents = rawInFlight;
    this.reservationCents = (spendCapDollars as SpendCapDollars) * 100;
  }

  /**
   * Validate one server-observed usage event and append a tariff-dated ledger
   * entry, or record a usage defect without mutating the ledger.
   *
   * Error codes: `USAGE_MALFORMED` (schema/quantity/observed time),
   * `USAGE_UNSUPPORTED` (modality, missing/inactive/mismatched tariff),
   * `USAGE_UNATTRIBUTABLE` (session binding, duplicate provider event id), and
   * `SETTLEMENT_TERMINAL` (late usage after a terminal settlement).
   */
  applyUsageEvent(event: unknown): UsageResult {
    if (this.isTerminalSettlement()) {
      return {
        accepted: false,
        error: "SETTLEMENT_TERMINAL",
        reason: "settlement is terminal",
      };
    }

    const record = isUnknownRecord(event) ? event : null;
    const providerEventId =
      record !== null &&
      typeof record.providerEventId === "string" &&
      record.providerEventId.trim().length > 0
        ? record.providerEventId
        : null;

    if (record === null) {
      return this.recordDefect(providerEventId, "USAGE_MALFORMED", "event must be an object");
    }
    if (!isValidEventKeys(record)) {
      return this.recordDefect(providerEventId, "USAGE_MALFORMED", "unknown or missing event field");
    }
    if (record.schema_version !== USAGE_SCHEMA_VERSION) {
      return this.recordDefect(providerEventId, "USAGE_MALFORMED", "unsupported schema_version");
    }
    if (providerEventId === null) {
      return this.recordDefect(providerEventId, "USAGE_MALFORMED", "providerEventId must be a non-empty string");
    }
    if (typeof record.sessionId !== "string" || record.sessionId !== this.sessionId) {
      return this.recordDefect(providerEventId, "USAGE_UNATTRIBUTABLE", "session binding mismatch");
    }
    if (!isModality(record.modality)) {
      return this.recordDefect(providerEventId, "USAGE_UNSUPPORTED", "unsupported modality");
    }
    const modality = record.modality;
    const quantityString = numberToCanonicalDecimalString(record.quantity);
    if (quantityString === null) {
      return this.recordDefect(providerEventId, "USAGE_MALFORMED", "quantity must be a positive finite number");
    }
    if (typeof record.observedAt !== "string" || parseSessionInstantMs(record.observedAt) === null) {
      return this.recordDefect(providerEventId, "USAGE_MALFORMED", "observedAt must be an ISO-8601 UTC instant");
    }
    if (typeof record.tariffId !== "string" || record.tariffId.trim().length === 0) {
      return this.recordDefect(providerEventId, "USAGE_MALFORMED", "tariffId must be a non-empty string");
    }
    if (this.acceptedEventIds.has(providerEventId)) {
      return this.recordDefect(providerEventId, "USAGE_UNATTRIBUTABLE", "duplicate providerEventId");
    }

    const observedAt = record.observedAt;
    const tariffDate = observedAt.slice(0, 10);
    let tariff: TariffEntry | undefined;
    try {
      tariff = this.tariffLookup({
        tariffId: record.tariffId,
        modality,
        at: tariffDate,
      });
    } catch {
      return this.recordDefect(providerEventId, "USAGE_UNSUPPORTED", "tariff lookup failed");
    }
    const tariffError = validateTariff(tariff, record.tariffId, modality, tariffDate);
    if (tariffError !== null) {
      return this.recordDefect(providerEventId, "USAGE_UNSUPPORTED", tariffError);
    }
    const effectiveTariff = tariff as TariffEntry;

    const chargeCents = computeChargeCents(record.quantity, effectiveTariff.tariffDecimal);
    if (chargeCents === null) {
      return this.recordDefect(providerEventId, "USAGE_UNSUPPORTED", "tariff rate cannot be priced");
    }
    const nextTrustedSpend = this.trustedSpendCents() + chargeCents;
    if (!Number.isSafeInteger(nextTrustedSpend)) {
      return this.recordDefect(providerEventId, "USAGE_UNSUPPORTED", "trusted spend exceeds safe integer cents");
    }

    const entry: LedgerEntry = Object.freeze({
      entryId: `ledger_${providerEventId}`,
      sessionId: this.sessionId,
      modality,
      tariffId: effectiveTariff.tariffId,
      tariffDate,
      quantity: record.quantity as number,
      chargeCents,
      sourceEventId: providerEventId,
      createdAt: observedAt,
    });
    this.ledger.push(entry);
    this.acceptedEventIds.add(providerEventId);
    return { accepted: true, entry };
  }

  /**
   * Derive the deterministic authoritative limit state for the injected
   * server instant. Never mutates settlement, ledger, relay or session phase.
   */
  deriveLimits(now: Date): LimitState {
    const nowMs = readDateMs(now);
    if (nowMs === null) {
      throw new RangeError("deriveLimits requires a valid Date");
    }
    const durationMs = this.durationMinutes * 60_000;
    const elapsedMs = Math.max(0, nowMs - this.startedAtMs);
    const elapsedSeconds = Math.floor(elapsedMs / 1000);
    const trustedSpendCents = this.trustedSpendCents();
    const inFlightAttributableCents = this.inFlightAttributableCents;

    const timeWarning =
      BigInt(elapsedMs) * 5n >= BigInt(durationMs) * 4n;
    const combinedSpendCents =
      BigInt(trustedSpendCents) + BigInt(inFlightAttributableCents);
    const spendWarning =
      combinedSpendCents > 0n &&
      combinedSpendCents * 5n >= BigInt(this.reservationCents) * 4n;
    let warning: WarningState = "none";
    if (timeWarning && spendWarning) warning = "both";
    else if (timeWarning) warning = "time";
    else if (spendWarning) warning = "spend";

    const cutoffReasons: CutoffReason[] = [];
    if (elapsedMs >= durationMs) cutoffReasons.push("time");
    if (trustedSpendCents >= this.reservationCents) cutoffReasons.push("spend");
    const frozenCutoffReasons = Object.freeze(cutoffReasons);

    return Object.freeze({
      elapsedSeconds,
      durationSeconds: this.durationMinutes * 60,
      reservationCents: this.reservationCents,
      spendCapCents: this.spendCapDollars * 100,
      spendCapDollars: formatDollars(this.spendCapDollars * 100),
      trustedSpendCents,
      trustedSpendDollars: formatDollars(trustedSpendCents),
      inFlightAttributableCents,
      inFlightAttributableDollars: formatDollars(inFlightAttributableCents),
      warning,
      cutoffReached: frozenCutoffReasons.length > 0,
      cutoffReasons: frozenCutoffReasons,
      settlementState: this.state.settlementState,
      stuckReservation: this.isStuckReservationMs(nowMs),
      evaluationAuthorized: this.isEvaluationAuthorized(),
    });
  }

  /**
   * Transition settlement `none -> pending` and record `settlementStartedAt`.
   * Calling again while pending is idempotent and preserves the first start
   * instant (so repeated calls cannot reset stuck-reservation timing).
   */
  beginSettlement(now: Date): SettlementDecision {
    const nowMs = readDateMs(now);
    if (nowMs === null) {
      return this.decision({
        ok: false,
        reason: "invalid_input",
        error: "MALFORMED_INPUT",
      });
    }
    if (this.isTerminalSettlement()) {
      return this.decision({
        ok: false,
        reason: "terminal",
        error: "SETTLEMENT_TERMINAL",
        decidedAt: this.state.terminalDecision?.decidedAt ?? null,
      });
    }
    if (this.state.settlementState === "pending") {
      return this.decision({ ok: true, reason: "pending_started" });
    }
    this.state.settlementState = "pending";
    this.state.settlementStartedAt = now.toISOString();
    this.state.settlementStartedAtMs = nowMs;
    return this.decision({ ok: true, reason: "pending_started" });
  }

  /**
   * Decide a pending settlement from trusted spend, recorded usage defects,
   * and usage-intake completeness:
   * - incomplete intake stays `pending`;
   * - complete intake with any defect becomes `blocked_unsettled`;
   * - complete zero trusted usage releases the reservation (`released`);
   * - complete valid trusted usage settles (`settled`).
   * Terminal states are idempotent and return the original decision.
   */
  settle(now: Date, request: SettlementRequest): SettlementDecision {
    const nowMs = readDateMs(now);
    const usageComplete = readUsageComplete(request);
    if (nowMs === null || usageComplete === null) {
      return this.decision({
        ok: false,
        reason: "invalid_input",
        error: "MALFORMED_INPUT",
      });
    }
    if (this.state.terminalDecision !== null) {
      return this.state.terminalDecision;
    }
    if (this.state.settlementState !== "pending") {
      return this.decision({
        ok: false,
        reason: "not_pending",
        error: "SETTLEMENT_NOT_PENDING",
      });
    }
    if (!usageComplete) {
      return this.decision({ ok: true, reason: "incomplete_usage" });
    }
    return this.finalizePendingSettlement(now);
  }

  /**
   * Explicit release of a pending reservation. Eligible only when usage
   * intake is complete, trusted spend is zero, and no usage defect exists —
   * identical eligibility to zero-usage `settle`, and it produces the
   * identical `released` decision through the same finalization path.
   */
  releaseExplicitly(now: Date, request: SettlementRequest): SettlementDecision {
    const nowMs = readDateMs(now);
    const usageComplete = readUsageComplete(request);
    if (nowMs === null || usageComplete === null) {
      return this.decision({
        ok: false,
        reason: "invalid_input",
        error: "MALFORMED_INPUT",
      });
    }
    if (this.state.terminalDecision !== null) {
      if (this.state.settlementState === "released") {
        return this.state.terminalDecision;
      }
      return this.decision({
        ok: false,
        reason: "terminal",
        error: "RELEASE_NOT_ELIGIBLE",
        decidedAt: this.state.terminalDecision.decidedAt,
      });
    }
    if (this.state.settlementState !== "pending") {
      return this.decision({
        ok: false,
        reason: "not_pending",
        error: "SETTLEMENT_NOT_PENDING",
      });
    }
    if (
      !usageComplete ||
      this.trustedSpendCents() !== 0 ||
      this.defects.length > 0
    ) {
      return this.decision({
        ok: false,
        reason: "release_ineligible",
        error: "RELEASE_NOT_ELIGIBLE",
      });
    }
    return this.finalizePendingSettlement(now);
  }

  /**
   * Flag a reservation whose settlement remains `pending` at or after
   * `settlementStartedAt + 60 s`, regardless of trusted usage.
   */
  detectStuckReservation(now: Date): boolean {
    const nowMs = readDateMs(now);
    if (nowMs === null) {
      throw new RangeError("detectStuckReservation requires a valid Date");
    }
    return this.isStuckReservationMs(nowMs);
  }

  /** Evaluation is authorized only after `settled` or `released`. */
  isEvaluationAuthorized(): boolean {
    return (
      this.state.settlementState === "settled" ||
      this.state.settlementState === "released"
    );
  }

  /** Current settlement state (terminal state is exposed here). */
  getSettlementState(): SettlementState {
    return this.state.settlementState;
  }

  /** Immutable copy of the tariff-dated ledger entries. */
  getLedgerEntries(): readonly LedgerEntry[] {
    return Object.freeze([...this.ledger]);
  }

  private finalizePendingSettlement(now: Date): SettlementDecision {
    let state: SettlementState;
    let reason: SettlementDecisionReason;
    if (this.defects.length > 0) {
      state = "blocked_unsettled";
      reason = "usage_defect";
    } else if (this.trustedSpendCents() === 0) {
      state = "released";
      reason = "zero_trusted_usage";
    } else {
      state = "settled";
      reason = "trusted_usage";
    }
    this.state.settlementState = state;
    const terminal = this.decision({
      ok: true,
      reason,
      decidedAt: now.toISOString(),
    });
    this.state.terminalDecision = terminal;
    return terminal;
  }

  private decision(overrides: {
    readonly ok: boolean;
    readonly reason: SettlementDecisionReason;
    readonly error?: SettlementError | null;
    readonly decidedAt?: string | null;
  }): SettlementDecision {
    return Object.freeze({
      ok: overrides.ok,
      state: this.state.settlementState,
      reason: overrides.reason,
      error: overrides.error ?? null,
      settlementStartedAt: this.state.settlementStartedAt,
      decidedAt: overrides.decidedAt ?? null,
      trustedSpendCents: this.trustedSpendCents(),
      defectCount: this.defects.length,
      defects: copyDefects(this.defects),
    });
  }

  private recordDefect(
    providerEventId: string | null,
    error: UsageDefect["error"],
    reason: string,
  ): UsageResult {
    this.defects.push(
      Object.freeze({ providerEventId, error, reason }),
    );
    return { accepted: false, error, reason };
  }

  private trustedSpendCents(): number {
    return this.ledger.reduce((sum, entry) => sum + entry.chargeCents, 0);
  }

  private isTerminalSettlement(): boolean {
    return TERMINAL_SETTLEMENT_STATES.has(this.state.settlementState);
  }

  private isStuckReservationMs(nowMs: number): boolean {
    if (
      this.state.settlementState !== "pending" ||
      this.state.settlementStartedAtMs === null
    ) {
      return false;
    }
    return nowMs >= this.state.settlementStartedAtMs + STUCK_RESERVATION_THRESHOLD_MS;
  }
}

function isValidEventKeys(record: UnknownRecord): boolean {
  for (const key of Object.keys(record)) {
    if (!EVENT_KEYS.has(key)) return false;
  }
  for (const key of EVENT_KEYS) {
    if (!Object.prototype.hasOwnProperty.call(record, key)) return false;
  }
  return true;
}

function isModality(value: unknown): value is Modality {
  return typeof value === "string" && MODALITIES.includes(value as Modality);
}

function readUsageComplete(request: unknown): boolean | null {
  if (!isUnknownRecord(request)) return null;
  const keys = Object.keys(request);
  if (keys.length !== 1 || keys[0] !== "usageComplete") return null;
  return typeof request.usageComplete === "boolean"
    ? request.usageComplete
    : null;
}

function validateTariff(
  tariff: unknown,
  expectedTariffId: string,
  expectedModality: Modality,
  tariffDate: string,
): string | null {
  if (!isUnknownRecord(tariff)) return "tariff not found";
  if (tariff.tariffId !== expectedTariffId) return "tariff id mismatch";
  if (tariff.modality !== expectedModality) return "tariff modality mismatch";
  if (typeof tariff.unit !== "string" || tariff.unit.trim().length === 0) {
    return "tariff unit is invalid";
  }
  if (typeof tariff.sourceRef !== "string" || tariff.sourceRef.trim().length === 0) {
    return "tariff sourceRef is invalid";
  }
  if (!isValidCalendarDate(tariff.effectiveFrom)) {
    return "tariff effectiveFrom is invalid";
  }
  if (tariff.effectiveFrom > tariffDate) {
    return "tariff is not active for the observed date";
  }
  const decimal = parseCanonicalDecimal(tariff.tariffDecimal);
  if (decimal === null || decimal.coefficient <= 0n) {
    return "tariff tariffDecimal is invalid";
  }
  return null;
}
