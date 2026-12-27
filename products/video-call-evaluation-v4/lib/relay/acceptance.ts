/**
 * VERIFIED-FACTS — MAMBO-4752-09-RELAYACCEPTANCE (component C8, relay
 * envelope acceptance predicate). Read directly from the live tree before
 * this module was written; every citation is `path:line` in this repository:
 *
 * 1. Existing session/readiness accessors:
 *    - `products/video-call-evaluation-v4/lib/session/repository.ts:69`
 *      (`SessionRepository`), `:237` (`getSession`), `:263` (`transition`).
 *    - `products/video-call-evaluation-v4/lib/session/lifecycle.ts:75-91`
 *      (`SessionRecord` carries `phase`, `authorizationGeneration`,
 *      `relayAuthorized`, `expiresAt`), `:175` (`parseSessionInstantMs`).
 *    - `products/video-call-evaluation-v4/lib/session/read-only-route.ts:470`
 *      (`ReadOnlySessionView`), `:503` (`loadReadOnlySessionView`).
 *    - `products/video-call-evaluation-v4/lib/readiness/evaluateReadiness.ts:643`
 *      (`evaluateReadiness`; canonical `capturePermitted` polarity at
 *      `:11-16` and `:640-641`),
 *      `products/video-call-evaluation-v4/app/api/readiness/check/route.ts:460`
 *      (`POST /api/readiness/check`). This predicate never re-evaluates
 *      readiness: it calls the injected `recheckReadiness` accessor and
 *      consumes only `capturePermitted`.
 * 2. Provider facts `openai_realtime` entries:
 *    - `products/video-call-evaluation-v4/lib/provider-facts/index.ts:19`
 *      (`providerId = "openai_realtime"`), `:206-211` (selected provider,
 *      model, transport), `:270-352` (the nine committed fact claims),
 *      `:429-500` (all ten capabilities `disabled`), `:502` (no tariffs),
 *      `:515-525` (`PROVIDER_FACT_RECORD`; recordId `openai_realtime` at
 *      `:517`), `:695-697` (`listTariffs`).
 *    - ABSENT FACT / FAIL-CLOSED: no committed provider-facts entry records
 *      an audio encoding bytes-per-second rate (the fact list at `:270-352`
 *      has only the nine `FACT_TOPICS` claims and `tariffs` at `:502` is
 *      empty). No figure is authored from memory here: `audioBytesPerSecond`
 *      is an injected `RelayAcceptanceDeps` input, and audio envelopes fail
 *      closed with `RELAY_ENVELOPE_INVALID` unless it is a positive finite
 *      number. No locked path is touched.
 * 3. Recovery auth helper:
 *    - `products/video-call-evaluation-v4/lib/capability/recovery.ts:232`
 *      (`RecoveryAuthority`), `:380` (`verifyRecoveryCookie`);
 *      `products/video-call-evaluation-v4/lib/session/read-only-route.ts:304`
 *      (`authorizeReadOnlyRequest`).
 * 4. N-05 limiter:
 *    - `products/video-call-evaluation-v4/lib/session/read-only-route.ts:259`
 *      (`createFixedWindowRateLimiter`), `:304` (`authorizeReadOnlyRequest`);
 *      `products/video-call-evaluation-v4/lib/session/runtime.ts:65-96`
 *      (shared recovery 10/min limiter); route limits at
 *      `app/api/readiness/check/route.ts:55`, `app/api/sessions/route.ts:74`,
 *      `app/api/sessions/[id]/lifecycle/route.ts:67`,
 *      `app/api/sessions/[id]/recovery/route.ts:41`,
 *      `app/api/sessions/[id]/snapshot/route.ts:39`.
 * 5. C6 usage sink:
 *    - `products/video-call-evaluation-v4/lib/spend/authority.ts:337`
 *      (`SpendAuthority`), `:422` (`applyUsageEvent`).
 * 6. C4 safe-end port:
 *    - `products/video-call-evaluation-v4/lib/session/lifecycle.ts:286-309`
 *      (the `active` -> `ending` authority-revoking edges for `end`,
 *      `cutoff`, `readiness_invalidated`, `session_authority_loss`, and
 *      `terminal_relay_failure`), `:385` (`applyTransition`);
 *      `products/video-call-evaluation-v4/lib/session/repository.ts:263`
 *      (`transition`).
 * 7. `.lockedfiles`:
 *    - `.lockedfiles:5-18` lists the protected globs. Neither
 *      `lib/relay/acceptance.ts` nor `lib/relay/acceptance.test.ts` matches
 *      any of them; no locked path is created, modified, or deleted.
 * 8. Registered command names:
 *    - `config/test-commands.v2.toml:115-128` registers install, build, test,
 *      and lint for `products/video-call-evaluation-v4`;
 *      `products/video-call-evaluation-v4/package.json:11-14` maps `build`,
 *      `test`, and `lint`;
 *      `products/video-call-evaluation-v4/vitest.config.ts:21-25` already
 *      collects `lib/**\/*.test.{ts,tsx}`.
 *
 * Contract mapping (architecture spec `docs/tickets/01a2a98d-6aac-7612-868b-8798da0bc650/spec.md:372-394`,
 * N-04 at `:65`, and the shared `RelayEnvelope` at
 * `products/video-call-evaluation-v4/lib/contracts/index.ts:170-182`):
 * - `RELAY_SESSION_INACTIVE`: no session view, non-`active` phase,
 *   `relayAuthorized !== true`, `now >= expiresAt`, unparseable clock or
 *   session expiry, or malformed session authority fields.
 * - `RELAY_GENERATION_STALE`: `meta.authorizationGeneration` differs from the
 *   session view's `authorizationGeneration`.
 * - `RELAY_READINESS_INVALID`: the injected canonical readiness recheck does
 *   not return `capturePermitted === true` (or throws / returns malformed).
 * - `RELAY_SOURCE_INELIGIBLE`: kind/source pairing, source selection, or
 *   source active-state fails, visual cadence is violated, or the optional
 *   C12 transmission-proof hook throws for an accepted visual.
 * - `RELAY_ENVELOPE_INVALID`: malformed metadata/payload, payload exceeds the
 *   N-04 byte cap (audio 64 KiB, visual 256 KiB), or audio duration derived
 *   from the injected verified bytes-per-second fact exceeds 1.0 s (including
 *   an absent or non-positive byte-rate fact, fail-closed).
 *
 * Determinism and data minimization: no network, filesystem, environment,
 * console, randomness, or ambient clock access. The predicate is synchronous
 * and retains no payload reference; the only module state is the process-local
 * per-session visual cadence map required by the ticket, which stores
 * server-clock timestamps only (never media bytes, never payload references).
 * Callers clear transient payload buffers with `zeroize` after send/discard.
 *
 * Validation order: structural metadata/payload validity is checked first
 * (`RELAY_ENVELOPE_INVALID`), then clock and session authority (including
 * `relayAuthorized` and expiry -> `RELAY_SESSION_INACTIVE`), then generation
 * (`RELAY_GENERATION_STALE`), readiness (`RELAY_READINESS_INVALID`), source
 * eligibility and visual cadence (`RELAY_SOURCE_INELIGIBLE`), then payload
 * bounds and audio duration (`RELAY_ENVELOPE_INVALID`). A structurally
 * invalid `RelayAcceptanceDeps` surface (missing/ill-typed accessors) throws
 * `TypeError` as a programming error; it never emits a fabricated rejection
 * code.
 */

import type {
  CreateSessionRequest,
  ErrorCode,
  Phase,
  RelayEnvelope as ContractRelayEnvelope,
  RelayKind,
  RelaySchemaVersion,
  RelaySource,
  SourceState,
} from "../contracts";
import { parseSessionInstantMs } from "../session/lifecycle";

export type { RelayKind, RelaySource };

/** N-04 audio envelope cap: 64 KiB. */
export const RELAY_AUDIO_MAX_BYTES = 64 * 1024;

/** N-04 visual envelope cap: 256 KiB. */
export const RELAY_VISUAL_MAX_BYTES = 256 * 1024;

/** N-04 audio envelope duration cap: 1.0 second. */
export const RELAY_AUDIO_MAX_DURATION_SECONDS = 1;

/** N-04 visual sampling interval: at least 10 s between accepted visuals. */
export const RELAY_VISUAL_MIN_INTERVAL_MS = 10_000;

/** N-04 visual cadence window: trailing 60 s. */
export const RELAY_VISUAL_WINDOW_MS = 60_000;

/** N-04 visual cadence cap: at most 6 accepted visuals per session per minute. */
export const RELAY_VISUAL_MAX_PER_WINDOW = 6;

/** The committed relay envelope schema version (`relay.v1`). */
const RELAY_ENVELOPE_SCHEMA_VERSION: RelaySchemaVersion = "relay.v1";

/**
 * The five stable typed rejection codes. The predicate emits no other
 * rejection shape, free-text message, or fallback code.
 */
export const RELAY_REJECTION_CODES = Object.freeze([
  "RELAY_SESSION_INACTIVE",
  "RELAY_GENERATION_STALE",
  "RELAY_READINESS_INVALID",
  "RELAY_SOURCE_INELIGIBLE",
  "RELAY_ENVELOPE_INVALID",
] as const);

export type RelayRejectionCode = Extract<
  ErrorCode,
  (typeof RELAY_REJECTION_CODES)[number]
>;

/** Shared relay envelope shape (contract `RelayEnvelope`). */
export type RelayEnvelope = ContractRelayEnvelope;

/**
 * Envelope metadata passed to `acceptEnvelope` separately from the transient
 * payload buffer. `capturedAtServerMonotonicHint` is contractually `never`
 * (client clocks are never authoritative) and is rejected when present.
 */
export type RelayEnvelopeMeta = Omit<ContractRelayEnvelope, "payload">;

/** Source selection accepted for a session (contract `sourceSelection`). */
export type RelaySourceSelection = CreateSessionRequest["sourceSelection"];

/** Per-source state snapshot consumed from the session relay view. */
export type RelaySourceStates = {
  readonly microphone?: SourceState;
  readonly camera?: SourceState;
  readonly screen?: SourceState;
};

/** Session relay view returned by the injected `getSessionView` accessor. */
export type RelaySessionView = {
  readonly phase: Phase;
  readonly authorizationGeneration: number;
  readonly relayAuthorized: boolean;
  readonly expiresAt: string;
  readonly sourceSelection: RelaySourceSelection;
  readonly sourceStates: RelaySourceStates;
};

/**
 * Result returned by the injected canonical readiness recheck. Only
 * `capturePermitted` is read; reason codes and every other readiness field
 * are ignored, never re-interpreted.
 */
export type ReadinessRecheckResult = {
  readonly capturePermitted: boolean;
};

/** Server-owned transmission proof passed to the optional C12 hook. */
export type RelayVisualTransmissionProof = {
  readonly sessionId: string;
  readonly kind: "visual";
  readonly source: RelaySource;
  readonly sequence: number;
  readonly authorizationGeneration: number;
  readonly acceptedAt: string;
};

/**
 * Injected dependency surface for `acceptEnvelope`:
 * - `now`: server clock returning a strict ISO-8601 UTC instant;
 * - `getSessionView`: session relay view accessor;
 * - `recheckReadiness`: canonical readiness accessor (verbatim
 *   `capturePermitted`);
 * - `audioBytesPerSecond`: verified audio encoding bytes-per-second fact;
 * - `onVisualTransmissionAccepted`: optional C12 transmission-proof hook
 *   invoked for each accepted visual with server metadata only.
 */
export type RelayAcceptanceDeps = {
  readonly now: () => string;
  readonly getSessionView: (sessionId: string) => RelaySessionView | null;
  readonly recheckReadiness: (
    sessionId: string,
    now: string,
  ) => ReadinessRecheckResult;
  readonly audioBytesPerSecond: number;
  readonly onVisualTransmissionAccepted?: (
    proof: RelayVisualTransmissionProof,
  ) => void;
};

/** Accepted envelope metadata (never contains the transient payload). */
export type RelayAcceptanceAccept = {
  readonly ok: true;
  readonly sessionId: string;
  readonly kind: RelayKind;
  readonly source: RelaySource;
  readonly sequence: number;
  readonly authorizationGeneration: number;
  readonly acceptedAt: string;
};

/** Typed rejection: exactly one of the five stable rejection codes. */
export type RelayAcceptanceReject = {
  readonly ok: false;
  readonly code: RelayRejectionCode;
};

export type RelayAcceptanceResult =
  | RelayAcceptanceAccept
  | RelayAcceptanceReject;

type UnknownRecord = Record<string, unknown>;

type ServerClockReading = {
  readonly iso: string;
  readonly ms: number;
};

type VisualCadenceState = {
  readonly generation: number;
  timestamps: number[];
};

/**
 * Process-local per-session visual cadence timestamps. Entries are keyed by
 * session id and reset when the session generation changes or the session is
 * observed inactive/expired. Only server-clock millisecond timestamps are
 * stored; no payload or media bytes are ever retained.
 */
const visualCadenceBySession = new Map<string, VisualCadenceState>();

const RELAY_META_KEYS: ReadonlySet<string> = new Set([
  "schema_version",
  "authorizationGeneration",
  "kind",
  "source",
  "sequence",
  "capturedAtServerMonotonicHint",
]);

function isRecord(value: unknown): value is UnknownRecord {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

function reject(code: RelayRejectionCode): RelayAcceptanceReject {
  return Object.freeze({ ok: false, code });
}

function resetVisualCadence(sessionId: string): void {
  visualCadenceBySession.delete(sessionId);
}

function assertDeps(value: unknown): asserts value is RelayAcceptanceDeps {
  if (!isRecord(value)) {
    throw new TypeError("RelayAcceptanceDeps must be an object");
  }
  if (typeof value.now !== "function") {
    throw new TypeError("RelayAcceptanceDeps.now must be a function");
  }
  if (typeof value.getSessionView !== "function") {
    throw new TypeError(
      "RelayAcceptanceDeps.getSessionView must be a function",
    );
  }
  if (typeof value.recheckReadiness !== "function") {
    throw new TypeError(
      "RelayAcceptanceDeps.recheckReadiness must be a function",
    );
  }
  if (
    value.onVisualTransmissionAccepted !== undefined &&
    typeof value.onVisualTransmissionAccepted !== "function"
  ) {
    throw new TypeError(
      "RelayAcceptanceDeps.onVisualTransmissionAccepted must be a function",
    );
  }
}

function readMeta(value: unknown): RelayEnvelopeMeta | null {
  if (!isRecord(value)) return null;
  for (const key of Object.keys(value)) {
    if (!RELAY_META_KEYS.has(key)) return null;
  }

  const schemaVersion = value.schema_version;
  if (schemaVersion !== RELAY_ENVELOPE_SCHEMA_VERSION) return null;

  const authorizationGeneration = value.authorizationGeneration;
  if (
    typeof authorizationGeneration !== "number" ||
    !Number.isSafeInteger(authorizationGeneration)
  ) {
    return null;
  }

  const kind = value.kind;
  if (kind !== "audio" && kind !== "visual") return null;

  const source = value.source;
  if (source !== "microphone" && source !== "camera" && source !== "screen") {
    return null;
  }

  const sequence = value.sequence;
  if (
    typeof sequence !== "number" ||
    !Number.isSafeInteger(sequence) ||
    sequence < 0
  ) {
    return null;
  }

  if (value.capturedAtServerMonotonicHint !== undefined) return null;

  return Object.freeze({
    schema_version: RELAY_ENVELOPE_SCHEMA_VERSION,
    authorizationGeneration,
    kind,
    source,
    sequence,
  });
}

function readClock(deps: RelayAcceptanceDeps): ServerClockReading | null {
  try {
    const raw: unknown = deps.now();
    if (typeof raw !== "string") return null;
    const ms = parseSessionInstantMs(raw);
    if (ms === null) return null;
    return { iso: new Date(ms).toISOString(), ms };
  } catch {
    return null;
  }
}

function readSessionView(
  deps: RelayAcceptanceDeps,
  sessionId: string,
): UnknownRecord | null {
  try {
    const value: unknown = deps.getSessionView(sessionId);
    return isRecord(value) ? value : null;
  } catch {
    return null;
  }
}

function isUsableExpiry(expiresAt: unknown, nowMs: number): boolean {
  const expiresAtMs = parseSessionInstantMs(expiresAt);
  return expiresAtMs !== null && nowMs < expiresAtMs;
}

function readinessPermitsCapture(
  deps: RelayAcceptanceDeps,
  sessionId: string,
  now: string,
): boolean {
  try {
    const result: unknown = deps.recheckReadiness(sessionId, now);
    if (!isRecord(result)) return false;
    return result.capturePermitted === true;
  } catch {
    return false;
  }
}

function sourceIsEligible(
  kind: RelayKind,
  source: RelaySource,
  view: UnknownRecord,
): boolean {
  const states = view.sourceStates;
  if (!isRecord(states)) return false;

  if (kind === "audio") {
    return source === "microphone" && states.microphone === "active";
  }

  if (source !== "camera" && source !== "screen") return false;
  const selection = view.sourceSelection;
  if (!isRecord(selection)) return false;
  return selection[source] === true && states[source] === "active";
}

function payloadWithinBounds(
  kind: RelayKind,
  byteLength: number,
  audioBytesPerSecond: number,
): boolean {
  if (kind === "visual") {
    return byteLength <= RELAY_VISUAL_MAX_BYTES;
  }

  if (byteLength > RELAY_AUDIO_MAX_BYTES) return false;
  if (
    typeof audioBytesPerSecond !== "number" ||
    !Number.isFinite(audioBytesPerSecond) ||
    audioBytesPerSecond <= 0
  ) {
    return false;
  }
  return (
    byteLength <= audioBytesPerSecond * RELAY_AUDIO_MAX_DURATION_SECONDS
  );
}

function pruneVisualTimestamps(
  timestamps: readonly number[],
  nowMs: number,
): number[] {
  return timestamps.filter((ts) => nowMs - ts <= RELAY_VISUAL_WINDOW_MS);
}

/**
 * Evaluate one relay envelope against the C8 acceptance predicate.
 *
 * Accepts only when: the session exists, `phase === "active"`,
 * `relayAuthorized === true`, `now < expiresAt`, the envelope generation
 * equals the session's current authorization generation, the injected
 * canonical readiness recheck returns `capturePermitted === true`, the
 * envelope schema/kind/source/sequence are well-formed, the selected source is
 * active and selected, payload bounds (audio 64 KiB / visual 256 KiB) and the
 * audio duration derived from the injected verified bytes-per-second fact
 * (<= 1.0 s) hold, and per-session visual cadence holds.
 *
 * Every rejection is `{ ok: false, code }` with exactly one of the five
 * `RelayRejectionCode` values. The payload is never retained, copied, or
 * mutated; the caller owns clearing it with `zeroize` after send/discard.
 */
export function acceptEnvelope(
  sessionId: string,
  meta: RelayEnvelopeMeta,
  payload: Uint8Array,
  deps: RelayAcceptanceDeps,
): RelayAcceptanceResult {
  assertDeps(deps);

  if (typeof sessionId !== "string" || sessionId.trim().length === 0) {
    return reject("RELAY_SESSION_INACTIVE");
  }

  const parsedMeta = readMeta(meta);
  if (parsedMeta === null || !(payload instanceof Uint8Array)) {
    return reject("RELAY_ENVELOPE_INVALID");
  }

  const clock = readClock(deps);
  if (clock === null) {
    resetVisualCadence(sessionId);
    return reject("RELAY_SESSION_INACTIVE");
  }

  const view = readSessionView(deps, sessionId);
  if (view === null) {
    resetVisualCadence(sessionId);
    return reject("RELAY_SESSION_INACTIVE");
  }

  const viewGeneration = view.authorizationGeneration;
  if (
    view.phase !== "active" ||
    view.relayAuthorized !== true ||
    typeof viewGeneration !== "number" ||
    !Number.isSafeInteger(viewGeneration) ||
    !isUsableExpiry(view.expiresAt, clock.ms)
  ) {
    resetVisualCadence(sessionId);
    return reject("RELAY_SESSION_INACTIVE");
  }

  const existingCadence = visualCadenceBySession.get(sessionId);
  if (
    existingCadence !== undefined &&
    existingCadence.generation !== viewGeneration
  ) {
    resetVisualCadence(sessionId);
  }

  if (parsedMeta.authorizationGeneration !== viewGeneration) {
    return reject("RELAY_GENERATION_STALE");
  }

  if (!readinessPermitsCapture(deps, sessionId, clock.iso)) {
    return reject("RELAY_READINESS_INVALID");
  }

  if (!sourceIsEligible(parsedMeta.kind, parsedMeta.source, view)) {
    return reject("RELAY_SOURCE_INELIGIBLE");
  }

  if (
    !payloadWithinBounds(
      parsedMeta.kind,
      payload.byteLength,
      deps.audioBytesPerSecond,
    )
  ) {
    return reject("RELAY_ENVELOPE_INVALID");
  }

  let retainedCadence: number[] | null = null;
  if (parsedMeta.kind === "visual") {
    const current = visualCadenceBySession.get(sessionId);
    const retained =
      current === undefined
        ? []
        : pruneVisualTimestamps(current.timestamps, clock.ms);

    if (current !== undefined) {
      if (retained.length === 0) {
        resetVisualCadence(sessionId);
      } else {
        current.timestamps = retained;
      }
    }

    const lastAccepted =
      retained.length > 0 ? retained[retained.length - 1] : undefined;
    if (
      lastAccepted !== undefined &&
      clock.ms - lastAccepted < RELAY_VISUAL_MIN_INTERVAL_MS
    ) {
      return reject("RELAY_SOURCE_INELIGIBLE");
    }
    if (retained.length >= RELAY_VISUAL_MAX_PER_WINDOW) {
      return reject("RELAY_SOURCE_INELIGIBLE");
    }
    retainedCadence = retained;
  }

  if (parsedMeta.kind === "visual") {
    const proof: RelayVisualTransmissionProof = Object.freeze({
      sessionId,
      kind: "visual",
      source: parsedMeta.source,
      sequence: parsedMeta.sequence,
      authorizationGeneration: parsedMeta.authorizationGeneration,
      acceptedAt: clock.iso,
    });
    if (deps.onVisualTransmissionAccepted !== undefined) {
      try {
        deps.onVisualTransmissionAccepted(proof);
      } catch {
        return reject("RELAY_SOURCE_INELIGIBLE");
      }
    }
  }

  if (parsedMeta.kind === "visual" && retainedCadence !== null) {
    retainedCadence.push(clock.ms);
    visualCadenceBySession.set(sessionId, {
      generation: viewGeneration,
      timestamps: retainedCadence,
    });
  }

  return Object.freeze({
    ok: true,
    sessionId,
    kind: parsedMeta.kind,
    source: parsedMeta.source,
    sequence: parsedMeta.sequence,
    authorizationGeneration: parsedMeta.authorizationGeneration,
    acceptedAt: clock.iso,
  });
}

/**
 * Overwrite every byte of the caller-supplied buffer with `0`.
 *
 * Mutates the provided view in place and returns nothing: no payload
 * reference is retained or returned, so callers clear transient media after
 * send or discard without creating another reference to the buffer. A
 * subarray view clears only the bytes it covers.
 */
export function zeroize(buffer: Uint8Array): void {
  if (!(buffer instanceof Uint8Array)) {
    throw new TypeError("zeroize requires a Uint8Array");
  }
  buffer.fill(0);
}
