// Policy consistency suite — machine-checks cross-document agreements that
// prose alone cannot enforce. Currently: the T3 locked-path list must be
// identical in `.lockedfiles` (the machine-readable source) and the mirror
// block in `docs/policies/risk-tiers.md` (the human-readable policy).
// A divergence is a T3 defect; this test is what makes that claim checked
// rather than declared.
//
// Run: npm test (from contracts/tests/). CI: .github/workflows/contracts.yml.

import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const repoRoot = join(dirname(fileURLToPath(import.meta.url)), "..", "..");

let pass = 0, fail = 0;
function assert(name, cond, detail) {
  if (cond) { pass++; console.log(`PASS ${name}`); }
  else { fail++; console.log(`FAIL ${name}`); if (detail) console.log(detail); }
}

// Source of truth: non-comment, non-empty lines of .lockedfiles.
const lockedGlobs = readFileSync(join(repoRoot, ".lockedfiles"), "utf8")
  .split("\n").map((l) => l.trim()).filter((l) => l && !l.startsWith("#"));

// Mirror: the fenced block between the lockedfiles-mirror markers in risk-tiers.md.
const policyText = readFileSync(join(repoRoot, "docs", "policies", "risk-tiers.md"), "utf8");
const mirrorMatch = policyText.match(
  /<!-- lockedfiles-mirror:begin[^>]*-->\s*```text\n([\s\S]*?)```\s*<!-- lockedfiles-mirror:end -->/
);
assert("risk-tiers.md contains the lockedfiles-mirror block", !!mirrorMatch);

const mirrorGlobs = mirrorMatch
  ? mirrorMatch[1].split("\n").map((l) => l.trim()).filter(Boolean)
  : [];

const missing = lockedGlobs.filter((g) => !mirrorGlobs.includes(g));
const extra = mirrorGlobs.filter((g) => !lockedGlobs.includes(g));
assert(
  "every .lockedfiles glob appears in the risk-tiers.md mirror block",
  missing.length === 0,
  missing.length ? `missing from policy: ${missing.join(", ")}` : undefined
);
assert(
  "the risk-tiers.md mirror block lists no glob absent from .lockedfiles",
  extra.length === 0,
  extra.length ? `not in .lockedfiles: ${extra.join(", ")}` : undefined
);
assert(
  "mirror preserves .lockedfiles order (one list, not two lists that happen to overlap)",
  JSON.stringify(lockedGlobs) === JSON.stringify(mirrorGlobs)
);

// Fixture port range: normative in ADR-0005 prose and in the stage-contract
// schema's execution_plane description (the artifact stage authors actually
// read). Same house rule as the mirror block above — one value, not two
// values that happen to agree (critique round 9). Dash normalized: the ADR
// uses an en-dash, the schema a hyphen.
const rangeTokens = (text) => [
  ...new Set([...text.matchAll(/\b(\d{5})\s*[–-]\s*(\d{5})\b/g)].map((m) => `${m[1]}-${m[2]}`)),
];
const adr5Ranges = rangeTokens(
  readFileSync(join(repoRoot, "docs", "architecture", "adr", "ADR-0005-execution-planes.md"), "utf8")
);
const schemaRanges = rangeTokens(
  readFileSync(join(repoRoot, "contracts", "schemas", "stage-contract.v0.schema.json"), "utf8")
);
assert(
  "fixture port range is a single value, identical in ADR-0005 and the stage-contract execution_plane description",
  adr5Ranges.length === 1 && schemaRanges.length === 1 && adr5Ranges[0] === schemaRanges[0],
  `ADR-0005 ranges: [${adr5Ranges.join(", ")}]; schema ranges: [${schemaRanges.join(", ")}]`
);

console.log(`\n${pass} passed, ${fail} failed`);
process.exit(fail ? 1 : 0);
