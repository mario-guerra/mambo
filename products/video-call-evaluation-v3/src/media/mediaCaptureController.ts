import type { MediaAdapter } from "./browserMediaAdapter";
import { classifyAcquisitionError } from "./acquisitionErrorClassification";
import type { MediaSourceKind, MediaStreamLike, SourceState } from "./types";

/**
 * The per-request context the guarded media controller requires before
 * it will ever call into the adapter (MAMBO-69249-03-02 Technical:
 * "Require a selected source and current `capturePermitted === true`
 * before requesting media"). Deliberately carries no trust/`isTrusted`
 * field of any kind: trust is enforced entirely by the production UI
 * handler, against the original browser event, before this controller
 * is ever called -- this type gives no caller a way to substitute a
 * caller-supplied trust boolean for that check.
 */
export type MediaCaptureRequestContext = {
  /** Whether the participant has currently selected this source (microphone is always selected). */
  selected: boolean;
  /** The current runtime-validated readiness decision; must be exactly `true`. */
  capturePermitted: boolean;
};

export type MediaCaptureSnapshot = Readonly<Record<MediaSourceKind, SourceState>>;

export type MediaCaptureController = {
  getSnapshot(): MediaCaptureSnapshot;
  getState(source: MediaSourceKind): SourceState;
  /** `useSyncExternalStore`-compatible subscription: returns an unsubscribe function. */
  subscribe(listener: () => void): () => void;
  requestSource(source: MediaSourceKind, context: MediaCaptureRequestContext): Promise<void>;
  /** Idempotent: stops this source's live stream (if any) and transitions it to `"ended"`. Safe to call repeatedly or when nothing is active. */
  stopSource(source: MediaSourceKind): void;
  /**
   * Idempotent concurrent terminal transition, distinct from
   * `stopSource`: used when the current readiness decision is revoked
   * (`capturePermitted` is no longer `true`) while this source may still
   * be in flight or active. Supersedes any in-flight acquisition via the
   * same per-source token mechanism `stopSource` uses (a late-settling
   * resolution or rejection is dropped and any late-arriving stream is
   * released), stops any already-live stream, and transitions a
   * `"requesting"`/`"active"` source straight to `"blocked"` -- never
   * `"ended"` -- so the presented state distinguishes "this source or
   * its track ended" from "this was forcibly revoked because capture is
   * no longer permitted". A source already in a terminal state
   * (`not_requested`/`denied`/`ended`/`unavailable`/`blocked`) is left
   * unchanged. Safe to call repeatedly or when nothing is active.
   */
  revokeSource(source: MediaSourceKind): void;
};

const INITIAL_SNAPSHOT: MediaCaptureSnapshot = {
  microphone: "not_requested",
  camera: "not_requested",
  screen: "not_requested",
};

/**
 * The guarded browser-media state machine (MAMBO-69249-03-02): owns
 * independent per-source presentation state for microphone, camera, and
 * screen and is the sole product-code caller of the injected
 * `MediaAdapter` (production wiring lives in
 * `productionMediaCaptureController.ts`, the sole call site that ever
 * constructs a production adapter).
 *
 * Acquisition-failure handling implements the verified classification
 * `acquisitionErrorClassification.ts` establishes: a `"denied"`
 * classification sets `"denied"`; `"unavailable"` sets `"unavailable"`;
 * `"abort"` restores `"not_requested"`; `"unknown"` fails closed to
 * `"blocked"`.
 *
 * Every in-flight request is tracked with a per-source monotonically
 * increasing token. Any concurrent terminal transition (`stopSource` ->
 * `"ended"`, an explicit participant/component-driven stop; or
 * `revokeSource` -> `"blocked"`, a forced revocation because the current
 * readiness decision no longer permits capture) increments that token
 * immediately; when a pending acquisition later settles (resolves or
 * rejects) and finds its token stale, it is a no-op -- it neither
 * overwrites the concurrent terminal state nor leaves an orphaned stream
 * running (a late-resolving success is stopped via the adapter instead
 * of being presented as active). This is exactly the "acquisition abort
 * restores `not_requested` unless a concurrent terminal transition
 * determines `ended` or `blocked`" requirement: when no concurrent
 * transition has superseded the token, an `"abort"` classification
 * restores `"not_requested"`; when one has, the stale resolution is
 * dropped entirely and the concurrent transition's state (`"ended"` or
 * `"blocked"`) stands.
 */
export function createMediaCaptureController(adapter: MediaAdapter): MediaCaptureController {
  let snapshot: MediaCaptureSnapshot = INITIAL_SNAPSHOT;
  const streams: Partial<Record<MediaSourceKind, MediaStreamLike>> = {};
  const tokens: Record<MediaSourceKind, number> = { microphone: 0, camera: 0, screen: 0 };
  const listeners = new Set<() => void>();

  function setState(source: MediaSourceKind, next: SourceState): void {
    if (snapshot[source] === next) {
      return;
    }
    snapshot = { ...snapshot, [source]: next };
    for (const listener of listeners) {
      listener();
    }
  }

  function acquire(source: MediaSourceKind): Promise<MediaStreamLike> {
    if (source === "microphone") {
      return adapter.requestMicrophone();
    }
    if (source === "camera") {
      return adapter.requestCamera();
    }
    return adapter.requestScreen();
  }

  function attachEndedListener(source: MediaSourceKind, stream: MediaStreamLike, token: number): void {
    for (const track of stream.getTracks()) {
      track.addEventListener("ended", () => {
        // A track-ended event from a stream this source has since moved
        // on from (a newer request, an explicit stop) must never
        // overwrite whatever terminal transition already superseded it.
        if (tokens[source] !== token) {
          return;
        }
        adapter.stopStream(stream);
        delete streams[source];
        setState(source, "ended");
      });
    }
  }

  async function requestSource(source: MediaSourceKind, context: MediaCaptureRequestContext): Promise<void> {
    if (context.selected !== true || context.capturePermitted !== true) {
      return;
    }
    const current = snapshot[source];
    if (current === "requesting" || current === "active") {
      return;
    }

    const token = ++tokens[source];
    setState(source, "requesting");

    let stream: MediaStreamLike;
    try {
      stream = await acquire(source);
    } catch (error) {
      if (tokens[source] !== token) {
        // Superseded by a concurrent terminal transition while this
        // acquisition was still in flight: that transition already owns
        // this source's state; this stale rejection must not overwrite it.
        return;
      }
      const classification = classifyAcquisitionError(error);
      if (classification === "denied") {
        setState(source, "denied");
      } else if (classification === "unavailable") {
        setState(source, "unavailable");
      } else if (classification === "abort") {
        setState(source, "not_requested");
      } else {
        setState(source, "blocked");
      }
      return;
    }

    if (tokens[source] !== token) {
      // Superseded while the acquisition was resolving: never present a
      // stream as active once something else already moved this source
      // on. Release what was just acquired so no track is left running
      // unaccounted for.
      adapter.stopStream(stream);
      return;
    }

    streams[source] = stream;
    attachEndedListener(source, stream, token);
    setState(source, "active");
  }

  function stopSource(source: MediaSourceKind): void {
    tokens[source] += 1;
    const stream = streams[source];
    delete streams[source];
    adapter.stopStream(stream);
    const current = snapshot[source];
    if (current === "active" || current === "requesting") {
      setState(source, "ended");
    }
  }

  function revokeSource(source: MediaSourceKind): void {
    tokens[source] += 1;
    const stream = streams[source];
    delete streams[source];
    adapter.stopStream(stream);
    const current = snapshot[source];
    if (current === "active" || current === "requesting") {
      setState(source, "blocked");
    }
  }

  return {
    getSnapshot: () => snapshot,
    getState: (source) => snapshot[source],
    subscribe(listener) {
      listeners.add(listener);
      return () => listeners.delete(listener);
    },
    requestSource,
    stopSource,
    revokeSource,
  };
}
