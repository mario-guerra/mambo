import { describe, it, expect } from "vitest";
import { readdirSync, readFileSync, statSync } from "node:fs";
import path from "node:path";

/**
 * Architectural guard for MAMBO-69249-03-02's Acceptance Criterion "The
 * controller is the only product code path that invokes the production
 * browser-media adapter": statically sweeps every real, committed
 * product source file under `app/` and `src/` (never `node_modules` or
 * `tests/`) and asserts that the only files importing
 * `createBrowserMediaAdapter` from `browserMediaAdapter.ts` are the
 * adapter module itself and `productionMediaCaptureController.ts` -- the
 * one sanctioned production wiring point
 * (`useMediaCaptureController.ts` -> `createProductionMediaCaptureController`
 * -> `createMediaCaptureController(createBrowserMediaAdapter())`). This
 * is a real structural assertion over the actual committed tree: it
 * would fail the instant a new file imported the adapter factory
 * directly, bypassing the guarded controller.
 */
const PRODUCT_ROOT = path.resolve(__dirname, "..", "..");
const SCAN_DIRS = ["app", "src"];
const ALLOWED_IMPORTERS = new Set([
  path.join(PRODUCT_ROOT, "src", "media", "browserMediaAdapter.ts"),
  path.join(PRODUCT_ROOT, "src", "media", "productionMediaCaptureController.ts"),
]);

function listSourceFiles(dir: string): string[] {
  const entries = readdirSync(dir);
  const files: string[] = [];
  for (const entry of entries) {
    const fullPath = path.join(dir, entry);
    const stats = statSync(fullPath);
    if (stats.isDirectory()) {
      files.push(...listSourceFiles(fullPath));
    } else if (/\.(ts|tsx)$/.test(entry)) {
      files.push(fullPath);
    }
  }
  return files;
}

/** Strips `/* ... *\/` and `// ...` comments so prose that merely *names* `createBrowserMediaAdapter` (this file's own docstrings included) is never mistaken for an actual import. */
function stripComments(source: string): string {
  return source.replace(/\/\*[\s\S]*?\*\//g, "").replace(/^[ \t]*\/\/.*$/gm, "");
}

/** Matches a real ES import statement that binds `createBrowserMediaAdapter` from the adapter module -- not a mere textual mention anywhere else in the file. */
const REAL_IMPORT_PATTERN = /import\s*\{[^}]*\bcreateBrowserMediaAdapter\b[^}]*\}\s*from\s*["'][^"']*browserMediaAdapter["']/;

describe("production browser-media adapter — sole caller", () => {
  it("is imported only by the adapter module itself and the production controller wiring", () => {
    const files = SCAN_DIRS.flatMap((dir) => listSourceFiles(path.join(PRODUCT_ROOT, dir)));
    const importers = files.filter((file) => {
      const contents = stripComments(readFileSync(file, "utf8"));
      return REAL_IMPORT_PATTERN.test(contents) && !ALLOWED_IMPORTERS.has(file);
    });

    expect(importers).toEqual([]);
  });

  it("the allow-list itself still exists and still defines the factory (guards against the sweep silently matching nothing)", () => {
    const adapterSource = readFileSync(
      path.join(PRODUCT_ROOT, "src", "media", "browserMediaAdapter.ts"),
      "utf8",
    );
    expect(adapterSource).toMatch(/export function createBrowserMediaAdapter/);
  });

  it("the sweep's own detection would in fact flag a direct import, proving the guard is not vacuous", () => {
    const violatingSource = stripComments(
      'import { createBrowserMediaAdapter } from "@/src/media/browserMediaAdapter";\nconst adapter = createBrowserMediaAdapter();\n',
    );
    expect(REAL_IMPORT_PATTERN.test(violatingSource)).toBe(true);
  });

  it("a file that only mentions the factory's name in a comment, without importing it, is not flagged", () => {
    const docOnlySource = stripComments(
      "// never call createBrowserMediaAdapter directly from a component\n" +
        "/** see createBrowserMediaAdapter for the production adapter */\n" +
        'import type { Something } from "./somewhere";\n',
    );
    expect(REAL_IMPORT_PATTERN.test(docOnlySource)).toBe(false);
  });
});
