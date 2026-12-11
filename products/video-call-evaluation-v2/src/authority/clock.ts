/**
 * Injected clock seam (MAMBO-7528-02-01 "Provide an injected clock seam for
 * deterministic expiry tests"). Every authority function accepts an
 * optional `Clock`; production code paths default to `systemClock`, and
 * offline tests inject a deterministic fake instead of depending on real
 * wall-clock timing to exercise the 900-second expiry cap or flush-retry
 * sequencing.
 */
export interface Clock {
  nowMs(): number;
}

export const systemClock: Clock = {
  nowMs: () => Date.now(),
};

/** Deterministic, test-only clock: starts at `startMs` and only advances when told to. */
export function createManualClock(startMs: number): Clock & { advanceMs(deltaMs: number): void; setMs(nextMs: number): void } {
  let current = startMs;
  return {
    nowMs: () => current,
    advanceMs: (deltaMs: number) => {
      current += deltaMs;
    },
    setMs: (nextMs: number) => {
      current = nextMs;
    },
  };
}
