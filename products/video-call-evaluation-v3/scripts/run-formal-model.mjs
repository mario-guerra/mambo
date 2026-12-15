#!/usr/bin/env node
/**
 * The deterministic Provider Gate formal-model runner
 * (MAMBO-69249-02 Technical "Formal verification and suite wiring").
 * Pure, local, offline computation: no credential, no network access, no
 * external state of any kind. Wired into this product's `npm test`
 * (see `package.json`'s `test` script) so every test run re-proves the
 * invariant and declared-action coverage before `vitest` ever runs.
 *
 * Exit code 0: the invariant holds everywhere reachable and every
 * declared gate action was exercised at least once.
 * Exit code 1: an invariant violation was found, or a declared gate
 * action had zero coverage.
 *
 * `--self-test-mutate` and `--self-test-zero-coverage` are checker-
 * validation-only flags (MAMBO-69249-02 Technical "Add a negative
 * self-test ... proving an invariant mutation produces a non-zero runner
 * exit"): they deliberately corrupt the model run to prove this runner
 * actually detects the corresponding failure class. Neither flag, nor
 * any equivalent selector, is reachable from the product's readiness
 * runtime: this script is a standalone, test-time-only tool.
 */
import { runProviderGateModel, DECLARED_GATE_ACTIONS } from "../src/formal/providerGateModel.mjs";

const args = process.argv.slice(2);
const options = {};
if (args.includes("--self-test-mutate")) {
  options.mutatedAction = "Revoked";
  options.skipPermittedReset = true;
}
if (args.includes("--self-test-zero-coverage")) {
  // Every action except "Revoked", so that one declared gate action is
  // deliberately never exercised during this run.
  options.actions = ["Check", ...DECLARED_GATE_ACTIONS.filter((name) => name !== "Revoked")];
}

const result = runProviderGateModel(options);

const report = {
  reachableStateCount: result.reachableStateCount,
  actionCoverage: result.actionCoverage,
  uncoveredDeclaredActions: result.uncoveredDeclaredActions,
  invariantViolationCount: result.violations.length,
  invariantHolds: result.invariantHolds,
  actionCoverageHolds: result.actionCoverageHolds,
};
console.log(JSON.stringify(report, null, 2));

if (!result.invariantHolds) {
  console.error(
    `Provider gate model: invariant CaptureRequiresFreshVerification violated in ${result.violations.length} reachable state(s).`,
  );
}
if (!result.actionCoverageHolds) {
  console.error(
    `Provider gate model: declared gate action(s) with zero coverage: ${result.uncoveredDeclaredActions.join(", ")}.`,
  );
}

process.exit(result.invariantHolds && result.actionCoverageHolds ? 0 : 1);
