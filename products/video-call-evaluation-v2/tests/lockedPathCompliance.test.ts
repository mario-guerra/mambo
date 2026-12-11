import { describe, expect, it } from "vitest";
import { execFileSync } from "node:child_process";
import { readFileSync } from "node:fs";
import path from "node:path";

/**
 * Regression coverage for the "locked-file-conflict" review finding against
 * MAMBO-7528-02-01. The finding asserted that this product's commit touches
 * paths listed as locked in `.lockedfiles`. Investigation (recorded in
 * docs/mambo-7528-02-verified-facts.md §4) found that claim false against
 * both the actual `.lockedfiles` contents and the repository's own
 * enforcement matcher. This test makes that finding mechanically checked on
 * every run instead of asserted once in prose: it re-implements the exact
 * matcher the repository uses to enforce `.lockedfiles`
 * (`glob_matches`/`classify_request`, crates/intake/src/lib.rs:1018-1042 and
 * :868-900) and runs it over every path this product currently tracks in
 * git, so a future change that actually collides with a locked glob fails
 * this test immediately -- no network access, no shelling beyond a local,
 * read-only `git ls-files` of the already-checked-out repository.
 */

const REPO_ROOT = path.resolve(__dirname, "..", "..", "..");
const PRODUCT_PREFIX = "products/video-call-evaluation-v2/";

/** Byte-for-byte port of crates/intake/src/lib.rs `glob_matches` (full-string
 * match, `*`/`?` wildcards only, no implicit any-depth matching). */
function globMatches(pattern: string, filePath: string): boolean {
  let patternIndex = 0;
  let pathIndex = 0;
  let starIndex: number | null = null;
  let retryPathIndex = 0;

  while (pathIndex < filePath.length) {
    const patternChar = pattern[patternIndex];
    if (patternIndex < pattern.length && (patternChar === "?" || patternChar === filePath[pathIndex])) {
      patternIndex += 1;
      pathIndex += 1;
    } else if (patternIndex < pattern.length && patternChar === "*") {
      starIndex = patternIndex;
      patternIndex += 1;
      retryPathIndex = pathIndex;
    } else if (starIndex !== null) {
      patternIndex = starIndex + 1;
      retryPathIndex += 1;
      pathIndex = retryPathIndex;
    } else {
      return false;
    }
  }

  while (patternIndex < pattern.length && pattern[patternIndex] === "*") {
    patternIndex += 1;
  }
  return patternIndex === pattern.length;
}

function loadLockedGlobs(): string[] {
  const contents = readFileSync(path.join(REPO_ROOT, ".lockedfiles"), "utf8");
  return contents
    .split("\n")
    .map((line) => line.trim())
    .filter((line) => line.length > 0 && !line.startsWith("#"));
}

function trackedProductPaths(): string[] {
  const output = execFileSync("git", ["ls-files", "--", PRODUCT_PREFIX], {
    cwd: REPO_ROOT,
    encoding: "utf8",
  });
  return output.split("\n").filter((line) => line.length > 0);
}

describe("locked-path compliance (finding: locked-file-conflict)", () => {
  it(".lockedfiles has no entries beyond its current, fully-enumerated glob list", () => {
    // Guards against the exact shape of the finding under investigation: a
    // claimed-but-nonexistent line range (the finding cited .lockedfiles
    // 19-48; the file has 18 lines total, 14 of them globs).
    const lines = readFileSync(path.join(REPO_ROOT, ".lockedfiles"), "utf8").split("\n");
    expect(lines.length).toBeLessThanOrEqual(19);
    expect(loadLockedGlobs().length).toBe(14);
  });

  it("no path tracked under this product matches any locked glob", () => {
    const globs = loadLockedGlobs();
    const paths = trackedProductPaths();
    expect(paths.length).toBeGreaterThan(0);

    const collisions = paths.filter((trackedPath) => globs.some((glob) => globMatches(glob, trackedPath)));

    expect(collisions).toEqual([]);
  });

  it("every path tracked under this product is actually under the product prefix", () => {
    const paths = trackedProductPaths();
    const outside = paths.filter((trackedPath) => !trackedPath.startsWith(PRODUCT_PREFIX));
    expect(outside).toEqual([]);
  });
});
