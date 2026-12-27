/**
 * MAMBO-4752-16-F2 — credential-free dry-run probe and schema-validation CLI.
 *
 * The exported `runDryRunProbe` runner drives the shared probe orchestration
 * (`scripts/probes/orchestration.ts`) over the product's injectable boundary
 * seams wired only to mocks:
 *
 * - provider: `createProviderTransport({ mode: "test", ... })` from
 *   `lib/provider/transport.ts` with an injected in-memory socket factory;
 * - browser capture: `BrowserCaptureAdapter` from
 *   `components/capture/CaptureAdapter.ts` with injected `mediaDevices`,
 *   `pagehide` target, and deterministic clock.
 *
 * No credential, participant hardware, network, filesystem write, or ambient
 * clock is used by a dry run. The CLI also hosts the live-outcome schema
 * validation modes: `--validate-schema <path>` validates a document and exits
 * 0 only when it conforms, and `--validate-schema-reject [path]` applies the
 * same validator to a deliberately invalid document (default: a pending
 * record claiming success) and exits 0 only when it is rejected.
 *
 * The one JSON Schema validator dependency is `ajv` (devDependency, pinned to
 * the repository's existing validator version); no application or runtime
 * bundle module imports it.
 */

import { existsSync, readFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";

import Ajv2020 from "ajv/dist/2020.js";

import {
  BrowserCaptureAdapter,
  type BrowserMediaDevices,
  type BrowserPageHideTarget,
  type MediaStreamLike,
  type MediaTrackLike,
  type MediaTrackReadyState,
} from "../../components/capture/CaptureAdapter";
import {
  createProviderTransport,
  type ProviderSocketFactory,
  type ProviderSocketLike,
  type ProviderUsageSink,
  type ProviderUsageSinkResult,
} from "../../lib/provider/transport";
import {
  PROBE_CLOCK_ISO,
  PROBE_CLOCK_MS,
  PROBE_SESSION_ID,
  runProbeOrchestration,
  type ProbeBoundaries,
  type ProbeOrchestrationResult,
} from "./orchestration";

const LIVE_OUTCOME_SCHEMA_RELATIVE_PATH = join(
  "docs",
  "live-outcome.schema.json",
);

function findRootContainingSchema(start: string): string | null {
  let current = resolve(start);
  for (;;) {
    if (existsSync(join(current, LIVE_OUTCOME_SCHEMA_RELATIVE_PATH))) {
      return current;
    }
    const parent = dirname(current);
    if (parent === current) return null;
    current = parent;
  }
}

/** Resolve the product root that owns `docs/live-outcome.schema.json`. */
export function resolveProductRoot(): string {
  const root =
    findRootContainingSchema(__dirname) ??
    findRootContainingSchema(process.cwd());
  if (root === null) {
    throw new Error("live-outcome.schema.json could not be located");
  }
  return root;
}

/** Path of the committed strict live-outcome schema. */
export function liveOutcomeSchemaPath(): string {
  return join(resolveProductRoot(), LIVE_OUTCOME_SCHEMA_RELATIVE_PATH);
}

type LiveOutcomeValidationError = {
  readonly instancePath: string;
  readonly keyword: string;
  readonly message: string;
};

type LiveOutcomeValidationResult =
  | { readonly ok: true }
  | { readonly ok: false; readonly errors: readonly LiveOutcomeValidationError[] };

const liveOutcomeSchema = JSON.parse(
  readFileSync(liveOutcomeSchemaPath(), "utf8"),
) as Record<string, unknown>;
const ajv = new Ajv2020({
  strict: true,
  strictRequired: false,
  allErrors: true,
});
const validateLiveOutcome = ajv.compile(liveOutcomeSchema);

function projectValidationErrors(
  errors: readonly { instancePath: string; keyword: string; message?: string }[] | null | undefined,
): readonly LiveOutcomeValidationError[] {
  return (errors ?? []).map((error) => ({
    instancePath: error.instancePath,
    keyword: error.keyword,
    message:
      typeof error.message === "string" && error.message.length > 0
        ? error.message
        : "validation failed",
  }));
}

/**
 * Validate one live-outcome document through the committed strict schema.
 * This is the single validator used by the positive/negative CLI commands and
 * by the probe suite; it never echoes document contents in its errors.
 */
export function validateLiveOutcomeDocument(
  document: unknown,
): LiveOutcomeValidationResult {
  if (validateLiveOutcome(document)) {
    return { ok: true };
  }
  return { ok: false, errors: projectValidationErrors(validateLiveOutcome.errors) };
}

/** Deliberately invalid document: a pending record claiming a pass. */
export const DELIBERATELY_INVALID_LIVE_OUTCOME_DOCUMENT = Object.freeze({
  schema_version: "live-outcome.v1",
  status: "pending",
  result: "passed",
});

export type DryRunBoundaryCounters = {
  socketFactoryCalls: number;
  socketRequestsWithCredential: number;
  socketSendCalls: number;
  socketCloseCalls: number;
  userMediaCalls: number;
  displayMediaCalls: number;
  trackStopCalls: number;
  pageHideListenersAttached: number;
};

export type DryRunBoundaries = ProbeBoundaries & {
  readonly counters: DryRunBoundaryCounters;
};

function createSyntheticTrack(counters: DryRunBoundaryCounters): MediaTrackLike {
  let readyState: MediaTrackReadyState = "live";
  const listeners = new Set<() => void>();
  return {
    get readyState(): MediaTrackReadyState {
      return readyState;
    },
    stop(): void {
      if (readyState === "live") {
        counters.trackStopCalls += 1;
      }
      readyState = "ended";
      listeners.clear();
    },
    addEventListener(_type: "ended", listener: () => void): void {
      listeners.add(listener);
    },
    removeEventListener(_type: "ended", listener: () => void): void {
      listeners.delete(listener);
    },
  };
}

function createSyntheticStream(
  counters: DryRunBoundaryCounters,
): MediaStreamLike {
  const tracks: readonly MediaTrackLike[] = [createSyntheticTrack(counters)];
  return {
    getTracks: () => tracks,
  };
}

/**
 * Build the mocked provider and browser-capture boundaries for a dry run.
 * Every call is observable through the returned counters; no method reaches
 * the network, credentials, a real media device, or the ambient clock.
 */
export function createDryRunBoundaries(): DryRunBoundaries {
  const counters: DryRunBoundaryCounters = {
    socketFactoryCalls: 0,
    socketRequestsWithCredential: 0,
    socketSendCalls: 0,
    socketCloseCalls: 0,
    userMediaCalls: 0,
    displayMediaCalls: 0,
    trackStopCalls: 0,
    pageHideListenersAttached: 0,
  };

  const socketFactory: ProviderSocketFactory = (request) => {
    counters.socketFactoryCalls += 1;
    if (request.credential !== null) {
      counters.socketRequestsWithCredential += 1;
    }
    const socket: ProviderSocketLike = {
      send: async () => {
        counters.socketSendCalls += 1;
      },
      close: async () => {
        counters.socketCloseCalls += 1;
      },
      addEventListener: () => undefined,
      removeEventListener: () => undefined,
    };
    return socket;
  };
  const usageSink: ProviderUsageSink = Object.freeze({
    applyUsageEvent: (): ProviderUsageSinkResult => ({ accepted: true }),
  });
  const provider = createProviderTransport({
    mode: "test",
    sessionId: PROBE_SESSION_ID,
    socketFactory,
    clock: { now: () => PROBE_CLOCK_ISO },
    usageSink,
  });

  const mediaDevices: BrowserMediaDevices = {
    getUserMedia: async () => {
      counters.userMediaCalls += 1;
      return createSyntheticStream(counters);
    },
    getDisplayMedia: async () => {
      counters.displayMediaCalls += 1;
      return createSyntheticStream(counters);
    },
  };
  const pageHideTarget: BrowserPageHideTarget = {
    addEventListener: () => {
      counters.pageHideListenersAttached += 1;
    },
    removeEventListener: () => undefined,
  };
  const capture = new BrowserCaptureAdapter({
    mediaDevices,
    pageHideTarget,
    nowMs: () => PROBE_CLOCK_MS,
  });

  return { provider, capture, counters };
}

/** Summary returned by a credential-free dry-run probe. */
export type DryRunProbeResult = ProbeOrchestrationResult & {
  readonly probe: "dry_run";
};

/**
 * Run the shared probe orchestration over mocked boundaries and return a
 * non-secret summary. Defaults to freshly created mocks; callers may pass the
 * boundaries they built with `createDryRunBoundaries` to inspect counters.
 */
export async function runDryRunProbe(
  boundaries: ProbeBoundaries = createDryRunBoundaries(),
): Promise<DryRunProbeResult> {
  const result = await runProbeOrchestration(boundaries);
  return { probe: "dry_run", ...result };
}

export type DryRunCliIo = {
  readonly cwd?: string;
  readonly boundaries?: ProbeBoundaries;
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

function readJsonDocument(documentPath: string): unknown {
  return JSON.parse(readFileSync(documentPath, "utf8")) as unknown;
}

function writeJson(
  write: (text: string) => void,
  value: Record<string, unknown>,
): void {
  write(`${JSON.stringify(value)}\n`);
}

async function runDryRunCommand(
  boundaries: ProbeBoundaries | undefined,
  writeStdout: (text: string) => void,
  writeStderr: (text: string) => void,
): Promise<number> {
  try {
    const result = await runDryRunProbe(boundaries);
    writeJson(writeStdout, { command: "dry-run", ...result });
    return 0;
  } catch (error) {
    writeJson(writeStderr, {
      command: "dry-run",
      error: "DRY_RUN_FAILED",
      code: errorCodeOf(error),
    });
    return 1;
  }
}

function runValidateSchemaCommand(
  filePath: string,
  cwd: string,
  writeStdout: (text: string) => void,
  writeStderr: (text: string) => void,
): number {
  let document: unknown;
  try {
    document = readJsonDocument(resolve(cwd, filePath));
  } catch {
    writeJson(writeStderr, {
      command: "validate-schema",
      error: "SCHEMA_DOCUMENT_UNREADABLE",
    });
    return 1;
  }
  const result = validateLiveOutcomeDocument(document);
  if (result.ok) {
    writeJson(writeStdout, { command: "validate-schema", valid: true });
    return 0;
  }
  writeJson(writeStderr, {
    command: "validate-schema",
    valid: false,
    errors: result.errors,
  });
  return 1;
}

function runValidateSchemaRejectCommand(
  filePath: string | null,
  cwd: string,
  writeStdout: (text: string) => void,
  writeStderr: (text: string) => void,
): number {
  let document: unknown = DELIBERATELY_INVALID_LIVE_OUTCOME_DOCUMENT;
  if (filePath !== null) {
    try {
      document = readJsonDocument(resolve(cwd, filePath));
    } catch {
      writeJson(writeStderr, {
        command: "validate-schema-reject",
        error: "SCHEMA_DOCUMENT_UNREADABLE",
      });
      return 1;
    }
  }
  const result = validateLiveOutcomeDocument(document);
  if (result.ok) {
    writeJson(writeStderr, {
      command: "validate-schema-reject",
      rejected: false,
      error: "EXPECTED_REJECTION",
    });
    return 1;
  }
  writeJson(writeStdout, {
    command: "validate-schema-reject",
    rejected: true,
    errors: result.errors,
  });
  return 0;
}

/**
 * Testable CLI entrypoint for the dry-run and schema-validation modes. Never
 * throws for user, file, or probe failures; returns the process exit code.
 */
export async function runDryRunCli(
  argv: readonly string[],
  io: DryRunCliIo = {},
): Promise<number> {
  const writeStdout =
    io.writeStdout ?? ((text: string) => void process.stdout.write(text));
  const writeStderr =
    io.writeStderr ?? ((text: string) => void process.stderr.write(text));
  const cwd = io.cwd ?? process.cwd();

  if (argv.length === 0) {
    return runDryRunCommand(io.boundaries, writeStdout, writeStderr);
  }
  const [command, ...rest] = argv;
  if (command === "--validate-schema") {
    if (rest.length !== 1 || rest[0].length === 0) {
      writeJson(writeStderr, {
        command: "validate-schema",
        error: "SCHEMA_PATH_REQUIRED",
      });
      return 1;
    }
    return runValidateSchemaCommand(rest[0], cwd, writeStdout, writeStderr);
  }
  if (command === "--validate-schema-reject") {
    if (rest.length > 1 || (rest.length === 1 && rest[0].length === 0)) {
      writeJson(writeStderr, {
        command: "validate-schema-reject",
        error: "UNEXPECTED_ARGUMENT",
      });
      return 1;
    }
    const filePath = rest.length === 1 ? rest[0] : null;
    return runValidateSchemaRejectCommand(
      filePath,
      cwd,
      writeStdout,
      writeStderr,
    );
  }
  writeJson(writeStderr, {
    command: "dry-run",
    error: "UNKNOWN_COMMAND",
  });
  return 1;
}

function isDirectExecution(): boolean {
  const invokedPath = process.argv[1];
  if (typeof module === "undefined" || typeof invokedPath !== "string") {
    return false;
  }
  return resolve(invokedPath) === module.filename;
}

if (isDirectExecution()) {
  void runDryRunCli(process.argv.slice(2)).then(
    (code) => {
      process.exitCode = code;
    },
    () => {
      process.stderr.write("dry-run probe failed\n");
      process.exitCode = 1;
    },
  );
}

