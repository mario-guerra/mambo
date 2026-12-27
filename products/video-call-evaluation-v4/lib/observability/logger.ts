/**
 * Allowlist structured logger — component C11 (MAMBO-4752-12-F2/F3).
 *
 * VERIFIED-FACTS (read directly from the pinned-base tree before this module
 * was written; every citation is `path:line` in this repository):
 *
 * 1. Shared log vocabulary:
 *    - `products/video-call-evaluation-v4/lib/contracts/index.ts:305-319`
 *      declares the closed `AllowlistedLogField` union with exactly the
 *      fourteen permitted structured-log fields.
 *    - `products/video-call-evaluation-v4/lib/contracts/index.ts:321-336`
 *      declares `AllowlistedLogEvent` over those fields, and `:103-141`
 *      declare the shared value-domain enums `Phase`, `SettlementState`, and
 *      `SourceState`; `:22` declares `ReadinessState`. No event-name enum is
 *      exported by the workspace contracts, so `event_name` is validated as a
 *      non-empty string.
 *    - `docs/tickets/01a2a98d-6aac-7612-868b-8798da0bc650/spec.md:524-542`
 *      fixes the exact fourteen permitted fields, the prohibited-field list,
 *      the drop-plus-metric behavior, and `redaction_rejections_total`.
 * 2. Shared metric vocabulary:
 *    - `products/video-call-evaluation-v4/lib/contracts/index.ts:279-292`
 *      declares the closed `MetricName` union, including
 *      `redaction_rejections_total` (`:291`), and `:296-303` declares the
 *      allowlisted metric labels; the spec table (`spec.md:541`) fixes
 *      `redaction_rejections_total` as an unlabeled counter.
 *    - `products/video-call-evaluation-v4/lib/observability/metrics.ts:176-192`
 *      exposes `MetricsRegistry.increment`; this module consumes only that
 *      operation and only for `redaction_rejections_total`.
 * 3. Registered product checks:
 *    - `config/test-commands.v2.toml:114-128` registers install, build, test,
 *      and lint for `products/video-call-evaluation-v4`.
 *    - `products/video-call-evaluation-v4/package.json:13-14` maps
 *      `test = vitest run` and `lint = eslint . --max-warnings=0 && tsc --noEmit`.
 *    - `products/video-call-evaluation-v4/vitest.config.ts:24-29` already
 *      collects `lib/**\/*.test.{ts,tsx}`.
 * 4. Lock status:
 *    - `.lockedfiles:5-18` protects no path under
 *      `products/video-call-evaluation-v4/lib/observability/`. No locked file
 *      is created, modified, or deleted by this ticket.
 *
 * Design: a fail-closed, field-by-field allowlist guard. An event is emitted
 * only when it is a plain object whose own keys (string and symbol,
 * enumerable or not) are all on the exact fourteen-field allowlist, whose
 * every own property is a data property with a valid value, and for which the
 * injected clock produces a valid server timestamp. Any rejection drops the
 * entire event before the sink, increments `redaction_rejections_total`
 * exactly once, never serializes or logs the rejected payload, and never
 * throws. Accepted records are fresh plain copies containing only validated
 * allowlisted fields with `server_timestamp` supplied by the injected clock.
 * Sink and metric exceptions are contained so observability failures never
 * disrupt product flows. All state is process-local; there is no filesystem
 * persistence, no network client, no external telemetry vendor, and no
 * console output.
 *
 * F3 composition: `createInMemoryLogSink` provides a bounded in-process ring
 * sink that exposes retained validated records for inspection, and
 * `createObservability` wires one logger, metrics registry, and sink together.
 * The dependency direction is one-way: this module imports `metrics.ts`, and
 * `metrics.ts` never imports this module.
 */

import type {
  AllowlistedLogEvent,
  AllowlistedLogField,
  MetricName,
  Phase,
  ReadinessState,
  SettlementState,
  SourceState,
} from "../contracts";
import { createMetricsRegistry } from "./metrics";
import type { MetricsRegistry } from "./metrics";

/**
 * The exact fourteen permitted structured-log fields, in the shared contract
 * order (`lib/contracts/index.ts:305-319`). Any own key outside this list —
 * prohibited, unknown, or symbol — drops the whole event.
 */
export const ALLOWLISTED_LOG_FIELDS = Object.freeze([
  "event_name",
  "session_correlation_id",
  "server_timestamp",
  "phase",
  "readiness_state",
  "source_state",
  "limit_state",
  "reservation_state",
  "settlement_state",
  "outcome",
  "tariff_id",
  "latency_bucket",
  "retry_count",
  "redacted_failure_class",
] as const satisfies readonly AllowlistedLogField[]);

const ALLOWLISTED_FIELD_SET: ReadonlySet<string> = new Set<string>(
  ALLOWLISTED_LOG_FIELDS,
);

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

const READINESS_STATE_VALUES: ReadonlySet<string> = new Set<string>([
  "supported",
  "blocked",
] satisfies readonly ReadinessState[]);

const SOURCE_STATE_VALUES: ReadonlySet<string> = new Set<string>([
  "not_requested",
  "requesting",
  "active",
  "denied",
  "ended",
  "unavailable",
  "blocked",
] satisfies readonly SourceState[]);

const SETTLEMENT_STATE_VALUES: ReadonlySet<string> = new Set<string>([
  "none",
  "pending",
  "settled",
  "released",
  "blocked_unsettled",
] satisfies readonly SettlementState[]);

const ENUM_VALUE_DOMAINS: Partial<
  Record<AllowlistedLogField, ReadonlySet<string>>
> = {
  phase: PHASE_VALUES,
  readiness_state: READINESS_STATE_VALUES,
  source_state: SOURCE_STATE_VALUES,
  settlement_state: SETTLEMENT_STATE_VALUES,
};

/** Server timestamps follow the repository's strict ISO-8601 UTC convention. */
const ISO_INSTANT_PATTERN =
  /^(\d{4})-(\d{2})-(\d{2})T(\d{2}):(\d{2}):(\d{2})(?:\.(\d{1,3}))?Z$/;

/**
 * Validated structured-log record. Contains only the fourteen allowlisted
 * fields; `server_timestamp` is always present and supplied by the logger's
 * clock, and every other field is present only when validated at the input.
 */
export type AllowlistedLogRecord = Readonly<AllowlistedLogEvent>;

/**
 * Accepted input shape: the shared `AllowlistedLogEvent` minus the required
 * `server_timestamp`. Callers may omit `server_timestamp` because the logger
 * always supplies it from its clock; if supplied anyway it is validated and
 * then replaced by the clock instant.
 */
export type AllowlistedLogEventInput = Omit<
  AllowlistedLogEvent,
  "server_timestamp"
> & {
  readonly server_timestamp?: string;
};

/**
 * Sink boundary. Receives only fresh, validated, allowlisted records; never
 * receives dropped events. Exceptions thrown by `write` are contained by the
 * logger.
 */
export type LogSink = {
  readonly write: (record: AllowlistedLogRecord) => void;
};

/** The single shared metric vocabulary name this logger may increment. */
const REDACTION_REJECTIONS_METRIC = "redaction_rejections_total" satisfies MetricName;

/** One-way metric dependency: only `redaction_rejections_total` is bumped. */
export type LoggerMetricIncrement = Pick<MetricsRegistry, "increment">;

export type CreateLoggerOptions = {
  readonly sink: LogSink;
  readonly metrics: LoggerMetricIncrement;
  /** Optional injected server clock returning a strict ISO-8601 UTC instant. */
  readonly now?: () => string;
};

/** Public allowlist logger contract. */
export type Logger = {
  log(event: AllowlistedLogEventInput): void;
};

type UnknownRecord = Record<string, unknown>;

function isPlainRecord(value: unknown): value is UnknownRecord {
  if (typeof value !== "object" || value === null || Array.isArray(value)) {
    return false;
  }
  const prototype = Object.getPrototypeOf(value);
  return prototype === Object.prototype || prototype === null;
}

function isNonEmptyString(value: unknown): value is string {
  return typeof value === "string" && value.trim().length > 0;
}

function isValidTimestamp(value: unknown): value is string {
  if (typeof value !== "string") {
    return false;
  }
  const match = ISO_INSTANT_PATTERN.exec(value);
  if (match === null) {
    return false;
  }
  const year = Number(match[1]);
  const month = Number(match[2]);
  const day = Number(match[3]);
  const hour = Number(match[4]);
  const minute = Number(match[5]);
  const second = Number(match[6]);
  const millis = match[7] === undefined ? 0 : Number(match[7].padEnd(3, "0"));
  if (year < 1000) {
    return false;
  }
  const ms = Date.UTC(year, month - 1, day, hour, minute, second, millis);
  if (!Number.isFinite(ms)) {
    return false;
  }
  const date = new Date(ms);
  return (
    date.getUTCFullYear() === year &&
    date.getUTCMonth() === month - 1 &&
    date.getUTCDate() === day &&
    date.getUTCHours() === hour &&
    date.getUTCMinutes() === minute &&
    date.getUTCSeconds() === second &&
    date.getUTCMilliseconds() === millis
  );
}

function isValidFieldValue(field: AllowlistedLogField, value: unknown): boolean {
  if (field === "retry_count") {
    return (
      typeof value === "number" &&
      Number.isSafeInteger(value) &&
      value >= 0
    );
  }
  if (field === "server_timestamp") {
    return isValidTimestamp(value);
  }
  const domain = ENUM_VALUE_DOMAINS[field];
  if (domain !== undefined) {
    return typeof value === "string" && domain.has(value);
  }
  return isNonEmptyString(value);
}

/**
 * Copy validated own data properties into a fresh object. Returns `null` on
 * any non-plain input, symbol key, non-allowlisted key, accessor property, or
 * invalid field value. The rejected payload is never read beyond its own
 * property descriptors and is never mutated, serialized, or logged.
 */
function readValidatedFields(event: unknown): UnknownRecord | null {
  if (!isPlainRecord(event)) {
    return null;
  }

  for (const key of Reflect.ownKeys(event)) {
    if (typeof key !== "string" || !ALLOWLISTED_FIELD_SET.has(key)) {
      return null;
    }
  }

  const fields: UnknownRecord = {};
  for (const field of ALLOWLISTED_LOG_FIELDS) {
    if (!Object.prototype.hasOwnProperty.call(event, field)) {
      continue;
    }
    const descriptor = Object.getOwnPropertyDescriptor(event, field);
    if (descriptor === undefined || !("value" in descriptor)) {
      return null;
    }
    const value: unknown = descriptor.value;
    if (!isValidFieldValue(field, value)) {
      return null;
    }
    fields[field] = value;
  }

  if (!Object.prototype.hasOwnProperty.call(fields, "event_name")) {
    return null;
  }
  return fields;
}

function buildRecord(
  fields: UnknownRecord,
  serverTimestamp: string,
): AllowlistedLogRecord {
  const record: UnknownRecord = {};
  for (const field of ALLOWLISTED_LOG_FIELDS) {
    if (field === "server_timestamp") {
      record[field] = serverTimestamp;
    } else if (Object.prototype.hasOwnProperty.call(fields, field)) {
      record[field] = fields[field];
    }
  }
  return record as AllowlistedLogRecord;
}

function assertLoggerOptions(
  value: unknown,
): asserts value is CreateLoggerOptions {
  if (typeof value !== "object" || value === null) {
    throw new TypeError("createLogger options must be an object");
  }
  const options = value as {
    sink?: unknown;
    metrics?: unknown;
    now?: unknown;
  };
  if (
    typeof options.sink !== "object" ||
    options.sink === null ||
    typeof (options.sink as { write?: unknown }).write !== "function"
  ) {
    throw new TypeError("createLogger option `sink` must expose write");
  }
  if (
    typeof options.metrics !== "object" ||
    options.metrics === null ||
    typeof (options.metrics as { increment?: unknown }).increment !==
      "function"
  ) {
    throw new TypeError("createLogger option `metrics` must expose increment");
  }
  if (options.now !== undefined && typeof options.now !== "function") {
    throw new TypeError("createLogger option `now` must be a function");
  }
}

/**
 * Create an allowlist logger over an injected sink, metric increment
 * dependency, and optional server clock.
 */
export function createLogger(options: CreateLoggerOptions): Logger {
  assertLoggerOptions(options);

  const { sink, metrics } = options;
  const now: () => string =
    options.now ?? (() => new Date().toISOString());

  function recordRedactionRejection(): void {
    try {
      metrics.increment(REDACTION_REJECTIONS_METRIC);
    } catch {
      // Observability failures never disrupt product flows.
    }
  }

  function emit(record: AllowlistedLogRecord): void {
    try {
      sink.write(record);
    } catch {
      // Observability failures never disrupt product flows.
    }
  }

  function readServerTimestamp(): string | null {
    try {
      const value: unknown = now();
      return isValidTimestamp(value) ? value : null;
    } catch {
      return null;
    }
  }

  function log(event: AllowlistedLogEventInput): void {
    let fields: UnknownRecord | null;
    try {
      fields = readValidatedFields(event);
    } catch {
      // A hostile or broken object (for example, a throwing proxy trap) is
      // treated exactly like any other rejected event.
      fields = null;
    }
    if (fields === null) {
      recordRedactionRejection();
      return;
    }
    const serverTimestamp = readServerTimestamp();
    if (serverTimestamp === null) {
      recordRedactionRejection();
      return;
    }
    emit(buildRecord(fields, serverTimestamp));
  }

  return { log };
}

/** Default ring capacity for `createInMemoryLogSink` when none is supplied. */
const DEFAULT_IN_MEMORY_LOG_SINK_CAPACITY = 128;

export type InMemoryLogSinkOptions = {
  /** Maximum number of records retained; oldest records are evicted first. */
  readonly capacity?: number;
};

/**
 * Bounded in-process ring sink. `write` stores a copy of the validated record
 * and evicts the oldest record once `capacity` is exceeded. `records` exposes
 * a fresh copy of the retained records in insertion order for inspection;
 * mutating the returned array or records never changes sink state.
 */
export type InMemoryLogSink = LogSink & {
  readonly capacity: number;
  readonly size: number;
  readonly records: readonly AllowlistedLogRecord[];
  clear(): void;
};

function resolveSinkCapacity(value: unknown): number {
  if (value === undefined) {
    return DEFAULT_IN_MEMORY_LOG_SINK_CAPACITY;
  }
  if (typeof value !== "number" || !Number.isSafeInteger(value)) {
    throw new TypeError(
      "createInMemoryLogSink option `capacity` must be a positive safe integer",
    );
  }
  if (value < 1) {
    throw new RangeError(
      "createInMemoryLogSink option `capacity` must be at least 1",
    );
  }
  return value;
}

/**
 * Create a bounded in-process ring sink over validated allowlist records.
 * The sink performs no I/O, no persistence, and no serialization; it stores
 * only shallow copies of the records it is given, in memory.
 */
export function createInMemoryLogSink(
  options?: InMemoryLogSinkOptions,
): InMemoryLogSink {
  if (
    options !== undefined &&
    (typeof options !== "object" || options === null || Array.isArray(options))
  ) {
    throw new TypeError("createInMemoryLogSink options must be an object");
  }
  const capacity = resolveSinkCapacity(options?.capacity);
  const stored: AllowlistedLogRecord[] = [];

  function write(record: AllowlistedLogRecord): void {
    stored.push({ ...record });
    if (stored.length > capacity) {
      stored.splice(0, stored.length - capacity);
    }
  }

  function snapshotRecords(): readonly AllowlistedLogRecord[] {
    return stored.map((record) => ({ ...record }));
  }

  function clear(): void {
    stored.length = 0;
  }

  return {
    capacity,
    get size(): number {
      return stored.length;
    },
    get records(): readonly AllowlistedLogRecord[] {
      return snapshotRecords();
    },
    write,
    clear,
  };
}

export type ObservabilityOptions = {
  /** Ring capacity of the composed in-memory sink. */
  readonly sinkCapacity?: number;
  /** Optional injected server clock returning a strict ISO-8601 UTC instant. */
  readonly now?: () => string;
};

/**
 * Product observability composition: one wired logger, metrics registry, and
 * bounded in-memory sink. Each call returns isolated instances; no lifecycle,
 * route, relay, evaluation, or component call site is modified by composing
 * this module.
 */
export type Observability = {
  readonly logger: Logger;
  readonly metrics: MetricsRegistry;
  readonly sink: InMemoryLogSink;
};

/**
 * Compose the allowlist logger, typed metrics registry, and bounded in-memory
 * sink into one wired observability instance. Logging through `logger` writes
 * accepted records to the returned `sink` and increments redaction rejections
 * on the returned `metrics` registry.
 */
export function createObservability(
  options?: ObservabilityOptions,
): Observability {
  if (
    options !== undefined &&
    (typeof options !== "object" || options === null || Array.isArray(options))
  ) {
    throw new TypeError("createObservability options must be an object");
  }
  const sink = createInMemoryLogSink({ capacity: options?.sinkCapacity });
  const metrics = createMetricsRegistry();
  const logger = createLogger({ sink, metrics, now: options?.now });
  return { logger, metrics, sink };
}
