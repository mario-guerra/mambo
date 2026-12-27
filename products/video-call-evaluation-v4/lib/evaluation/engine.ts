/**
 * Evaluation engine — component C13 (MAMBO-4752-14-ENGINE).
 *
 * `requestEvaluation(command, dependencies)` is the single, in-process
 * evaluation entry point consumed by the session lifecycle route caller. It
 * is a deterministic authorization, generation, and report-composition
 * pipeline over injected seams; it adds no HTTP path, method, or transport
 * surface, reads no ambient clock, filesystem, network, environment,
 * randomness, or credential source, and keeps no shadow retry counter.
 *
 * Consumed seams (all injected; nothing ambient is read):
 * - `getSessionSnapshot` — authoritative session view supplying `phase`,
 *   `settlementState`, `retryCount`, and `expiresAt`.
 * - `verifyCurrentSuccessor` — successor-capability verification seam owned by
 *   the capability chain. The submitted capability is passed to this seam and
 *   nowhere else: it is never echoed in a response, logged, hashed, stored, or
 *   serialized.
 * - `validateEvidence` — the C12 same-session evidence validity predicate,
 *   consumed before generation (`lib/evidence/validity.ts`).
 * - `generate(GeneratorInput)` — provider-transport generation seam, stubbed
 *   offline; called at most once per request (no internal retry loop).
 * - `buildReport` — C13 report composition/validation entry point imported
 *   from `reportBuilder.ts`.
 * - `now`, `newId`, `logger`, `metrics` — injected clock, opaque ID factory,
 *   C11 allowlist logger, and typed metric registry.
 *
 * Deterministic rejection precedence:
 *   1. malformed dependencies or command -> `MALFORMED_INPUT`
 *   2. missing/malformed session snapshot -> `EVALUATION_PREREQ_UNSETTLED`
 *      (absent session) / `MALFORMED_INPUT` (malformed snapshot)
 *   3. settlement/phase prerequisite, including stuck reservations, pending,
 *      unsettled, blocked_unsettled, and phase/settlement mismatches ->
 *      `EVALUATION_PREREQ_UNSETTLED`, checked before any successor or retry
 *      check
 *   4. invalid injected clock or an already-expired session ->
 *      `MALFORMED_INPUT` / `REPORT_EXPIRY_INVALID`
 *   5. successor capability not verified as the current head ->
 *      `EVALUATION_SUCCESSION_REQUIRED`
 *   6. `kind === "retry"` with `retryCount >= 2` ->
 *      `EVALUATION_RETRY_EXHAUSTED` with zero session/report/persistence work
 *   7. invalid same-session evidence -> `EVIDENCE_INVALID` (forwarded builder
 *      code) before generation, with `invalid_evidence_total{reason}`
 *   8. generator rejection, timeout, or malformed output ->
 *      `EVALUATION_GENERATION_FAILED`, `retryCount = nextRetryCount`,
 *      `retryAllowed = nextRetryCount < 2`, no partial report
 *   9. report-builder rejection -> forwarded builder code with no partial
 *      report; prohibited report content also increments
 *      `redaction_rejections_total` and never exposes matched report text.
 *
 * Every response carries the authoritative `retryCount` (always within
 * `0..2`) and `retryAllowed` for persistence by the session lifecycle caller;
 * when the injected dependencies expose an optional `persistAttempt` API the
 * engine calls it after an evaluation attempt, and never invents one when it
 * is absent. No call mutates the session snapshot, evidence records, or
 * capability expiry.
 */

import type { Phase, SettlementState } from "../contracts";
import { validateEvidence } from "../evidence/validity";
import type {
  EvidenceInvalidReason,
  EvidenceRecord,
  EvidenceSessionFixture,
} from "../evidence/validity";
import type { AllowlistedLogEventInput, Logger } from "../observability/logger";
import type { MetricsRegistry } from "../observability/metrics";
import { parseSessionInstantMs } from "../session/lifecycle";
import { buildReport, MAX_EVALUATION_RETRIES } from "./reportBuilder";
import type {
  GeneratorOutput,
  OptionalSourceSnapshot,
  ProhibitedClass,
  Report,
  ReportErrorCode,
  ReportSessionSnapshot,
  ReportValidationError,
} from "./reportBuilder";

export type { GeneratorOutput, Report, ReportItem } from "./reportBuilder";
export { MAX_EVALUATION_RETRIES } from "./reportBuilder";

/** Command and generator-input schema tag fixed by the evaluation contract. */
export const EVALUATION_SCHEMA_VERSION = "evaluation.v1" as const;

/** Structured-log event name emitted once per evaluation request. */
export const EVALUATION_LOG_EVENT_NAME = "evaluation.request" as const;

/** Default generator deadline; bounded provider invocation, never retried here. */
export const DEFAULT_GENERATION_TIMEOUT_MS = 15_000;

/** Evaluation request kinds: an initial attempt or a participant retry. */
export type EvaluationKind = "initial" | "retry";

/** Discriminant values of the `EvaluationResponse` union. */
export type EvaluationOutcome = "report_ready" | "rejected" | "evaluation_failed";

/** Engine-owned evaluation error codes (the four named by the ticket). */
export type EvaluationOwnErrorCode =
  | "EVALUATION_PREREQ_UNSETTLED"
  | "EVALUATION_SUCCESSION_REQUIRED"
  | "EVALUATION_RETRY_EXHAUSTED"
  | "EVALUATION_GENERATION_FAILED";

/** Engine codes plus report-builder codes forwarded verbatim on rejection. */
export type EvaluationErrorCode = EvaluationOwnErrorCode | ReportErrorCode;

/** Closed-vocabulary detail carried by an `EvaluationError`. */
export type EvaluationErrorDetails = {
  readonly reason?: EvidenceInvalidReason;
  readonly field?: string;
  readonly itemId?: string;
  readonly prohibitedClass?: ProhibitedClass;
  readonly section?: string;
};

function evaluationErrorMessage(code: EvaluationErrorCode): string {
  switch (code) {
    case "EVALUATION_PREREQ_UNSETTLED":
      return "evaluation requires a settled or released session";
    case "EVALUATION_SUCCESSION_REQUIRED":
      return "evaluation requires the session's current successor capability";
    case "EVALUATION_RETRY_EXHAUSTED":
      return "evaluation retry limit reached";
    case "EVALUATION_GENERATION_FAILED":
      return "evaluation generation failed";
    default:
      return `evaluation rejected: ${code}`;
  }
}

/**
 * Typed evaluation failure. The message is fixed per closed error code and
 * never includes a capability value, report text, evidence text, cookie, or
 * other input payload; builder details are restricted to closed vocabularies,
 * field paths, and identifiers (never matched report text).
 */
export class EvaluationError extends Error {
  readonly code: EvaluationErrorCode;
  readonly reason?: EvidenceInvalidReason;
  readonly field?: string;
  readonly itemId?: string;
  readonly prohibitedClass?: ProhibitedClass;
  readonly section?: string;

  constructor(code: EvaluationErrorCode, details: EvaluationErrorDetails = {}) {
    super(evaluationErrorMessage(code));
    this.name = "EvaluationError";
    this.code = code;
    this.reason = details.reason;
    this.field = details.field;
    this.itemId = details.itemId;
    this.prohibitedClass = details.prohibitedClass;
    this.section = details.section;
  }
}

/** `evaluation.v1` command envelope: closed shape, no unknown fields. */
export type EvaluationCommand = {
  readonly schema_version: typeof EVALUATION_SCHEMA_VERSION;
  readonly sessionId: string;
  readonly capability: string;
  readonly kind: EvaluationKind;
};

/** Authoritative session view consumed for authorization and response counts. */
export type EvaluationSessionSnapshot = {
  readonly sessionId: string;
  readonly phase: Phase;
  readonly settlementState: SettlementState;
  readonly retryCount: number;
  readonly expiresAt: string;
};

/** Authoritative session-snapshot accessor seam. */
export type SessionSnapshotAccessor = (
  sessionId: string,
) =>
  | EvaluationSessionSnapshot
  | null
  | Promise<EvaluationSessionSnapshot | null>;

/** Capability-chain successor verification seam. */
export type VerifyCurrentSuccessor = (
  sessionId: string,
  capability: string,
) => boolean | Promise<boolean>;

/** Provider-transport generation input; never carries capability material. */
export type GeneratorInput = {
  readonly schema_version: typeof EVALUATION_SCHEMA_VERSION;
  readonly sessionId: string;
  readonly kind: EvaluationKind;
  readonly retryCount: number;
  readonly expiresAt: string;
  readonly evidence: readonly EvidenceRecord[];
};

/** Provider-transport generation seam (`GeneratorInput` -> `GeneratorOutput`). */
export type EvaluationGenerator = (
  input: GeneratorInput,
) => GeneratorOutput | Promise<GeneratorOutput>;

/** Evidence fixture view consumed by the C12 predicate and report builder. */
export type EvaluationEvidenceSession = EvidenceSessionFixture & {
  readonly optionalSources?: OptionalSourceSnapshot;
};

/** Attempt record handed to an exposed attempt-persistence API (no payloads). */
export type EvaluationAttemptRecord = {
  readonly sessionId: string;
  readonly kind: EvaluationKind;
  readonly outcome: EvaluationOutcome;
  readonly retryCount: number;
  readonly retryAllowed: boolean;
  readonly reportId?: string;
};

/** Optional attempt-persistence API, called only when exposed by dependencies. */
export type AttemptPersistence = (attempt: EvaluationAttemptRecord) => void;

/** Injected evaluation seams and observability dependencies. */
export type EvaluationDependencies = {
  readonly getSessionSnapshot: SessionSnapshotAccessor;
  readonly verifyCurrentSuccessor: VerifyCurrentSuccessor;
  readonly evidenceSession: EvaluationEvidenceSession;
  readonly evidenceRecords: readonly unknown[];
  readonly generate: EvaluationGenerator;
  readonly now: () => string;
  readonly newId: () => string;
  readonly logger: Logger;
  readonly metrics: MetricsRegistry;
  readonly persistAttempt?: AttemptPersistence;
  readonly generationTimeoutMs?: number;
};

/**
 * Typed evaluation response union. Every variant carries the authoritative
 * `retryCount` (within `0..2`) and `retryAllowed` for the session lifecycle
 * caller to persist; `report` exists only on the `report_ready` variant and
 * no partial report is ever returned.
 */
export type EvaluationResponse =
  | {
      readonly outcome: "report_ready";
      readonly report: Report;
      readonly retryCount: number;
      readonly retryAllowed: boolean;
    }
  | {
      readonly outcome: "rejected";
      readonly error: EvaluationError;
      readonly retryCount: number;
      readonly retryAllowed: boolean;
    }
  | {
      readonly outcome: "evaluation_failed";
      readonly error: EvaluationError;
      readonly retryCount: number;
      readonly retryAllowed: boolean;
    };

type UnknownRecord = Record<string, unknown>;

type ResolvedDependencies = {
  readonly getSessionSnapshot: SessionSnapshotAccessor;
  readonly verifyCurrentSuccessor: VerifyCurrentSuccessor;
  readonly evidenceSession: unknown;
  readonly evidenceRecords: unknown;
  readonly generate: EvaluationGenerator;
  readonly now: () => string;
  readonly newId: () => string;
  readonly logger: Logger;
  readonly metrics: MetricsRegistry;
  readonly persistAttempt?: AttemptPersistence;
  readonly generationTimeoutMs: number;
};

const EVALUATION_KINDS: ReadonlySet<string> = new Set<string>([
  "initial",
  "retry",
] satisfies readonly EvaluationKind[]);

const PHASE_VALUES: ReadonlySet<string> = new Set<string>([
  "admitted",
  "active",
  "ending",
  "settling",
  "settled",
  "released",
  "unsettled",
  "evaluating",
  "evaluation_failed",
  "report_ready",
  "expired",
  "lost",
] satisfies readonly Phase[]);

const SETTLEMENT_STATE_VALUES: ReadonlySet<string> = new Set<string>([
  "none",
  "pending",
  "settled",
  "released",
  "blocked_unsettled",
] satisfies readonly SettlementState[]);

const COMMAND_KEYS: ReadonlySet<string> = new Set<string>([
  "schema_version",
  "sessionId",
  "capability",
  "kind",
]);

const EVALUATION_RETRY_METRIC_ALLOWED = "allowed" as const;
const EVALUATION_RETRY_METRIC_EXHAUSTED = "exhausted" as const;
const EVALUATION_RETRY_METRIC_FAILED = "failed" as const;

function isPlainRecord(value: unknown): value is UnknownRecord {
  if (typeof value !== "object" || value === null || Array.isArray(value)) {
    return false;
  }
  try {
    const prototype = Object.getPrototypeOf(value);
    return prototype === Object.prototype || prototype === null;
  } catch {
    return false;
  }
}

function isNonEmptyString(value: unknown): value is string {
  return typeof value === "string" && value.trim().length > 0;
}

function isSessionId(value: unknown): value is string {
  return isNonEmptyString(value) && value === value.trim();
}

function readProperty(value: unknown, key: string): unknown {
  if (
    (typeof value !== "object" || value === null) &&
    typeof value !== "function"
  ) {
    return undefined;
  }
  try {
    return (value as Record<string, unknown>)[key];
  } catch {
    return undefined;
  }
}

/**
 * Copy own data properties (string and symbol) without invoking accessors.
 * Returns null for non-plain objects or any accessor property so untrusted
 * command, snapshot, and generator shapes fail closed.
 */
function copyOwnDataProperties(value: unknown): UnknownRecord | null {
  if (!isPlainRecord(value)) return null;
  try {
    const copy: UnknownRecord = {};
    for (const key of Reflect.ownKeys(value)) {
      const descriptor = Object.getOwnPropertyDescriptor(value, key);
      if (descriptor === undefined || !("value" in descriptor)) return null;
      Reflect.set(copy, key, descriptor.value);
    }
    return copy;
  } catch {
    return null;
  }
}

function readStrictDataRecord(
  value: unknown,
  allowedKeys: ReadonlySet<string>,
): UnknownRecord | null {
  if (!isPlainRecord(value)) return null;
  try {
    const ownKeys = Reflect.ownKeys(value);
    if (ownKeys.length !== allowedKeys.size) return null;
    const fields: UnknownRecord = {};
    for (const key of ownKeys) {
      if (typeof key !== "string" || !allowedKeys.has(key)) return null;
      const descriptor = Object.getOwnPropertyDescriptor(value, key);
      if (descriptor === undefined || !("value" in descriptor)) return null;
      fields[key] = descriptor.value;
    }
    return fields;
  } catch {
    return null;
  }
}

function readEvaluationCommand(value: unknown): EvaluationCommand | null {
  const fields = readStrictDataRecord(value, COMMAND_KEYS);
  if (fields === null) return null;
  const schemaVersion = fields.schema_version;
  if (schemaVersion !== EVALUATION_SCHEMA_VERSION) return null;
  const sessionId = fields.sessionId;
  if (!isSessionId(sessionId)) return null;
  const capability = fields.capability;
  if (typeof capability !== "string" || capability.length === 0) return null;
  const kind = fields.kind;
  if (typeof kind !== "string" || !EVALUATION_KINDS.has(kind)) return null;
  return {
    schema_version: schemaVersion,
    sessionId,
    capability,
    kind: kind as EvaluationKind,
  };
}

function readSessionSnapshot(
  value: unknown,
): EvaluationSessionSnapshot | null {
  if (!isPlainRecord(value)) return null;
  const fields = copyOwnDataProperties(value);
  if (fields === null) return null;
  const sessionId = fields.sessionId;
  if (!isSessionId(sessionId)) return null;
  const phase = fields.phase;
  if (typeof phase !== "string" || !PHASE_VALUES.has(phase)) return null;
  const settlementState = fields.settlementState;
  if (
    typeof settlementState !== "string" ||
    !SETTLEMENT_STATE_VALUES.has(settlementState)
  ) {
    return null;
  }
  const retryCount = fields.retryCount;
  if (
    typeof retryCount !== "number" ||
    !Number.isSafeInteger(retryCount) ||
    retryCount < 0
  ) {
    return null;
  }
  const expiresAt = fields.expiresAt;
  if (
    typeof expiresAt !== "string" ||
    parseSessionInstantMs(expiresAt) === null
  ) {
    return null;
  }
  return {
    sessionId,
    phase: phase as Phase,
    settlementState: settlementState as SettlementState,
    retryCount,
    expiresAt,
  };
}

function readDependencies(value: unknown): ResolvedDependencies | null {
  if (typeof value !== "object" || value === null || Array.isArray(value)) {
    return null;
  }
  const getSessionSnapshot = readProperty(value, "getSessionSnapshot");
  if (typeof getSessionSnapshot !== "function") return null;
  const verifyCurrentSuccessor = readProperty(value, "verifyCurrentSuccessor");
  if (typeof verifyCurrentSuccessor !== "function") return null;
  const generate = readProperty(value, "generate");
  if (typeof generate !== "function") return null;
  const now = readProperty(value, "now");
  if (typeof now !== "function") return null;
  const newId = readProperty(value, "newId");
  if (typeof newId !== "function") return null;
  const logger = readProperty(value, "logger");
  if (typeof readProperty(logger, "log") !== "function") return null;
  const metrics = readProperty(value, "metrics");
  if (typeof readProperty(metrics, "increment") !== "function") return null;
  const persistAttempt = readProperty(value, "persistAttempt");
  if (persistAttempt !== undefined && typeof persistAttempt !== "function") {
    return null;
  }

  let generationTimeoutMs = DEFAULT_GENERATION_TIMEOUT_MS;
  const timeoutValue = readProperty(value, "generationTimeoutMs");
  if (timeoutValue !== undefined) {
    if (
      typeof timeoutValue !== "number" ||
      !Number.isInteger(timeoutValue) ||
      timeoutValue <= 0
    ) {
      return null;
    }
    generationTimeoutMs = timeoutValue;
  }

  return {
    getSessionSnapshot: getSessionSnapshot as SessionSnapshotAccessor,
    verifyCurrentSuccessor: verifyCurrentSuccessor as VerifyCurrentSuccessor,
    evidenceSession: readProperty(value, "evidenceSession"),
    evidenceRecords: readProperty(value, "evidenceRecords"),
    generate: generate as EvaluationGenerator,
    now: now as () => string,
    newId: newId as () => string,
    logger: logger as Logger,
    metrics: metrics as MetricsRegistry,
    ...(persistAttempt === undefined
      ? {}
      : { persistAttempt: persistAttempt as AttemptPersistence }),
    generationTimeoutMs,
  };
}

type ParsedEvidenceSession = {
  readonly fixture: EvidenceSessionFixture;
  readonly optionalSources?: OptionalSourceSnapshot;
};

function readEvidenceSession(
  value: unknown,
  expectedSessionId: string,
): ParsedEvidenceSession | null {
  if (!isPlainRecord(value)) return null;
  const fields = copyOwnDataProperties(value);
  if (fields === null) return null;
  const sessionId = fields.sessionId;
  if (!isSessionId(sessionId) || sessionId !== expectedSessionId) return null;
  const { statements, events, sourceAuthorizations, transmissionProofs } =
    fields;
  if (
    !Array.isArray(statements) ||
    !Array.isArray(events) ||
    !Array.isArray(sourceAuthorizations) ||
    !Array.isArray(transmissionProofs)
  ) {
    return null;
  }
  const fixture: EvidenceSessionFixture = {
    sessionId,
    statements: statements as EvidenceSessionFixture["statements"],
    events: events as EvidenceSessionFixture["events"],
    sourceAuthorizations:
      sourceAuthorizations as EvidenceSessionFixture["sourceAuthorizations"],
    transmissionProofs:
      transmissionProofs as EvidenceSessionFixture["transmissionProofs"],
  };
  const optionalSources = fields.optionalSources;
  if (optionalSources === undefined) return { fixture };
  return {
    fixture,
    optionalSources: optionalSources as OptionalSourceSnapshot,
  };
}

/**
 * Settlement/phase prerequisite. An initial evaluation requires a trusted
 * settlement (`settled` + `settled`) or explicit release (`released` +
 * `released`); a retry is legal only from `evaluation_failed` while the same
 * trusted settlement state remains in force.
 */
function meetsSettlementPrerequisite(
  snapshot: EvaluationSessionSnapshot,
  kind: EvaluationKind,
): boolean {
  if (kind === "initial") {
    return (
      (snapshot.phase === "settled" &&
        snapshot.settlementState === "settled") ||
      (snapshot.phase === "released" &&
        snapshot.settlementState === "released")
    );
  }
  return (
    snapshot.phase === "evaluation_failed" &&
    (snapshot.settlementState === "settled" ||
      snapshot.settlementState === "released")
  );
}

function readClockInstant(now: () => string): string | null {
  let value: unknown;
  try {
    value = now();
  } catch {
    return null;
  }
  return typeof value === "string" && parseSessionInstantMs(value) !== null
    ? value
    : null;
}

async function verifySuccessor(
  verify: VerifyCurrentSuccessor,
  sessionId: string,
  capability: string,
): Promise<boolean> {
  try {
    const result = await verify(sessionId, capability);
    return result === true;
  } catch {
    return false;
  }
}

type GeneratorOutcome =
  | { readonly ok: true; readonly output: unknown }
  | { readonly ok: false };

/**
 * Invoke the provider-transport generator exactly once with a bounded
 * deadline. Synchronous throws, promise rejections, and timeout all collapse
 * to `{ ok: false }`; a late rejection is always observed so it can never
 * surface as an unhandled rejection.
 */
async function invokeGenerator(
  generate: EvaluationGenerator,
  input: GeneratorInput,
  timeoutMs: number,
): Promise<GeneratorOutcome> {
  let timer: ReturnType<typeof setTimeout> | undefined;
  try {
    const generation = Promise.resolve().then(() => generate(input));
    const settled = generation.then(
      (output): GeneratorOutcome => ({ ok: true, output }),
      (): GeneratorOutcome => ({ ok: false }),
    );
    const timeout = new Promise<GeneratorOutcome>((resolve) => {
      timer = setTimeout(() => resolve({ ok: false }), timeoutMs);
    });
    return await Promise.race([settled, timeout]);
  } catch {
    return { ok: false };
  } finally {
    if (timer !== undefined) clearTimeout(timer);
  }
}

function nextRetryCountFor(retryCount: number): number {
  return Math.min(retryCount + 1, MAX_EVALUATION_RETRIES);
}

function boundRetryCount(value: number): number {
  if (!Number.isFinite(value)) return 0;
  if (value < 0) return 0;
  if (value > MAX_EVALUATION_RETRIES) return MAX_EVALUATION_RETRIES;
  return Math.trunc(value);
}

function isGeneratorOutputBuilderError(error: ReportValidationError): boolean {
  if (error.code === "MALFORMED_INPUT") {
    return (
      error.field === "generatorOutput" ||
      error.field.startsWith("generatorOutput.")
    );
  }
  if (error.code === "REPORT_SESSION_MISMATCH") {
    return error.field === "generatorOutput.sessionId";
  }
  return false;
}

/**
 * Convert a report-builder rejection into a typed evaluation error with the
 * builder code forwarded verbatim. Matched prohibited report text (`hits`) is
 * deliberately dropped here and never carried into the response.
 */
function toEvaluationErrorFromBuilder(
  error: ReportValidationError,
): EvaluationError {
  switch (error.code) {
    case "EVIDENCE_INVALID":
      return new EvaluationError("EVIDENCE_INVALID", { reason: error.reason });
    case "MALFORMED_INPUT":
      return new EvaluationError("MALFORMED_INPUT", { field: error.field });
    case "REPORT_ITEM_INVALID_KIND":
      return new EvaluationError("REPORT_ITEM_INVALID_KIND", {
        itemId: error.itemId,
        field: error.field,
      });
    case "REPORT_ITEM_UNGROUNDED":
      return new EvaluationError("REPORT_ITEM_UNGROUNDED", {
        itemId: error.itemId,
        field: error.field,
      });
    case "REPORT_PROHIBITED_CONTENT":
      return new EvaluationError("REPORT_PROHIBITED_CONTENT", {
        prohibitedClass: error.class,
        field: error.field,
        ...(error.itemId === undefined ? {} : { itemId: error.itemId }),
      });
    case "REPORT_INCOMPLETE":
      return new EvaluationError("REPORT_INCOMPLETE", {
        section: error.section,
        field: error.field,
      });
    case "REPORT_EXPIRY_INVALID":
      return new EvaluationError("REPORT_EXPIRY_INVALID", {
        field: error.field,
      });
    case "REPORT_SESSION_MISMATCH":
      return new EvaluationError("REPORT_SESSION_MISMATCH", {
        field: error.field,
      });
  }
  return new EvaluationError("MALFORMED_INPUT", { field: "report" });
}

function rejectedResponse(
  error: EvaluationError,
  retryCount: number,
  retryAllowed: boolean,
): EvaluationResponse {
  return {
    outcome: "rejected",
    error,
    retryCount: boundRetryCount(retryCount),
    retryAllowed,
  };
}

function evaluationFailedResponse(
  error: EvaluationError,
  retryCount: number,
  retryAllowed: boolean,
): EvaluationResponse {
  return {
    outcome: "evaluation_failed",
    error,
    retryCount: boundRetryCount(retryCount),
    retryAllowed,
  };
}

function recordEvaluationRetry(metrics: MetricsRegistry, result: string): void {
  try {
    metrics.increment("evaluation_retries_total", { result });
  } catch {
    // Observability failures never disrupt evaluation flows.
  }
}

function recordInvalidEvidence(
  metrics: MetricsRegistry,
  reason: EvidenceInvalidReason,
): void {
  try {
    metrics.increment("invalid_evidence_total", { reason });
  } catch {
    // Observability failures never disrupt evaluation flows.
  }
}

function recordRedactionRejection(metrics: MetricsRegistry): void {
  try {
    metrics.increment("redaction_rejections_total");
  } catch {
    // Observability failures never disrupt evaluation flows.
  }
}

type LogContext = {
  readonly sessionId?: string;
  readonly phase?: Phase;
  readonly settlementState?: SettlementState;
};

/**
 * Emit one allowlisted structured-log event. Only the closed allowlisted
 * fields below are ever populated: no report text, evidence text, capability
 * value or hash, cookie, or payload field can enter a log event.
 */
function emitLog(
  logger: Logger,
  context: LogContext,
  response: EvaluationResponse,
): void {
  const errorCode =
    response.outcome === "report_ready" ? undefined : response.error.code;
  const event: AllowlistedLogEventInput = {
    event_name: EVALUATION_LOG_EVENT_NAME,
    outcome: response.outcome,
    retry_count: response.retryCount,
    ...(context.sessionId === undefined
      ? {}
      : { session_correlation_id: context.sessionId }),
    ...(context.phase === undefined ? {} : { phase: context.phase }),
    ...(context.settlementState === undefined
      ? {}
      : { settlement_state: context.settlementState }),
    ...(errorCode === undefined
      ? {}
      : { redacted_failure_class: errorCode }),
  };
  try {
    logger.log(event);
  } catch {
    // Observability failures never disrupt evaluation flows.
  }
}

function attemptRecordFor(
  sessionId: string,
  kind: EvaluationKind,
  response: EvaluationResponse,
): EvaluationAttemptRecord {
  return {
    sessionId,
    kind,
    outcome: response.outcome,
    retryCount: response.retryCount,
    retryAllowed: response.retryAllowed,
    ...(response.outcome === "report_ready"
      ? { reportId: response.report.reportId }
      : {}),
  };
}

/**
 * Call the optional attempt-persistence API only when the injected
 * dependencies expose one. A throwing persistence API fails closed so the
 * engine never returns `report_ready` without a persisted attempt.
 */
function finalizeAttempt(
  dependencies: ResolvedDependencies,
  attempt: EvaluationAttemptRecord,
  response: EvaluationResponse,
): EvaluationResponse {
  if (typeof dependencies.persistAttempt !== "function") return response;
  try {
    dependencies.persistAttempt(Object.freeze({ ...attempt }));
    return response;
  } catch {
    return rejectedResponse(
      new EvaluationError("MALFORMED_INPUT", { field: "persistAttempt" }),
      attempt.retryCount,
      false,
    );
  }
}

/**
 * Request one evaluation: authorize the session and current successor, enforce
 * the retry cap, validate same-session evidence, invoke the generation seam
 * once, and compose/validate the report. Returns a typed `EvaluationResponse`
 * and never throws for malformed commands, snapshots, evidence, generator
 * output, or observability failures.
 */
export async function requestEvaluation(
  command: EvaluationCommand,
  dependencies: EvaluationDependencies,
): Promise<EvaluationResponse> {
  const deps = readDependencies(dependencies);
  if (deps === null) {
    return rejectedResponse(
      new EvaluationError("MALFORMED_INPUT", { field: "dependencies" }),
      0,
      false,
    );
  }

  const parsedCommand = readEvaluationCommand(command);
  if (parsedCommand === null) {
    const response = rejectedResponse(
      new EvaluationError("MALFORMED_INPUT", { field: "command" }),
      0,
      false,
    );
    emitLog(deps.logger, {}, response);
    return response;
  }

  let snapshotValue: unknown;
  try {
    snapshotValue = await deps.getSessionSnapshot(parsedCommand.sessionId);
  } catch {
    snapshotValue = null;
  }

  if (snapshotValue === null || snapshotValue === undefined) {
    const response = rejectedResponse(
      new EvaluationError("EVALUATION_PREREQ_UNSETTLED"),
      0,
      false,
    );
    emitLog(deps.logger, { sessionId: parsedCommand.sessionId }, response);
    return response;
  }

  const snapshot = readSessionSnapshot(snapshotValue);
  if (snapshot === null || snapshot.sessionId !== parsedCommand.sessionId) {
    const response = rejectedResponse(
      new EvaluationError("MALFORMED_INPUT", { field: "sessionSnapshot" }),
      0,
      false,
    );
    emitLog(deps.logger, { sessionId: parsedCommand.sessionId }, response);
    return response;
  }

  const logContext: LogContext = {
    sessionId: snapshot.sessionId,
    phase: snapshot.phase,
    settlementState: snapshot.settlementState,
  };

  // The response/report retry count is always bounded to 0..2, even if an
  // authoritative record somehow carries a larger value.
  const retryCount = boundRetryCount(snapshot.retryCount);

  // 1. Settlement/phase prerequisite — checked before successor and retry.
  if (!meetsSettlementPrerequisite(snapshot, parsedCommand.kind)) {
    const response = rejectedResponse(
      new EvaluationError("EVALUATION_PREREQ_UNSETTLED"),
      retryCount,
      false,
    );
    emitLog(deps.logger, logContext, response);
    return response;
  }

  // 2. Injected clock and session-expiry floor before any provider work.
  const nowIso = readClockInstant(deps.now);
  if (nowIso === null) {
    const response = rejectedResponse(
      new EvaluationError("MALFORMED_INPUT", { field: "now" }),
      retryCount,
      false,
    );
    emitLog(deps.logger, logContext, response);
    return response;
  }
  const nowMs = parseSessionInstantMs(nowIso);
  const sessionExpiresAtMs = parseSessionInstantMs(snapshot.expiresAt);
  if (nowMs === null || sessionExpiresAtMs === null) {
    const response = rejectedResponse(
      new EvaluationError("MALFORMED_INPUT", { field: "session.expiresAt" }),
      retryCount,
      false,
    );
    emitLog(deps.logger, logContext, response);
    return response;
  }
  if (nowMs >= sessionExpiresAtMs) {
    const response = rejectedResponse(
      new EvaluationError("REPORT_EXPIRY_INVALID", {
        field: "session.expiresAt",
      }),
      retryCount,
      false,
    );
    emitLog(deps.logger, logContext, response);
    return response;
  }

  // 3. Successor capability verification. The submitted capability goes only
  // to the verifier seam; it never enters state, logs, or the response.
  const successorValid = await verifySuccessor(
    deps.verifyCurrentSuccessor,
    snapshot.sessionId,
    parsedCommand.capability,
  );
  if (!successorValid) {
    const response = rejectedResponse(
      new EvaluationError("EVALUATION_SUCCESSION_REQUIRED"),
      retryCount,
      false,
    );
    emitLog(deps.logger, logContext, response);
    return response;
  }

  // 4. Retry cap: a retry with retryCount >= 2 is rejected before any
  // evidence/generation/persistence work and mutates nothing.
  if (parsedCommand.kind === "retry") {
    if (retryCount >= MAX_EVALUATION_RETRIES) {
      recordEvaluationRetry(deps.metrics, EVALUATION_RETRY_METRIC_EXHAUSTED);
      const response = rejectedResponse(
        new EvaluationError("EVALUATION_RETRY_EXHAUSTED"),
        retryCount,
        false,
      );
      emitLog(deps.logger, logContext, response);
      return response;
    }
    recordEvaluationRetry(deps.metrics, EVALUATION_RETRY_METRIC_ALLOWED);
  }

  // 5. Same-session evidence validity before generation.
  const parsedEvidenceSession = readEvidenceSession(
    deps.evidenceSession,
    snapshot.sessionId,
  );
  if (parsedEvidenceSession === null) {
    const response = rejectedResponse(
      new EvaluationError("MALFORMED_INPUT", { field: "evidenceSession" }),
      retryCount,
      false,
    );
    emitLog(deps.logger, logContext, response);
    return response;
  }
  if (!Array.isArray(deps.evidenceRecords)) {
    const response = rejectedResponse(
      new EvaluationError("MALFORMED_INPUT", { field: "evidenceRecords" }),
      retryCount,
      false,
    );
    emitLog(deps.logger, logContext, response);
    return response;
  }

  const validatedEvidence: EvidenceRecord[] = [];
  for (const record of deps.evidenceRecords) {
    let invalidReason: EvidenceInvalidReason | null = null;
    try {
      const result = validateEvidence(
        record,
        parsedEvidenceSession.fixture,
        nowIso,
      );
      if (result.ok) {
        validatedEvidence.push(result.value);
        continue;
      }
      invalidReason = result.error.reason;
    } catch {
      // A hostile or broken record object is invalid evidence, never a crash.
      invalidReason = "malformed";
    }
    recordInvalidEvidence(deps.metrics, invalidReason);
    const response = rejectedResponse(
      new EvaluationError("EVIDENCE_INVALID", { reason: invalidReason }),
      retryCount,
      false,
    );
    emitLog(deps.logger, logContext, response);
    return response;
  }

  // 6. Single bounded generator invocation (no internal retry loop).
  const generatorInput: GeneratorInput = {
    schema_version: EVALUATION_SCHEMA_VERSION,
    sessionId: snapshot.sessionId,
    kind: parsedCommand.kind,
    retryCount,
    expiresAt: snapshot.expiresAt,
    evidence: Object.freeze([...validatedEvidence]),
  };

  const generation = await invokeGenerator(
    deps.generate,
    generatorInput,
    deps.generationTimeoutMs,
  );

  const generationFailed = (): EvaluationResponse => {
    const nextRetryCount = nextRetryCountFor(retryCount);
    const retryAllowed = nextRetryCount < MAX_EVALUATION_RETRIES;
    recordEvaluationRetry(deps.metrics, EVALUATION_RETRY_METRIC_FAILED);
    const draft = evaluationFailedResponse(
      new EvaluationError("EVALUATION_GENERATION_FAILED"),
      nextRetryCount,
      retryAllowed,
    );
    const response = finalizeAttempt(
      deps,
      attemptRecordFor(snapshot.sessionId, parsedCommand.kind, draft),
      draft,
    );
    emitLog(deps.logger, logContext, response);
    return response;
  };

  if (!generation.ok) return generationFailed();

  const copiedOutput = copyOwnDataProperties(generation.output);
  if (copiedOutput === null) return generationFailed();
  // `retryCount` is owned by the authoritative session snapshot, never the
  // generator; overriding prevents a forged retry count from entering a report.
  Reflect.set(copiedOutput, "retryCount", retryCount);

  const evidenceById = new Map<string, EvidenceRecord>();
  for (const record of validatedEvidence) {
    if (!evidenceById.has(record.evidenceId)) {
      evidenceById.set(record.evidenceId, record);
    }
  }

  const reportSession: ReportSessionSnapshot = {
    sessionId: snapshot.sessionId,
    expiresAt: snapshot.expiresAt,
    statements: parsedEvidenceSession.fixture.statements,
    events: parsedEvidenceSession.fixture.events,
    sourceAuthorizations:
      parsedEvidenceSession.fixture.sourceAuthorizations,
    transmissionProofs:
      parsedEvidenceSession.fixture.transmissionProofs,
    ...(parsedEvidenceSession.optionalSources === undefined
      ? {}
      : { optionalSources: parsedEvidenceSession.optionalSources }),
  };

  let built: ReturnType<typeof buildReport> | null = null;
  try {
    built = buildReport(copiedOutput, {
      session: reportSession,
      resolveEvidence: (evidenceId) => evidenceById.get(evidenceId),
      now: () => nowIso,
      newId: deps.newId,
    });
  } catch {
    built = null;
  }
  if (built === null) return generationFailed();

  if (!built.ok) {
    if (isGeneratorOutputBuilderError(built.error)) return generationFailed();
    if (built.error.code === "REPORT_PROHIBITED_CONTENT") {
      recordRedactionRejection(deps.metrics);
    }
    const draft = rejectedResponse(
      toEvaluationErrorFromBuilder(built.error),
      retryCount,
      false,
    );
    const response = finalizeAttempt(
      deps,
      attemptRecordFor(snapshot.sessionId, parsedCommand.kind, draft),
      draft,
    );
    emitLog(deps.logger, logContext, response);
    return response;
  }

  // 7. report_ready only after authorization, evidence, and report validation.
  const draft: EvaluationResponse = {
    outcome: "report_ready",
    report: built.value,
    retryCount,
    retryAllowed: false,
  };
  const response = finalizeAttempt(
    deps,
    attemptRecordFor(snapshot.sessionId, parsedCommand.kind, draft),
    draft,
  );
  emitLog(deps.logger, logContext, response);
  return response;
}
