import { createBrowserMediaAdapter } from "./browserMediaAdapter";
import { createMediaCaptureController, type MediaCaptureController } from "./mediaCaptureController";

/**
 * The sole production wiring point between the guarded media controller
 * and the production browser-media adapter (MAMBO-69249-03-02:
 * "Make the guarded media controller the sole browser-side caller of
 * the production adapter"). This is the only module in this product
 * that ever calls `createBrowserMediaAdapter()`; every UI component that
 * needs capture must call this factory instead -- never
 * `createBrowserMediaAdapter()` or `navigator.mediaDevices` directly --
 * so the controller remains the only product code path that reaches the
 * production adapter. `tests/media/adapterSoleCaller.test.ts` sweeps the
 * committed source tree to confirm no other product module imports
 * `createBrowserMediaAdapter`.
 */
export function createProductionMediaCaptureController(): MediaCaptureController {
  return createMediaCaptureController(createBrowserMediaAdapter());
}
