/**
 * Shared probe orchestration for MAMBO-4752-16-F2 (C15 validation tooling).
 *
 * One orchestration drives both the credential-free dry-run probe and the
 * fail-closed non-dry-run probe so the mocked and configured paths cannot
 * diverge. The caller supplies the two boundary seams the product already
 * exposes:
 *
 * - `ProviderTransport` from `lib/provider/transport.ts` (test adapter for
 *   dry-run, production adapter for the configured path);
 * - `MediaCaptureAdapter` from `components/capture/CaptureAdapter.ts`
 *   (`BrowserCaptureAdapter` with injected browser surfaces for dry-run, the
 *   production adapter for the configured path), driven through the real
 *   `createSourceManager` state machine from `lib/capture/sourceManager.ts`.
 *
 * The orchestration never reads credentials, the environment, an ambient
 * clock, the filesystem, or the network, and it returns only fixed-shape
 * operational metadata. It retains no payload, media, transcript, cookie,
 * capability, or participant identifier; the session identifier is the short
 * low-entropy placeholder `test-placeholder`.
 */

import type {
  ActivationGesture,
  SourceKind,
  SourceState,
} from "../../lib/capture/sourceManager";
import { createSourceManager } from "../../lib/capture/sourceManager";
import type { MediaCaptureAdapter } from "../../components/capture/CaptureAdapter";
import type { RelayEnvelope } from "../../lib/contracts";
import type { ProviderTransport } from "../../lib/provider/transport";
import { zeroize } from "../../lib/relay/acceptance";

/** Short low-entropy placeholder identifier used by every probe fixture. */
export const PROBE_SESSION_ID = "test-placeholder";

/** Deterministic server instant used by the mocked provider clock. */
export const PROBE_CLOCK_ISO = "2026-01-01T00:00:00.000Z";

/** Deterministic monotonic clock value used by the mocked browser boundary. */
export const PROBE_CLOCK_MS = Date.parse(PROBE_CLOCK_ISO);

/** Authorization generation carried by the probe's synthetic session view. */
export const PROBE_AUTHORIZATION_GENERATION = 1;

/** Sources exercised in deterministic order by every probe run. */
export const PROBE_SOURCE_KINDS: readonly SourceKind[] = Object.freeze([
  "microphone",
  "camera",
  "screen",
]);

/** Genuine activation gesture supplied to the capture state machine. */
export const PROBE_GENUINE_GESTURE: ActivationGesture = Object.freeze({
  isTrusted: true,
  controlConnected: true,
  controlDisabled: false,
});

/** Injected provider and browser-capture boundary seams. */
export type ProbeBoundaries = {
  readonly provider: ProviderTransport;
  readonly capture: MediaCaptureAdapter;
};

/** Non-secret summary of one completed probe orchestration run. */
export type ProbeOrchestrationResult = {
  readonly sessionId: string;
  readonly providerMode: ProviderTransport["mode"];
  readonly providerStarted: true;
  readonly providerStopped: true;
  readonly envelopesSent: number;
  readonly captureSources: readonly SourceKind[];
  readonly captureStates: Readonly<Record<SourceKind, SourceState>>;
  readonly captureStopped: true;
};

function createProbeEnvelope(): RelayEnvelope {
  return {
    schema_version: "relay.v1",
    authorizationGeneration: PROBE_AUTHORIZATION_GENERATION,
    kind: "audio",
    source: "microphone",
    sequence: 0,
    payload: new Uint8Array(4),
  };
}

/**
 * Run one probe through the injected provider and browser-capture boundaries.
 * Provider start/send/stop and capture acquisition/stop are always paired in
 * `finally` blocks so a failure leaves no started transport or live track.
 */
export async function runProbeOrchestration(
  boundaries: ProbeBoundaries,
): Promise<ProbeOrchestrationResult> {
  const { provider, capture } = boundaries;

  let envelopesSent = 0;
  await provider.start();
  try {
    const envelope = createProbeEnvelope();
    try {
      await provider.send(envelope);
      envelopesSent = 1;
    } finally {
      zeroize(envelope.payload);
    }
  } finally {
    await provider.stop();
  }

  const manager = createSourceManager({ adapter: capture });
  const captureStates: Record<SourceKind, SourceState> = {
    microphone: "not_requested",
    camera: "not_requested",
    screen: "not_requested",
  };
  try {
    manager.acknowledgeDisclosure();
    manager.reconcile({
      sessionId: PROBE_SESSION_ID,
      authorizationGeneration: PROBE_AUTHORIZATION_GENERATION,
      phase: "active",
      readinessCapturePermitted: true,
      sessionAuthorityValid: true,
      selection: {
        microphone: true,
        camera: true,
        screen: true,
      },
    });
    for (const kind of PROBE_SOURCE_KINDS) {
      await manager.requestSource(kind, PROBE_GENUINE_GESTURE);
      captureStates[kind] = manager.getSourceView(kind).state;
    }
  } finally {
    manager.stopAll();
    manager.dispose();
  }

  return Object.freeze({
    sessionId: PROBE_SESSION_ID,
    providerMode: provider.mode,
    providerStarted: true,
    providerStopped: true,
    envelopesSent,
    captureSources: PROBE_SOURCE_KINDS,
    captureStates: Object.freeze({ ...captureStates }),
    captureStopped: true,
  });
}
