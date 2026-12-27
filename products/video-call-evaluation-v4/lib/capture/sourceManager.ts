/**
 * VERIFIED-FACTS — MAMBO-4752-10-CAPTURECORE (C9 browser capture state
 * machine and source-generation layer).
 *
 * Facts read from the pinned-base tree 63da85f before authoring this module
 * (see `docs/reports/MAMBO-4752-10-verified-facts.md`):
 *
 * - Shared closed vocabularies: `products/video-call-evaluation-v4/lib/contracts/index.ts:60-64`
 *   (`ReadinessDecision`), `:103-115` (`Phase`), and `:134-141` (`SourceState`).
 * - Relay cadence constants mirrored for C9 visual sampling:
 *   `products/video-call-evaluation-v4/lib/relay/acceptance.ts:131`
 *   (`RELAY_VISUAL_MIN_INTERVAL_MS = 10_000`),
 *   `:134` (`RELAY_VISUAL_WINDOW_MS = 60_000`), and
 *   `:137` (`RELAY_VISUAL_MAX_PER_WINDOW = 6`); the counting semantics
 *   (inclusive rolling window at `:448-453` and strict minimum interval at
 *   `:561-563`) are mirrored so an emitted sample is acceptable to C8.
 * - Capture state vocabulary: `lib/contracts/index.ts:134-141` defines the
 *   seven independent states `not_requested | requesting | active | denied |
 *   ended | unavailable | blocked`.
 * - Node DOM exception / browser API boundaries are isolated behind
 *   `components/capture/CaptureAdapter.ts`; this module never references the
 *   browser media API directly.
 * - `.lockedfiles:5-18` protects none of `lib/capture/*` or
 *   `components/capture/*`.
 *
 * Fail-closed acquisition order (every check happens before any adapter
 * acquisition call, and every checked failure rejects with its stable code):
 * disposed -> disclosure accepted -> activation gesture trusted -> control
 * enabled and connected -> fresh authority snapshot -> readiness ->
 * session authority -> capture phase -> source selection -> duplicate source
 * request. The current `authorizationGeneration` is captured before the
 * adapter call; after the returned stream resolves, one synchronous
 * revalidation checks snapshot freshness and the captured generation,
 * readiness, session authority, selection, and phase. Any mismatch stops
 * every returned track synchronously, leaves the source `blocked`, keeps
 * relay eligibility false, emits `onInvalidated` when the source was not
 * already invalidated, and rejects `STALE_ACQUISITION_DISCARDED`.
 *
 * Bounded visual sampling is timer-driven for active camera/screen sources
 * only, shares one per-session rolling-window budget across both sources,
 * enforces at least 10,000 ms between samples and at most 6 samples per
 * rolling 60 s, and cancels its timer on invalidation, stop, source end,
 * relay failure, pagehide, and dispose. All timing comes from the adapter's
 * injected `nowMs()` clock; no ambient clock, storage, persistence, logging,
 * console, network, credential, or provider authority is used.
 */

import type {
  Phase,
  SourceState as ContractSourceState,
} from "../contracts";
import {
  classifyBrowserMediaError,
  isCaptureAdapterError,
  type MediaCaptureAdapter,
  type MediaStreamLike,
} from "../../components/capture/CaptureAdapter";

/** The three independent capture sources. */
export type SourceKind = "microphone" | "camera" | "screen";

/** Declared once so every consumer iterates the same three values in order. */
export const SOURCE_KINDS: readonly SourceKind[] = Object.freeze([
  "microphone",
  "camera",
  "screen",
]);

/** Independent per-source presentation state (shared contract vocabulary). */
export type SourceState = ContractSourceState;

/** Capture-relevant lifecycle phase, matching the shared `Phase` union. */
export type CapturePhase = Phase;

/** Per-source participant selection carried by the authority snapshot. */
export type CaptureSourceSelection = Readonly<Record<SourceKind, boolean>>;

/**
 * Caller-supplied authority snapshot. No upstream implementation is imported:
 * the caller reconciles it at least every 15 s from the session/readiness
 * authority, and C9 consumes only these verbatim fields.
 */
export type CaptureAuthoritySnapshot = {
  readonly sessionId: string;
  readonly authorizationGeneration: number;
  readonly phase: CapturePhase;
  readonly readinessCapturePermitted: boolean;
  readonly sessionAuthorityValid: boolean;
  readonly selection: CaptureSourceSelection;
};

/**
 * Genuine activation evidence supplied by the UI caller from the original
 * browser event and its control: trust requires a trusted event on an enabled,
 * connected control.
 */
export type ActivationGesture = {
  readonly isTrusted: boolean;
  readonly controlConnected: boolean;
  readonly controlDisabled: boolean;
};

/** Read-only per-source view returned by `getSourceView`. */
export type CaptureSourceView = {
  readonly kind: SourceKind;
  readonly state: SourceState;
  readonly liveTrack: boolean;
  readonly authorizationGeneration: number | null;
};

/** Why one source was synchronously invalidated. */
export type InvalidationCause =
  | "generation_changed"
  | "readiness_invalidated"
  | "session_authority_invalid"
  | "selection_changed"
  | "phase_disallowed"
  | "snapshot_stale"
  | "relay_failure"
  | "track_ended"
  | "source_stopped"
  | "stop_all"
  | "page_hide"
  | "disposed";

/**
 * Synchronous invalidation payload delivered to `onInvalidated`. Downstream
 * relay wiring uses it to gate envelopes and clear buffers; it carries only
 * opaque session/generation identifiers and a clock instant, never media.
 */
export type InvalidationEvent = {
  readonly source: SourceKind;
  readonly cause: InvalidationCause;
  readonly sessionId: string | null;
  readonly authorizationGeneration: number | null;
  readonly atMs: number;
};

/** One bounded visual sample event for an active camera/screen source. */
export type VisualSampleEvent = {
  readonly sessionId: string | null;
  readonly source: "camera" | "screen";
  readonly sequence: number;
  readonly authorizationGeneration: number | null;
  readonly sampledAtMs: number;
};

/** Stable capture error taxonomy. */
export const CAPTURE_ERROR_CODES = Object.freeze([
  "DISCLOSURE_REQUIRED",
  "SYNTHETIC_ACTIVATION_REJECTED",
  "CONTROL_DISABLED",
  "READINESS_BLOCKED",
  "SESSION_AUTHORITY_INVALID",
  "PHASE_CAPTURE_DISALLOWED",
  "SOURCE_NOT_SELECTED",
  "SOURCE_ALREADY_REQUESTING",
  "SOURCE_ALREADY_ACTIVE",
  "SOURCE_PERMISSION_DENIED",
  "SOURCE_UNAVAILABLE",
  "SOURCE_BLOCKED",
  "STALE_ACQUISITION_DISCARDED",
  "SNAPSHOT_STALE",
  "TRACK_ENDED",
  "RELAY_FAILURE",
  "DISPOSED",
] as const);

export type CaptureErrorCode = (typeof CAPTURE_ERROR_CODES)[number];

/** Typed capture rejection carrying one stable taxonomy code. */
export class CaptureError extends Error {
  readonly code: CaptureErrorCode;

  constructor(code: CaptureErrorCode, message?: string) {
    super(message ?? `capture rejected: ${code}`);
    this.name = "CaptureError";
    this.code = code;
  }
}

/** Type guard for `CaptureError`. */
export function isCaptureError(value: unknown): value is CaptureError {
  return value instanceof CaptureError;
}

/** Snapshot freshness bound: a snapshot older than 15,000 ms is stale. */
export const SNAPSHOT_FRESHNESS_MS = 15_000;

/** Minimum spacing between visual samples (N-04: at least 10 s). */
export const VISUAL_SAMPLE_MIN_INTERVAL_MS = 10_000;

/** Rolling visual cadence window (N-04: per 60 s). */
export const VISUAL_SAMPLE_WINDOW_MS = 60_000;

/** Maximum visual samples per rolling 60 s window per session. */
export const VISUAL_SAMPLE_MAX_PER_WINDOW = 6;

/** The only lifecycle phase in which capture and relay are permitted. */
export const CAPTURE_ALLOWED_PHASE: CapturePhase = "active";

const KNOWN_PHASES: ReadonlySet<string> = new Set<Phase>([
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
]);

const VISUAL_SOURCE_KINDS: readonly ("camera" | "screen")[] = Object.freeze([
  "camera",
  "screen",
]);

export type SourceManagerOptions = {
  readonly adapter: MediaCaptureAdapter;
  readonly onInvalidated?: (event: InvalidationEvent) => void;
  readonly onVisualSample?: (event: VisualSampleEvent) => void;
};

/** Overall read-only capture state returned by `getSnapshot`. */
export type CaptureManagerSnapshot = {
  readonly disclosureAccepted: boolean;
  readonly disposed: boolean;
  readonly sources: Readonly<Record<SourceKind, CaptureSourceView>>;
  readonly authority: CaptureAuthoritySnapshot | null;
  readonly authorityReceivedAtMs: number | null;
};

/** Public source-manager contract. */
export type SourceManager = {
  acknowledgeDisclosure(): void;
  requestSource(kind: SourceKind, gesture: ActivationGesture): Promise<void>;
  reconcile(snapshot: CaptureAuthoritySnapshot, receivedAtMs?: number): void;
  isRelayEligible(source: SourceKind, generation: number): boolean;
  getSourceView(kind: SourceKind): CaptureSourceView;
  getSnapshot(): CaptureManagerSnapshot;
  stopSource(kind: SourceKind): void;
  stopAll(): void;
  handleRelayFailure(source?: SourceKind): void;
  dispose(): void;
};

type SourceRecord = {
  state: SourceState;
  stream: MediaStreamLike | null;
  detachTrackEnded: (() => void) | null;
  /** Incremented on every acquisition start and every superseding transition. */
  token: number;
  /** Generation captured for the currently active stream, if any. */
  activeGeneration: number | null;
};

type EventContext = {
  readonly sessionId: string | null;
  readonly authorizationGeneration: number | null;
};

type UnknownRecord = Record<string, unknown>;

function isRecord(value: unknown): value is UnknownRecord {
  return typeof value === "object" && value !== null;
}

function isSourceKind(value: unknown): value is SourceKind {
  return value === "microphone" || value === "camera" || value === "screen";
}

function assertSourceKind(value: unknown): asserts value is SourceKind {
  if (!isSourceKind(value)) {
    throw new TypeError(`invalid capture source kind: ${String(value)}`);
  }
}

function isValidSelection(value: unknown): value is CaptureSourceSelection {
  if (!isRecord(value)) {
    return false;
  }
  return SOURCE_KINDS.every((kind) => typeof value[kind] === "boolean");
}

function isValidAuthoritySnapshot(
  value: unknown,
): value is CaptureAuthoritySnapshot {
  if (!isRecord(value)) {
    return false;
  }
  return (
    typeof value.sessionId === "string" &&
    value.sessionId.trim().length > 0 &&
    typeof value.authorizationGeneration === "number" &&
    Number.isSafeInteger(value.authorizationGeneration) &&
    value.authorizationGeneration >= 0 &&
    typeof value.phase === "string" &&
    KNOWN_PHASES.has(value.phase) &&
    typeof value.readinessCapturePermitted === "boolean" &&
    typeof value.sessionAuthorityValid === "boolean" &&
    isValidSelection(value.selection)
  );
}

function cloneSnapshot(
  snapshot: CaptureAuthoritySnapshot,
): CaptureAuthoritySnapshot {
  return Object.freeze({
    sessionId: snapshot.sessionId,
    authorizationGeneration: snapshot.authorizationGeneration,
    phase: snapshot.phase,
    readinessCapturePermitted: snapshot.readinessCapturePermitted,
    sessionAuthorityValid: snapshot.sessionAuthorityValid,
    selection: Object.freeze({
      microphone: snapshot.selection.microphone,
      camera: snapshot.selection.camera,
      screen: snapshot.selection.screen,
    }),
  });
}

function isGestureTrusted(gesture: unknown): boolean {
  if (!isRecord(gesture)) {
    return false;
  }
  return (gesture as { readonly isTrusted?: unknown }).isTrusted === true;
}

function isGestureControlEnabled(gesture: unknown): boolean {
  if (!isRecord(gesture)) {
    return false;
  }
  const candidate = gesture as {
    readonly controlConnected?: unknown;
    readonly controlDisabled?: unknown;
  };
  return (
    candidate.controlConnected === true && candidate.controlDisabled === false
  );
}

function rethrowAsync(error: unknown): void {
  queueMicrotask(() => {
    throw error;
  });
}

function hasLiveTrack(stream: MediaStreamLike | null): boolean {
  if (stream === null) {
    return false;
  }
  try {
    return stream.getTracks().some((track) => track.readyState === "live");
  } catch {
    return false;
  }
}

/**
 * Create the C9 browser capture state machine over an injected
 * `MediaCaptureAdapter`. Disclosure starts unaccepted; every state transition
 * is synchronous except the acquisition wait itself.
 */
export function createSourceManager(options: SourceManagerOptions): SourceManager {
  const { adapter, onInvalidated, onVisualSample } = options;

  let disclosureAccepted = false;
  let disposed = false;
  let authority: CaptureAuthoritySnapshot | null = null;
  let authorityReceivedAtMs: number | null = null;
  let detachPageHide: (() => void) | null = null;

  const records: Record<SourceKind, SourceRecord> = {
    microphone: {
      state: "not_requested",
      stream: null,
      detachTrackEnded: null,
      token: 0,
      activeGeneration: null,
    },
    camera: {
      state: "not_requested",
      stream: null,
      detachTrackEnded: null,
      token: 0,
      activeGeneration: null,
    },
    screen: {
      state: "not_requested",
      stream: null,
      detachTrackEnded: null,
      token: 0,
      activeGeneration: null,
    },
  };

  const visualSampleTimestamps: number[] = [];
  let visualSampleSequence = 0;
  let visualSampleCursor = 0;
  let visualTimer: ReturnType<typeof setTimeout> | null = null;

  function readNowMs(): number | null {
    try {
      const value = adapter.nowMs();
      return typeof value === "number" && Number.isFinite(value) ? value : null;
    } catch {
      return null;
    }
  }

  function notifyInvalidated(events: readonly InvalidationEvent[]): void {
    if (onInvalidated === undefined || events.length === 0) {
      return;
    }
    for (const event of events) {
      try {
        onInvalidated(event);
      } catch (error) {
        rethrowAsync(error);
      }
    }
  }

  function stopStreamSafely(stream: MediaStreamLike): void {
    try {
      adapter.stopStream(stream);
      return;
    } catch (error) {
      // A failing adapter must not leave a returned track live: stop each
      // track directly, then surface the adapter failure asynchronously so
      // cleanup paths stay synchronous and non-throwing.
      try {
        for (const track of stream.getTracks()) {
          track.stop();
        }
      } catch {
        // The stream itself is unreadable; nothing further can be stopped.
      }
      rethrowAsync(error);
    }
  }

  function detachTrackListeners(record: SourceRecord): void {
    const detach = record.detachTrackEnded;
    record.detachTrackEnded = null;
    if (detach === null) {
      return;
    }
    try {
      detach();
    } catch (error) {
      rethrowAsync(error);
    }
  }

  function activeVisualSources(): ("camera" | "screen")[] {
    return VISUAL_SOURCE_KINDS.filter((kind) => {
      const record = records[kind];
      return record.state === "active" && hasLiveTrack(record.stream);
    });
  }

  function pruneVisualTimestamps(nowMs: number): void {
    // Mirrors C8 relay cadence retention: a timestamp stays in the rolling
    // window while `now - timestamp <= 60_000`.
    while (
      visualSampleTimestamps.length > 0 &&
      nowMs - visualSampleTimestamps[0] > VISUAL_SAMPLE_WINDOW_MS
    ) {
      visualSampleTimestamps.shift();
    }
  }

  function requiredVisualDelay(nowMs: number): number {
    pruneVisualTimestamps(nowMs);
    let delay = 0;
    const last =
      visualSampleTimestamps.length > 0
        ? visualSampleTimestamps[visualSampleTimestamps.length - 1]
        : undefined;
    if (last !== undefined) {
      const intervalRemaining = VISUAL_SAMPLE_MIN_INTERVAL_MS - (nowMs - last);
      if (intervalRemaining > delay) {
        delay = intervalRemaining;
      }
    }
    if (visualSampleTimestamps.length >= VISUAL_SAMPLE_MAX_PER_WINDOW) {
      const oldest = visualSampleTimestamps[0];
      // Retention is inclusive at exactly the window edge, so the oldest
      // timestamp leaves the window at oldest + window + 1 ms.
      const windowRemaining =
        oldest + VISUAL_SAMPLE_WINDOW_MS + 1 - nowMs;
      if (windowRemaining > delay) {
        delay = windowRemaining;
      }
    }
    return delay;
  }

  function cancelVisualTimer(): void {
    if (visualTimer !== null) {
      clearTimeout(visualTimer);
      visualTimer = null;
    }
  }

  function scheduleVisualTimer(delayMs: number): void {
    if (visualTimer !== null) {
      clearTimeout(visualTimer);
    }
    const safeDelay = Math.max(0, Math.ceil(delayMs));
    visualTimer = setTimeout(handleVisualTimer, safeDelay);
  }

  function ensureVisualTimer(): void {
    if (
      disposed ||
      onVisualSample === undefined ||
      visualTimer !== null ||
      activeVisualSources().length === 0
    ) {
      return;
    }
    const nowMs = readNowMs();
    if (nowMs === null) {
      return;
    }
    let delay = requiredVisualDelay(nowMs);
    if (delay <= 0) {
      // First sample for a newly active visual source is bounded to at
      // least one full sampling interval after activation.
      delay = VISUAL_SAMPLE_MIN_INTERVAL_MS;
    }
    visualTimer = setTimeout(handleVisualTimer, delay);
  }

  function syncVisualTimer(): void {
    if (activeVisualSources().length === 0) {
      cancelVisualTimer();
    } else {
      ensureVisualTimer();
    }
  }

  function handleVisualTimer(): void {
    visualTimer = null;
    if (disposed) {
      return;
    }
    const activeSources = activeVisualSources();
    if (activeSources.length === 0) {
      return;
    }
    const nowMs = readNowMs();
    if (nowMs === null) {
      return;
    }
    const delay = requiredVisualDelay(nowMs);
    if (delay > 0) {
      scheduleVisualTimer(delay);
      return;
    }

    const source = activeSources[visualSampleCursor % activeSources.length];
    visualSampleCursor += 1;
    visualSampleTimestamps.push(nowMs);
    visualSampleSequence += 1;
    const event: VisualSampleEvent = Object.freeze({
      sessionId: authority?.sessionId ?? null,
      source,
      sequence: visualSampleSequence,
      authorizationGeneration: authority?.authorizationGeneration ?? null,
      sampledAtMs: nowMs,
    });

    // Schedule the next bounded tick before delivering the callback so an
    // exception in a consumer callback cannot stall the cadence.
    scheduleVisualTimer(
      requiredVisualDelay(nowMs) || VISUAL_SAMPLE_MIN_INTERVAL_MS,
    );
    if (onVisualSample !== undefined) {
      try {
        onVisualSample(event);
      } catch (error) {
        rethrowAsync(error);
      }
    }
  }

  function makeEvent(
    source: SourceKind,
    cause: InvalidationCause,
    context: EventContext | null,
  ): InvalidationEvent {
    const record = records[source];
    const nowMs = readNowMs();
    return Object.freeze({
      source,
      cause,
      sessionId:
        context !== null ? context.sessionId : authority?.sessionId ?? null,
      authorizationGeneration:
        context !== null
          ? context.authorizationGeneration
          : record.activeGeneration ?? authority?.authorizationGeneration ?? null,
      atMs: nowMs ?? 0,
    });
  }

  function invalidateSource(
    source: SourceKind,
    cause: InvalidationCause,
    nextState: "blocked" | "ended",
    context: EventContext | null,
  ): InvalidationEvent | null {
    const record = records[source];
    const wasLive =
      record.state === "requesting" ||
      record.state === "active" ||
      record.stream !== null;
    const stream = record.stream;
    record.token += 1;
    record.stream = null;
    record.activeGeneration = null;
    detachTrackListeners(record);
    if (stream !== null) {
      stopStreamSafely(stream);
    }
    if (!wasLive) {
      return null;
    }
    record.state = nextState;
    return makeEvent(source, cause, context);
  }

  function invalidateSources(
    sources: readonly SourceKind[],
    cause: InvalidationCause,
    nextState: "blocked" | "ended",
    context: EventContext | null,
  ): InvalidationEvent[] {
    const events: InvalidationEvent[] = [];
    for (const source of sources) {
      const event = invalidateSource(source, cause, nextState, context);
      if (event !== null) {
        events.push(event);
      }
    }
    syncVisualTimer();
    return events;
  }

  function handleTrackEnded(
    source: SourceKind,
    token: number,
    stream: MediaStreamLike,
  ): void {
    if (disposed) {
      return;
    }
    const record = records[source];
    if (
      record.token !== token ||
      record.stream !== stream ||
      record.state !== "active"
    ) {
      return;
    }
    const eventContext: EventContext = {
      sessionId: authority?.sessionId ?? null,
      authorizationGeneration:
        record.activeGeneration ?? authority?.authorizationGeneration ?? null,
    };
    record.token += 1;
    record.stream = null;
    record.activeGeneration = null;
    detachTrackListeners(record);
    record.state = "ended";
    stopStreamSafely(stream);
    syncVisualTimer();
    notifyInvalidated([makeEvent(source, "track_ended", eventContext)]);
  }

  function handlePageHide(): void {
    if (disposed) {
      return;
    }
    const events = invalidateSources(
      SOURCE_KINDS,
      "page_hide",
      "ended",
      null,
    );
    notifyInvalidated(events);
  }

  function isAuthorityFresh(nowMs: number | null): boolean {
    if (authority === null || authorityReceivedAtMs === null || nowMs === null) {
      return false;
    }
    const age = nowMs - authorityReceivedAtMs;
    return age >= 0 && age <= SNAPSHOT_FRESHNESS_MS;
  }

  function revalidationCause(
    kind: SourceKind,
    capturedSessionId: string,
    capturedGeneration: number,
    nowMs: number | null,
  ): InvalidationCause | null {
    if (authority === null || !isAuthorityFresh(nowMs)) {
      return "snapshot_stale";
    }
    if (authority.sessionId !== capturedSessionId) {
      return "session_authority_invalid";
    }
    if (authority.authorizationGeneration !== capturedGeneration) {
      return "generation_changed";
    }
    if (authority.readinessCapturePermitted !== true) {
      return "readiness_invalidated";
    }
    if (authority.sessionAuthorityValid !== true) {
      return "session_authority_invalid";
    }
    if (authority.selection[kind] !== true) {
      return "selection_changed";
    }
    if (authority.phase !== CAPTURE_ALLOWED_PHASE) {
      return "phase_disallowed";
    }
    return null;
  }

  function acquire(kind: SourceKind): Promise<MediaStreamLike> {
    if (kind === "microphone") {
      return adapter.getMicrophoneStream();
    }
    if (kind === "camera") {
      return adapter.getCameraStream();
    }
    return adapter.getScreenStream();
  }

  function acquisitionFailureCode(error: unknown): CaptureErrorCode {
    if (isCaptureAdapterError(error)) {
      return error.code;
    }
    return classifyBrowserMediaError(error);
  }

  function acknowledgeDisclosure(): void {
    if (disposed) {
      throw new CaptureError("DISPOSED", "capture source manager is disposed");
    }
    disclosureAccepted = true;
  }

  async function requestSource(
    kind: SourceKind,
    gesture: ActivationGesture,
  ): Promise<void> {
    assertSourceKind(kind);

    if (disposed) {
      throw new CaptureError("DISPOSED", "capture source manager is disposed");
    }
    if (!disclosureAccepted) {
      throw new CaptureError(
        "DISCLOSURE_REQUIRED",
        "capture disclosure must be acknowledged before requesting a source",
      );
    }
    if (!isGestureTrusted(gesture)) {
      throw new CaptureError(
        "SYNTHETIC_ACTIVATION_REJECTED",
        "capture activation requires a trusted browser event",
      );
    }
    if (!isGestureControlEnabled(gesture)) {
      throw new CaptureError(
        "CONTROL_DISABLED",
        "capture activation requires an enabled, connected control",
      );
    }

    const nowMs = readNowMs();
    if (authority === null || !isAuthorityFresh(nowMs)) {
      throw new CaptureError(
        "SNAPSHOT_STALE",
        "capture authority snapshot is absent or older than 15000 ms",
      );
    }
    const snapshot = authority;
    if (snapshot.readinessCapturePermitted !== true) {
      throw new CaptureError(
        "READINESS_BLOCKED",
        "readiness does not permit capture",
      );
    }
    if (snapshot.sessionAuthorityValid !== true) {
      throw new CaptureError(
        "SESSION_AUTHORITY_INVALID",
        "session authority is invalid",
      );
    }
    if (snapshot.phase !== CAPTURE_ALLOWED_PHASE) {
      throw new CaptureError(
        "PHASE_CAPTURE_DISALLOWED",
        `capture is disallowed in phase ${snapshot.phase}`,
      );
    }
    if (snapshot.selection[kind] !== true) {
      throw new CaptureError(
        "SOURCE_NOT_SELECTED",
        `capture source ${kind} is not selected`,
      );
    }

    const record = records[kind];
    if (record.state === "requesting") {
      throw new CaptureError(
        "SOURCE_ALREADY_REQUESTING",
        `capture source ${kind} is already requesting`,
      );
    }
    if (record.state === "active") {
      throw new CaptureError(
        "SOURCE_ALREADY_ACTIVE",
        `capture source ${kind} is already active`,
      );
    }

    // Capture the authorization generation before the adapter acquisition.
    const capturedSessionId = snapshot.sessionId;
    const capturedGeneration = snapshot.authorizationGeneration;
    const token = record.token + 1;
    record.token = token;
    record.state = "requesting";
    record.activeGeneration = null;

    let stream: MediaStreamLike;
    try {
      stream = await acquire(kind);
    } catch (error) {
      if (disposed) {
        throw new CaptureError(
          "DISPOSED",
          "capture source manager was disposed during acquisition",
        );
      }
      if (record.token !== token) {
        throw new CaptureError(
          "STALE_ACQUISITION_DISCARDED",
          `stale acquisition for ${kind} was superseded before rejection`,
        );
      }
      const code = acquisitionFailureCode(error);
      record.state =
        code === "SOURCE_PERMISSION_DENIED"
          ? "denied"
          : code === "SOURCE_UNAVAILABLE"
            ? "unavailable"
            : "blocked";
      record.activeGeneration = null;
      throw new CaptureError(code, `capture acquisition for ${kind} failed`);
    }

    if (disposed) {
      record.token += 1;
      stopStreamSafely(stream);
      throw new CaptureError(
        "DISPOSED",
        "capture source manager was disposed during acquisition",
      );
    }

    if (record.token !== token) {
      // Explicit stop / invalidation / disposal superseded this in-flight
      // acquisition while it was resolving. Stop every returned track and
      // preserve the superseding terminal state.
      stopStreamSafely(stream);
      throw new CaptureError(
        "STALE_ACQUISITION_DISCARDED",
        `stale acquisition for ${kind} was superseded before activation`,
      );
    }

    const failureCause = revalidationCause(
      kind,
      capturedSessionId,
      capturedGeneration,
      readNowMs(),
    );
    if (failureCause !== null) {
      record.token += 1;
      record.stream = null;
      record.activeGeneration = null;
      stopStreamSafely(stream);
      record.state = "blocked";
      syncVisualTimer();
      notifyInvalidated([
        makeEvent(kind, failureCause, {
          sessionId: capturedSessionId,
          authorizationGeneration: capturedGeneration,
        }),
      ]);
      throw new CaptureError(
        "STALE_ACQUISITION_DISCARDED",
        `authority changed during ${kind} acquisition`,
      );
    }

    if (!hasLiveTrack(stream)) {
      record.token += 1;
      record.stream = null;
      record.activeGeneration = null;
      stopStreamSafely(stream);
      record.state = "blocked";
      syncVisualTimer();
      notifyInvalidated([
        makeEvent(kind, "track_ended", {
          sessionId: capturedSessionId,
          authorizationGeneration: capturedGeneration,
        }),
      ]);
      throw new CaptureError(
        "TRACK_ENDED",
        `acquired ${kind} stream has no live track`,
      );
    }

    // Synchronous activation: attach ended observation, publish active state,
    // and start bounded visual sampling for camera/screen.
    record.stream = stream;
    record.activeGeneration = capturedGeneration;
    record.state = "active";
    try {
      const detach = adapter.attachTrackEnded(stream, () => {
        handleTrackEnded(kind, token, stream);
      });
      if (
        record.token !== token ||
        record.stream !== stream ||
        record.state !== "active"
      ) {
        // The stream ended synchronously while listeners were attached.
        detach();
        return;
      }
      record.detachTrackEnded = detach;
    } catch (error) {
      record.token += 1;
      record.stream = null;
      record.activeGeneration = null;
      record.state = "blocked";
      stopStreamSafely(stream);
      syncVisualTimer();
      notifyInvalidated([
        makeEvent(kind, "track_ended", {
          sessionId: capturedSessionId,
          authorizationGeneration: capturedGeneration,
        }),
      ]);
      rethrowAsync(error);
      throw new CaptureError(
        "SOURCE_BLOCKED",
        `failed to observe ended events for ${kind}`,
      );
    }
    syncVisualTimer();
  }

  function reconcile(
    snapshot: CaptureAuthoritySnapshot,
    receivedAtMs?: number,
  ): void {
    if (disposed) {
      return;
    }

    if (!isValidAuthoritySnapshot(snapshot)) {
      const previous = authority;
      const context: EventContext = {
        sessionId: previous?.sessionId ?? null,
        authorizationGeneration: previous?.authorizationGeneration ?? null,
      };
      const events = invalidateSources(
        SOURCE_KINDS,
        "session_authority_invalid",
        "blocked",
        context,
      );
      authority = null;
      authorityReceivedAtMs = null;
      notifyInvalidated(events);
      return;
    }

    const nowMs = readNowMs();
    const received =
      receivedAtMs === undefined
        ? nowMs
        : typeof receivedAtMs === "number" && Number.isFinite(receivedAtMs)
          ? receivedAtMs
          : null;
    const previous = authority;
    const next = cloneSnapshot(snapshot);

    if (
      previous !== null &&
      previous.sessionId !== next.sessionId
    ) {
      // Rolling sampling budget is per session; a new session starts fresh.
      visualSampleTimestamps.length = 0;
      visualSampleSequence = 0;
      visualSampleCursor = 0;
    }

    authority = next;
    authorityReceivedAtMs = received;

    const freshAtReceipt =
      nowMs !== null &&
      received !== null &&
      nowMs >= received &&
      nowMs - received <= SNAPSHOT_FRESHNESS_MS;
    if (!freshAtReceipt) {
      const events = invalidateSources(
        SOURCE_KINDS,
        "snapshot_stale",
        "blocked",
        {
          sessionId: previous?.sessionId ?? next.sessionId,
          authorizationGeneration:
            previous?.authorizationGeneration ?? next.authorizationGeneration,
        },
      );
      notifyInvalidated(events);
      return;
    }

    let globalCause: InvalidationCause | null = null;
    if (previous !== null) {
      if (previous.sessionId !== next.sessionId) {
        globalCause = "session_authority_invalid";
      } else if (
        previous.authorizationGeneration !== next.authorizationGeneration
      ) {
        globalCause = "generation_changed";
      } else if (next.readinessCapturePermitted !== true) {
        globalCause = "readiness_invalidated";
      } else if (next.sessionAuthorityValid !== true) {
        globalCause = "session_authority_invalid";
      } else if (next.phase !== CAPTURE_ALLOWED_PHASE) {
        globalCause = "phase_disallowed";
      }
    }

    const context: EventContext = {
      sessionId: previous?.sessionId ?? next.sessionId,
      authorizationGeneration:
        previous?.authorizationGeneration ?? next.authorizationGeneration,
    };

    const events: InvalidationEvent[] = [];
    for (const kind of SOURCE_KINDS) {
      const record = records[kind];
      const live =
        record.state === "requesting" ||
        record.state === "active" ||
        record.stream !== null;
      if (!live) {
        continue;
      }
      let cause: InvalidationCause | null = globalCause;
      if (cause === null && next.selection[kind] !== true) {
        cause = "selection_changed";
      }
      if (cause === null) {
        continue;
      }
      const event = invalidateSource(kind, cause, "blocked", context);
      if (event !== null) {
        events.push(event);
      }
    }
    syncVisualTimer();
    notifyInvalidated(events);
  }

  function isRelayEligible(source: SourceKind, generation: number): boolean {
    assertSourceKind(source);
    if (disposed) {
      return false;
    }

    const nowMs = readNowMs();
    if (authority === null || !isAuthorityFresh(nowMs)) {
      const context: EventContext = {
        sessionId: authority?.sessionId ?? null,
        authorizationGeneration: authority?.authorizationGeneration ?? null,
      };
      const events = invalidateSources(
        SOURCE_KINDS,
        "snapshot_stale",
        "blocked",
        context,
      );
      notifyInvalidated(events);
      return false;
    }

    if (typeof generation !== "number" || !Number.isSafeInteger(generation)) {
      return false;
    }
    if (authority.phase !== CAPTURE_ALLOWED_PHASE) {
      return false;
    }
    if (authority.readinessCapturePermitted !== true) {
      return false;
    }
    if (authority.sessionAuthorityValid !== true) {
      return false;
    }
    if (authority.selection[source] !== true) {
      return false;
    }
    const record = records[source];
    if (record.state !== "active" || record.stream === null) {
      return false;
    }
    if (!hasLiveTrack(record.stream)) {
      return false;
    }
    if (record.activeGeneration !== generation) {
      return false;
    }
    return authority.authorizationGeneration === generation;
  }

  function getSourceView(kind: SourceKind): CaptureSourceView {
    assertSourceKind(kind);
    const record = records[kind];
    const liveTrack =
      record.state === "active" && hasLiveTrack(record.stream);
    return Object.freeze({
      kind,
      state: record.state,
      liveTrack,
      authorizationGeneration: record.activeGeneration,
    });
  }

  function getSnapshot(): CaptureManagerSnapshot {
    const sources = Object.freeze({
      microphone: getSourceView("microphone"),
      camera: getSourceView("camera"),
      screen: getSourceView("screen"),
    });
    return Object.freeze({
      disclosureAccepted,
      disposed,
      sources,
      authority,
      authorityReceivedAtMs,
    });
  }

  function stopSource(kind: SourceKind): void {
    assertSourceKind(kind);
    if (disposed) {
      return;
    }
    const event = invalidateSource(kind, "source_stopped", "ended", null);
    syncVisualTimer();
    if (event !== null) {
      notifyInvalidated([event]);
    }
  }

  function stopAll(): void {
    if (disposed) {
      return;
    }
    const events = invalidateSources(SOURCE_KINDS, "stop_all", "ended", null);
    notifyInvalidated(events);
  }

  function handleRelayFailure(source?: SourceKind): void {
    if (source !== undefined) {
      assertSourceKind(source);
    }
    if (disposed) {
      return;
    }
    const targets = source === undefined ? SOURCE_KINDS : [source];
    const events = invalidateSources(targets, "relay_failure", "blocked", null);
    notifyInvalidated(events);
  }

  function dispose(): void {
    if (disposed) {
      return;
    }
    disposed = true;
    const context: EventContext = {
      sessionId: authority?.sessionId ?? null,
      authorizationGeneration: authority?.authorizationGeneration ?? null,
    };
    const events = invalidateSources(
      SOURCE_KINDS,
      "disposed",
      "blocked",
      context,
    );
    cancelVisualTimer();
    const detach = detachPageHide;
    detachPageHide = null;
    if (detach !== null) {
      try {
        detach();
      } catch (error) {
        rethrowAsync(error);
      }
    }
    authority = null;
    authorityReceivedAtMs = null;
    visualSampleTimestamps.length = 0;
    visualSampleSequence = 0;
    visualSampleCursor = 0;
    notifyInvalidated(events);
  }

  detachPageHide = adapter.attachPageHide(handlePageHide);

  return {
    acknowledgeDisclosure,
    requestSource,
    reconcile,
    isRelayEligible,
    getSourceView,
    getSnapshot,
    stopSource,
    stopAll,
    handleRelayFailure,
    dispose,
  };
}
