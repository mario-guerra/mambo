import type { MediaStreamLike } from "./types";

/**
 * Thrown by this adapter when the platform does not expose the browser
 * media API a request needs, so that a *verified* API absence is
 * classified deterministically as `"unavailable"`
 * (`acquisitionErrorClassification.ts`) rather than letting an unrelated
 * `TypeError` ("... is not a function") escape and be misclassified as
 * an unknown acquisition failure (MAMBO-69249-03-02 Technical: "verified
 * API absence ... become[s] unavailable").
 */
export class MediaApiUnavailableError extends Error {
  constructor(message: string) {
    super(message);
    this.name = "MediaApiUnavailableError";
  }
}

/**
 * The production browser-media adapter's seam
 * (MAMBO-69249-03-02 Technical: "Implement a production
 * `BrowserMediaAdapter` that encapsulates microphone, camera, and
 * display acquisition plus idempotent stream stopping"). The guarded
 * media controller (`mediaCaptureController.ts`) is the sole product
 * caller of an implementation of this interface, wired exclusively
 * through `productionMediaCaptureController.ts`'s
 * `createProductionMediaCaptureController` in product code
 * (`tests/media/adapterSoleCaller.test.ts` sweeps the source tree to
 * confirm no other product module ever imports
 * `createBrowserMediaAdapter`).
 */
export type MediaAdapter = {
  requestMicrophone(): Promise<MediaStreamLike>;
  requestCamera(): Promise<MediaStreamLike>;
  requestScreen(): Promise<MediaStreamLike>;
  /**
   * Stops every track of `stream`. Idempotent: safe to call repeatedly
   * on the same stream (a `MediaStreamTrack.stop()` call is itself a
   * no-op once the track's `readyState` is already `"ended"`, per the
   * Media Capture and Streams specification) and safe to call with
   * `undefined` (nothing to stop).
   */
  stopStream(stream: MediaStreamLike | undefined): void;
};

function requiredMediaDevices(): MediaDevices {
  if (typeof navigator === "undefined" || !navigator.mediaDevices) {
    throw new MediaApiUnavailableError("navigator.mediaDevices is not available in this browser");
  }
  return navigator.mediaDevices;
}

async function requestUserMedia(constraints: MediaStreamConstraints): Promise<MediaStreamLike> {
  const mediaDevices = requiredMediaDevices();
  if (typeof mediaDevices.getUserMedia !== "function") {
    throw new MediaApiUnavailableError("navigator.mediaDevices.getUserMedia is not available in this browser");
  }
  const stream = await mediaDevices.getUserMedia(constraints);
  return stream as unknown as MediaStreamLike;
}

async function requestDisplayMedia(constraints: DisplayMediaStreamOptions): Promise<MediaStreamLike> {
  const mediaDevices = requiredMediaDevices();
  if (typeof mediaDevices.getDisplayMedia !== "function") {
    throw new MediaApiUnavailableError("navigator.mediaDevices.getDisplayMedia is not available in this browser");
  }
  const stream = await mediaDevices.getDisplayMedia(constraints);
  return stream as unknown as MediaStreamLike;
}

/**
 * The sole production implementation of `MediaAdapter`. Requests only
 * the browser media a given selected source needs (microphone
 * acquisition never also requests video; camera acquisition never also
 * requests audio; screen acquisition uses `getDisplayMedia`, never
 * `getUserMedia`) -- MAMBO-69249-03-02 Technical: "The production
 * adapter requests only the browser media needed for the selected
 * source."
 */
export function createBrowserMediaAdapter(): MediaAdapter {
  return {
    requestMicrophone: () => requestUserMedia({ audio: true, video: false }),
    requestCamera: () => requestUserMedia({ audio: false, video: true }),
    requestScreen: () => requestDisplayMedia({ video: true }),
    stopStream(stream) {
      if (!stream) {
        return;
      }
      for (const track of stream.getTracks()) {
        track.stop();
      }
    },
  };
}
