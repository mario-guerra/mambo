/**
 * Participant-facing readout formatting (C1 presentational views).
 *
 * Internal accounting is integer US cents; views render dollars. Elapsed and
 * duration values render as clock readouts. Both formatters fail closed to a
 * zero value for non-finite input rather than emitting `NaN` markup.
 */

import { CENTS_PER_DOLLAR } from "../../lib/contracts";

/** Formats integer US cents as dollars, e.g. `300` becomes `$3.00`. */
export function formatCentsAsDollars(cents: number): string {
  const safeCents = Number.isFinite(cents) ? Math.max(0, Math.round(cents)) : 0;
  return `$${(safeCents / CENTS_PER_DOLLAR).toFixed(2)}`;
}

/** Formats a non-negative second count as a clock readout, e.g. `600` becomes `10:00`. */
export function formatClockSeconds(totalSeconds: number): string {
  const safeSeconds = Number.isFinite(totalSeconds)
    ? Math.max(0, Math.floor(totalSeconds))
    : 0;
  const minutes = Math.floor(safeSeconds / 60);
  const seconds = safeSeconds % 60;
  return `${String(minutes).padStart(2, "0")}:${String(seconds).padStart(2, "0")}`;
}
