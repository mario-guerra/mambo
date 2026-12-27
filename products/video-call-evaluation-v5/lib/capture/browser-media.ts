/**
 * Rehearsal v5 — browser media environment adapter (MAMBO-57569-03-F3).
 *
 * `createBrowserMediaEnvironment` wraps an injected `mediaDevices`-like
 * object into the internal `BrowserMediaEnvironment` port: microphone and
 * camera use `getUserMedia` with audio-only or video-only constraints and
 * screen uses `getDisplayMedia`. Track-ended listeners are attached and
 * detached through the same wrapper. There is no fallback API and no ambient
 * `navigator` access here: callers inject the browser surface, which keeps
 * this module deterministic and importable in the Node test environment.
 */

import type {
  BrowserMediaEnvironment,
  BrowserMediaStreamLike,
  BrowserMediaTrackLike,
  CaptureNavigationPort,
} from "./types";

/** Audio/video constraints passed to `getUserMedia`. */
export interface CaptureUserMediaConstraints {
  readonly audio: boolean;
  readonly video: boolean;
}

/** Display constraints passed to `getDisplayMedia`. */
export interface CaptureDisplayMediaConstraints {
  readonly video: boolean;
  readonly audio: boolean;
}

/** Structural browser `navigator.mediaDevices` surface consumed by the wrapper. */
export interface BrowserMediaDevicesLike {
  getUserMedia(
    constraints: CaptureUserMediaConstraints,
  ): Promise<BrowserMediaStreamLike>;
  getDisplayMedia?(
    constraints: CaptureDisplayMediaConstraints,
  ): Promise<BrowserMediaStreamLike>;
}

function unsupportedError(name: string): Error {
  const error = new Error(`browser media API unavailable: ${name}`);
  error.name = name;
  return error;
}

function readTracks(stream: BrowserMediaStreamLike): readonly BrowserMediaTrackLike[] {
  if (
    typeof stream === "object" &&
    stream !== null &&
    typeof stream.getTracks === "function"
  ) {
    const tracks = stream.getTracks();
    if (Array.isArray(tracks)) {
      return tracks;
    }
  }
  return [];
}

/**
 * Wraps a browser media-devices surface into the injected environment port.
 * The wrapper never reads storage, logs, or environment state.
 */
export function createBrowserMediaEnvironment(
  mediaDevices: BrowserMediaDevicesLike,
): BrowserMediaEnvironment {
  if (
    typeof mediaDevices !== "object" ||
    mediaDevices === null ||
    typeof mediaDevices.getUserMedia !== "function"
  ) {
    throw new TypeError(
      "BrowserMediaEnvironment requires a getUserMedia-capable mediaDevices object",
    );
  }
  return {
    requestUserMedia(source: "microphone" | "camera"): Promise<BrowserMediaStreamLike> {
      const constraints: CaptureUserMediaConstraints =
        source === "microphone"
          ? { audio: true, video: false }
          : { audio: false, video: true };
      return Promise.resolve(mediaDevices.getUserMedia(constraints));
    },
    requestDisplayMedia(): Promise<BrowserMediaStreamLike> {
      if (typeof mediaDevices.getDisplayMedia !== "function") {
        // Fail closed when the browser does not expose screen capture.
        return Promise.reject(unsupportedError("NotSupportedError"));
      }
      return Promise.resolve(
        mediaDevices.getDisplayMedia({ video: true, audio: false }),
      );
    },
    getTracks(stream: BrowserMediaStreamLike): readonly BrowserMediaTrackLike[] {
      return readTracks(stream);
    },
    stopTrack(track: BrowserMediaTrackLike): void {
      if (typeof track?.stop === "function") {
        track.stop();
      }
    },
    subscribeTrackEnded(
      track: BrowserMediaTrackLike,
      listener: () => void,
    ): () => void {
      if (
        typeof track?.addEventListener === "function" &&
        typeof track.removeEventListener === "function"
      ) {
        track.addEventListener("ended", listener);
        return () => {
          if (typeof track.removeEventListener === "function") {
            track.removeEventListener("ended", listener);
          }
        };
      }
      return () => {};
    },
  };
}

/** Structural target that dispatches page-hide lifecycle events. */
export interface BrowserPageHideTarget {
  addEventListener(type: "pagehide", listener: () => void): void;
  removeEventListener(type: "pagehide", listener: () => void): void;
}

/**
 * Wraps a browser page-hide target into the injected navigation port used for
 * navigation cleanup. The listener stops every active or pending source.
 */
export function createBrowserNavigationPort(
  target: BrowserPageHideTarget,
): CaptureNavigationPort {
  if (
    typeof target !== "object" ||
    target === null ||
    typeof target.addEventListener !== "function" ||
    typeof target.removeEventListener !== "function"
  ) {
    throw new TypeError(
      "BrowserNavigationPort requires an addEventListener-capable target",
    );
  }
  return {
    onPageHide(listener: () => void): () => void {
      target.addEventListener("pagehide", listener);
      return () => {
        target.removeEventListener("pagehide", listener);
      };
    },
  };
}
