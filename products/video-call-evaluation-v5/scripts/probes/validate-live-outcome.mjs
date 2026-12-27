/**
 * Operator/CI entry point for live-outcome schema validation.
 */

import process from "node:process";

import { withProbeModule } from "./run-ts-module.mjs";

try {
  const result = await withProbeModule(
    "/scripts/probes/validate-live-outcome-lib.ts",
    (validator) => validator.runValidateLiveOutcomeCli(process.argv.slice(2)),
  );
  if (result.stdout.length > 0) {
    process.stdout.write(result.stdout);
  }
  if (result.stderr.length > 0) {
    process.stderr.write(result.stderr);
  }
  process.exitCode = result.exitCode;
} catch (error) {
  const message =
    error instanceof Error && error.message.length > 0
      ? error.message
      : "unknown error";
  process.stderr.write(`validate-live-outcome failed: ${message}\n`);
  process.exitCode = 2;
}
