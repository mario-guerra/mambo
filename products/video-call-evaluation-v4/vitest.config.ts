import { defineConfig } from "vitest/config";
import react from "@vitejs/plugin-react";
import path from "node:path";

export default defineConfig({
  plugins: [react()],
  resolve: {
    alias: {
      "@": path.resolve(__dirname, "."),
    },
  },
  test: {
    environment: "node",
    // `lib/**` is collected alongside `tests/**` so the colocated domain
    // suites delivered under `lib/` (first: MAMBO-4752-03
    // `lib/readiness/evaluateReadiness.test.ts`) are discovered by the
    // registered `pnpm run test` command. `app/**` is collected so the
    // colocated route suites (first: MAMBO-4752-08-TESTSUITE
    // `app/api/sessions/routes.test.ts`) are discovered by the same command.
    // `components/**` is collected so the colocated state-surface suite
    // (MAMBO-4752-11-F1 `components/views.test.tsx`) is discovered by the
    // same command. `scripts/**` is collected so the committed probe suite
    // (MAMBO-4752-16-F2 `scripts/probes/probes.test.ts`) is discovered by
    // the same command. This widens collection only; it relaxes no check and
    // adds no dependency.
    include: [
      "tests/**/*.test.{ts,tsx}",
      "lib/**/*.test.{ts,tsx}",
      "app/**/*.test.{ts,tsx}",
      "components/**/*.test.{ts,tsx}",
      "scripts/**/*.test.{ts,tsx}",
    ],
    exclude: ["tests/browser/**"],
  },
});
