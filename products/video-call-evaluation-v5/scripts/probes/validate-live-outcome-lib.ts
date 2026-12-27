/**
 * Strict live-outcome schema validation command (MAMBO-57569-04-C1VALIDATION).
 *
 * Validates one live-outcome JSON document against
 * `docs/validation/live-outcome.schema.json` (JSON Schema draft 2020-12).
 * The schema rejects undeclared fields (`additionalProperties: false`) and
 * enforces the pending-versus-executed split, so a merge-time pending artifact
 * can never claim live success.
 *
 * Exit codes:
 * - 0: the document conforms to the schema;
 * - 1: the document does not conform (including malformed JSON);
 * - 2: usage error (missing argument) or unreadable input file.
 */

import { readFileSync } from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

import Ajv2020 from "ajv/dist/2020.js";
import type { ErrorObject, ValidateFunction } from "ajv/dist/2020.js";

export interface LiveOutcomeValidationIssue {
  readonly instancePath: string;
  readonly keyword: string;
  readonly message: string;
}

export interface LiveOutcomeValidationResult {
  readonly valid: boolean;
  readonly errors: LiveOutcomeValidationIssue[];
}

export interface LiveOutcomeCliResult {
  readonly exitCode: 0 | 1 | 2;
  readonly stdout: string;
  readonly stderr: string;
}

const PRODUCT_ROOT = path.resolve(
  path.dirname(fileURLToPath(import.meta.url)),
  "..",
  "..",
);

export const LIVE_OUTCOME_SCHEMA_PATH = path.join(
  PRODUCT_ROOT,
  "docs",
  "validation",
  "live-outcome.schema.json",
);

export const LIVE_OUTCOME_EXAMPLE_PATH = path.join(
  PRODUCT_ROOT,
  "docs",
  "validation",
  "live-outcome.pending.example.json",
);

function readSchema(): Record<string, unknown> {
  const raw = readFileSync(LIVE_OUTCOME_SCHEMA_PATH, "utf8");
  const parsed: unknown = JSON.parse(raw);
  if (typeof parsed !== "object" || parsed === null || Array.isArray(parsed)) {
    throw new Error("live-outcome schema must be a JSON object");
  }
  return parsed as Record<string, unknown>;
}

let cachedValidator: ValidateFunction | null = null;

function liveOutcomeValidator(): ValidateFunction {
  if (cachedValidator === null) {
    const ajv = new Ajv2020({
      strict: true,
      allErrors: true,
    });
    cachedValidator = ajv.compile(readSchema());
  }
  return cachedValidator;
}

function toIssue(error: ErrorObject): LiveOutcomeValidationIssue {
  return {
    instancePath: error.instancePath.length > 0 ? error.instancePath : "/",
    keyword: error.keyword,
    message: error.message ?? "schema violation",
  };
}

/** Validates a parsed live-outcome value against the committed schema. */
export function validateLiveOutcomeObject(
  value: unknown,
): LiveOutcomeValidationResult {
  const validate = liveOutcomeValidator();
  const valid = validate(value) === true;
  const errors = valid
    ? []
    : (validate.errors ?? []).map(toIssue);
  return { valid, errors };
}

/** Reads and validates a live-outcome JSON file. */
export function validateLiveOutcomeFile(
  filePath: string,
): LiveOutcomeValidationResult {
  const raw = readFileSync(filePath, "utf8");
  let parsed: unknown;
  try {
    parsed = JSON.parse(raw) as unknown;
  } catch {
    return {
      valid: false,
      errors: [
        {
          instancePath: "/",
          keyword: "json",
          message: "file is not valid JSON",
        },
      ],
    };
  }
  return validateLiveOutcomeObject(parsed);
}

function formatResult(
  displayPath: string,
  result: LiveOutcomeValidationResult,
): string {
  if (result.valid) {
    return `valid: ${displayPath}\n`;
  }
  const lines = [`invalid: ${displayPath}`];
  for (const issue of result.errors) {
    lines.push(`  ${issue.instancePath} [${issue.keyword}] ${issue.message}`);
  }
  return `${lines.join("\n")}\n`;
}

/**
 * Runs the validation command against `args` (the CLI arguments after the
 * script name). Relative paths resolve against `cwd`, defaulting to the
 * current working directory.
 */
export function runValidateLiveOutcomeCli(
  args: readonly string[],
  cwd: string = process.cwd(),
): LiveOutcomeCliResult {
  if (args.length !== 1 || args[0].trim().length === 0) {
    return {
      exitCode: 2,
      stdout: "",
      stderr:
        "usage: node scripts/probes/validate-live-outcome.mjs <live-outcome.json>\n",
    };
  }
  const requested = args[0];
  const resolved = path.isAbsolute(requested)
    ? requested
    : path.resolve(cwd, requested);

  let raw: string;
  try {
    raw = readFileSync(resolved, "utf8");
  } catch (error) {
    const code =
      typeof error === "object" && error !== null && "code" in error
        ? String((error as { code?: unknown }).code ?? "read-error")
        : "read-error";
    return {
      exitCode: 2,
      stdout: "",
      stderr: `validate-live-outcome: cannot read ${requested} (${code})\n`,
    };
  }

  let parsed: unknown;
  try {
    parsed = JSON.parse(raw) as unknown;
  } catch {
    return {
      exitCode: 1,
      stdout: formatResult(requested, {
        valid: false,
        errors: [
          {
            instancePath: "/",
            keyword: "json",
            message: "file is not valid JSON",
          },
        ],
      }),
      stderr: "",
    };
  }

  let result: LiveOutcomeValidationResult;
  try {
    result = validateLiveOutcomeObject(parsed);
  } catch (error) {
    const message =
      error instanceof Error && error.message.length > 0
        ? error.message
        : "schema compilation failed";
    return {
      exitCode: 2,
      stdout: "",
      stderr: `validate-live-outcome: schema error: ${message}\n`,
    };
  }

  return {
    exitCode: result.valid ? 0 : 1,
    stdout: formatResult(requested, result),
    stderr: "",
  };
}
