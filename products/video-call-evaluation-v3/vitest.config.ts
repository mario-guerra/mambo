import { defineConfig } from "vitest/config";
import path from "node:path";
import react from "@vitejs/plugin-react";

export default defineConfig({
  // The default test environment stays "node": the readiness-domain and
  // route tests exercise plain TypeScript modules and the real route
  // handler directly and must never require a DOM. Only the rendered-page
  // test opts into jsdom, per-file, via a `// @vitest-environment jsdom`
  // docblock. Mirrors products/video-call-evaluation/vitest.config.ts.
  test: { environment: "node" },
  // Narrowly required so the jsdom page-render test (which renders
  // `app/page.tsx` through `@testing-library/react`) gets a working JSX
  // transform; Vitest's default esbuild transform does not inject the
  // `react` import the authored JSX (`jsx: "preserve"` in tsconfig.json)
  // requires. This never affects the real Next.js build, which uses
  // Next's own SWC/webpack JSX transform, not Vitest/Vite.
  plugins: [react()],
  resolve: {
    alias: {
      "@": path.resolve(__dirname, "."),
    },
  },
});
