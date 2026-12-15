"use client";

import { useEffect, useId, useRef, useState, type MouseEvent as ReactMouseEvent } from "react";
// Imported from the concrete module, not the `@/src/readiness` barrel:
// the barrel also re-exports `signature.ts`'s `node:crypto`-backed
// adapter, which must never be pulled into this client component's
// browser bundle. `runtimeContract.ts` itself only imports plain types
// and a string-literal array from `./types`, so this import is safe for
// a `"use client"` module.
import { evaluateRuntimeReadiness, type RuntimeReadinessEnvelope } from "@/src/readiness/runtimeContract";
// Type-only import: erased entirely at compile time, so this client
// component never bundles `src/sessions`'s server-only modules (e.g.
// `node:crypto` in `credentialAuthority.ts`) merely to reuse this one
// shared shape.
import type { MediaSelection } from "@/src/sessions/types";
import { MEDIA_SOURCE_KINDS, type MediaSourceKind, type SourceState } from "@/src/media/types";
import type { MediaCaptureController, MediaCaptureSnapshot } from "@/src/media/mediaCaptureController";
import { useMediaCaptureController } from "./useMediaCaptureController";

/**
 * The disclosure-first participant setup surface (MAMBO-69249-03-01).
 *
 * This component owns exactly two responsibilities:
 *
 * 1. Always render the six required privacy/retention disclosures as
 *    visible, accessible content, before any interactive source
 *    control (UI/UX: "Render each disclosure as visible, accessible
 *    setup content before interactive source controls").
 * 2. Gate the interactive source-selection controls (camera, screen
 *    sharing) entirely on the runtime-validated readiness decision:
 *    the controls are not rendered at all — the strictest possible
 *    reading of "disabled" — unless `evaluateRuntimeReadiness` returns
 *    `"permitted"`, which only happens for a structurally valid *and*
 *    internally coherent `capturePermitted === true` decision.
 *
 * The `response` prop is the loosened `RuntimeReadinessEnvelope` shape
 * (not the server's literal/typed `ApiResponse<ReadinessStatus>`) so
 * this component can never assume the envelope it receives is
 * well-formed: a real production envelope is always assignable here,
 * and a test can construct any malformed/contradictory shape through
 * this same public prop.
 *
 * Selecting a source here only records the participant's *intent*
 * (what later session-creation request should include); it never
 * claims a source is active — later controller state (a later member)
 * is the sole authority over actual acquisition/active-source
 * presentation. Nothing here calls `getUserMedia`/`getDisplayMedia`,
 * and nothing here reads or writes any browser storage API: component
 * state lives only in React state for the lifetime of this mount.
 *
 * A `response` is evaluated once per render, but a decision that was
 * coherently `capturePermitted: true` at mount time does not stay
 * permitted forever: `evaluateRuntimeReadiness` already demotes a
 * *newly evaluated* envelope to `"blocked"` once its `expiresAt` has
 * passed relative to the real clock (`runtimeContract.ts`'s clock-based
 * expiry check), but nothing previously re-ran that evaluation once a
 * permitted decision had already been rendered and its controls
 * mounted — so a participant who kept this surface open past
 * `expiresAt`, with no new `response` prop ever arriving, kept seeing
 * enabled controls indefinitely (MAMBO-69249-03-01 remediation,
 * `readiness-expiry-does-not-revoke-rendered-controls`). The effect
 * below schedules a real-clock timer for exactly the remaining time
 * until the currently rendered decision's `expiresAt` and forces one
 * re-render when it fires; the re-render recomputes
 * `evaluateRuntimeReadiness(response)` against the (now later) real
 * clock, which is the same sole runtime authority every other consumer
 * uses, so the decision is demoted to `"blocked"` exactly as it would
 * be for a freshly arriving stale envelope, unmounting
 * `SourceSelectionControls` and rendering the blocked notice instead.
 */
export function CaptureSetup({ response }: { response: RuntimeReadinessEnvelope }) {
  const evaluated = evaluateRuntimeReadiness(response);
  const capturePermitted = evaluated.kind === "permitted";
  const permittedExpiresAt = evaluated.kind === "permitted" ? evaluated.status.expiresAt : undefined;

  // Re-evaluate readiness, against the real clock, the instant the
  // currently rendered permitted decision's `expiresAt` is reached —
  // even though `response` itself never changes — so capture controls
  // are revoked the moment the decision goes stale while mounted, not
  // only on the next unrelated re-render or prop change.
  const [, forceReEvaluation] = useState(0);
  useEffect(() => {
    if (typeof permittedExpiresAt !== "string") {
      return;
    }
    const expiresAtEpochMs = Date.parse(permittedExpiresAt);
    if (Number.isNaN(expiresAtEpochMs)) {
      return;
    }
    const msUntilExpiry = expiresAtEpochMs - Date.now();
    if (msUntilExpiry <= 0) {
      forceReEvaluation((tick) => tick + 1);
      return;
    }
    const timer = setTimeout(() => forceReEvaluation((tick) => tick + 1), msUntilExpiry);
    return () => clearTimeout(timer);
  }, [permittedExpiresAt]);

  // Owned here, at the component that stays mounted for this setup
  // surface's whole lifetime -- never inside `SourceSelectionControls`,
  // which itself is mounted/unmounted every time `capturePermitted`
  // flips -- so a single controller instance (and its request-token
  // bookkeeping) persists across any number of permit/revoke cycles
  // instead of being silently discarded (and any of its live streams
  // leaked) each time readiness is re-evaluated.
  const { controller, snapshot } = useMediaCaptureController();

  // Readiness-revocation media-lifecycle cleanup (MAMBO-69249-03-02
  // remediation, `media-lifecycle-revocation`): the instant this
  // component's own `capturePermitted` transitions from `true` to
  // `false` while it stays mounted (e.g. the effect above reaches the
  // currently rendered decision's `expiresAt`), force every source that
  // is still `"requesting"`/`"active"` straight to `"blocked"` and
  // release its stream, via the controller's `revokeSource` -- a
  // concurrent terminal transition distinct from an explicit stop
  // (`"ended"`), so a source that was actively capturing because
  // capture *was* permitted is never left running, or silently
  // forgotten, once it no longer is. (The hook above separately owns
  // "this controller instance itself is being torn down" via its own
  // unmount cleanup; this effect owns "capture is no longer permitted
  // while the controller instance is still alive".)
  const wasCapturePermittedRef = useRef(capturePermitted);
  useEffect(() => {
    if (wasCapturePermittedRef.current && !capturePermitted) {
      for (const source of MEDIA_SOURCE_KINDS) {
        controller.revokeSource(source);
      }
    }
    wasCapturePermittedRef.current = capturePermitted;
  }, [capturePermitted, controller]);

  return (
    <section
      aria-label="Capture setup"
      className="mt-6 w-full max-w-xl rounded-md border border-border bg-surface p-6 text-text"
    >
      <h2 className="text-lg font-semibold">Before you select a capture source</h2>
      <p className="mt-1 text-sm text-text-muted">
        Review each item below. Capture-source selection only becomes available once provider
        verification has confirmed eligibility.
      </p>

      <DisclosureList />

      {capturePermitted ? (
        <SourceSelectionControls capturePermitted={capturePermitted} controller={controller} snapshot={snapshot} />
      ) : (
        <p
          role="status"
          aria-live="polite"
          data-testid="capture-setup-blocked"
          className="mt-4 rounded-md border border-border bg-bg p-3 text-sm text-text-muted"
        >
          Capture-source selection is currently unavailable. No camera, screen-sharing, or
          microphone source control is rendered until provider verification confirms capture
          eligibility.
        </p>
      )}
    </section>
  );
}

const DISCLOSURES: { testId: string; title: string; body: string }[] = [
  {
    testId: "disclosure-microphone",
    title: "Microphone",
    body: "Audio from your microphone may be captured and sent to the interview provider once your session begins.",
  },
  {
    testId: "disclosure-camera",
    title: "Camera",
    body: "Video from your camera may be captured and sent to the interview provider if you choose to include it.",
  },
  {
    testId: "disclosure-screen-share",
    title: "Screen sharing",
    body: "Screen content you choose to include may be captured and sent to the interview provider.",
  },
  {
    testId: "disclosure-provider-destination",
    title: "Provider destination",
    body: "Captured audio, video, and screen content is transmitted through this application's server-controlled relay to the OpenAI Realtime API — the configured interview provider — for real-time processing during your session. The browser never receives an OpenAI API key, provider session secret, or direct provider connection.",
  },
  {
    testId: "disclosure-retention",
    title: "Application retention",
    body: "This application does not persist raw audio, video, or screen frames; only permitted session records are retained, and only for the policy-defined retention window.",
  },
  {
    testId: "disclosure-provider-data-control",
    title: "Provider data-control posture",
    body: "Capture-source controls are enabled only after provider verification confirms the configured OpenAI Realtime API deployment currently holds one of this product's two supported data-control commitments: zero data retention (ZDR) or no-training on submitted content. If that verified commitment is not currently confirmed, capture-source controls remain disabled.",
  },
];

/** Renders the six required disclosures (`DISCLOSURES` above), each independently visible and labeled. */
function DisclosureList() {
  return (
    <dl data-testid="capture-setup-disclosures" className="mt-4 space-y-3">
      {DISCLOSURES.map((disclosure) => (
        <div key={disclosure.testId} data-testid={disclosure.testId}>
          <dt className="text-sm font-medium">{disclosure.title}</dt>
          <dd className="text-sm text-text-muted">{disclosure.body}</dd>
        </div>
      ))}
    </dl>
  );
}

/** Human-readable label for each independent per-source presentation state (MAMBO-69249-03-02 UI/UX: "Render independent accessible state labels for microphone, camera, and screen"). None of these strings may ever be reused across states: "Ensure a source in requesting, denied, unavailable, or blocked is never represented as active." */
const SOURCE_STATE_LABELS: Record<SourceState, string> = {
  not_requested: "Not requested",
  requesting: "Requesting access…",
  active: "Active",
  denied: "Permission denied",
  ended: "Ended",
  unavailable: "Unavailable",
  blocked: "Blocked",
};

/**
 * The interactive source-selection and capture-request controls. Only
 * ever mounted by the parent when the readiness decision is coherently
 * `capturePermitted: true`; this component itself never re-checks
 * readiness, so it is never reachable in a blocked/malformed state.
 * Microphone is always included (`MediaSelection.microphone` is the
 * literal type `true`) and is disclosed above but is not a toggle;
 * camera and screen sharing are independent opt-in selections.
 *
 * `capturePermitted` is threaded through (rather than hardcoded) so the
 * guarded media controller's own "current `capturePermitted === true`"
 * requirement is checked against the live value the parent currently
 * holds, not an assumption baked in at mount time.
 *
 * The guarded media controller (`createProductionMediaCaptureController`,
 * in turn the sole caller of `createBrowserMediaAdapter` -- the guarded
 * media controller is this product's only code path that ever reaches
 * the production browser-media adapter, MAMBO-69249-03-02 Acceptance
 * Criteria) is owned by the parent `CaptureSetup` and threaded through
 * as a prop, not constructed here: `CaptureSetup` outlives any single
 * mount of this component (readiness can permit, then revoke, then
 * re-permit capture without this component's own lifetime ever
 * spanning that), so the one controller instance -- and its live
 * streams/request-token bookkeeping -- must persist across this
 * component's own mounts/unmounts rather than being recreated (and any
 * live stream silently leaked) every time readiness flips.
 */
function SourceSelectionControls({
  capturePermitted,
  controller,
  snapshot,
}: {
  capturePermitted: boolean;
  controller: MediaCaptureController;
  snapshot: MediaCaptureSnapshot;
}) {
  const [selection, setSelection] = useState<MediaSelection>({ microphone: true, camera: false, screen: false });
  const cameraId = useId();
  const screenId = useId();

  /**
   * Builds the production capture-control click handler for `source`.
   * This is the trusted-interaction boundary MAMBO-69249-03-02 requires:
   * it inspects `event.nativeEvent.isTrusted` -- the real, original
   * browser event, never a caller-supplied boolean -- and returns before
   * calling the controller (and therefore before any adapter or
   * platform-media call) unless that native event was genuinely
   * dispatched by the user agent in response to a real user action. No
   * other function in this product calls `controller.requestSource`, so
   * this is the only place that boundary needs to be enforced.
   */
  function handleRequestSource(source: MediaSourceKind, selected: boolean) {
    return (event: ReactMouseEvent<HTMLButtonElement>) => {
      if (event.nativeEvent.isTrusted !== true) {
        return;
      }
      void controller.requestSource(source, { selected, capturePermitted });
    };
  }

  return (
    <fieldset data-testid="capture-source-controls" className="mt-4 rounded-md border border-border p-3">
      <legend className="px-1 text-sm font-medium">Choose capture sources to include</legend>
      <p className="text-xs text-text-muted">
        Microphone is always included. Select any additional sources below; selecting a source
        here only records your choice for the upcoming session and does not start capture.
      </p>

      <div className="mt-3 flex items-center gap-2">
        <input id={cameraId} type="checkbox" checked={selection.camera} onChange={(event) => setSelection((current) => ({ ...current, camera: event.target.checked }))} />
        <label htmlFor={cameraId} className="text-sm">
          Include camera
        </label>
      </div>

      <div className="mt-2 flex items-center gap-2">
        <input id={screenId} type="checkbox" checked={selection.screen} onChange={(event) => setSelection((current) => ({ ...current, screen: event.target.checked }))} />
        <label htmlFor={screenId} className="text-sm">
          Include screen sharing
        </label>
      </div>

      <div className="mt-4 space-y-2 border-t border-border pt-3">
        <SourceCaptureRow
          source="microphone"
          label="Microphone"
          selected={true}
          state={snapshot.microphone}
          onRequest={handleRequestSource("microphone", true)}
        />
        <SourceCaptureRow
          source="camera"
          label="Camera"
          selected={selection.camera}
          state={snapshot.camera}
          onRequest={handleRequestSource("camera", selection.camera)}
        />
        <SourceCaptureRow
          source="screen"
          label="Screen sharing"
          selected={selection.screen}
          state={snapshot.screen}
          onRequest={handleRequestSource("screen", selection.screen)}
        />
      </div>
    </fieldset>
  );
}

/**
 * One source's independent accessible state label plus its request
 * button (MAMBO-69249-03-02 UI/UX). `selected` gates the button
 * (camera/screen require their checkbox to be checked; microphone is
 * always selected) as a defensive, user-visible mirror of the
 * controller's own "Require a selected source ... before requesting
 * media" enforcement -- the controller enforces this regardless of
 * whether the button happens to be reachable.
 */
function SourceCaptureRow({
  source,
  label,
  selected,
  state,
  onRequest,
}: {
  source: MediaSourceKind;
  label: string;
  selected: boolean;
  state: SourceState;
  onRequest: (event: ReactMouseEvent<HTMLButtonElement>) => void;
}) {
  const requestInFlightOrActive = state === "requesting" || state === "active";
  return (
    <div data-testid={`capture-source-row-${source}`} className="flex items-center justify-between gap-3">
      <span className="text-sm">{label}</span>
      <span
        role="status"
        aria-live="polite"
        data-testid={`source-state-${source}`}
        className="text-xs text-text-muted"
      >
        {SOURCE_STATE_LABELS[state]}
      </span>
      <button
        type="button"
        data-testid={`request-source-${source}`}
        disabled={!selected || requestInFlightOrActive}
        onClick={onRequest}
        className="rounded-md border border-border px-2 py-1 text-xs disabled:opacity-50"
      >
        {state === "active" ? "Requested" : "Request access"}
      </button>
    </div>
  );
}
