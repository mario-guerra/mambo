/**
 * Server-owned provider transport — component C8, served by
 * MAMBO-4752-09-PROVIDERTRANSPORT.
 *
 * VERIFIED-FACTS (read directly from the live tree before this module was
 * written; every citation is `path:line` in this repository):
 *
 * 1. Relay envelope acceptance (MAMBO-4752-09-RELAYACCEPTANCE):
 *    - `products/video-call-evaluation-v4/lib/relay/acceptance.ts:160`
 *      (`RelayEnvelope` re-export of the contract shape), `:122`/`:125`
 *      (`RELAY_AUDIO_MAX_BYTES`, `RELAY_VISUAL_MAX_BYTES`).
 *    - `products/video-call-evaluation-v4/lib/contracts/index.ts:175-182`
 *      (`RelayEnvelope`).
 * 2. Provider facts (C1):
 *    - `products/video-call-evaluation-v4/lib/provider-facts/index.ts:19`
 *      (`providerId = "openai_realtime"`), `:21` (`modelId = "gpt-realtime"`),
 *      `:22` (`transportContract = "server-owned-websocket.v1"`). The fact
 *      record commits no provider endpoint URL (source retrieval was denied,
 *      `docs/provider-facts/provider-facts.md:15-20`); the endpoint identity
 *      used here is therefore the committed fact triple, never an authored
 *      URL.
 * 3. Usage / ledger sink (C6):
 *    - `products/video-call-evaluation-v4/lib/spend/authority.ts:422`
 *      (`SpendAuthority.applyUsageEvent(event: unknown)`), `:97-102`
 *      (`UsageDefect`), `:474-499` (malformed / unsupported / unattributable
 *      rejection paths pin settlement blocked).
 *    - `products/video-call-evaluation-v4/lib/contracts/index.ts:184-193`
 *      (`ProviderUsageEvent`, `usage.v1`).
 * 4. Retry / circuit-breaker policy:
 *    - `docs/tickets/01a2a98d-6aac-7612-868b-8798da0bc650/spec.md:512`
 *      (max 2 retries, 250 ms base x2 exponential backoff + full jitter,
 *      5 s per-operation timeout, 15 s total budget),
 *      `:513` (circuit breaker: 5 consecutive failures or 50 % over 20 events
 *      with at least 10 events; half-open probe after 30 s only for new
 *      sessions).
 *
 * The module performs no network, filesystem, console or ambient environment
 * access. The socket factory, server clock, server environment and C6 usage
 * sink are injected at construction time. A production credential is read
 * from the injected server environment only when `start()` runs and is never
 * stored, returned, logged, emitted in a usage event, or attached to an error.
 */

import { modelId, providerId, transportContract } from "../provider-facts";
import {
  RELAY_AUDIO_MAX_BYTES,
  RELAY_VISUAL_MAX_BYTES,
} from "../relay/acceptance";
import type { RelayEnvelope } from "../relay/acceptance";
import { parseSessionInstantMs } from "../session/lifecycle";
import type { ProviderUsageEvent } from "../spend/authority";

/** Per-operation (start / single send attempt) timeout: 5 s. */
export const PROVIDER_PER_CALL_TIMEOUT_MS = 5_000;

/** Total send operation budget including retries and backoff: 15 s. */
export const PROVIDER_TOTAL_OPERATION_BUDGET_MS = 15_000;

/** Maximum retries after the initial send attempt: 2 (3 attempts total). */
export const PROVIDER_SEND_MAX_RETRIES = 2;

/** Exponential backoff base delay: 250 ms. */
export const PROVIDER_RETRY_BASE_DELAY_MS = 250;

/** Exponential backoff factor: x2 per retry. */
export const PROVIDER_RETRY_BACKOFF_FACTOR = 2;

/** Circuit breaker: consecutive transport failures required to open. */
export const PROVIDER_CIRCUIT_CONSECUTIVE_FAILURE_THRESHOLD = 5;

/** Circuit breaker: rolling event window size. */
export const PROVIDER_CIRCUIT_RATE_WINDOW = 20;

/** Circuit breaker: minimum events before the failure-rate rule applies. */
export const PROVIDER_CIRCUIT_MIN_EVENTS = 10;

/** Circuit breaker: failure rate that opens the circuit. */
export const PROVIDER_CIRCUIT_FAILURE_RATE = 0.5;

/** Circuit breaker: half-open probe delay after opening: 30 s. */
export const PROVIDER_CIRCUIT_HALF_OPEN_MS = 30_000;

/** `stop()` bounded shutdown budget: 5 s. */
export const PROVIDER_STOP_TIMEOUT_MS = 5_000;

/** Server environment variable that carries the production credential. */
export const PROVIDER_CREDENTIAL_ENV_VAR = "OPENAI_API_KEY";

/** Committed provider endpoint facts (provider/model/transport triple). */
export type ProviderEndpoint = {
  readonly providerId: string;
  readonly modelId: string;
  readonly transportContract: string;
};

/** Endpoint identity derived verbatim from the committed provider facts. */
export const PROVIDER_ENDPOINT: ProviderEndpoint = Object.freeze({
  providerId,
  modelId,
  transportContract,
});

const ENDPOINT_KEY = `${providerId}/${modelId}/${transportContract}`;

/** Closed provider-transport failure vocabulary. */
export const PROVIDER_TRANSPORT_ERROR_CODES = Object.freeze([
  "PROVIDER_ADAPTER_INVALID",
  "PROVIDER_TRANSPORT_SERVER_ONLY",
  "PROVIDER_CREDENTIAL_UNAVAILABLE",
  "PROVIDER_TRANSPORT_START_FAILED",
  "PROVIDER_TRANSPORT_TIMEOUT",
  "PROVIDER_TRANSPORT_FAILURE",
  "PROVIDER_TRANSPORT_CIRCUIT_OPEN",
  "PROVIDER_TRANSPORT_NOT_STARTED",
  "PROVIDER_TRANSPORT_STOPPED",
  "PROVIDER_ACCEPTANCE_REJECTED",
  "PROVIDER_ENVELOPE_INVALID",
] as const);

export type ProviderTransportErrorCode =
  (typeof PROVIDER_TRANSPORT_ERROR_CODES)[number];

/** Typed code thrown when adapter selection mode is not a literal mode. */
export const PROVIDER_ADAPTER_INVALID: ProviderTransportErrorCode =
  "PROVIDER_ADAPTER_INVALID";

const TRANSIENT_ERROR_CODES: ReadonlySet<ProviderTransportErrorCode> = new Set([
  "PROVIDER_TRANSPORT_TIMEOUT",
  "PROVIDER_TRANSPORT_FAILURE",
]);

const ERROR_MESSAGES: Readonly<Record<ProviderTransportErrorCode, string>> =
  Object.freeze({
    PROVIDER_ADAPTER_INVALID: "provider adapter selection is invalid",
    PROVIDER_TRANSPORT_SERVER_ONLY:
      "production provider adapter is server-only",
    PROVIDER_CREDENTIAL_UNAVAILABLE:
      "provider credential is unavailable in the server environment",
    PROVIDER_TRANSPORT_START_FAILED:
      "provider socket construction failed",
    PROVIDER_TRANSPORT_TIMEOUT: "provider transport operation timed out",
    PROVIDER_TRANSPORT_FAILURE: "provider transport failure",
    PROVIDER_TRANSPORT_CIRCUIT_OPEN: "provider transport circuit is open",
    PROVIDER_TRANSPORT_NOT_STARTED: "provider transport is not started",
    PROVIDER_TRANSPORT_STOPPED: "provider transport is stopped",
    PROVIDER_ACCEPTANCE_REJECTED: "provider rejected the envelope",
    PROVIDER_ENVELOPE_INVALID: "relay envelope is invalid",
  });

/**
 * Typed provider-transport failure. The message is a fixed string per code so
 * a credential or provider payload can never leak through a serialized error.
 */
export class ProviderTransportError extends Error {
  readonly code: ProviderTransportErrorCode;
  readonly retryable: boolean;

  constructor(
    code: ProviderTransportErrorCode,
    options: { readonly retryable?: boolean } = {},
  ) {
    super(`${code}: ${ERROR_MESSAGES[code]}`);
    this.name = "ProviderTransportError";
    this.code = code;
    this.retryable = options.retryable ?? TRANSIENT_ERROR_CODES.has(code);
  }
}

/** Runtime type guard for a typed provider-transport failure. */
export function isProviderTransportError(
  value: unknown,
): value is ProviderTransportError {
  return (
    value instanceof ProviderTransportError &&
    typeof value.code === "string" &&
    typeof value.retryable === "boolean"
  );
}

/** Adapter selection mode; only these two literal values are accepted. */
export type ProviderAdapterMode = "production" | "test";

/** Server clock returning a strict ISO-8601 UTC instant. */
export type ProviderServerClock =
  | (() => string)
  | { readonly now: () => string };

function normalizeClock(clock: ProviderServerClock): () => string {
  if (typeof clock === "function") return clock;
  return () => clock.now();
}

/** Injected server environment (never the ambient `process.env`). */
export type ProviderEnvironment = Readonly<
  Record<string, string | undefined>
>;

/** Server-observed provider usage event listener. */
export type ProviderUsageEventListener = (event: ProviderUsageEvent) => void;

/** Structural result shape of the C6 usage sink (`SpendAuthority`). */
export type ProviderUsageSinkResult =
  | { readonly accepted: true }
  | { readonly accepted: false; readonly error: string; readonly reason: string };

/**
 * Injected C6 usage/ledger sink. The existing `SpendAuthority` satisfies this
 * port structurally through its `applyUsageEvent(event)` method, which records
 * malformed, unsupported and unattributable events as settlement-blocking
 * defects.
 */
export type ProviderUsageSink = {
  readonly applyUsageEvent: (event: unknown) => ProviderUsageSinkResult;
};

/** Server-observed provider socket message event. */
export type ProviderSocketMessageEvent = { readonly data?: unknown };

/** Listener attached to the provider socket's `message` event. */
export type ProviderSocketMessageListener = (
  event: ProviderSocketMessageEvent,
) => void;

/** Minimal injectable provider socket surface (mock socket used in tests). */
export type ProviderSocketLike = {
  send(data: Uint8Array): Promise<void> | void;
  close(): Promise<void> | void;
  addEventListener(
    type: "message",
    listener: ProviderSocketMessageListener,
  ): void;
  removeEventListener(
    type: "message",
    listener: ProviderSocketMessageListener,
  ): void;
};

/** Construction request handed to the injected socket factory. */
export type ProviderSocketRequest = {
  readonly endpoint: ProviderEndpoint;
  readonly sessionId: string;
  /** Production credential read at `start()` time; `null` for the test adapter. */
  readonly credential: string | null;
};

/**
 * Injectable socket-construction surface. Production and test adapters
 * construct their socket exclusively through this function; no socket class is
 * instantiated inside this module.
 */
export type ProviderSocketFactory = (
  request: ProviderSocketRequest,
) => ProviderSocketLike | Promise<ProviderSocketLike>;

type ProviderAdapterCommonSelection = {
  readonly sessionId: string;
  readonly socketFactory: ProviderSocketFactory;
  readonly clock: ProviderServerClock;
  readonly usageSink: ProviderUsageSink;
};

/** Explicit production adapter selection (server-only, credentialed). */
export type ProductionProviderAdapterSelection = ProviderAdapterCommonSelection &
  {
    readonly mode: "production";
    readonly env: ProviderEnvironment;
  };

/** Explicit test adapter selection (credential-free, deterministic). */
export type TestProviderAdapterSelection = ProviderAdapterCommonSelection & {
  readonly mode: "test";
  readonly env?: ProviderEnvironment;
};

/** Discriminated provider adapter selection accepted by the factory. */
export type ProviderAdapterSelection =
  | ProductionProviderAdapterSelection
  | TestProviderAdapterSelection;

/** Server-owned provider transport handle returned by the adapter factory. */
export interface ProviderTransport {
  readonly mode: ProviderAdapterMode;
  start(): Promise<void>;
  send(envelope: RelayEnvelope): Promise<void>;
  stop(): Promise<void>;
  onUsageEvent(listener: ProviderUsageEventListener): () => void;
}

type UnknownRecord = Record<string, unknown>;

function isRecord(value: unknown): value is UnknownRecord {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

function isNonEmptyString(value: unknown): value is string {
  return typeof value === "string" && value.trim().length > 0;
}

/** Server-only guard for the production adapter (no env heuristic). */
function assertServerRuntime(): void {
  const scope = globalThis as { window?: unknown };
  if (typeof scope.window !== "undefined") {
    throw new ProviderTransportError("PROVIDER_TRANSPORT_SERVER_ONLY");
  }
}

function assertCommonSelection(
  selection: UnknownRecord,
): asserts selection is UnknownRecord & ProviderAdapterCommonSelection {
  if (!isNonEmptyString(selection.sessionId)) {
    throw new TypeError(
      "ProviderAdapterSelection.sessionId must be a non-empty string",
    );
  }
  if (typeof selection.socketFactory !== "function") {
    throw new TypeError(
      "ProviderAdapterSelection.socketFactory must be a function",
    );
  }
  const clock: unknown = selection.clock;
  if (
    typeof clock !== "function" &&
    !(
      isRecord(clock) &&
      typeof (clock as { now?: unknown }).now === "function"
    )
  ) {
    throw new TypeError(
      "ProviderAdapterSelection.clock must be a function or expose now",
    );
  }
  if (
    !isRecord(selection.usageSink) ||
    typeof selection.usageSink.applyUsageEvent !== "function"
  ) {
    throw new TypeError(
      "ProviderAdapterSelection.usageSink must expose applyUsageEvent",
    );
  }
}

function assertProductionSelection(
  selection: UnknownRecord,
): asserts selection is UnknownRecord & ProductionProviderAdapterSelection {
  if (!isRecord(selection.env)) {
    throw new TypeError(
      "ProductionProviderAdapterSelection.env must be an environment object",
    );
  }
}

function isProviderSocketLike(value: unknown): value is ProviderSocketLike {
  return (
    isRecord(value) &&
    typeof value.send === "function" &&
    typeof value.close === "function" &&
    typeof value.addEventListener === "function" &&
    typeof value.removeEventListener === "function"
  );
}

function isStoppedError(error: unknown): boolean {
  return (
    error instanceof ProviderTransportError &&
    error.code === "PROVIDER_TRANSPORT_STOPPED"
  );
}

/* -------------------------------------------------------------------------- */
/* Circuit breaker (per endpoint, process-scoped)                             */
/* -------------------------------------------------------------------------- */

type CircuitState = "closed" | "open" | "half_open";

type CircuitOutcome = {
  readonly failed: boolean;
  readonly sessionId: string;
};

type CircuitBreaker = {
  state: CircuitState;
  outcomes: CircuitOutcome[];
  consecutiveFailures: number;
  openedAtMs: number | null;
  probeSessionId: string | null;
  /** Sessions seen when the circuit opened; only unseen sessions may probe. */
  openSessionIds: Set<string>;
};

const circuitBreakers = new Map<string, CircuitBreaker>();

function freshCircuit(): CircuitBreaker {
  return {
    state: "closed",
    outcomes: [],
    consecutiveFailures: 0,
    openedAtMs: null,
    probeSessionId: null,
    openSessionIds: new Set<string>(),
  };
}

function getCircuitBreaker(): CircuitBreaker {
  let circuit = circuitBreakers.get(ENDPOINT_KEY);
  if (circuit === undefined) {
    circuit = freshCircuit();
    circuitBreakers.set(ENDPOINT_KEY, circuit);
  }
  return circuit;
}

/**
 * Clear all process-scoped per-endpoint circuit breakers. Operational and
 * test hook: breaker state is shared by endpoint, so tests reset between
 * cases to isolate their injected clock.
 */
export function resetProviderCircuitBreaker(): void {
  circuitBreakers.clear();
}

type BreakerAdmission =
  | { readonly admitted: true; readonly probe: boolean }
  | { readonly admitted: false };

function admitSend(
  circuit: CircuitBreaker,
  sessionId: string,
  nowMs: number,
): BreakerAdmission {
  if (circuit.state === "closed") {
    return { admitted: true, probe: false };
  }
  if (
    circuit.state === "open" &&
    circuit.openedAtMs !== null &&
    nowMs - circuit.openedAtMs >= PROVIDER_CIRCUIT_HALF_OPEN_MS &&
    !circuit.openSessionIds.has(sessionId)
  ) {
    circuit.state = "half_open";
    circuit.probeSessionId = sessionId;
    return { admitted: true, probe: true };
  }
  return { admitted: false };
}

function openCircuit(
  circuit: CircuitBreaker,
  sessionId: string,
  nowMs: number,
): void {
  if (circuit.state !== "half_open") {
    circuit.openSessionIds = new Set(
      circuit.outcomes.map((outcome) => outcome.sessionId),
    );
  }
  circuit.openSessionIds.add(sessionId);
  circuit.state = "open";
  circuit.outcomes = [];
  circuit.consecutiveFailures = 0;
  circuit.openedAtMs = nowMs;
  circuit.probeSessionId = null;
}

function abandonProbe(circuit: CircuitBreaker): void {
  if (circuit.state === "half_open" && circuit.probeSessionId !== null) {
    circuit.state = "open";
    circuit.probeSessionId = null;
  }
}

function closeCircuit(circuit: CircuitBreaker): void {
  circuit.state = "closed";
  circuit.outcomes = [];
  circuit.consecutiveFailures = 0;
  circuit.openedAtMs = null;
  circuit.probeSessionId = null;
  circuit.openSessionIds.clear();
}

function recordSendOutcome(
  circuit: CircuitBreaker,
  sessionId: string,
  failed: boolean,
  probe: boolean,
  nowMs: number,
): void {
  if (probe) {
    if (failed) {
      openCircuit(circuit, sessionId, nowMs);
    } else {
      closeCircuit(circuit);
    }
    return;
  }
  if (circuit.state !== "closed") return;

  if (failed) {
    circuit.consecutiveFailures += 1;
  } else {
    circuit.consecutiveFailures = 0;
  }
  circuit.outcomes.push({ failed, sessionId });
  if (circuit.outcomes.length > PROVIDER_CIRCUIT_RATE_WINDOW) {
    circuit.outcomes.splice(
      0,
      circuit.outcomes.length - PROVIDER_CIRCUIT_RATE_WINDOW,
    );
  }
  let failures = 0;
  for (const outcome of circuit.outcomes) {
    if (outcome.failed) failures += 1;
  }
  const rateOpen =
    circuit.outcomes.length >= PROVIDER_CIRCUIT_MIN_EVENTS &&
    failures / circuit.outcomes.length >= PROVIDER_CIRCUIT_FAILURE_RATE;
  if (
    circuit.consecutiveFailures >=
      PROVIDER_CIRCUIT_CONSECUTIVE_FAILURE_THRESHOLD ||
    rateOpen
  ) {
    openCircuit(circuit, sessionId, nowMs);
  }
}

/* -------------------------------------------------------------------------- */
/* Timing / async helpers                                                     */
/* -------------------------------------------------------------------------- */

type Settled<T> = { readonly ok: true; readonly value: T } | {
  readonly ok: false;
  readonly error: unknown;
};

function settle<T>(promise: Promise<T>): Promise<Settled<T>> {
  return promise.then(
    (value) => ({ ok: true as const, value }),
    (error: unknown) => ({ ok: false as const, error }),
  );
}

function raceTimeoutAndStop<T>(
  work: Promise<T>,
  timeoutMs: number,
  timeoutCode: ProviderTransportErrorCode,
  stopPromise: Promise<never>,
): Promise<T> {
  let timer: ReturnType<typeof setTimeout> | undefined;
  const timeout = new Promise<never>((_, reject) => {
    timer = setTimeout(
      () => reject(new ProviderTransportError(timeoutCode)),
      Math.max(0, timeoutMs),
    );
  });
  return Promise.race([work, timeout, stopPromise]).finally(() => {
    if (timer !== undefined) clearTimeout(timer);
  });
}

async function raceTimeout<T>(
  work: Promise<T>,
  timeoutMs: number,
  timeoutCode: ProviderTransportErrorCode,
): Promise<T> {
  let timer: ReturnType<typeof setTimeout> | undefined;
  const timeout = new Promise<never>((_, reject) => {
    timer = setTimeout(
      () => reject(new ProviderTransportError(timeoutCode)),
      Math.max(0, timeoutMs),
    );
  });
  try {
    return await Promise.race([work, timeout]);
  } finally {
    if (timer !== undefined) clearTimeout(timer);
  }
}

function fullJitterDelayMs(retryIndex: number): number {
  const cap =
    PROVIDER_RETRY_BASE_DELAY_MS *
    Math.pow(PROVIDER_RETRY_BACKOFF_FACTOR, retryIndex);
  const sample = Math.random();
  const jitter =
    typeof sample === "number" && Number.isFinite(sample) && sample >= 0
      ? Math.min(sample, 1)
      : 1;
  return jitter * cap;
}

async function waitForRetry(
  delayMs: number,
  stopPromise: Promise<never>,
): Promise<void> {
  let timer: ReturnType<typeof setTimeout> | undefined;
  const wait = new Promise<void>((resolve) => {
    timer = setTimeout(resolve, Math.max(0, delayMs));
  });
  try {
    await Promise.race([wait, stopPromise]);
  } finally {
    if (timer !== undefined) clearTimeout(timer);
  }
}

async function closeSocketBestEffort(
  socket: ProviderSocketLike,
  timeoutMs: number,
): Promise<void> {
  try {
    await raceTimeout(
      settle(Promise.resolve().then(() => socket.close())),
      timeoutMs,
      "PROVIDER_TRANSPORT_TIMEOUT",
    );
  } catch {
    // Shutdown is best-effort and bounded: a close failure never blocks stop.
  }
}

function readObservedAt(clock: () => string): string {
  try {
    const value = clock();
    return typeof value === "string" ? value : "";
  } catch {
    return "";
  }
}

/* -------------------------------------------------------------------------- */
/* Relay envelope validation                                                  */
/* -------------------------------------------------------------------------- */

const RELAY_ENVELOPE_REQUIRED_KEYS: readonly string[] = Object.freeze([
  "schema_version",
  "authorizationGeneration",
  "kind",
  "source",
  "sequence",
  "payload",
]);
const RELAY_ENVELOPE_ALLOWED_KEYS: ReadonlySet<string> = new Set([
  ...RELAY_ENVELOPE_REQUIRED_KEYS,
  "capturedAtServerMonotonicHint",
]);

function readRelayEnvelopePayload(envelope: unknown): Uint8Array | null {
  if (!isRecord(envelope)) return null;
  for (const key of Object.keys(envelope)) {
    if (!RELAY_ENVELOPE_ALLOWED_KEYS.has(key)) return null;
  }
  for (const key of RELAY_ENVELOPE_REQUIRED_KEYS) {
    if (!Object.prototype.hasOwnProperty.call(envelope, key)) return null;
  }
  if (envelope.capturedAtServerMonotonicHint !== undefined) return null;
  if (envelope.schema_version !== "relay.v1") return null;

  const generation = envelope.authorizationGeneration;
  if (typeof generation !== "number" || !Number.isSafeInteger(generation)) {
    return null;
  }
  const sequence = envelope.sequence;
  if (
    typeof sequence !== "number" ||
    !Number.isSafeInteger(sequence) ||
    sequence < 0
  ) {
    return null;
  }
  const kind = envelope.kind;
  const source = envelope.source;
  if (kind === "audio") {
    if (source !== "microphone") return null;
  } else if (kind === "visual") {
    if (source !== "camera" && source !== "screen") return null;
  } else {
    return null;
  }
  const payload = envelope.payload;
  if (!(payload instanceof Uint8Array)) return null;
  const maxBytes =
    kind === "visual" ? RELAY_VISUAL_MAX_BYTES : RELAY_AUDIO_MAX_BYTES;
  if (payload.byteLength > maxBytes) return null;
  return payload;
}

/* -------------------------------------------------------------------------- */
/* Server-observed usage intake                                               */
/* -------------------------------------------------------------------------- */

const PROVIDER_USAGE_MESSAGE_KEYS: ReadonlySet<string> = new Set([
  "type",
  "providerEventId",
  "sessionId",
  "modality",
  "quantity",
  "tariffId",
]);

function parseJsonOrRaw(text: string): unknown {
  try {
    return JSON.parse(text) as unknown;
  } catch {
    return text;
  }
}

function decodeSocketMessageData(data: unknown): unknown {
  if (typeof data === "string") return parseJsonOrRaw(data);
  if (data instanceof Uint8Array) {
    return parseJsonOrRaw(new TextDecoder().decode(data));
  }
  if (data instanceof ArrayBuffer) {
    return parseJsonOrRaw(new TextDecoder().decode(new Uint8Array(data)));
  }
  return data;
}

/**
 * Map one server-observed socket message onto the C6 event shape. Valid
 * `type: "usage"` messages receive the construction-context `sessionId` and
 * the server `observedAt`; a provider-claimed session mismatch is preserved
 * so C6 classifies it as `USAGE_UNATTRIBUTABLE`. Unknown fields are preserved
 * so C6 rejects them as malformed rather than silently dropping them.
 */
function buildUsageSinkEvent(
  raw: unknown,
  sessionId: string,
  observedAt: string,
): unknown {
  if (!isRecord(raw)) return raw;
  if (raw.type !== "usage") return raw;
  const hasSessionClaim = Object.prototype.hasOwnProperty.call(
    raw,
    "sessionId",
  );
  for (const key of Object.keys(raw)) {
    if (!PROVIDER_USAGE_MESSAGE_KEYS.has(key)) {
      // Reject unknown provider fields through the C6 key validation, and
      // never let a provider supply authoritative schema_version/observedAt.
      return raw;
    }
  }
  return {
    schema_version: "usage.v1",
    providerEventId: raw.providerEventId,
    sessionId: hasSessionClaim ? raw.sessionId : sessionId,
    modality: raw.modality,
    quantity: raw.quantity,
    tariffId: raw.tariffId,
    observedAt,
  };
}

function toProviderUsageEvent(
  value: unknown,
  sessionId: string,
): ProviderUsageEvent | null {
  if (!isRecord(value)) return null;
  if (Object.keys(value).length !== 7) return null;
  if (value.schema_version !== "usage.v1") return null;
  if (!isNonEmptyString(value.providerEventId)) return null;
  if (value.sessionId !== sessionId) return null;
  if (
    value.modality !== "audio_in" &&
    value.modality !== "audio_out" &&
    value.modality !== "visual_in"
  ) {
    return null;
  }
  if (
    typeof value.quantity !== "number" ||
    !Number.isFinite(value.quantity) ||
    value.quantity <= 0
  ) {
    return null;
  }
  if (!isNonEmptyString(value.tariffId)) return null;
  if (parseSessionInstantMs(value.observedAt) === null) return null;
  return Object.freeze({
    schema_version: "usage.v1",
    providerEventId: value.providerEventId,
    sessionId,
    modality: value.modality,
    quantity: value.quantity,
    tariffId: value.tariffId,
    observedAt: value.observedAt as string,
  });
}

/* -------------------------------------------------------------------------- */
/* Transport handle                                                           */
/* -------------------------------------------------------------------------- */

type TransportState = "idle" | "starting" | "started" | "stopping" | "stopped";

type StopDeferred = {
  readonly promise: Promise<never>;
  readonly cancel: () => void;
};

type SendOutcome =
  | { readonly kind: "accepted" }
  | {
      readonly kind: "acceptance_rejected";
      readonly error: ProviderTransportError;
    }
  | { readonly kind: "transient"; readonly error: ProviderTransportError }
  | { readonly kind: "fatal"; readonly error: ProviderTransportError }
  | { readonly kind: "stopped"; readonly error: ProviderTransportError };

function classifySocketFailure(error: unknown): SendOutcome {
  if (error instanceof ProviderTransportError) {
    if (error.code === "PROVIDER_ACCEPTANCE_REJECTED") {
      return { kind: "acceptance_rejected", error };
    }
    if (error.retryable) {
      return { kind: "transient", error };
    }
    return { kind: "fatal", error };
  }
  return {
    kind: "transient",
    error: new ProviderTransportError("PROVIDER_TRANSPORT_FAILURE"),
  };
}

class ProviderTransportHandle implements ProviderTransport {
  readonly mode: ProviderAdapterMode;

  private readonly sessionId: string;
  private readonly socketFactory: ProviderSocketFactory;
  private readonly clock: () => string;
  private readonly usageSink: ProviderUsageSink;
  readonly #env: ProviderEnvironment | null;

  private state: TransportState = "idle";
  private socket: ProviderSocketLike | null = null;
  private messageListener: ProviderSocketMessageListener | null = null;
  private startPromise: Promise<void> | null = null;
  private stopPromise: Promise<void> | null = null;
  private readonly pendingStops = new Set<StopDeferred>();
  private readonly usageListeners = new Set<ProviderUsageEventListener>();

  constructor(
    mode: ProviderAdapterMode,
    common: ProviderAdapterCommonSelection,
    env: ProviderEnvironment | null,
  ) {
    this.mode = mode;
    this.sessionId = common.sessionId;
    this.socketFactory = common.socketFactory;
    this.clock = normalizeClock(common.clock);
    this.usageSink = common.usageSink;
    this.#env = env;
  }

  start(): Promise<void> {
    if (this.state === "started") return Promise.resolve();
    if (this.state === "stopping" || this.state === "stopped") {
      return Promise.reject(
        new ProviderTransportError("PROVIDER_TRANSPORT_STOPPED"),
      );
    }
    if (this.startPromise !== null) return this.startPromise;
    const promise = this.performStart();
    this.startPromise = promise;
    void promise.catch(() => {
      if (this.startPromise === promise) this.startPromise = null;
    });
    return promise;
  }

  send(envelope: RelayEnvelope): Promise<void> {
    if (this.state !== "started" || this.socket === null) {
      if (this.state === "stopping" || this.state === "stopped") {
        return Promise.reject(
          new ProviderTransportError("PROVIDER_TRANSPORT_STOPPED"),
        );
      }
      return Promise.reject(
        new ProviderTransportError("PROVIDER_TRANSPORT_NOT_STARTED"),
      );
    }
    const payload = readRelayEnvelopePayload(envelope);
    if (payload === null) {
      return Promise.reject(
        new ProviderTransportError("PROVIDER_ENVELOPE_INVALID"),
      );
    }
    const nowMs = this.readClockMs();
    if (nowMs === null) {
      return Promise.reject(
        new ProviderTransportError("PROVIDER_TRANSPORT_FAILURE"),
      );
    }
    const circuit = getCircuitBreaker();
    const admission = admitSend(circuit, this.sessionId, nowMs);
    if (!admission.admitted) {
      return Promise.reject(
        new ProviderTransportError("PROVIDER_TRANSPORT_CIRCUIT_OPEN"),
      );
    }
    const stopDeferred = this.createStopDeferred();
    this.pendingStops.add(stopDeferred);
    return this.runSend(payload, circuit, admission.probe, stopDeferred).finally(
      () => {
        this.pendingStops.delete(stopDeferred);
      },
    );
  }

  stop(): Promise<void> {
    if (this.stopPromise === null) {
      this.stopPromise = this.performStop();
    }
    return this.stopPromise;
  }

  onUsageEvent(listener: ProviderUsageEventListener): () => void {
    if (typeof listener !== "function") {
      throw new TypeError(
        "ProviderTransport.onUsageEvent requires a listener function",
      );
    }
    if (this.state === "stopping" || this.state === "stopped") {
      return () => undefined;
    }
    this.usageListeners.add(listener);
    return () => {
      this.usageListeners.delete(listener);
    };
  }

  private createStopDeferred(): StopDeferred {
    let rejectStop: ((error: ProviderTransportError) => void) | null = null;
    const promise = new Promise<never>((_, reject) => {
      rejectStop = reject;
    });
    void promise.catch(() => undefined);
    return {
      promise,
      cancel: () => {
        const reject = rejectStop;
        rejectStop = null;
        reject?.(new ProviderTransportError("PROVIDER_TRANSPORT_STOPPED"));
      },
    };
  }

  private readClockMs(): number | null {
    try {
      return parseSessionInstantMs(this.clock());
    } catch {
      return null;
    }
  }

  private async performStart(): Promise<void> {
    this.state = "starting";
    const stopDeferred = this.createStopDeferred();
    this.pendingStops.add(stopDeferred);
    try {
      let credential: string | null = null;
      if (this.mode === "production") {
        credential = this.readCredential();
      }
      const request: ProviderSocketRequest = {
        endpoint: PROVIDER_ENDPOINT,
        sessionId: this.sessionId,
        credential,
      };
      const guarded = settle(
        Promise.resolve().then(() => this.socketFactory(request)),
      );
      let settled: Settled<ProviderSocketLike>;
      try {
        settled = await raceTimeoutAndStop(
          guarded,
          PROVIDER_PER_CALL_TIMEOUT_MS,
          "PROVIDER_TRANSPORT_TIMEOUT",
          stopDeferred.promise,
        );
      } catch (error) {
        void guarded.then((late) => {
          if (late.ok && isProviderSocketLike(late.value)) {
            void closeSocketBestEffort(late.value, PROVIDER_STOP_TIMEOUT_MS);
          }
        });
        if (isStoppedError(error)) throw error;
        throw new ProviderTransportError("PROVIDER_TRANSPORT_TIMEOUT");
      }
      if (!settled.ok || !isProviderSocketLike(settled.value)) {
        throw new ProviderTransportError("PROVIDER_TRANSPORT_START_FAILED");
      }
      const socket = settled.value;
      if (this.state !== "starting") {
        void closeSocketBestEffort(socket, PROVIDER_STOP_TIMEOUT_MS);
        throw new ProviderTransportError("PROVIDER_TRANSPORT_STOPPED");
      }
      const listener: ProviderSocketMessageListener = (event) => {
        this.handleSocketMessage(event);
      };
      try {
        socket.addEventListener("message", listener);
      } catch {
        void closeSocketBestEffort(socket, PROVIDER_STOP_TIMEOUT_MS);
        throw new ProviderTransportError("PROVIDER_TRANSPORT_START_FAILED");
      }
      this.socket = socket;
      this.messageListener = listener;
      this.state = "started";
    } catch (error) {
      if (this.state === "starting") this.state = "idle";
      throw error;
    } finally {
      this.pendingStops.delete(stopDeferred);
    }
  }

  private readCredential(): string {
    const env = this.#env;
    if (env === null) {
      throw new ProviderTransportError("PROVIDER_CREDENTIAL_UNAVAILABLE");
    }
    const value = env[PROVIDER_CREDENTIAL_ENV_VAR];
    if (!isNonEmptyString(value)) {
      throw new ProviderTransportError("PROVIDER_CREDENTIAL_UNAVAILABLE");
    }
    return value;
  }

  private async runSend(
    payload: Uint8Array,
    circuit: CircuitBreaker,
    probe: boolean,
    stopDeferred: StopDeferred,
  ): Promise<void> {
    try {
      await this.executeSend(payload, circuit, probe, stopDeferred);
    } catch (error) {
      // A cancelled or interrupted probe must never leave the circuit stuck
      // half-open; revert to open so another new session may probe later.
      if (probe) abandonProbe(circuit);
      throw error;
    }
  }

  private async executeSend(
    payload: Uint8Array,
    circuit: CircuitBreaker,
    probe: boolean,
    stopDeferred: StopDeferred,
  ): Promise<void> {
    const startedAtMs = this.readClockMs();
    if (startedAtMs === null) {
      throw new ProviderTransportError("PROVIDER_TRANSPORT_FAILURE");
    }
    let attempt = 0;
    let lastFailure: ProviderTransportError | null = null;
    for (;;) {
      const socket = this.socket;
      if (socket === null || this.state !== "started") {
        throw new ProviderTransportError("PROVIDER_TRANSPORT_STOPPED");
      }
      const currentMs = this.readClockMs();
      if (currentMs === null) {
        lastFailure = new ProviderTransportError("PROVIDER_TRANSPORT_FAILURE");
        break;
      }
      const remaining =
        PROVIDER_TOTAL_OPERATION_BUDGET_MS - (currentMs - startedAtMs);
      if (remaining <= 0) {
        lastFailure =
          lastFailure ?? new ProviderTransportError("PROVIDER_TRANSPORT_TIMEOUT");
        break;
      }
      const attemptTimeout = Math.min(
        PROVIDER_PER_CALL_TIMEOUT_MS,
        remaining,
      );
      const outcome = await this.attemptSend(
        socket,
        payload,
        attemptTimeout,
        stopDeferred.promise,
      );
      if (outcome.kind === "accepted") {
        this.recordBreaker(circuit, false, probe);
        return;
      }
      if (outcome.kind === "acceptance_rejected") {
        this.recordBreaker(circuit, false, probe);
        throw outcome.error;
      }
      if (outcome.kind === "fatal") {
        this.recordBreaker(circuit, true, probe);
        throw outcome.error;
      }
      if (outcome.kind === "stopped") {
        throw outcome.error;
      }
      lastFailure = outcome.error;
      if (attempt >= PROVIDER_SEND_MAX_RETRIES) break;
      const delayMs = fullJitterDelayMs(attempt);
      const afterMs = this.readClockMs();
      if (afterMs === null) {
        lastFailure = new ProviderTransportError("PROVIDER_TRANSPORT_FAILURE");
        break;
      }
      if (
        afterMs - startedAtMs + delayMs >=
        PROVIDER_TOTAL_OPERATION_BUDGET_MS
      ) {
        break;
      }
      await waitForRetry(delayMs, stopDeferred.promise);
      attempt += 1;
    }
    this.recordBreaker(circuit, true, probe);
    throw new ProviderTransportError(
      lastFailure?.code === "PROVIDER_TRANSPORT_TIMEOUT"
        ? "PROVIDER_TRANSPORT_TIMEOUT"
        : "PROVIDER_TRANSPORT_FAILURE",
      { retryable: false },
    );
  }

  private async attemptSend(
    socket: ProviderSocketLike,
    payload: Uint8Array,
    timeoutMs: number,
    stopPromise: Promise<never>,
  ): Promise<SendOutcome> {
    const guarded = settle(
      Promise.resolve().then(() => socket.send(payload)),
    );
    let settled: Settled<void>;
    try {
      settled = await raceTimeoutAndStop(
        guarded,
        timeoutMs,
        "PROVIDER_TRANSPORT_TIMEOUT",
        stopPromise,
      );
    } catch (error) {
      if (isStoppedError(error)) {
        return {
          kind: "stopped",
          error: new ProviderTransportError("PROVIDER_TRANSPORT_STOPPED"),
        };
      }
      return {
        kind: "transient",
        error: new ProviderTransportError("PROVIDER_TRANSPORT_TIMEOUT"),
      };
    }
    if (settled.ok) return { kind: "accepted" };
    return classifySocketFailure(settled.error);
  }

  private recordBreaker(
    circuit: CircuitBreaker,
    failed: boolean,
    probe: boolean,
  ): void {
    const nowMs = this.readClockMs();
    recordSendOutcome(
      circuit,
      this.sessionId,
      failed,
      probe,
      nowMs ?? Number.MAX_SAFE_INTEGER,
    );
  }

  private async performStop(): Promise<void> {
    if (this.state !== "stopped") this.state = "stopping";
    const socket = this.socket;
    this.socket = null;
    this.detachMessageListener(socket);
    for (const pending of [...this.pendingStops]) {
      pending.cancel();
    }
    this.pendingStops.clear();
    this.usageListeners.clear();
    if (socket !== null) {
      await closeSocketBestEffort(socket, PROVIDER_STOP_TIMEOUT_MS);
    }
    this.state = "stopped";
  }

  private detachMessageListener(socket: ProviderSocketLike | null): void {
    const listener = this.messageListener;
    this.messageListener = null;
    if (socket === null || listener === null) return;
    try {
      socket.removeEventListener("message", listener);
    } catch {
      // Listener removal is best-effort during bounded shutdown.
    }
  }

  private handleSocketMessage(event: ProviderSocketMessageEvent): void {
    if (this.state !== "started") return;
    const observedAt = readObservedAt(this.clock);
    const raw = decodeSocketMessageData(event?.data);
    const sinkEvent = buildUsageSinkEvent(raw, this.sessionId, observedAt);
    const result = this.usageSink.applyUsageEvent(sinkEvent);
    if (!isRecord(result) || result.accepted !== true) return;
    const usageEvent = toProviderUsageEvent(sinkEvent, this.sessionId);
    if (usageEvent === null) return;
    this.notifyUsageListeners(usageEvent);
  }

  private notifyUsageListeners(event: ProviderUsageEvent): void {
    for (const listener of [...this.usageListeners]) {
      try {
        listener(event);
      } catch {
        // One listener failure never blocks intake or other listeners.
      }
    }
  }
}

/* -------------------------------------------------------------------------- */
/* Adapter factory                                                            */
/* -------------------------------------------------------------------------- */

function createProductionAdapter(
  selection: UnknownRecord & ProductionProviderAdapterSelection,
): ProviderTransport {
  assertServerRuntime();
  return new ProviderTransportHandle(
    "production",
    {
      sessionId: selection.sessionId,
      socketFactory: selection.socketFactory,
      clock: selection.clock,
      usageSink: selection.usageSink,
    },
    selection.env,
  );
}

function createTestAdapter(
  selection: UnknownRecord & TestProviderAdapterSelection,
): ProviderTransport {
  return new ProviderTransportHandle(
    "test",
    {
      sessionId: selection.sessionId,
      socketFactory: selection.socketFactory,
      clock: selection.clock,
      usageSink: selection.usageSink,
    },
    null,
  );
}

/**
 * Create the server-owned provider transport handle for an explicit adapter
 * selection.
 *
 * Selection is decided exclusively by the literal `selection.mode`:
 * `"production"` returns the server-only production adapter and `"test"`
 * returns the deterministic test adapter. Any other, empty or missing mode —
 * including a non-object selection — throws `PROVIDER_ADAPTER_INVALID`. No
 * environment flag, `NODE_ENV`, credential presence, or other heuristic ever
 * selects the test adapter.
 */
export function createProviderTransport(
  selection: ProviderAdapterSelection,
): ProviderTransport {
  const candidate: unknown = selection;
  if (!isRecord(candidate)) {
    throw new ProviderTransportError("PROVIDER_ADAPTER_INVALID");
  }
  const mode = candidate.mode;
  if (mode === "production") {
    assertCommonSelection(candidate);
    assertProductionSelection(candidate);
    return createProductionAdapter(candidate);
  }
  if (mode === "test") {
    assertCommonSelection(candidate);
    return createTestAdapter(candidate as UnknownRecord & TestProviderAdapterSelection);
  }
  throw new ProviderTransportError("PROVIDER_ADAPTER_INVALID");
}
