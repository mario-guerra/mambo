/**
 * Rehearsal v5 — browser capture controller (MAMBO-57569-03-F3).
 *
 * Implements the frozen `CaptureController` seam from `lib/contracts`:
 * `begin`, `stop`, and `stopAll`. The controller is browser-only and consumes
 * only injected ports: the browser media environment, a synchronous
 * authorization-context reader, the injected clock and scheduler, and an
 * optional navigation port. It imports no Node built-ins, server modules, or
 * storage APIs.
 *
 * Fail-closed acquisition order:
 *   1. genuine trusted activation and active user activation (synthetic or
 *      disabled activation rejects before any browser media API call);
 *   2. readiness `capturePermitted === true`, current session authority,
 *      current source selection (microphone required), permitted phase, and
 *      the caller's current authorization generation and selection revision;
 *   3. capture the authorization generation snapshot;
 *   4. invoke the browser media API;
 *   5. after resolution, perform exactly one synchronous revalidation against
 *      the current context; any mismatch stops every returned track
 *      immediately and leaves the source blocked, unsampled, and relay-ineligible.
 *
 * Microphone, camera, and screen are independent per-source machines over the
 * closed contract `SourceState` vocabulary. Authoritative change subscriptions,
 * the injected reconciliation scheduler, track-ended events, and page-hide
 * navigation cleanup all invalidate active or pending sources synchronously.
 */

import type {
  AuthorizationGeneration,
  CaptureActivation,
  CaptureBeginResult,
  CaptureController as CaptureControllerSeam,
  Clock,
  Metrics,
  SourceKind,
  SourceSelections,
  SourceState,
} from "../contracts";
import { SOURCE_KINDS, SOURCE_STATES } from "../contracts";
import type {
  BrowserMediaEnvironment,
  BrowserMediaStreamLike,
  BrowserMediaTrackLike,
  CaptureAuthorityPort,
  CaptureAuthorizationContext,
  CaptureInvalidationEvent,
  CaptureInvalidationReason,
  CaptureListener,
  CaptureNavigationPort,
  CaptureScheduledTask,
  CaptureScheduler,
  CaptureSnapshot,
  CaptureStateEvent,
  VisualSampleEvent,
} from "./types";
import {
  CAPTURE_ERROR_CODES,
  CAPTURE_PERMITTED_PHASES,
  CAPTURE_RECONCILIATION_INTERVAL_MS,
  CaptureError,
  VISUAL_SAMPLE_MAX_PER_WINDOW,
  VISUAL_SAMPLE_MIN_INTERVAL_MS,
  VISUAL_SAMPLE_WINDOW_MS,
  assertCaptureClock,
} from "./types";

export interface CaptureControllerOptions {
  readonly media: BrowserMediaEnvironment;
  readonly clock: Clock;
  readonly scheduler: CaptureScheduler;
  readonly authority: CaptureAuthorityPort;
  readonly navigation?: CaptureNavigationPort;
  readonly reconciliationIntervalMs?: number;
  readonly onVisualSample?: (event: VisualSampleEvent) => void;
  readonly onInvalidated?: (event: CaptureInvalidationEvent) => void;
  readonly metrics?: Metrics;
}

interface CapturedAuthoritySnapshot {
  readonly sessionId: string;
  readonly authorizationGeneration: AuthorizationGeneration;
  readonly selectionRevision: number;
  readonly selections: SourceSelections;
}

interface SourceRuntime {
  state: SourceState;
  authorizationGeneration: AuthorizationGeneration | null;
  selectionRevision: number | null;
  captured: CapturedAuthoritySnapshot | null;
  stream: BrowserMediaStreamLike | null;
  tracks: BrowserMediaTrackLike[];
  trackCleanups: (() => void)[];
  reconciliationTask: CaptureScheduledTask | null;
  requestToken: number;
  sent: boolean;
}

const SOURCE_STATE_SET: ReadonlySet<string> = new Set<string>(SOURCE_STATES);
const SOURCE_KIND_SET: ReadonlySet<string> = new Set<string>(SOURCE_KINDS);
const PERMITTED_PHASE_SET: ReadonlySet<string> = new Set<string>(
  CAPTURE_PERMITTED_PHASES,
);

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

function isSafeNonNegativeInteger(value: unknown): value is number {
  return (
    typeof value === "number" &&
    Number.isSafeInteger(value) &&
    value >= 0
  );
}

function isSourceKind(value: unknown): value is SourceKind {
  return typeof value === "string" && SOURCE_KIND_SET.has(value);
}

function readSelections(value: unknown): SourceSelections | null {
  if (!isPlainRecord(value)) {
    return null;
  }
  const microphone = value.microphone;
  const camera = value.camera;
  const screen = value.screen;
  if (
    typeof microphone !== "boolean" ||
    typeof camera !== "boolean" ||
    typeof screen !== "boolean"
  ) {
    return null;
  }
  return { microphone, camera, screen };
}

function readContext(
  authority: CaptureAuthorityPort,
): CaptureAuthorizationContext | null {
  let raw: unknown;
  try {
    raw = authority.readContext();
  } catch {
    return null;
  }
  if (!isPlainRecord(raw)) {
    return null;
  }
  if (
    !isNonEmptyString(raw.sessionId) ||
    !isSafeNonNegativeInteger(raw.authorizationGeneration) ||
    !isSafeNonNegativeInteger(raw.selectionRevision) ||
    typeof raw.phase !== "string" ||
    typeof raw.capturePermitted !== "boolean" ||
    typeof raw.sessionAuthorityCurrent !== "boolean"
  ) {
    return null;
  }
  const selections = readSelections(raw.sourceSelections);
  if (selections === null) {
    return null;
  }
  return {
    sessionId: raw.sessionId,
    authorizationGeneration: raw.authorizationGeneration,
    selectionRevision: raw.selectionRevision,
    phase: raw.phase as CaptureAuthorizationContext["phase"],
    capturePermitted: raw.capturePermitted,
    sessionAuthorityCurrent: raw.sessionAuthorityCurrent,
    sourceSelections: selections,
  };
}

function selectionSnapshot(selections: SourceSelections): SourceSelections {
  return {
    microphone: selections.microphone,
    camera: selections.camera,
    screen: selections.screen,
  };
}

function selectionsEqual(left: SourceSelections, right: SourceSelections): boolean {
  return (
    left.microphone === right.microphone &&
    left.camera === right.camera &&
    left.screen === right.screen
  );
}

function errorName(error: unknown): string {
  if (typeof error === "object" && error !== null) {
    const name = (error as { name?: unknown }).name;
    if (typeof name === "string") {
      return name;
    }
  }
  return "";
}

function classifyAcquisitionError(error: unknown): {
  readonly state: Extract<SourceState, "denied" | "unavailable" | "blocked">;
  readonly code: (typeof CAPTURE_ERROR_CODES)[number];
  readonly message: string;
} {
  const name = errorName(error);
  switch (name) {
    case "NotAllowedError":
    case "PermissionDeniedError":
      return {
        state: "denied",
        code: "permission_denied",
        message: "Browser media permission was denied.",
      };
    case "NotFoundError":
    case "DevicesNotFoundError":
    case "OverconstrainedError":
    case "NotReadableError":
    case "AbortError":
      return {
        state: "unavailable",
        code: "source_unavailable",
        message: "The requested capture source is unavailable.",
      };
    case "NotSupportedError":
    case "SecurityError":
      return {
        state: "blocked",
        code: "source_blocked",
        message: "The requested capture source is blocked by this browser.",
      };
    default:
      return {
        state: "unavailable",
        code: "source_unavailable",
        message: "The requested capture source could not be acquired.",
      };
  }
}

function compareContextToSnapshot(
  context: CaptureAuthorizationContext | null,
  snapshot: CapturedAuthoritySnapshot,
  source: SourceKind,
): CaptureInvalidationReason | null {
  if (context === null) {
    return "session_authority_invalid";
  }
  if (!isNonEmptyString(context.sessionId)) {
    return "session_authority_invalid";
  }
  if (context.sessionId !== snapshot.sessionId) {
    return "session_authority_invalid";
  }
  if (context.sessionAuthorityCurrent !== true) {
    return "session_authority_invalid";
  }
  if (context.authorizationGeneration !== snapshot.authorizationGeneration) {
    return "generation_changed";
  }
  if (context.capturePermitted !== true) {
    return "readiness_changed";
  }
  if (!PERMITTED_PHASE_SET.has(context.phase)) {
    return "phase_changed";
  }
  if (context.sourceSelections.microphone !== true) {
    return "selection_changed";
  }
  if (context.sourceSelections[source] !== true) {
    return "selection_changed";
  }
  if (context.selectionRevision !== snapshot.selectionRevision) {
    return "selection_changed";
  }
  if (!selectionsEqual(context.sourceSelections, snapshot.selections)) {
    return "selection_changed";
  }
  return null;
}

/**
 * Deterministic browser capture controller. One instance owns one session's
 * transient capture state; it never stores media, logs payloads, or touches
 * browser storage.
 */
export class CaptureControllerService implements CaptureControllerSeam {
  readonly #media: BrowserMediaEnvironment;
  readonly #clock: Clock;
  readonly #scheduler: CaptureScheduler;
  readonly #authority: CaptureAuthorityPort;
  readonly #navigation: CaptureNavigationPort | null;
  readonly #reconciliationIntervalMs: number;
  readonly #onVisualSample: ((event: VisualSampleEvent) => void) | null;
  readonly #onInvalidated: ((event: CaptureInvalidationEvent) => void) | null;
  readonly #metrics: Metrics | null;
  readonly #sources: Record<SourceKind, SourceRuntime>;
  readonly #listeners = new Set<CaptureListener>();
  readonly #sampleTimestamps: number[] = [];
  #sampleSequence = 0;
  #disposed = false;
  #unsubscribeAuthority: (() => void) | null = null;
  #unsubscribeNavigation: (() => void) | null = null;

  constructor(options: CaptureControllerOptions) {
    if (typeof options !== "object" || options === null) {
      throw new TypeError("CaptureController options must be an object");
    }
    assertCaptureClock(options.clock);
    if (
      typeof options.media !== "object" ||
      options.media === null ||
      typeof options.media.requestUserMedia !== "function" ||
      typeof options.media.requestDisplayMedia !== "function" ||
      typeof options.media.getTracks !== "function" ||
      typeof options.media.stopTrack !== "function" ||
      typeof options.media.subscribeTrackEnded !== "function"
    ) {
      throw new TypeError("CaptureController requires a BrowserMediaEnvironment");
    }
    if (
      typeof options.scheduler !== "object" ||
      options.scheduler === null ||
      typeof options.scheduler.schedule !== "function"
    ) {
      throw new TypeError("CaptureController requires a Scheduler");
    }
    if (
      typeof options.authority !== "object" ||
      options.authority === null ||
      typeof options.authority.readContext !== "function"
    ) {
      throw new TypeError("CaptureController requires a capture authority port");
    }
    if (
      options.reconciliationIntervalMs !== undefined &&
      (!Number.isFinite(options.reconciliationIntervalMs) ||
        options.reconciliationIntervalMs < 0)
    ) {
      throw new RangeError(
        "CaptureController reconciliationIntervalMs must be a finite non-negative number",
      );
    }

    this.#media = options.media;
    this.#clock = options.clock;
    this.#scheduler = options.scheduler;
    this.#authority = options.authority;
    this.#navigation = options.navigation ?? null;
    this.#reconciliationIntervalMs =
      options.reconciliationIntervalMs ?? CAPTURE_RECONCILIATION_INTERVAL_MS;
    this.#onVisualSample = options.onVisualSample ?? null;
    this.#onInvalidated = options.onInvalidated ?? null;
    this.#metrics = options.metrics ?? null;
    this.#sources = {
      microphone: createSourceRuntime(),
      camera: createSourceRuntime(),
      screen: createSourceRuntime(),
    };

    if (typeof this.#authority.subscribe === "function") {
      try {
        this.#unsubscribeAuthority = this.#authority.subscribe(() => {
          this.invalidate("authority_changed");
        });
      } catch {
        this.#unsubscribeAuthority = null;
      }
    }
    if (this.#navigation !== null) {
      try {
        this.#unsubscribeNavigation = this.#navigation.onPageHide(() => {
          this.#stopAllWithReason("navigation_cleanup");
        });
      } catch {
        this.#unsubscribeNavigation = null;
      }
    }
  }

  /* --------------------------------------------------------------------- */
  /* CaptureController seam                                                */
  /* --------------------------------------------------------------------- */

  async begin(
    source: SourceKind,
    activation: CaptureActivation,
    authorizationGeneration: AuthorizationGeneration,
    selectionRevision: number,
  ): Promise<CaptureBeginResult> {
    if (this.#disposed) {
      throw new CaptureError("disposed");
    }
    if (!isSourceKind(source)) {
      throw new CaptureError("invalid_source");
    }
    try {
      this.#assertGenuineActivation(activation);
    } catch (error) {
      this.#recordMetric("capture_before_readiness_rejections", 1);
      throw error;
    }
    if (!isSafeNonNegativeInteger(authorizationGeneration)) {
      throw new CaptureError("stale_authorization");
    }
    if (!isSafeNonNegativeInteger(selectionRevision)) {
      throw new CaptureError("stale_selection");
    }

    const runtime = this.#sources[source];
    if (runtime.state === "requesting") {
      throw new CaptureError("source_already_requesting");
    }
    if (runtime.state === "active") {
      throw new CaptureError("source_already_active");
    }

    const context = readContext(this.#authority);
    const precheck = this.#precheckContext(
      source,
      context,
      authorizationGeneration,
      selectionRevision,
    );
    if (precheck !== null) {
      if (
        precheck.code === "readiness_blocked" ||
        precheck.code === "session_authority_invalid"
      ) {
        this.#recordMetric("capture_before_readiness_rejections", 1);
      }
      throw precheck;
    }
    // `precheck` guarantees a fully-shaped context with matching revision and
    // selection; capture the generation snapshot before invoking the browser API.
    if (context === null) {
      throw new CaptureError("session_authority_invalid");
    }
    const captured: CapturedAuthoritySnapshot = {
      sessionId: context.sessionId,
      authorizationGeneration: context.authorizationGeneration,
      selectionRevision: context.selectionRevision,
      selections: selectionSnapshot(context.sourceSelections),
    };

    runtime.requestToken += 1;
    const token = runtime.requestToken;
    runtime.state = "requesting";
    runtime.authorizationGeneration = captured.authorizationGeneration;
    runtime.selectionRevision = captured.selectionRevision;
    runtime.captured = captured;
    runtime.sent = false;
    runtime.stream = null;
    runtime.tracks = [];

    let acquisition: Promise<BrowserMediaStreamLike>;
    try {
      acquisition =
        source === "screen"
          ? this.#media.requestDisplayMedia()
          : this.#media.requestUserMedia(source);
    } catch (error) {
      throw this.#failAcquisition(source, runtime, error);
    }

    let stream: BrowserMediaStreamLike;
    try {
      stream = await acquisition;
    } catch (error) {
      if (
        runtime.requestToken !== token ||
        runtime.state !== "requesting"
      ) {
        throw this.#errorForInactiveSource(runtime);
      }
      throw this.#failAcquisition(source, runtime, error);
    }

    // A stop, invalidation, or disposal during the pending acquisition: dispose
    // every returned track immediately and never activate the source.
    if (runtime.requestToken !== token || runtime.state !== "requesting") {
      this.#disposeStreamTracks(stream);
      this.#recordMetric("stale_acquisition_disposals", 1);
      return {
        source,
        state: runtime.state,
        authorizationGeneration: captured.authorizationGeneration,
        staleDisposed: true,
      };
    }

    const tracks = this.#readTracks(stream);
    if (tracks.length === 0) {
      this.#disposeStreamTracks(stream);
      const failure = this.#failAcquisition(
        source,
        runtime,
        Object.assign(new Error("capture stream contained no tracks"), {
          name: "NotFoundError",
        }),
      );
      throw failure;
    }

    // Exactly one synchronous post-resolution revalidation.
    const current = readContext(this.#authority);
    const mismatch = compareContextToSnapshot(current, captured, source);
    if (mismatch !== null) {
      this.#disposeTracks(tracks);
      runtime.stream = null;
      runtime.tracks = [];
      runtime.captured = null;
      runtime.selectionRevision = null;
      runtime.sent = false;
      this.#cancelReconciliation(runtime);
      this.#recordMetric("stale_acquisition_disposals", 1);
      this.#transition(
        source,
        runtime,
        "blocked",
        mismatch,
        captured.authorizationGeneration,
        { invalidation: true },
      );
      return {
        source,
        state: "blocked",
        authorizationGeneration: captured.authorizationGeneration,
        staleDisposed: true,
      };
    }

    runtime.stream = stream;
    runtime.tracks = [...tracks];
    runtime.trackCleanups = tracks.map((track) => {
      try {
        return this.#media.subscribeTrackEnded(track, () => {
          this.#handleTrackEnded(source, runtime, token);
        });
      } catch {
        return () => {};
      }
    });
    runtime.sent = false;
    this.#transition(
      source,
      runtime,
      "active",
      null,
      captured.authorizationGeneration,
      { invalidation: false },
    );
    this.#scheduleReconciliation(source, runtime, token);
    return {
      source,
      state: "active",
      authorizationGeneration: captured.authorizationGeneration,
      staleDisposed: false,
    };
  }

  stop(source: SourceKind): void {
    if (!isSourceKind(source)) {
      throw new CaptureError("invalid_source");
    }
    this.#stopSource(source, "stopped", "ended");
  }

  stopAll(): void {
    this.#stopAllWithReason("stopped");
  }

  /* --------------------------------------------------------------------- */
  /* Public server-agnostic extensions consumed by UI/relay orchestration  */
  /* --------------------------------------------------------------------- */

  get disposed(): boolean {
    return this.#disposed;
  }

  stateOf(source: SourceKind): SourceState {
    if (!isSourceKind(source)) {
      throw new CaptureError("invalid_source");
    }
    return this.#sources[source].state;
  }

  snapshot(): CaptureSnapshot {
    return {
      disposed: this.#disposed,
      sources: {
        microphone: this.#sources.microphone.state,
        camera: this.#sources.camera.state,
        screen: this.#sources.screen.state,
      },
    };
  }

  /** Subscribes to per-source state transitions. Returns an unsubscribe handle. */
  subscribe(listener: CaptureListener): () => void {
    if (typeof listener !== "function") {
      throw new TypeError("Capture listener must be a function");
    }
    this.#listeners.add(listener);
    return () => {
      this.#listeners.delete(listener);
    };
  }

  /**
   * Synchronously re-reads the authority context and invalidates every source
   * whose captured readiness, authority, selection, lifecycle, or generation
   * no longer matches. Used by authority subscriptions and callers reconciling
   * an authoritative snapshot.
   */
  invalidate(reason: CaptureInvalidationReason = "authority_changed"): void {
    if (this.#disposed) {
      return;
    }
    for (const source of SOURCE_KINDS) {
      const runtime = this.#sources[source];
      if (runtime.state !== "requesting" && runtime.state !== "active") {
        continue;
      }
      const captured = runtime.captured;
      if (captured === null) {
        this.#invalidateSource(source, runtime, reason);
        continue;
      }
      const current = readContext(this.#authority);
      const mismatch = compareContextToSnapshot(current, captured, source);
      if (mismatch !== null) {
        this.#invalidateSource(source, runtime, mismatch);
      }
    }
  }

  /**
   * True only while the source is active and the current authority context
   * still satisfies readiness, authority, selection, lifecycle, and generation.
   */
  isRelayEligible(source: SourceKind): boolean {
    if (!isSourceKind(source)) {
      return false;
    }
    const runtime = this.#sources[source];
    if (this.#disposed || runtime.state !== "active" || runtime.captured === null) {
      return false;
    }
    const current = readContext(this.#authority);
    return compareContextToSnapshot(current, runtime.captured, source) === null;
  }

  /**
   * Marks an active source as sent over the relay. Visual sampling omits
   * sources that have never been sent. Inactive sources are never marked.
   */
  markSourceSent(source: SourceKind): void {
    if (!isSourceKind(source)) {
      throw new CaptureError("invalid_source");
    }
    const runtime = this.#sources[source];
    if (runtime.state === "active") {
      runtime.sent = true;
    }
  }

  /**
   * Attempts one bounded visual sample. Returns `null` without emitting when
   * the source is unsupported (microphone), not active, unavailable/ended,
   * stale or unauthorized, not yet sent, or outside the sampling bounds.
   */
  sampleVisual(source: SourceKind): VisualSampleEvent | null {
    if (!isSourceKind(source)) {
      return null;
    }
    if (this.#disposed || (source !== "camera" && source !== "screen")) {
      return null;
    }
    const runtime = this.#sources[source];
    if (runtime.state !== "active" || runtime.captured === null) {
      return null;
    }
    if (runtime.sent !== true) {
      return null;
    }
    if (runtime.tracks.length === 0) {
      return null;
    }
    for (const track of runtime.tracks) {
      if (track.readyState === "ended") {
        return null;
      }
    }
    const current = readContext(this.#authority);
    if (compareContextToSnapshot(current, runtime.captured, source) !== null) {
      return null;
    }
    if (current === null) {
      return null;
    }
    const nowMs = this.#nowMs();
    if (nowMs === null) {
      return null;
    }
    const retained = this.#sampleTimestamps.filter(
      (timestamp) => nowMs - timestamp <= VISUAL_SAMPLE_WINDOW_MS,
    );
    this.#sampleTimestamps.length = 0;
    this.#sampleTimestamps.push(...retained);
    if (retained.length >= VISUAL_SAMPLE_MAX_PER_WINDOW) {
      return null;
    }
    const last = retained.length === 0 ? null : retained[retained.length - 1];
    if (last !== null && nowMs - last < VISUAL_SAMPLE_MIN_INTERVAL_MS) {
      return null;
    }
    this.#sampleTimestamps.push(nowMs);
    this.#sampleSequence += 1;
    const event: VisualSampleEvent = {
      sessionId: current.sessionId,
      source,
      sequence: this.#sampleSequence,
      authorizationGeneration: runtime.authorizationGeneration,
      sampledAtMs: nowMs,
    };
    if (this.#onVisualSample !== null) {
      try {
        this.#onVisualSample(event);
      } catch {
        // A presentation callback failure never alters capture state.
      }
    }
    return event;
  }

  /** Detaches subscriptions and stops every source. Subsequent begins reject. */
  dispose(): void {
    if (this.#disposed) {
      return;
    }
    this.#disposed = true;
    this.#stopAllWithReason("disposed");
    const unsubscribeAuthority = this.#unsubscribeAuthority;
    this.#unsubscribeAuthority = null;
    if (unsubscribeAuthority !== null) {
      try {
        unsubscribeAuthority();
      } catch {
        // Ignore unsubscribe failures during disposal.
      }
    }
    const unsubscribeNavigation = this.#unsubscribeNavigation;
    this.#unsubscribeNavigation = null;
    if (unsubscribeNavigation !== null) {
      try {
        unsubscribeNavigation();
      } catch {
        // Ignore unsubscribe failures during disposal.
      }
    }
    this.#listeners.clear();
  }

  /* --------------------------------------------------------------------- */
  /* Internal helpers                                                      */
  /* --------------------------------------------------------------------- */

  #stopAllWithReason(reason: CaptureInvalidationReason): void {
    for (const source of SOURCE_KINDS) {
      this.#stopSource(source, reason, "ended");
    }
  }

  #assertGenuineActivation(activation: CaptureActivation): void {
    if (typeof activation !== "object" || activation === null) {
      throw new CaptureError("activation_invalid");
    }
    const candidate = activation as {
      trusted?: unknown;
      userActivationActive?: unknown;
    };
    if (candidate.trusted !== true) {
      throw new CaptureError("synthetic_activation_rejected");
    }
    if (candidate.userActivationActive !== true) {
      throw new CaptureError("activation_disabled");
    }
  }

  #precheckContext(
    source: SourceKind,
    context: CaptureAuthorizationContext | null,
    authorizationGeneration: AuthorizationGeneration,
    selectionRevision: number,
  ): CaptureError | null {
    if (context === null) {
      return new CaptureError("session_authority_invalid");
    }
    if (!isNonEmptyString(context.sessionId)) {
      return new CaptureError("session_authority_invalid");
    }
    if (context.sessionAuthorityCurrent !== true) {
      return new CaptureError("session_authority_invalid");
    }
    if (context.capturePermitted !== true) {
      return new CaptureError("readiness_blocked");
    }
    if (!PERMITTED_PHASE_SET.has(context.phase)) {
      return new CaptureError("phase_not_permitted");
    }
    if (context.sourceSelections.microphone !== true) {
      return new CaptureError("microphone_required");
    }
    const selections = context.sourceSelections;
    if (selections[source] !== true) {
      return new CaptureError("source_not_selected");
    }
    if (context.authorizationGeneration !== authorizationGeneration) {
      return new CaptureError("stale_authorization");
    }
    if (context.selectionRevision !== selectionRevision) {
      return new CaptureError("stale_selection");
    }
    return null;
  }

  #failAcquisition(
    source: SourceKind,
    runtime: SourceRuntime,
    error: unknown,
  ): CaptureError {
    const classified = classifyAcquisitionError(error);
    runtime.stream = null;
    runtime.tracks = [];
    runtime.captured = null;
    runtime.selectionRevision = null;
    runtime.sent = false;
    this.#cancelReconciliation(runtime);
    this.#transition(source, runtime, classified.state, null, null, {
      invalidation: false,
    });
    return new CaptureError(classified.code, classified.message);
  }

  #errorForInactiveSource(runtime: SourceRuntime): CaptureError {
    if (this.#disposed) {
      return new CaptureError("disposed");
    }
    if (runtime.state === "blocked") {
      return new CaptureError("source_blocked");
    }
    return new CaptureError("source_unavailable");
  }

  #readTracks(stream: BrowserMediaStreamLike): readonly BrowserMediaTrackLike[] {
    let tracks: readonly BrowserMediaTrackLike[];
    try {
      tracks = this.#media.getTracks(stream);
    } catch {
      return [];
    }
    if (!Array.isArray(tracks)) {
      return [];
    }
    const seen = new Set<BrowserMediaTrackLike>();
    const unique: BrowserMediaTrackLike[] = [];
    for (const track of tracks) {
      if (typeof track === "object" && track !== null && !seen.has(track)) {
        seen.add(track);
        unique.push(track);
      }
    }
    return unique;
  }

  #disposeTracks(tracks: readonly BrowserMediaTrackLike[]): void {
    const seen = new Set<BrowserMediaTrackLike>();
    for (const track of tracks) {
      if (seen.has(track)) {
        continue;
      }
      seen.add(track);
      try {
        this.#media.stopTrack(track);
      } catch {
        // Every other track is still stopped even if one stop throws.
      }
    }
  }

  #disposeStreamTracks(stream: BrowserMediaStreamLike): void {
    this.#disposeTracks(this.#readTracks(stream));
  }

  #stopTrackHandles(runtime: SourceRuntime): void {
    for (const cleanup of runtime.trackCleanups) {
      try {
        cleanup();
      } catch {
        // Detaching a listener never blocks disposing tracks.
      }
    }
    runtime.trackCleanups = [];
  }

  #stopSourceStream(runtime: SourceRuntime): void {
    this.#cancelReconciliation(runtime);
    this.#stopTrackHandles(runtime);
    this.#disposeTracks(runtime.tracks);
    runtime.tracks = [];
    runtime.stream = null;
    runtime.sent = false;
  }

  #stopSource(
    source: SourceKind,
    reason: CaptureInvalidationReason,
    nextState: SourceState,
  ): void {
    const runtime = this.#sources[source];
    if (runtime.state !== "requesting" && runtime.state !== "active") {
      return;
    }
    const previous = runtime.state;
    const generation = runtime.authorizationGeneration;
    if (previous === "requesting") {
      // Invalidate the pending token so a late resolution is disposed.
      runtime.requestToken += 1;
      runtime.captured = null;
      runtime.selectionRevision = null;
    }
    this.#stopSourceStream(runtime);
    runtime.state = nextState;
    runtime.authorizationGeneration = null;
    runtime.captured = null;
    runtime.selectionRevision = null;
    this.#emitStateEvent(source, previous, nextState, reason, generation);
    this.#emitInvalidated(source, reason, nextState, generation);
  }

  #invalidateSource(
    source: SourceKind,
    runtime: SourceRuntime,
    reason: CaptureInvalidationReason,
  ): void {
    const previous = runtime.state;
    if (previous !== "active" && previous !== "requesting") {
      return;
    }
    const generation = runtime.authorizationGeneration;
    if (previous === "requesting") {
      runtime.requestToken += 1;
    } else {
      this.#stopSourceStream(runtime);
      this.#recordMetric("stale_acquisition_disposals", 1);
    }
    this.#cancelReconciliation(runtime);
    runtime.captured = null;
    runtime.selectionRevision = null;
    runtime.sent = false;
    runtime.state = "blocked";
    runtime.authorizationGeneration = null;
    this.#emitStateEvent(source, previous, "blocked", reason, generation);
    this.#emitInvalidated(source, reason, "blocked", generation);
  }

  #handleTrackEnded(
    source: SourceKind,
    runtime: SourceRuntime,
    token: number,
  ): void {
    if (this.#disposed) {
      return;
    }
    if (runtime.requestToken !== token || runtime.state !== "active") {
      return;
    }
    const previous = runtime.state;
    const generation = runtime.authorizationGeneration;
    this.#stopSourceStream(runtime);
    runtime.captured = null;
    runtime.selectionRevision = null;
    runtime.state = "ended";
    runtime.authorizationGeneration = null;
    this.#emitStateEvent(source, previous, "ended", "track_ended", generation);
    this.#emitInvalidated(source, "track_ended", "ended", generation);
  }

  #scheduleReconciliation(
    source: SourceKind,
    runtime: SourceRuntime,
    token: number,
  ): void {
    if (this.#reconciliationIntervalMs <= 0 || this.#disposed) {
      return;
    }
    this.#cancelReconciliation(runtime);
    try {
      runtime.reconciliationTask = this.#scheduler.schedule(
        this.#reconciliationIntervalMs,
        () => {
          runtime.reconciliationTask = null;
          if (
            this.#disposed ||
            runtime.requestToken !== token ||
            runtime.state !== "active" ||
            runtime.captured === null
          ) {
            return;
          }
          const current = readContext(this.#authority);
          const mismatch = compareContextToSnapshot(
            current,
            runtime.captured,
            source,
          );
          if (mismatch !== null) {
            this.#invalidateSource(source, runtime, mismatch);
            return;
          }
          this.#scheduleReconciliation(source, runtime, token);
        },
      );
    } catch {
      runtime.reconciliationTask = null;
    }
  }

  #cancelReconciliation(runtime: SourceRuntime): void {
    const task = runtime.reconciliationTask;
    runtime.reconciliationTask = null;
    if (task !== null) {
      try {
        task.cancel();
      } catch {
        // Cancelling an already settled task is a no-op.
      }
    }
  }

  #transition(
    source: SourceKind,
    runtime: SourceRuntime,
    nextState: SourceState,
    reason: CaptureInvalidationReason | null,
    generation: AuthorizationGeneration | null,
    options: { readonly invalidation: boolean },
  ): void {
    const previous = runtime.state;
    if (!SOURCE_STATE_SET.has(nextState)) {
      throw new RangeError("Source state must be a closed source state value");
    }
    runtime.state = nextState;
    if (generation !== null) {
      runtime.authorizationGeneration = generation;
    }
    this.#emitStateEvent(source, previous, nextState, reason, generation);
    if (options.invalidation && reason !== null) {
      this.#emitInvalidated(source, reason, nextState, generation);
    }
  }

  #emitStateEvent(
    source: SourceKind,
    previousState: SourceState,
    state: SourceState,
    reason: CaptureInvalidationReason | null,
    authorizationGeneration: AuthorizationGeneration | null,
  ): void {
    const event: CaptureStateEvent = {
      source,
      state,
      previousState,
      reason,
      authorizationGeneration,
    };
    for (const listener of [...this.#listeners]) {
      try {
        listener(event);
      } catch {
        // One subscriber failure never blocks state propagation.
      }
    }
  }

  #emitInvalidated(
    source: SourceKind,
    reason: CaptureInvalidationReason,
    state: SourceState,
    authorizationGeneration: AuthorizationGeneration | null,
  ): void {
    if (this.#onInvalidated === null) {
      return;
    }
    try {
      this.#onInvalidated({
        source,
        reason,
        state,
        authorizationGeneration,
      });
    } catch {
      // Invalidation delivery is best-effort and never alters capture state.
    }
  }

  #nowMs(): number | null {
    try {
      const now = this.#clock.nowServer();
      if (!(now instanceof Date) || !Number.isFinite(now.getTime())) {
        return null;
      }
      return now.getTime();
    } catch {
      return null;
    }
  }

  #recordMetric(name: "stale_acquisition_disposals" | "capture_before_readiness_rejections", value: number): void {
    if (this.#metrics === null) {
      return;
    }
    try {
      this.#metrics.record(name, value);
    } catch {
      // Observability is best-effort and never alters capture state.
    }
  }
}

function createSourceRuntime(): SourceRuntime {
  return {
    state: "not_requested",
    authorizationGeneration: null,
    selectionRevision: null,
    captured: null,
    stream: null,
    tracks: [],
    trackCleanups: [],
    reconciliationTask: null,
    requestToken: 0,
    sent: false,
  };
}

/** Constructs a browser capture controller over injected ports. */
export function createCaptureController(
  options: CaptureControllerOptions,
): CaptureControllerService {
  return new CaptureControllerService(options);
}

