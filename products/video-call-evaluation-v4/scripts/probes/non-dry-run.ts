/**
 * MAMBO-4752-16-F2 — fail-closed non-dry-run probe guard and CLI.
 *
 * The exported `assertNonDryRunConfigured` guard checks, before any dynamic
 * import or construction of provider or browser-capture adapters:
 *
 * 1. explicit operator intent, supplied only through the dedicated
 *    `MAMBO_LIVE_PROBE_OPERATOR_INTENT` environment value;
 * 2. the complete provider configuration through the product's existing
 *    configuration validator, `validateProviderFactsRegistry` from
 *    `lib/provider-facts/index.ts` (no second ad hoc configuration list);
 * 3. the provider credential named by the existing
 *    `PROVIDER_CREDENTIAL_ENV_VAR` constant from `lib/provider/transport.ts`.
 *
 * Every failure emits a `NonDryRunGuardError` carrying a closed error code
 * and, for configuration violations, only violation codes and paths. No
 * credential value or environment dump is ever placed in an error, log, or
 * output. `runNonDryRunProbe` calls the guard before importing or invoking
 * the shared orchestration (`scripts/probes/orchestration.ts`), so every
 * failure path records zero network and zero capture calls.
 */

import { resolve } from "node:path";

import {
  PROVIDER_FACT_RECORD,
  validateProviderFactsRegistry,
  type ProviderFactRecord,
} from "../../lib/provider-facts";
import {
  PROVIDER_CREDENTIAL_ENV_VAR,
  type ProviderEnvironment,
  type ProviderSocketFactory,
  type ProviderUsageSink,
  type ProviderUsageSinkResult,
} from "../../lib/provider/transport";
import type {
  ProbeBoundaries,
  ProbeOrchestrationResult,
} from "./orchestration";

/** Dedicated environment variable carrying explicit operator intent. */
export const PROBE_OPERATOR_INTENT_ENV_VAR =
  "MAMBO_LIVE_PROBE_OPERATOR_INTENT";

/** Exact value that constitutes explicit operator intent. */
export const PROBE_OPERATOR_INTENT_VALUE = "confirm-live-probe";

/** Closed failure vocabulary for the fail-closed guard. */
export const NON_DRY_RUN_GUARD_ERROR_CODES = Object.freeze([
  "OPERATOR_INTENT_REQUIRED",
  "PROVIDER_CONFIGURATION_INVALID",
  "PROVIDER_CREDENTIAL_UNAVAILABLE",
] as const);

export type NonDryRunGuardErrorCode =
  (typeof NON_DRY_RUN_GUARD_ERROR_CODES)[number];

const GUARD_ERROR_MESSAGES: Readonly<
  Record<NonDryRunGuardErrorCode, string>
> = Object.freeze({
  OPERATOR_INTENT_REQUIRED: "explicit operator intent is required",
  PROVIDER_CONFIGURATION_INVALID: "provider configuration is invalid",
  PROVIDER_CREDENTIAL_UNAVAILABLE: "provider credential is unavailable",
});

export type GuardViolation = {
  readonly code: string;
  readonly path: string;
};

/** Typed, non-secret guard failure. */
export class NonDryRunGuardError extends Error {
  readonly code: NonDryRunGuardErrorCode;
  readonly violations: readonly GuardViolation[];

  constructor(
    code: NonDryRunGuardErrorCode,
    violations: readonly GuardViolation[] = [],
  ) {
    super(`${code}: ${GUARD_ERROR_MESSAGES[code]}`);
    this.name = "NonDryRunGuardError";
    this.code = code;
    this.violations = Object.freeze([...violations]);
  }
}

export function isNonDryRunGuardError(
  value: unknown,
): value is NonDryRunGuardError {
  return value instanceof NonDryRunGuardError && typeof value.code === "string";
}

export type NonDryRunGuardInput = {
  readonly env: ProviderEnvironment;
  readonly providerFacts?: ProviderFactRecord;
};

export type NonDryRunConfiguration = {
  readonly providerFacts: ProviderFactRecord;
  /** Only the validated credential is carried into the provider adapter. */
  readonly providerEnv: ProviderEnvironment;
};

function readConfiguredCredential(env: ProviderEnvironment): string | null {
  const value = env[PROVIDER_CREDENTIAL_ENV_VAR];
  if (typeof value !== "string" || value.trim().length === 0) return null;
  return value;
}

/**
 * Fail-closed guard over injected environment and provider facts. Reads no
 * ambient environment and constructs no adapter.
 */
export function assertNonDryRunConfigured(
  input: NonDryRunGuardInput,
): NonDryRunConfiguration {
  const env = input.env;
  if (env[PROBE_OPERATOR_INTENT_ENV_VAR] !== PROBE_OPERATOR_INTENT_VALUE) {
    throw new NonDryRunGuardError("OPERATOR_INTENT_REQUIRED");
  }

  const providerFacts = input.providerFacts ?? PROVIDER_FACT_RECORD;
  let validation: ReturnType<typeof validateProviderFactsRegistry>;
  try {
    validation = validateProviderFactsRegistry(providerFacts);
  } catch {
    throw new NonDryRunGuardError("PROVIDER_CONFIGURATION_INVALID");
  }
  if (!validation.ok) {
    throw new NonDryRunGuardError(
      "PROVIDER_CONFIGURATION_INVALID",
      validation.violations.map((violation) => ({
        code: violation.code,
        path: violation.path,
      })),
    );
  }

  const credential = readConfiguredCredential(env);
  if (credential === null) {
    throw new NonDryRunGuardError("PROVIDER_CREDENTIAL_UNAVAILABLE");
  }

  return Object.freeze({
    providerFacts,
    providerEnv: Object.freeze({ [PROVIDER_CREDENTIAL_ENV_VAR]: credential }),
  });
}

const UNAVAILABLE_PROVIDER_SOCKET_FACTORY: ProviderSocketFactory = () => {
  throw new Error("provider socket factory is unavailable");
};

const PROBE_USAGE_SINK: ProviderUsageSink = Object.freeze({
  applyUsageEvent: (): ProviderUsageSinkResult => ({
    accepted: false,
    error: "USAGE_SINK_UNAVAILABLE",
    reason: "probe_usage_sink",
  }),
});

async function createConfiguredBoundaries(
  configuration: NonDryRunConfiguration,
  sessionId: string,
): Promise<ProbeBoundaries> {
  const [{ createProviderTransport }, { BrowserCaptureAdapter }] =
    await Promise.all([
      import("../../lib/provider/transport"),
      import("../../components/capture/CaptureAdapter"),
    ]);
  const provider = createProviderTransport({
    mode: "production",
    sessionId,
    socketFactory: UNAVAILABLE_PROVIDER_SOCKET_FACTORY,
    clock: { now: () => new Date().toISOString() },
    usageSink: PROBE_USAGE_SINK,
    env: configuration.providerEnv,
  });
  const capture = new BrowserCaptureAdapter();
  return { provider, capture };
}

export type NonDryRunProbeOptions = {
  readonly env: ProviderEnvironment;
  readonly providerFacts?: ProviderFactRecord;
  readonly createBoundaries?: () =>
    | Promise<ProbeBoundaries>
    | ProbeBoundaries;
};

export type NonDryRunProbeResult = ProbeOrchestrationResult & {
  readonly probe: "non_dry_run";
};

/**
 * Run the guarded probe: the guard runs first and, only when it passes, the
 * shared orchestration is imported and driven over the configured (or
 * caller-supplied) boundaries.
 */
export async function runNonDryRunProbe(
  options: NonDryRunProbeOptions,
): Promise<NonDryRunProbeResult> {
  const configuration = assertNonDryRunConfigured({
    env: options.env,
    providerFacts: options.providerFacts,
  });
  const orchestration = await import("./orchestration");
  const boundaries =
    options.createBoundaries !== undefined
      ? await options.createBoundaries()
      : await createConfiguredBoundaries(
          configuration,
          orchestration.PROBE_SESSION_ID,
        );
  const result = await orchestration.runProbeOrchestration(boundaries);
  return { probe: "non_dry_run", ...result };
}

export type NonDryRunCliIo = {
  readonly env?: ProviderEnvironment;
  readonly createBoundaries?: () =>
    | Promise<ProbeBoundaries>
    | ProbeBoundaries;
  readonly writeStdout?: (text: string) => void;
  readonly writeStderr?: (text: string) => void;
};

function errorCodeOf(error: unknown): string {
  if (typeof error === "object" && error !== null) {
    const code = (error as { readonly code?: unknown }).code;
    if (typeof code === "string" && code.trim().length > 0) return code;
    const name = (error as { readonly name?: unknown }).name;
    if (typeof name === "string" && name.trim().length > 0) return name;
  }
  return "UNKNOWN_ERROR";
}

function writeJson(
  write: (text: string) => void,
  value: Record<string, unknown>,
): void {
  write(`${JSON.stringify(value)}\n`);
}

/**
 * Testable CLI entrypoint for the non-dry-run probe. Runs the guard before
 * any adapter import; exits non-zero with a typed, non-secret error on every
 * failure path.
 */
export async function runNonDryRunCli(
  argv: readonly string[],
  io: NonDryRunCliIo = {},
): Promise<number> {
  const writeStdout =
    io.writeStdout ?? ((text: string) => void process.stdout.write(text));
  const writeStderr =
    io.writeStderr ?? ((text: string) => void process.stderr.write(text));

  if (argv.length > 0) {
    writeJson(writeStderr, {
      command: "non-dry-run",
      error: "UNEXPECTED_ARGUMENT",
    });
    return 1;
  }

  const env = io.env ?? process.env;
  try {
    const result = await runNonDryRunProbe({
      env,
      createBoundaries: io.createBoundaries,
    });
    writeJson(writeStdout, { command: "non-dry-run", ...result });
    return 0;
  } catch (error) {
    if (isNonDryRunGuardError(error)) {
      writeJson(writeStderr, {
        command: "non-dry-run",
        error: "NON_DRY_RUN_GUARD_FAILED",
        code: error.code,
        violations: error.violations,
      });
    } else {
      writeJson(writeStderr, {
        command: "non-dry-run",
        error: "NON_DRY_RUN_PROBE_FAILED",
        code: errorCodeOf(error),
      });
    }
    return 1;
  }
}

function isDirectExecution(): boolean {
  const invokedPath = process.argv[1];
  if (typeof module === "undefined" || typeof invokedPath !== "string") {
    return false;
  }
  return resolve(invokedPath) === module.filename;
}

if (isDirectExecution()) {
  void runNonDryRunCli(process.argv.slice(2)).then(
    (code) => {
      process.exitCode = code;
    },
    () => {
      process.stderr.write("non-dry-run probe failed\n");
      process.exitCode = 1;
    },
  );
}
