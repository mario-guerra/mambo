/**
 * Operator/CI entry point for the credential-free dry-run probe.
 * Runs offline over mocked boundaries and the real C1 pipeline.
 */

import process from "node:process";

import { withProbeModule } from "./run-ts-module.mjs";

try {
  const outcome = await withProbeModule(
    "/scripts/probes/dry-run-probe.ts",
    (probe) => probe.runDryRunProbe(),
  );
  process.stdout.write(`${JSON.stringify(outcome, null, 2)}\n`);
} catch (error) {
  const message =
    error instanceof Error && error.message.length > 0
      ? error.message
      : "unknown error";
  process.stderr.write(`dry-run probe failed: ${message}\n`);
  process.exitCode = 1;
}
