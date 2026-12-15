import { useEffect, useMemo, useSyncExternalStore } from "react";
import type { MediaCaptureController, MediaCaptureSnapshot } from "@/src/media/mediaCaptureController";
import { createProductionMediaCaptureController } from "@/src/media/productionMediaCaptureController";
import { MEDIA_SOURCE_KINDS } from "@/src/media/types";

/**
 * The one hook `CaptureSetup.tsx` uses to obtain the guarded media
 * controller (MAMBO-69249-03-02). Constructs exactly one controller
 * (and, beneath it, exactly one production adapter) per mount via
 * `createProductionMediaCaptureController` -- never
 * `createBrowserMediaAdapter` directly -- and subscribes to it with
 * `useSyncExternalStore`, React's standard external-store integration,
 * so every independent per-source state transition re-renders the
 * component that displays it.
 *
 * Owns this controller's full lifecycle, including teardown
 * (MAMBO-69249-03-02 remediation, `media-lifecycle-revocation`): a real
 * component unmount (the participant navigates away from the setup
 * surface entirely) must never leave a live microphone/camera/screen
 * stream running, nor let a still-settling acquisition surface as
 * `"active"` after nothing is left mounted to present it. The cleanup
 * below calls the controller's own idempotent `stopSource` for every
 * source on unmount: this both stops any already-live stream via the
 * adapter and, via the controller's per-source request-token mechanism,
 * supersedes any acquisition still in flight so a later resolution or
 * rejection is dropped and any late-arriving stream is released rather
 * than presented or left running. (A readiness-driven revocation while
 * this hook's owning component stays mounted is a distinct case, handled
 * by `CaptureSetup`'s own effect calling `controller.revokeSource` --
 * this hook only owns the "this controller instance is going away"
 * teardown.)
 */
export function useMediaCaptureController(): { controller: MediaCaptureController; snapshot: MediaCaptureSnapshot } {
  const controller = useMemo(() => createProductionMediaCaptureController(), []);
  const snapshot = useSyncExternalStore(controller.subscribe, controller.getSnapshot, controller.getSnapshot);

  useEffect(() => {
    return () => {
      for (const source of MEDIA_SOURCE_KINDS) {
        controller.stopSource(source);
      }
    };
  }, [controller]);

  return { controller, snapshot };
}
