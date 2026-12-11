import { defineConfig } from "vitest/config";
import path from "node:path";

export default defineConfig({
  // Every offline test in this product exercises the authority domain
  // boundary directly (plain TypeScript modules); none renders a component
  // or touches a DOM, so the default "node" environment is sufficient and
  // no DOM/component-rendering dependency is added. See
  // docs/mambo-7528-02-verified-facts.md for the dependency-set citation.
  test: { environment: "node" },
  resolve: {
    alias: {
      // Vitest runs in a plain Node environment without Next's
      // `react-server` webpack condition, so the "server-only" marker
      // package would otherwise unconditionally throw. Tests exercise
      // server-only authority modules directly and offline, so the marker
      // is a no-op here -- this never affects the real Next.js build.
      // Mirrors products/video-call-evaluation/vitest.config.ts.
      "server-only": path.resolve(__dirname, "node_modules/server-only/empty.js"),
      "@": path.resolve(__dirname, "."),
    },
  },
});
