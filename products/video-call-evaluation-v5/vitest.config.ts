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
    // Widened in MAMBO-57569-02-F2 so the colocated route suite at
    // `app/api/readiness/route.test.ts` is discovered by the registered
    // `pnpm run test` command. Collection only; no check is relaxed.
    include: [
      "tests/**/*.test.{ts,tsx}",
      "lib/**/*.test.ts",
      "app/**/*.test.{ts,tsx}",
    ],
  },
});
