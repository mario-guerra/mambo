import { MediaApiUnavailableError } from "./browserMediaAdapter";

/**
 * The four acquisition-failure outcome classes MAMBO-69249-03-02's
 * Technical section requires: "permission or policy rejection becomes
 * `denied`; verified API absence and device unavailability become
 * `unavailable`; acquisition abort restores `not_requested` unless a
 * concurrent terminal transition determines `ended` or `blocked`;
 * unknown failure fails closed as `blocked`." This type enumerates only
 * the classification itself; the controller (`mediaCaptureController.ts`)
 * owns mapping each class to the resulting `SourceState`, including the
 * concurrent-transition nuance for `"abort"`.
 */
export type AcquisitionErrorClass = "denied" | "unavailable" | "abort" | "unknown";

/**
 * Verified `DOMException` names a rejected `getUserMedia`/
 * `getDisplayMedia` promise carries when the user or a Permissions-Policy
 * restriction denies the request:
 *
 * - `NotAllowedError` — the user denied permission at the prompt, a
 *   persistent per-origin denial is in effect, or a Permissions-Policy
 *   (`camera`/`microphone`/`display-capture`) restriction applies.
 *   https://developer.mozilla.org/en-US/docs/Web/API/MediaDevices/getUserMedia#notallowederror
 *   https://developer.mozilla.org/en-US/docs/Web/API/MediaDevices/getDisplayMedia#notallowederror
 * - `SecurityError` — user-media support is disabled for the current
 *   document (a configuration/policy rejection distinct from a per-call
 *   user denial).
 *   https://developer.mozilla.org/en-US/docs/Web/API/MediaDevices/getUserMedia#securityerror
 */
const DENIED_ERROR_NAMES: ReadonlySet<string> = new Set(["NotAllowedError", "SecurityError"]);

/**
 * Verified `DOMException` names indicating the requested device is
 * unavailable:
 *
 * - `NotFoundError` — no track of the requested kind satisfies the
 *   request (no matching device present).
 *   https://developer.mozilla.org/en-US/docs/Web/API/MediaDevices/getUserMedia#notfounderror
 * - `NotReadableError` — permission was granted but a hardware/OS/
 *   browser-level failure prevented the device from being used (for
 *   example, already claimed by another application).
 *   https://developer.mozilla.org/en-US/docs/Web/API/MediaDevices/getUserMedia#notreadableerror
 * - `OverconstrainedError` — no candidate device satisfies the given
 *   constraints.
 *   https://developer.mozilla.org/en-US/docs/Web/API/MediaDevices/getUserMedia#overconstrainederror
 */
const UNAVAILABLE_ERROR_NAMES: ReadonlySet<string> = new Set([
  "NotFoundError",
  "NotReadableError",
  "OverconstrainedError",
]);

/**
 * `AbortError` — the user agent or platform could not start the device
 * for a reason other than a permission or hardware-readability failure.
 * https://developer.mozilla.org/en-US/docs/Web/API/MediaDevices/getUserMedia#aborterror
 */
const ABORT_ERROR_NAMES: ReadonlySet<string> = new Set(["AbortError"]);

/**
 * Extracts the verified `name` from a genuine platform `DOMException`
 * only. This deliberately does **not** accept an arbitrary object that
 * merely carries a `name` property with a recognized string value:
 * `getUserMedia`/`getDisplayMedia` rejections are specified to reject
 * with real `DOMException` instances
 * (https://developer.mozilla.org/en-US/docs/Web/API/MediaDevices/getUserMedia#exceptions),
 * so any value that is not actually a `DOMException` cannot be a
 * verified browser acquisition error no matter what `name` it claims --
 * accepting duck-typed `{ name: "NotAllowedError" }` objects would let a
 * spoofed/non-`DOMException` unknown failure masquerade as `denied`,
 * `unavailable`, or `abort` instead of failing closed as `"unknown"`
 * (-> `"blocked"`).
 */
function verifiedDomExceptionName(error: unknown): string | undefined {
  if (typeof DOMException === "undefined" || !(error instanceof DOMException)) {
    return undefined;
  }
  return error.name;
}

/**
 * Classifies a rejected acquisition (or this adapter's own verified
 * API-absence error) into exactly one of the four classes above. Fails
 * closed: anything that is not a recognized `MediaApiUnavailableError`
 * and is not a genuine `DOMException` carrying one of the verified
 * names above is `"unknown"` (MAMBO-69249-03-02 Technical: "unknown
 * failure fails closed as `blocked`" -- the controller maps `"unknown"`
 * to `"blocked"`).
 */
export function classifyAcquisitionError(error: unknown): AcquisitionErrorClass {
  if (error instanceof MediaApiUnavailableError) {
    return "unavailable";
  }
  const name = verifiedDomExceptionName(error);
  if (name !== undefined) {
    if (DENIED_ERROR_NAMES.has(name)) {
      return "denied";
    }
    if (UNAVAILABLE_ERROR_NAMES.has(name)) {
      return "unavailable";
    }
    if (ABORT_ERROR_NAMES.has(name)) {
      return "abort";
    }
  }
  return "unknown";
}
