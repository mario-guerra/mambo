/**
 * Typed media-source and source-state contracts (MAMBO-69249-03-02
 * Technical: "Implement typed media-source and source-state contracts
 * for microphone, camera, and screen").
 *
 * Spec basis: `docs/tickets/01a272c9-1aaa-7d78-a58d-8a4c3962b161/spec.md`'s
 * embedded `RehearsalMediaController` TLA+ module declares independent
 * `mic`/`camera`/`screen` variables, each ranging over an "off"/"on"-style
 * domain. This product's UI/UX requirement widens that binary domain to
 * the full set of independently observable presentation states a real
 * acquisition attempt can land in: `not_requested`, `requesting`,
 * `active`, `denied`, `ended`, `unavailable`, and `blocked`.
 */

/** The three independent capture sources this product's setup UI controls. */
export type MediaSourceKind = "microphone" | "camera" | "screen";

/** `MediaSourceKind`'s full domain, declared once so every consumer iterates the same three values in the same order. */
export const MEDIA_SOURCE_KINDS: readonly MediaSourceKind[] = ["microphone", "camera", "screen"] as const;

/**
 * Independent per-source presentation state
 * (MAMBO-69249-03-02 Technical: "Implement independent per-source
 * presentation states"):
 *
 * - `not_requested` — no acquisition has been attempted yet (or a prior
 *   attempt was aborted with nothing else superseding it).
 * - `requesting` — an acquisition is currently in flight.
 * - `active` — a live stream was acquired and has not yet ended or been
 *   stopped.
 * - `denied` — the platform rejected the request for a permission or
 *   policy reason.
 * - `ended` — a previously active stream ended, either because its
 *   track(s) fired a native `ended` event or because it was explicitly
 *   stopped.
 * - `unavailable` — the platform media API is verified absent, or the
 *   requested device is verified unavailable.
 * - `blocked` — either an unrecognized acquisition failure occurred and
 *   this source fails closed, or the current readiness decision was
 *   revoked (`capturePermitted` is no longer `true`) while this source
 *   was in flight or active, forcibly ending it via a concurrent
 *   terminal transition distinct from an explicit stop (`"ended"`).
 */
export type SourceState = "not_requested" | "requesting" | "active" | "denied" | "ended" | "unavailable" | "blocked";

/** `SourceState`'s full domain, declared once for exhaustive iteration/validation. */
export const ALL_SOURCE_STATES: readonly SourceState[] = [
  "not_requested",
  "requesting",
  "active",
  "denied",
  "ended",
  "unavailable",
  "blocked",
] as const;

/**
 * Minimal structural interface over a live `MediaStreamTrack` that the
 * guarded media controller depends on: stopping it and observing its
 * native `ended` event. A real `MediaStreamTrack` satisfies this
 * directly; deterministic tests substitute a plain object.
 */
export type MediaStreamTrackLike = {
  stop(): void;
  addEventListener(type: "ended", listener: () => void): void;
  removeEventListener(type: "ended", listener: () => void): void;
};

/**
 * Minimal structural interface over a live `MediaStream` that the
 * guarded media controller and production adapter depend on. A real
 * `MediaStream` satisfies this directly; deterministic tests substitute
 * a plain object exposing only `getTracks()`.
 */
export type MediaStreamLike = {
  getTracks(): MediaStreamTrackLike[];
};
