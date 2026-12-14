/**
 * Injected clock seam. Readiness factories accept an optional `Clock` so
 * that `checkedAt` generation is deterministic and testable offline;
 * production code paths default to `systemClock` (real wall-clock time),
 * never anything provider-sourced. Mirrors
 * products/video-call-evaluation-v2/src/authority/clock.ts.
 */
export interface Clock {
  nowIso(): string;
}

export const systemClock: Clock = {
  nowIso: () => new Date().toISOString(),
};

/** Deterministic, test-only clock that always reports the same instant. */
export function createFixedClock(isoTimestamp: string): Clock {
  return { nowIso: () => isoTimestamp };
}
