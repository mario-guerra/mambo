import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { mkdir, readFile, readdir, rm, rmdir, writeFile } from "node:fs/promises";
import path from "node:path";
import { fileURLToPath } from "node:url";
import autoprefixer from "autoprefixer";
import postcss, { type AcceptedPlugin } from "postcss";
import tailwindcss from "tailwindcss";
import { afterAll, afterEach, beforeAll, describe, expect, it, vi } from "vitest";

import tailwindConfig from "../tailwind.config";
import RootLayout from "../app/layout";
import HomePage from "../app/page";

const PRODUCT_ROOT = path.resolve(
  path.dirname(fileURLToPath(import.meta.url)),
  "..",
);
const APP_ROOT = path.join(PRODUCT_ROOT, "app");
const GLOBALS_CSS = path.join(APP_ROOT, "globals.css");

/** The three scanning roots the v5 visual design contract requires. */
const REQUIRED_CONTENT_GLOBS = [
  "./app/**/*.{ts,tsx}",
  "./components/**/*.{ts,tsx}",
  "./src/**/*.{ts,tsx}",
] as const;

/**
 * `components/` and `src/` carry no product files yet, so the test writes a
 * short-lived probe under each root to prove the glob actually scans it. The
 * probe classes are chosen to appear nowhere else in the tree.
 */
const CONTENT_PROBES = [
  {
    glob: "./components/**/*.{ts,tsx}",
    dir: path.join(PRODUCT_ROOT, "components", "__tailwind_probe__"),
    utility: "bg-emerald-100",
  },
  {
    glob: "./src/**/*.{ts,tsx}",
    dir: path.join(PRODUCT_ROOT, "src", "__tailwind_probe__"),
    utility: "text-violet-700",
  },
] as const;

/** A utility class no scanned source file names; it must never be emitted. */
const UNUSED_UTILITY = "bg-fuchsia-500";

/** The Tailwind/PostCSS plugin names this product installs. */
const POSTCSS_PLUGIN_FACTORIES = new Map<
  string,
  (options: unknown) => AcceptedPlugin
>([
  [
    "tailwindcss",
    (options) => tailwindcss(options as Parameters<typeof tailwindcss>[0]),
  ],
  [
    "autoprefixer",
    (options) => autoprefixer(options as Parameters<typeof autoprefixer>[0]),
  ],
]);

afterEach(() => {
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
  vi.doUnmock("../app/globals.css");
});

describe("tailwind content scanning", () => {
  it("lists the app, components, and src globs exactly once each", () => {
    const content: unknown = tailwindConfig.content;
    const entries = Array.isArray(content) ? content : [];
    const globs = entries.filter(
      (entry): entry is string => typeof entry === "string",
    );

    expect(globs).toEqual([...REQUIRED_CONTENT_GLOBS]);
    for (const glob of REQUIRED_CONTENT_GLOBS) {
      expect(globs.filter((entry) => entry === glob)).toHaveLength(1);
    }
  });
});

describe("tailwind + postcss pipeline", () => {
  let css = "";

  beforeAll(async () => {
    for (const probe of CONTENT_PROBES) {
      await rm(probe.dir, { recursive: true, force: true });
      await mkdir(probe.dir, { recursive: true });
      await writeFile(
        path.join(probe.dir, "probe.tsx"),
        `export const probe = "${probe.utility}";\n`,
        "utf8",
      );
    }
    css = await processGlobalsCss();
  });

  afterAll(async () => {
    vi.restoreAllMocks();
    for (const probe of CONTENT_PROBES) {
      await rm(probe.dir, { recursive: true, force: true });
      // Only drop the root directory when this test created it; a root that
      // already holds product files is left untouched.
      await removeEmptyDir(path.dirname(probe.dir));
    }
  });

  it("compiles globals.css through the shipped postcss plugins", () => {
    // If postcss.config.mjs stopped loading the tailwindcss plugin the
    // directives would survive unprocessed and none of the classes below
    // could be emitted.
    expect(css).not.toContain("@tailwind");
    expect(css).toContain("box-sizing: border-box");
  });

  it("emits the utilities referenced from the app root", () => {
    for (const utility of ["bg-slate-50", "text-slate-900", "antialiased", "font-semibold"]) {
      expect(css).toContain(`.${utility}`);
    }
  });

  it("emits the utilities referenced from the components and src roots", () => {
    for (const probe of CONTENT_PROBES) {
      expect(css, `${probe.glob} did not scan ${probe.dir}`).toContain(
        `.${probe.utility}`,
      );
    }
  });

  it("emits nothing that no scanned source file names", () => {
    expect(css).not.toContain(`.${UNUSED_UTILITY}`);
  });
});

describe("root layout", () => {
  it("imports ./globals.css", async () => {
    let stylesheetImportSeen = false;
    vi.resetModules();
    vi.doMock("../app/globals.css", () => {
      stylesheetImportSeen = true;
      return { default: "" };
    });

    await import("../app/layout");

    expect(stylesheetImportSeen).toBe(true);
  });

  it("applies the slate page canvas and base text styling to the body", () => {
    const markup = renderToStaticMarkup(
      createElement(RootLayout, null, createElement("div", null, "content")),
    );

    expect(markup).toContain('<html lang="en">');
    expect(markup).toContain(
      '<body class="bg-slate-50 text-slate-900 antialiased">',
    );
  });
});

describe("product entry point", () => {
  it("renders the wired setup surface without placeholder copy or network access", () => {
    const fetchSpy = vi.fn(() => {
      throw new Error("the entry point must not issue requests");
    });
    vi.stubGlobal("fetch", fetchSpy);

    const markup = renderToStaticMarkup(createElement(HomePage));

    expect(markup).toContain("Rehearsal v5");
    expect(markup).toContain("Set up rehearsal");
    expect(markup).not.toContain("Placeholder entry point");
    expect(markup.toLowerCase()).not.toContain("placeholder");
    expect(fetchSpy).not.toHaveBeenCalled();
  });

  it("ships only the readiness route, the five B1 session routes, and the report route", async () => {
    // Foundation pinned the placeholder shell with no route handlers. The
    // A1 readiness lane (MAMBO-57569-02-F2) adds exactly one route, the B1
    // session API lane (MAMBO-57569-03-F4) adds exactly five, and the
    // vertical-integration ticket (MAMBO-57569-05) adds the thin report
    // route; any other route handler is still rejected.
    expect(await findRouteHandlers(APP_ROOT)).toEqual([
      "app/api/readiness/route.ts",
      "app/api/sessions/[id]/commands/route.ts",
      "app/api/sessions/[id]/recovery/route.ts",
      "app/api/sessions/[id]/relay/route.ts",
      "app/api/sessions/[id]/report/route.ts",
      "app/api/sessions/[id]/snapshot/route.ts",
      "app/api/sessions/route.ts",
    ]);
  });
});

/** Runs `app/globals.css` through the plugins named in `postcss.config.mjs`. */
async function processGlobalsCss(): Promise<string> {
  const config = (await import("../postcss.config.mjs")).default as {
    plugins?: Record<string, unknown>;
  };
  const configured = Object.entries(config.plugins ?? {});
  if (configured.length === 0) {
    throw new Error("postcss.config.mjs declares no plugins");
  }
  const plugins = configured.map(([name, options]) => {
    const factory = POSTCSS_PLUGIN_FACTORIES.get(name);
    if (!factory) {
      throw new Error(`postcss.config.mjs names an uninstalled plugin: ${name}`);
    }
    return factory(options);
  });

  // Next and the registered `pnpm run` commands resolve `tailwind.config.ts`
  // and its relative content globs from the product root; pin the same
  // working directory so the pipeline is exercised exactly as it ships.
  const cwdSpy = vi.spyOn(process, "cwd").mockReturnValue(PRODUCT_ROOT);
  try {
    const source = await readFile(GLOBALS_CSS, "utf8");
    const result = await postcss(plugins).process(source, { from: GLOBALS_CSS });
    return result.css;
  } finally {
    cwdSpy.mockRestore();
  }
}

/** Removes `dir` only when it is empty; a populated directory is kept. */
async function removeEmptyDir(dir: string): Promise<void> {
  try {
    await rmdir(dir);
  } catch (error) {
    const code = (error as NodeJS.ErrnoException).code;
    if (code !== "ENOENT" && code !== "ENOTEMPTY" && code !== "EEXIST") {
      throw error;
    }
  }
}

/** Every Next.js route handler file under `root`. */
async function findRouteHandlers(root: string): Promise<string[]> {
  const entries = await readdir(root, { withFileTypes: true });
  const handlers: string[] = [];
  for (const entry of entries) {
    const full = path.join(root, entry.name);
    if (entry.isDirectory()) {
      handlers.push(...(await findRouteHandlers(full)));
    } else if (/^route\.(ts|tsx|js|jsx|mjs|cjs)$/.test(entry.name)) {
      handlers.push(path.relative(PRODUCT_ROOT, full));
    }
  }
  return handlers.sort();
}
