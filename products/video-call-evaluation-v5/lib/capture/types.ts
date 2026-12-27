/**
 * Rehearsal v5 — browser capture types and closed vocabulary
 * (MAMBO-57569-03-F3).
 *
 * The public `CaptureController` seam, `CaptureActivation`, `CaptureBeginResult`,
 * `Clock`, `SourceKind`, `SourceSelections`, and `SourceState` symbols are
 * imported verbatim from `lib/contracts`; this module only adds the internal
 * browser-environment and authorization-context ports the controller consumes.
 * It is browser-only: no Node built-ins, no server modules, no storage APIs.
 */

import type {
  AuthorizationGeneration,
  Clock,
  Phase,
  SourceKind,
  SourceSelections,
  SourceState,
} from "../contracts";

/** Injected browser media stream shape (structural subset of `MediaStream`). */
export interface BrowserMediaStreamLike {
  getTracks(): readonly BrowserMediaTrackLike[];
}

/** Injected browser track shape (structural subset of `MediaStreamTrack`). */
export interface BrowserMediaTrackLike {
  readonly kind?: string;
  readonly readyState?: string;
  stop(): void;
  addEventListener?(type: "ended", listener: () => void): void;
  removeEventListener?(type: "ended", listener: () => void): void;
}

/**
 * Injected internal media-environment port wrapping `getUserMedia`,
 * `getDisplayMedia`, and track lifecycle events. The controller never touches
 * ambient browser APIs directly, so every acquisition is deterministic in
 * tests and no implicit fallback exists.
 */
export interface BrowserMediaEnvironment {
  requestUserMedia(source: "microphone" | "camera"): Promise<BrowserMediaStreamLike>;
  requestDisplayMedia(): Promise<BrowserMediaStreamLike>;
  getTracks(stream: BrowserMediaStreamLike): readonly BrowserMediaTrackLike[];
  stopTrack(track: BrowserMediaTrackLike): void;
  subscribeTrackEnded(
    track: BrowserMediaTrackLike,
    listener: () => void,
  ): () => void;
}

/** Observable context the controller re-reads for every gate and revalidation. */
export interface CaptureAuthorizationContext {
  readonly sessionId: string;
  readonly authorizationGeneration: AuthorizationGeneration;
  readonly selectionRevision: number;
  readonly phase: Phase;
  /** Canonical readiness decision polarity: only literal `true` permits capture. */
  readonly capturePermitted: boolean;
  /** True only while the authoritative session authority is current. */
  readonly sessionAuthorityCurrent: boolean;
  readonly sourceSelections: SourceSelections;
}

/**
 * Injected authority context port. `readContext` is synchronous so the single
 * post-resolution revalidation is one synchronous section; `subscribe`, when
 * supplied, notifies the controller that authoritative state changed so
 * active or pending sources can be invalidated without polling.
 */
export interface CaptureAuthorityPort {
  readContext(): CaptureAuthorizationContext | null;
  subscribe?(listener: () => void): () => void;
}

/** Injected navigation port used for page-hide cleanup. */
export interface CaptureNavigationPort {
  onPageHide(listener: () => void): () => void;
}

/** Minimal scheduler port structurally compatible with the F2 `Scheduler`. */
export interface CaptureScheduledTask {
  cancel(): void;
}

/** Minimal scheduler port structurally compatible with the F2 `Scheduler`. */
export interface CaptureScheduler {
  schedule(delayMs: number, callback: () => void): CaptureScheduledTask;
}

/** Closed capture rejection codes. */
export const CAPTURE_ERROR_CODES = [
  "synthetic_activation_rejected",
  "activation_disabled",
  "activation_invalid",
  "readiness_blocked",
  "session_authority_invalid",
  "phase_not_permitted",
  "source_not_selected",
  "microphone_required",
  "stale_authorization",
  "stale_selection",
  "source_already_requesting",
  "source_already_active",
  "permission_denied",
  "source_unavailable",
  "source_blocked",
  "invalid_source",
  "disposed",
] as const;
export type CaptureErrorCode = (typeof CAPTURE_ERROR_CODES)[number];

/** Typed capture rejection with a fixed safe message per code. */
export class CaptureError extends Error {
  readonly code: CaptureErrorCode;

  constructor(code: CaptureErrorCode, message?: string) {
    super(message ?? `capture rejected: ${code}`);
    this.name = "CaptureError";
    this.code = code;
  }
}

export function isCaptureError(value: unknown): value is CaptureError {
  return value instanceof CaptureError;
}

/** Closed invalidation reasons emitted when a source stops being eligible. */
export const CAPTURE_INVALIDATION_REASONS = [
  "stale_acquisition",
  "authority_changed",
  "readiness_changed",
  "session_authority_invalid",
  "selection_changed",
  "phase_changed",
  "generation_changed",
  "snapshot_stale",
  "track_ended",
  "navigation_cleanup",
  "stopped",
  "disposed",
] as const;
export type CaptureInvalidationReason =
  (typeof CAPTURE_INVALIDATION_REASONS)[number];

/** One per-source state transition notification. */
export interface CaptureStateEvent {
  readonly source: SourceKind;
  readonly state: SourceState;
  readonly previousState: SourceState;
  readonly reason: CaptureInvalidationReason | null;
  readonly authorizationGeneration: AuthorizationGeneration | null;
}

/** Payload delivered to the optional invalidation callback (no media data). */
export interface CaptureInvalidationEvent {
  readonly source: SourceKind;
  readonly reason: CaptureInvalidationReason;
  readonly state: SourceState;
  readonly authorizationGeneration: AuthorizationGeneration | null;
}

/** Metadata-only visual sample event; never carries frames or raw media. */
export interface VisualSampleEvent {
  readonly sessionId: string;
  readonly source: "camera" | "screen";
  readonly sequence: number;
  readonly authorizationGeneration: AuthorizationGeneration | null;
  readonly sampledAtMs: number;
}

/** Read-only capture snapshot for presentation/orchestration. */
export interface CaptureSnapshot {
  readonly disposed: boolean;
  readonly sources: Readonly<Record<SourceKind, SourceState>>;
}

/** Lifecycle phases in which capture may acquire or hold a source. */
export const CAPTURE_PERMITTED_PHASES: readonly Phase[] = Object.freeze([
  "created",
  "active",
] as const);

/** Reconciliation cadence when no subscription notification arrives. */
export const CAPTURE_RECONCILIATION_INTERVAL_MS = 15_000;

/**
 * Bounded visual sampling policy: at least 10 seconds between samples and at
 * most 6 samples per rolling 60 seconds across camera and screen.
 */
export const VISUAL_SAMPLE_MIN_INTERVAL_MS = 10_000;
export const VISUAL_SAMPLE_WINDOW_MS = 60_000;
export const VISUAL_SAMPLE_MAX_PER_WINDOW = 6;

export type CaptureListener = (event: CaptureStateEvent) => void;

/** Validates the injected clock shape. */
export function assertCaptureClock(clock: unknown): asserts clock is Clock {
  if (
    typeof clock !== "object" ||
    clock === null ||
    typeof (clock as { nowServer?: unknown }).nowServer !== "function"
  ) {
    throw new TypeError("CaptureController requires a Clock");
  }
}
