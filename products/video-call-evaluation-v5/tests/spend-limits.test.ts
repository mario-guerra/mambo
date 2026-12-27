import { describe, expect, it } from "vitest";

import { evaluateLimits } from "../lib/spend";
import type { LimitEvaluationInput } from "../lib/spend";

function input(overrides: Partial<LimitEvaluationInput> = {}): LimitEvaluationInput {
  return {
    elapsedSecondsServer: 0,
    durationSeconds: 600,
    trustedAccruedCents: 0,
    attributableInFlightCents: 0,
    spendCapCents: 300,
    ...overrides,
  };
}

describe("evaluateLimits warning and cutoff thresholds", () => {
  it("reports no limit while elapsed and spend are below the warning basis", () => {
    expect(evaluateLimits(input())).toEqual({
      warningReason: "none",
      limitState: "none",
    });
    expect(
      evaluateLimits(
        input({
          elapsedSecondsServer: 479,
          trustedAccruedCents: 200,
          attributableInFlightCents: 39,
        }),
      ),
    ).toEqual({ warningReason: "none", limitState: "none" });
  });

  it("warns at exactly 80% of the selected duration", () => {
    expect(
      evaluateLimits(input({ elapsedSecondsServer: 480 })),
    ).toEqual({ warningReason: "time_80", limitState: "warning" });
    expect(
      evaluateLimits(
        input({ elapsedSecondsServer: 479, durationSeconds: 600 }),
      ),
    ).toEqual({ warningReason: "none", limitState: "none" });
  });

  it("warns at exactly 80% of the cap using in-flight cents alone", () => {
    expect(
      evaluateLimits(input({ attributableInFlightCents: 240 })),
    ).toEqual({ warningReason: "spend_80", limitState: "warning" });
    expect(
      evaluateLimits(input({ attributableInFlightCents: 239 })),
    ).toEqual({ warningReason: "none", limitState: "none" });
  });

  it("warns using trusted accrued plus attributable in-flight cents", () => {
    expect(
      evaluateLimits(
        input({
          trustedAccruedCents: 200,
          attributableInFlightCents: 40,
        }),
      ),
    ).toEqual({ warningReason: "spend_80", limitState: "warning" });
    expect(
      evaluateLimits(
        input({
          trustedAccruedCents: 199,
          attributableInFlightCents: 40,
        }),
      ),
    ).toEqual({ warningReason: "none", limitState: "none" });
  });

  it("reports both warning reasons when time and spend both reach 80%", () => {
    expect(
      evaluateLimits(
        input({
          elapsedSecondsServer: 480,
          attributableInFlightCents: 240,
        }),
      ),
    ).toEqual({ warningReason: "both", limitState: "warning" });
  });

  it("cuts off at exactly the selected duration", () => {
    expect(
      evaluateLimits(input({ elapsedSecondsServer: 600 })),
    ).toEqual({ warningReason: "time_80", limitState: "cutoff" });
    expect(
      evaluateLimits(input({ elapsedSecondsServer: 601 })),
    ).toEqual({ warningReason: "time_80", limitState: "cutoff" });
  });

  it("cuts off at exactly the spend cap", () => {
    expect(
      evaluateLimits(input({ attributableInFlightCents: 300 })),
    ).toEqual({ warningReason: "spend_80", limitState: "cutoff" });
  });

  it("reports both reasons at cutoff when both thresholds are passed", () => {
    expect(
      evaluateLimits(
        input({
          elapsedSecondsServer: 600,
          trustedAccruedCents: 300,
        }),
      ),
    ).toEqual({ warningReason: "both", limitState: "cutoff" });
  });

  it("uses exact integer boundaries for each supported duration and cap", () => {
    // 5 minutes: 80% is 240 s, cutoff at 300 s.
    expect(evaluateLimits(input({ durationSeconds: 300, elapsedSecondsServer: 239 }))).toEqual({
      warningReason: "none",
      limitState: "none",
    });
    expect(evaluateLimits(input({ durationSeconds: 300, elapsedSecondsServer: 240 }))).toEqual({
      warningReason: "time_80",
      limitState: "warning",
    });
    expect(evaluateLimits(input({ durationSeconds: 300, elapsedSecondsServer: 300 }))).toEqual({
      warningReason: "time_80",
      limitState: "cutoff",
    });
    // 15 minutes: 80% is 720 s, cutoff at 900 s.
    expect(evaluateLimits(input({ durationSeconds: 900, elapsedSecondsServer: 719 }))).toEqual({
      warningReason: "none",
      limitState: "none",
    });
    expect(evaluateLimits(input({ durationSeconds: 900, elapsedSecondsServer: 720 }))).toEqual({
      warningReason: "time_80",
      limitState: "warning",
    });
    // $1 cap: 80% of 100 cents is 80 cents.
    expect(evaluateLimits(input({ spendCapCents: 100, attributableInFlightCents: 79 }))).toEqual({
      warningReason: "none",
      limitState: "none",
    });
    expect(evaluateLimits(input({ spendCapCents: 100, attributableInFlightCents: 80 }))).toEqual({
      warningReason: "spend_80",
      limitState: "warning",
    });
    expect(evaluateLimits(input({ spendCapCents: 100, attributableInFlightCents: 100 }))).toEqual({
      warningReason: "spend_80",
      limitState: "cutoff",
    });
  });

  it("has no reservation input, so a reserved cap alone never warns", () => {
    // The function only accepts elapsed time and trusted/in-flight spend; a
    // fully reserved session with zero spend evaluates to no limit.
    expect(evaluateLimits(input({ spendCapCents: 300, elapsedSecondsServer: 0 }))).toEqual({
      warningReason: "none",
      limitState: "none",
    });
  });

  it("is pure: identical inputs yield identical outputs and inputs are not mutated", () => {
    const value = input({
      elapsedSecondsServer: 480,
      attributableInFlightCents: 120,
    });
    const snapshot = { ...value };
    const first = evaluateLimits(value);
    const second = evaluateLimits(value);
    expect(second).toEqual(first);
    expect(value).toEqual(snapshot);
  });
});

describe("evaluateLimits input validation", () => {
  it("fails closed on invalid inputs rather than guessing a limit", () => {
    expect(() => evaluateLimits(null as never)).toThrow(TypeError);
    expect(() => evaluateLimits(input({ elapsedSecondsServer: -1 }))).toThrow(
      RangeError,
    );
    expect(() => evaluateLimits(input({ elapsedSecondsServer: 1.5 }))).toThrow(
      TypeError,
    );
    expect(() => evaluateLimits(input({ durationSeconds: 0 }))).toThrow(
      RangeError,
    );
    expect(() => evaluateLimits(input({ spendCapCents: 0 }))).toThrow(
      RangeError,
    );
    expect(() => evaluateLimits(input({ spendCapCents: 1.5 }))).toThrow(
      TypeError,
    );
    expect(() => evaluateLimits(input({ trustedAccruedCents: -5 }))).toThrow(
      RangeError,
    );
    expect(
      () => evaluateLimits(input({ attributableInFlightCents: Number.NaN })),
    ).toThrow(TypeError);
  });
});
