/**
 * Rehearsal v5 — browser capture module public surface (MAMBO-57569-03-F3).
 *
 * Exports the injected browser-media and navigation ports together with the
 * `CaptureController` implementation. The frozen `CaptureController`,
 * `CaptureActivation`, `CaptureBeginResult`, `Clock`, `SourceKind`,
 * `SourceSelections`, and `SourceState` symbols are imported verbatim from
 * `lib/contracts` by consumers; this surface redeclares no seam type.
 * Browser-only: no Node built-ins, no server modules, no storage APIs.
 */

export {
  CAPTURE_ERROR_CODES,
  CAPTURE_INVALIDATION_REASONS,
  CAPTURE_PERMITTED_PHASES,
  CAPTURE_RECONCILIATION_INTERVAL_MS,
  CaptureError,
  VISUAL_SAMPLE_MAX_PER_WINDOW,
  VISUAL_SAMPLE_MIN_INTERVAL_MS,
  VISUAL_SAMPLE_WINDOW_MS,
  isCaptureError,
} from "./types";
export type {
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
  CaptureErrorCode,
  VisualSampleEvent,
} from "./types";
export {
  createBrowserMediaEnvironment,
  createBrowserNavigationPort,
} from "./browser-media";
export type {
  BrowserMediaDevicesLike,
  BrowserPageHideTarget,
  CaptureDisplayMediaConstraints,
  CaptureUserMediaConstraints,
} from "./browser-media";
export {
  CaptureControllerService,
  createCaptureController,
} from "./controller";
export type { CaptureControllerOptions } from "./controller";
