import { readdirSync, readFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";

const PRODUCT_ROOT = resolve(dirname(fileURLToPath(import.meta.url)), "../..");
const CAPTURE_DIR = join(PRODUCT_ROOT, "lib/capture");
const RELAY_DIR = join(PRODUCT_ROOT, "lib/relay");

function productionSources(dir: string): Array<{ path: string; source: string }> {
  return readdirSync(dir)
    .filter((name) => name.endsWith(".ts") && !name.endsWith(".test.ts"))
    .sort()
    .map((name) => ({
      path: join(dir, name),
      source: readFileSync(join(dir, name), "utf8"),
    }));
}

function importSpecifiers(source: string): string[] {
  const specifiers: string[] = [];
  const patterns = [
    /from\s+["']([^"']+)["']/g,
    /import\s+["']([^"']+)["']/g,
    /require\(\s*["']([^"']+)["']\s*\)/g,
    /import\(\s*["']([^"']+)["']\s*\)/g,
  ];
  for (const pattern of patterns) {
    for (const match of source.matchAll(pattern)) {
      specifiers.push(match[1]);
    }
  }
  return specifiers;
}

const SERVER_MODULE_PREFIXES = [
  "../session",
  "../readiness",
  "../capability",
  "../spend",
  "../evidence",
  "../evaluation",
  "../retention",
  "../observability",
  "../provider-facts",
  "../../app",
];

describe("browser capture module boundary", () => {
  it("imports no Node built-ins, server modules, or storage APIs", () => {
    const sources = productionSources(CAPTURE_DIR);
    expect(sources.length).toBeGreaterThan(0);

    for (const file of sources) {
      for (const specifier of importSpecifiers(file.source)) {
        expect(specifier.startsWith("node:")).toBe(false);
        expect(specifier.startsWith("next")).toBe(false);
        expect(
          SERVER_MODULE_PREFIXES.some((prefix) =>
            specifier.startsWith(prefix),
          ),
        ).toBe(false);
        expect(specifier.startsWith(".") || specifier === "../contracts").toBe(true);
      }
      expect(file.source).not.toMatch(/require\(\s*["']node:/);
      expect(file.source).not.toMatch(
        /\b(localStorage|sessionStorage|indexedDB)\b/,
      );
      expect(file.source).not.toMatch(/document\.cookie/);
      expect(file.source).not.toMatch(/\bconsole\./);
      expect(file.source).not.toMatch(/process\.env/);
    }
  });
});

describe("relay module boundary", () => {
  it("uses no browser storage, console logging, or filesystem persistence", () => {
    const sources = productionSources(RELAY_DIR);
    expect(sources.length).toBeGreaterThan(0);

    for (const file of sources) {
      for (const specifier of importSpecifiers(file.source)) {
        expect(specifier.startsWith("node:fs")).toBe(false);
        expect(specifier.startsWith("fs")).toBe(false);
      }
      expect(file.source).not.toMatch(
        /\b(localStorage|sessionStorage|indexedDB)\b/,
      );
      expect(file.source).not.toMatch(/document\.cookie/);
      expect(file.source).not.toMatch(/\bconsole\./);
      expect(file.source).not.toMatch(/\b(writeFile|appendFile|createWriteStream)\b/);
    }
  });

  it("never redeclares the frozen cross-lane seam types", () => {
    const seamNames = [
      "CaptureController",
      "RelayGateway",
      "ProviderAdapter",
      "ProviderTransport",
      "RelayEnvelope",
      "RuntimeProfile",
    ];
    for (const file of [
      ...productionSources(CAPTURE_DIR),
      ...productionSources(RELAY_DIR),
    ]) {
      for (const seam of seamNames) {
        expect(file.source).not.toMatch(
          new RegExp(`(?:export\\s+)?(?:interface|type)\\s+${seam}\\b`),
        );
      }
    }
  });
});
