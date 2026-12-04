import { defineConfig } from "vitest/config";
import path from "node:path";

export default defineConfig({
  test: { environment: "node" },
  resolve: {
    alias: {
      // Vitest runs in a plain Node environment without Next's
      // `react-server` webpack condition, so the "server-only" marker
      // package would otherwise unconditionally throw. Tests exercise
      // server-only modules (src/store.ts) directly and offline, so the
      // marker is a no-op here -- this never affects the real Next.js build.
      "server-only": path.resolve(__dirname, "node_modules/server-only/empty.js"),
      "@": path.resolve(__dirname, "."),
    },
  },
});
