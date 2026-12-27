/**
 * Allowlist-only structured logger (MAMBO-57569-04-C1OBSERVABILITY).
 *
 * Implements the `Logger` seam from `lib/contracts/index.ts`:
 * `log(event: AllowedLogEvent): void`. The contract `AllowedLogEvent` is the
 * compile-time allowlist (TypeScript excess-property checks reject any
 * unlisted key on an object literal); this module enforces the same closed
 * key set and field domains at runtime for untyped callers.
 *
 * A rejected event is dropped without echoing any of its values: no field or
 * nested payload reaches the sink. Instead the logger emits one allowlisted
 * record carrying a fixed redacted failure class and increments the
 * `redaction_rejections` metric. The logger never mutates its input, never
 * performs I/O, and never consults an ambient clock; the injected `Clock`
 * supplies the server timestamp of the redacted rejection record.
 */

import {
  LIMIT_STATES,
  LOG_OUTCOMES,
  PHASES,
  READINESS_REASONS,
  RESERVATION_STATES,
  SETTLEMENT_STATES,
  SOURCE_STATES,
} from "../contracts";
import type {
  AllowedLogEvent,
  Clock,
  EvaluationRetryCount,
  IsoTimestamp,
  Logger,
  MetricName,
  Metrics,
} from "../contracts";

/** Metric name incremented for every dropped log event. */
const REDACTION_REJECTIONS_METRIC: MetricName = "redaction_rejections";

/** Fixed, safe record fields emitted in place of a rejected event. */
export const REDACTED_EVENT_NAME = "log_event_rejected";
export const REDACTED_SESSION_CORRELATION_ID = "redacted";
export const REDACTED_FAILURE_CLASS = "redacted_payload";

/**
 * The closed `AllowedLogEvent` key set, in contract declaration order. The
 * `Record<keyof AllowedLogEvent, true>` constraint fails compilation if the
 * frozen contract adds or removes a field, so the runtime allowlist cannot
 * silently drift from the contract.
 */
const ALLOWLISTED_LOG_FIELD_FLAGS = {
  event: true,
  sessionCorrelationId: true,
  serverTimestamp: true,
  phase: true,
  readinessReason: true,
  sourceState: true,
  limitState: true,
  reservationState: true,
  settlementState: true,
  outcome: true,
  tariffId: true,
  latencyBucket: true,
  retryCount: true,
  failureClass: true,
} as const satisfies Record<keyof AllowedLogEvent, true>;

export type AllowedLogField = keyof AllowedLogEvent;

export const ALLOWLISTED_LOG_FIELDS: readonly AllowedLogField[] = Object.freeze(
  Object.keys(ALLOWLISTED_LOG_FIELD_FLAGS) as AllowedLogField[],
);

const ALLOWLISTED_LOG_FIELD_SET: ReadonlySet<string> = new Set<string>(
  ALLOWLISTED_LOG_FIELDS,
);

const PHASE_VALUES: ReadonlySet<string> = new Set<string>(PHASES);
const READINESS_REASON_VALUES: ReadonlySet<string> = new Set<string>(
  READINESS_REASONS,
);
const SOURCE_STATE_VALUES: ReadonlySet<string> = new Set<string>(SOURCE_STATES);
const LIMIT_STATE_VALUES: ReadonlySet<string> = new Set<string>(LIMIT_STATES);
const RESERVATION_STATE_VALUES: ReadonlySet<string> = new Set<string>(
  RESERVATION_STATES,
);
const SETTLEMENT_STATE_VALUES: ReadonlySet<string> = new Set<string>(
  SETTLEMENT_STATES,
);
const OUTCOME_VALUES: ReadonlySet<string> = new Set<string>(LOG_OUTCOMES);
const RETRY_COUNT_VALUES: ReadonlySet<number> = new Set<number>([
  0, 1, 2,
] satisfies readonly EvaluationRetryCount[]);

/** Strict ISO-8601 UTC instant, matching the repository timestamp convention. */
const ISO_INSTANT_PATTERN =
  /^(\d{4})-(\d{2})-(\d{2})T(\d{2}):(\d{2}):(\d{2})(?:\.(\d{1,3}))?Z$/;

const REQUIRED_LOG_FIELDS: readonly AllowedLogField[] = [
  "event",
  "sessionCorrelationId",
  "serverTimestamp",
];

function isPlainRecord(value: unknown): value is Record<string, unknown> {
  if (typeof value !== "object" || value === null || Array.isArray(value)) {
    return false;
  }
  const prototype = Object.getPrototypeOf(value);
  return prototype === Object.prototype || prototype === null;
}

function isNonEmptyString(value: unknown): value is string {
  return typeof value === "string" && value.trim().length > 0;
}

function isValidIsoTimestamp(value: unknown): value is IsoTimestamp {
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

function isClosedValue(
  values: ReadonlySet<string>,
): (value: unknown) => boolean {
  return (value: unknown): boolean =>
    typeof value === "string" && values.has(value);
}

const FIELD_VALIDATORS: Record<AllowedLogField, (value: unknown) => boolean> = {
  event: isNonEmptyString,
  sessionCorrelationId: isNonEmptyString,
  serverTimestamp: isValidIsoTimestamp,
  phase: isClosedValue(PHASE_VALUES),
  readinessReason: isClosedValue(READINESS_REASON_VALUES),
  sourceState: isClosedValue(SOURCE_STATE_VALUES),
  limitState: isClosedValue(LIMIT_STATE_VALUES),
  reservationState: isClosedValue(RESERVATION_STATE_VALUES),
  settlementState: isClosedValue(SETTLEMENT_STATE_VALUES),
  outcome: isClosedValue(OUTCOME_VALUES),
  tariffId: isNonEmptyString,
  latencyBucket: isNonEmptyString,
  retryCount: (value: unknown): boolean =>
    typeof value === "number" &&
    Number.isSafeInteger(value) &&
    RETRY_COUNT_VALUES.has(value),
  failureClass: isNonEmptyString,
};

/**
 * Verify one own data property. Returns the validated value, `undefined` for
 * an absent or explicitly-`undefined` optional field, or `null` when the
 * field is invalid. Accessor properties are rejected without invocation so a
 * hostile object can never run code or leak through a getter.
 */
function readValidatedField(
  event: Record<string, unknown>,
  field: AllowedLogField,
): { ok: true; present: boolean; value?: unknown } | { ok: false } {
  const descriptor = Object.getOwnPropertyDescriptor(event, field);
  if (descriptor === undefined) {
    return { ok: true, present: false };
  }
  if (!("value" in descriptor)) {
    return { ok: false };
  }
  const value: unknown = descriptor.value;
  if (value === undefined) {
    if (REQUIRED_LOG_FIELDS.includes(field)) {
      return { ok: false };
    }
    return { ok: true, present: false };
  }
  if (!FIELD_VALIDATORS[field](value)) {
    return { ok: false };
  }
  return { ok: true, present: true, value };
}

/**
 * Copy validated own data properties into a fresh fields map. Returns `null`
 * on any non-plain input, symbol key, unlisted key, nested payload, accessor
 * property, or invalid field value. The rejected payload is never echoed,
 * mutated, serialized, or logged.
 */
function readValidatedEvent(event: unknown): Record<string, unknown> | null {
  if (!isPlainRecord(event)) {
    return null;
  }

  for (const key of Reflect.ownKeys(event)) {
    if (typeof key !== "string" || !ALLOWLISTED_LOG_FIELD_SET.has(key)) {
      return null;
    }
  }

  const fields: Record<string, unknown> = {};
  for (const field of ALLOWLISTED_LOG_FIELDS) {
    const result = readValidatedField(event, field);
    if (!result.ok) {
      return null;
    }
    if (result.present) {
      fields[field] = result.value;
    }
  }

  for (const required of REQUIRED_LOG_FIELDS) {
    if (!Object.prototype.hasOwnProperty.call(fields, required)) {
      return null;
    }
  }
  return fields;
}

function buildRecord(fields: Record<string, unknown>): AllowedLogEvent {
  const record: Record<string, unknown> = {};
  for (const field of ALLOWLISTED_LOG_FIELDS) {
    if (Object.prototype.hasOwnProperty.call(fields, field)) {
      record[field] = fields[field];
    }
  }
  return record as unknown as AllowedLogEvent;
}

function buildRedactedRecord(serverTimestamp: IsoTimestamp): AllowedLogEvent {
  return {
    event: REDACTED_EVENT_NAME,
    sessionCorrelationId: REDACTED_SESSION_CORRELATION_ID,
    serverTimestamp,
    failureClass: REDACTED_FAILURE_CLASS,
  };
}

function readServerTimestamp(clock: Clock): IsoTimestamp {
  const now: unknown = clock.nowServer();
  if (!(now instanceof Date) || !Number.isFinite(now.getTime())) {
    throw new TypeError("clock.nowServer() must return a valid Date");
  }
  return now.toISOString();
}

/** Sink boundary that receives only validated allowlist records. */
export interface LogSink {
  write(record: AllowedLogEvent): void;
}

/**
 * Deterministic in-memory log sink. Stores a shallow copy of each validated
 * record in emission order; `snapshot()` returns fresh copies so callers can
 * never mutate sink state.
 */
export class InMemoryLogSink implements LogSink {
  readonly #records: AllowedLogEvent[] = [];

  write(record: AllowedLogEvent): void {
    this.#records.push({ ...record });
  }

  snapshot(): readonly AllowedLogEvent[] {
    return this.#records.map((record) => ({ ...record }));
  }

  clear(): void {
    this.#records.length = 0;
  }

  get size(): number {
    return this.#records.length;
  }
}

export interface AllowlistLoggerOptions {
  readonly sink: LogSink;
  readonly metrics: Metrics;
  readonly clock: Clock;
}

function assertLoggerOptions(
  options: unknown,
): asserts options is AllowlistLoggerOptions {
  if (typeof options !== "object" || options === null) {
    throw new TypeError("AllowlistLogger options must be an object");
  }
  const candidate = options as {
    sink?: unknown;
    metrics?: unknown;
    clock?: unknown;
  };
  if (
    typeof candidate.sink !== "object" ||
    candidate.sink === null ||
    typeof (candidate.sink as { write?: unknown }).write !== "function"
  ) {
    throw new TypeError("AllowlistLogger option `sink` must expose write");
  }
  if (
    typeof candidate.metrics !== "object" ||
    candidate.metrics === null ||
    typeof (candidate.metrics as { record?: unknown }).record !== "function"
  ) {
    throw new TypeError("AllowlistLogger option `metrics` must expose record");
  }
  if (
    typeof candidate.clock !== "object" ||
    candidate.clock === null ||
    typeof (candidate.clock as { nowServer?: unknown }).nowServer !==
      "function"
  ) {
    throw new TypeError(
      "AllowlistLogger option `clock` must expose nowServer",
    );
  }
}

/** Default implementation of the contract `Logger` seam. */
export class AllowlistLogger implements Logger {
  readonly #sink: LogSink;
  readonly #metrics: Metrics;
  readonly #clock: Clock;

  constructor(options: AllowlistLoggerOptions) {
    assertLoggerOptions(options);
    this.#sink = options.sink;
    this.#metrics = options.metrics;
    this.#clock = options.clock;
  }

  log(event: AllowedLogEvent): void {
    let fields: Record<string, unknown> | null;
    try {
      fields = readValidatedEvent(event);
    } catch {
      // A hostile or broken object (for example, a throwing proxy trap) is
      // treated exactly like any other rejected event.
      fields = null;
    }
    if (fields === null) {
      this.#recordRedactionRejection();
      return;
    }
    this.#sink.write(buildRecord(fields));
  }

  #recordRedactionRejection(): void {
    this.#sink.write(buildRedactedRecord(readServerTimestamp(this.#clock)));
    this.#metrics.record(REDACTION_REJECTIONS_METRIC, 1);
  }
}

/** Constructs the allowlist logger over injected sink, metrics, and clock. */
export function createAllowlistLogger(
  options: AllowlistLoggerOptions,
): AllowlistLogger {
  return new AllowlistLogger(options);
}
