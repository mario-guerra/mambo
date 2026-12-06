"use client";
import { useEffect, useRef, useState, useSyncExternalStore } from "react";
import { RealtimeSessionController } from "@/src/realtimeController";
import { createBrowserAdapters } from "@/src/browser/adapters";
import { AppBar } from "@/app/components/AppBar";
import { Landing } from "@/app/components/Landing";
import { LiveSession } from "@/app/components/LiveSession";
import { Results } from "@/app/components/Results";
import type { Report } from "@/src/schemas";

export function HomeView() {
  const cameraVideoRef = useRef<HTMLVideoElement | null>(null);
  const screenVideoRef = useRef<HTMLVideoElement | null>(null);
  const [message, setMessage] = useState("");
  const [seconds, setSeconds] = useState(0);

  const controllerRef = useRef<RealtimeSessionController | undefined>(undefined);
  if (!controllerRef.current) {
    controllerRef.current = new RealtimeSessionController(
      createBrowserAdapters({
        cameraVideo: () => cameraVideoRef.current,
        screenVideo: () => screenVideoRef.current,
      }),
    );
  }
  const controller = controllerRef.current;

  // The client and server snapshot callbacks both return the controller's
  // monotonically increasing state-version accessor rather than `phase`
  // alone: `phase` does not change on every rendered-state mutation (e.g.
  // consent, camera/microphone/screen readiness), so a phase-only snapshot
  // causes React to skip re-rendering for those changes. All actually
  // rendered values are still read directly from the controller below; the
  // version is only the invalidation signal.
  useSyncExternalStore(
    (onChange) => controller.subscribe(onChange),
    () => controller.stateVersion(),
    () => controller.stateVersion(),
  );

  // Keep the rendered camera/screen <video> tiles bound to the controller's
  // live MediaStream objects whenever they change (initial acquisition or
  // input-loss reacquisition), so the session UI shows the real feeds
  // instead of placeholder chrome.
  useEffect(() => {
    const cameraStream = controller.getCameraStream() as unknown as MediaStream | undefined;
    if (cameraVideoRef.current) cameraVideoRef.current.srcObject = cameraStream ?? null;
  }, [controller, controller.inputs.camera, controller.phase]);

  useEffect(() => {
    const screenStream = controller.getScreenStream() as unknown as MediaStream | undefined;
    if (screenVideoRef.current) screenVideoRef.current.srcObject = screenStream ?? null;
  }, [controller, controller.inputs.screen, controller.phase]);

  const secondsSinceLastFrameSampleRef = useRef(0);

  useEffect(() => {
    if (controller.phase !== "live") return;
    secondsSinceLastFrameSampleRef.current = 0;
    const timer = setInterval(() => {
      setSeconds((s) => s + 1);
      const capReached = controller.tickClock(1);
      controller.checkCutoff();
      if (capReached) {
        // Duration exhaustion pauses immediately with a typed reason; it
        // never auto-ends the session or auto-initiates evaluation. The
        // operator ends the session explicitly from the paused state.
        controller.handleDurationExhausted();
        return;
      }
      secondsSinceLastFrameSampleRef.current += 1;
      if (secondsSinceLastFrameSampleRef.current >= controller.frameIntervalSeconds) {
        secondsSinceLastFrameSampleRef.current = 0;
        controller.sampleFrames();
        void controller.periodicEvidenceFlush();
      }
    }, 1000);
    return () => clearInterval(timer);
  }, [controller, controller.phase]);

  async function enableCameraMic() {
    try {
      await controller.acquireCameraAndMicrophone();
      setMessage("");
    } catch {
      setMessage("Camera and microphone permission is required.");
    }
  }

  async function shareScreen() {
    try {
      await controller.acquireScreen();
      setMessage("");
    } catch {
      setMessage("Screen sharing is required.");
    }
  }

  async function start() {
    try {
      setSeconds(0);
      await controller.startSession();
    } catch {
      setMessage("Could not start the realtime session.");
    }
  }

  async function endSession() {
    await controller.endSession();
  }

  async function reconnect(kind: "camera" | "microphone" | "screen") {
    try {
      await controller.reacquireInput(kind);
    } catch {
      setMessage(`Could not reacquire ${kind}.`);
    }
  }

  async function reconnectProvider() {
    await controller.reconnectProvider();
  }

  function copyReport() {
    const report = controller.lastReport as Report | undefined;
    if (report) void navigator.clipboard?.writeText(JSON.stringify(report, null, 2));
  }

  async function startNew() {
    await controller.startNewSession();
    setSeconds(0);
    setMessage("");
  }

  const statusLabel =
    {
      landing: "Preparing",
      connecting: "Connecting",
      awaiting_greeting: "Connecting",
      live: "Live",
      paused_input_loss: "Paused · input lost",
      paused_cutoff: "Paused · spend cutoff",
      paused_budget: "Paused · response budget reached",
      paused_frame_cap: "Paused · frame cap reached",
      paused_duration: "Paused · session duration limit reached",
      paused_evidence_rejected: "Paused · evidence could not be confirmed",
      paused_disconnected: "Paused · provider disconnected",
      paused_reconnect_failed: "Paused · reconnect failed",
      ending: "Ending session",
      fail_closed_transcription_timeout: "Fail-closed · settlement timeout",
      fail_closed_usage_unconfirmed: "Fail-closed · usage unconfirmed",
      evaluating: "Evaluating",
      results: "Results",
      error: "Error",
    }[controller.phase] ?? controller.phase;

  return (
    <main>
      <AppBar status={statusLabel} seconds={controller.phase === "live" || controller.phase.startsWith("paused") ? seconds : undefined} />

      {controller.phase === "landing" && (
        <Landing
          camera={controller.inputs.camera}
          microphone={controller.inputs.microphone}
          screen={controller.inputs.screen}
          consent={controller.inputs.consent}
          startable={controller.canStart()}
          message={message}
          onEnableCameraMic={enableCameraMic}
          onShareScreen={shareScreen}
          onConsentChange={(checked) => controller.setConsent(checked)}
          onStart={start}
        />
      )}

      {(controller.phase === "live" ||
        controller.phase === "paused_input_loss" ||
        controller.phase === "paused_cutoff" ||
        controller.phase === "paused_budget" ||
        controller.phase === "paused_frame_cap" ||
        controller.phase === "paused_duration" ||
        controller.phase === "paused_evidence_rejected" ||
        controller.phase === "paused_disconnected" ||
        controller.phase === "paused_reconnect_failed" ||
        controller.phase === "connecting" ||
        controller.phase === "awaiting_greeting") && (
        <LiveSession
          phase={controller.phase}
          inputs={controller.inputs}
          cutoffReached={controller.usageState().cutoffReached}
          onEndSession={endSession}
          onReconnect={reconnect}
          onReconnectProvider={reconnectProvider}
          cameraVideoRef={cameraVideoRef}
          screenVideoRef={screenVideoRef}
          evidenceRejection={controller.evidenceRejection()}
        />
      )}

      {(controller.phase === "results" || controller.phase === "error") && (
        <Results
          report={controller.lastReport as Report | undefined}
          onCopy={copyReport}
          onStartNew={startNew}
          onRetry={() => void controller.retryEvaluation()}
          failure={controller.getFailure()}
        />
      )}

      {controller.phase === "ending" && (
        <section className="max-w-3xl mx-auto p-4">
          <p>Ending session: settling transcription and confirming usage before evaluation…</p>
        </section>
      )}

      {controller.phase === "fail_closed_transcription_timeout" && (
        <section className="max-w-3xl mx-auto p-4">
          <p className="text-danger">
            Transcription settlement timed out. The session remains in a fail-closed state; evidence was not flushed.
          </p>
        </section>
      )}

      {controller.phase === "fail_closed_usage_unconfirmed" && (
        <section className="max-w-3xl mx-auto p-4">
          <p className="text-danger">Usage accounting could not be confirmed. The session remains fail-closed.</p>
        </section>
      )}
    </main>
  );
}

