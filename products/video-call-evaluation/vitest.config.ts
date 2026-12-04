import { defineConfig } from "vitest/config";
import path from "node:path";
import react from "@vitejs/plugin-react";

export default defineConfig({
  // The default test environment stays "node": every existing offline
  // controller/route/store test exercises server-only and controller
  // modules directly and must never require a DOM. Only the real-page
  // render-boundary regression tests opt into jsdom, per-file, via a
  // `// @vitest-environment jsdom` docblock.
  test: { environment: "node" },
  // Narrowly required so that the real-page jsdom tests (which render
  // `app/page.tsx` and its JSX descendants through `@testing-library/react`)
  // get a working JSX transform; Vitest's default esbuild transform does not
  // inject the `react` import the authored JSX (`jsx: "preserve"` in
  // tsconfig.json) requires. This never affects the real Next.js build,
  // which uses Next's own SWC/webpack JSX transform, not Vitest/Vite.
  plugins: [react()],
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
