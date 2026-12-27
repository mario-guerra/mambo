/**
 * Operator entry point for the fail-closed live probe.
 * Missing configuration fails before any network or capture call.
 */

import process from "node:process";

import { withProbeModule } from "./run-ts-module.mjs";

const GENERIC_FAILURE = "live probe failed closed: unexpected error";

try {
  await withProbeModule("/scripts/probes/live-probe.ts", async (probe) => {
    try {
      const outcome = await probe.runLiveProbe();
      process.stdout.write(`${JSON.stringify(outcome, null, 2)}\n`);
    } catch (error) {
      process.stderr.write(`${probe.safeLiveProbeErrorMessage(error)}\n`);
      process.exitCode = 1;
    }
  });
} catch {
  process.stderr.write(`${GENERIC_FAILURE}\n`);
  process.exitCode = 1;
}
