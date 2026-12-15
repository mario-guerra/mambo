import { describe, it, expect } from "vitest";
import { execFileSync } from "node:child_process";
import path from "node:path";
import { runProviderGateModel, DECLARED_GATE_ACTIONS } from "@/src/formal/providerGateModel.mjs";

const RUNNER_PATH = path.resolve(__dirname, "../scripts/run-formal-model.mjs");

/**
 * Exercises the committed finite provider-gate model and its deterministic
 * runner directly (MAMBO-69249-02 Technical "Formal verification and
 * suite wiring"). The clean run is also re-asserted here (in addition to
 * `npm test`'s own `node scripts/run-formal-model.mjs` step) so a
 * regression is caught by `vitest` even if the package-script wiring is
 * ever changed.
 */
describe("provider gate formal model — invariant and action coverage", () => {
  it("the invariant CaptureRequiresFreshVerification holds across every reachable state", () => {
    const result = runProviderGateModel();
    expect(result.violations).toEqual([]);
    expect(result.invariantHolds).toBe(true);
  });

  it("every declared gate action is exercised at least once", () => {
    const result = runProviderGateModel();
    expect(result.uncoveredDeclaredActions).toEqual([]);
    for (const action of DECLARED_GATE_ACTIONS) {
      expect(result.actionCoverage[action]).toBeGreaterThan(0);
    }
  });

  it("reaches a fully-permitted state (the baseline Valid attestation, after Check)", () => {
    const result = runProviderGateModel();
    // A nonempty state space alone would still pass if `Check` never
    // actually flipped `permitted` to true anywhere reachable (e.g. a
    // regression in `isFresh`/`Check` that always reports unpermitted);
    // assert the specific permitted state is itself reachable, not just
    // that the exploration produced some states.
    expect(result.reachableStateCount).toBeGreaterThan(0);
    expect(result.reachedPermittedState).toBe(true);
  });

  it("does not report a reachable permitted state when the baseline can never satisfy every flag (regression guard on reachedPermittedState itself)", () => {
    // Excluding "Check" means `permitted` is never recomputed from any
    // state, so it stays false everywhere reachable — proving
    // `reachedPermittedState` actually tracks the model's `permitted`
    // flag rather than unconditionally reporting true.
    const result = runProviderGateModel({ actions: DECLARED_GATE_ACTIONS.filter((name) => name !== "Check") });
    expect(result.reachedPermittedState).toBe(false);
  });
});

describe("provider gate formal-model runner — process exit codes", () => {
  it("exits 0 on a clean run", () => {
    expect(() => execFileSync("node", [RUNNER_PATH], { stdio: "pipe" })).not.toThrow();
  });

  it("exits non-zero when a negative self-test mutates the invariant (a checker-validation proof, not a production code path)", () => {
    expect(() => execFileSync("node", [RUNNER_PATH, "--self-test-mutate"], { stdio: "pipe" })).toThrow();
  });

  it("exits non-zero when a declared gate action has zero coverage", () => {
    expect(() => execFileSync("node", [RUNNER_PATH, "--self-test-zero-coverage"], { stdio: "pipe" })).toThrow();
  });
});
