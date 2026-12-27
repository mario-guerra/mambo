/**
 * Rehearsal v5 — server-time and trusted-spend limit evaluation
 * (MAMBO-57569-03-F2).
 *
 * `evaluateLimits` is a pure function over server-authoritative inputs:
 *
 * - warning when `elapsed >= 80%` of the selected duration, or
 *   `trustedAccruedCents + attributableInFlightCents >= 80%` of the cap;
 * - cutoff when `elapsed >= duration`, or
 *   `trustedAccruedCents + attributableInFlightCents >= cap`.
 *
 * The reservation is intentionally not an input: reservation alone never
 * warns or cuts off. Only trusted accrued plus attributable in-flight cents
 * (or server elapsed time) can reach a threshold. Thresholds are compared
 * with exact integer cross-multiplication; no floating-point percentage is
 * ever computed.
 */

import { WARNING_BASIS_PERCENT } from "../contracts";
import type {
  IntegerCents,
  LimitState,
  WarningReason,
} from "../contracts";

/** Authoritative inputs to one limit evaluation. */
export interface LimitEvaluationInput {
  /** Whole server elapsed seconds since session creation. */
  readonly elapsedSecondsServer: number;
  /** Selected duration in whole seconds (duration minutes x 60). */
  readonly durationSeconds: number;
  /** Trusted accrued integer cents (never includes the reservation). */
  readonly trustedAccruedCents: IntegerCents;
  /** Attributable in-flight integer cents (server-observed, not yet trusted). */
  readonly attributableInFlightCents: IntegerCents;
  /** Selected spend cap in integer cents. */
  readonly spendCapCents: IntegerCents;
}

/** Authoritative limit outcome. */
export interface LimitEvaluation {
  readonly warningReason: WarningReason;
  readonly limitState: LimitState;
}

function assertWholeNumber(
  value: unknown,
  label: string,
  options: { min: number; exclusiveMin?: boolean },
): asserts value is number {
  if (typeof value !== "number" || !Number.isSafeInteger(value)) {
    throw new TypeError(`${label} must be a safe integer`);
  }
  if (options.exclusiveMin === true ? value <= options.min : value < options.min) {
    throw new RangeError(
      `${label} must be ${options.exclusiveMin === true ? "greater than" : "at least"} ${options.min}`,
    );
  }
}

/**
 * Pure limit evaluation. Invalid input fails closed with a `TypeError` or
 * `RangeError` rather than guessing a limit state.
 */
export function evaluateLimits(input: LimitEvaluationInput): LimitEvaluation {
  if (typeof input !== "object" || input === null) {
    throw new TypeError("Limit evaluation input must be an object");
  }
  const {
    elapsedSecondsServer,
    durationSeconds,
    trustedAccruedCents,
    attributableInFlightCents,
    spendCapCents,
  } = input;

  assertWholeNumber(elapsedSecondsServer, "elapsedSecondsServer", { min: 0 });
  assertWholeNumber(durationSeconds, "durationSeconds", {
    min: 0,
    exclusiveMin: true,
  });
  assertWholeNumber(trustedAccruedCents, "trustedAccruedCents", { min: 0 });
  assertWholeNumber(attributableInFlightCents, "attributableInFlightCents", {
    min: 0,
  });
  assertWholeNumber(spendCapCents, "spendCapCents", {
    min: 0,
    exclusiveMin: true,
  });

  // BigInt keeps the cross-multiplied thresholds exact for any safe integer.
  const elapsed = BigInt(elapsedSecondsServer);
  const duration = BigInt(durationSeconds);
  const trustedSpend =
    BigInt(trustedAccruedCents) + BigInt(attributableInFlightCents);
  const cap = BigInt(spendCapCents);
  const basis = BigInt(WARNING_BASIS_PERCENT);
  const hundred = 100n;

  const timeWarning = elapsed * hundred >= duration * basis;
  const spendWarning = trustedSpend * hundred >= cap * basis;
  const durationReached = elapsed >= duration;
  const capReached = trustedSpend >= cap;

  let warningReason: WarningReason = "none";
  if (timeWarning && spendWarning) {
    warningReason = "both";
  } else if (timeWarning) {
    warningReason = "time_80";
  } else if (spendWarning) {
    warningReason = "spend_80";
  }

  let limitState: LimitState = "none";
  if (durationReached || capReached) {
    limitState = "cutoff";
  } else if (timeWarning || spendWarning) {
    limitState = "warning";
  }

  return { warningReason, limitState };
}
