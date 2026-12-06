"use client";
import type { RefObject } from "react";

export function LiveSession({
  phase,
  inputs,
  cutoffReached,
  onEndSession,
  onReconnect,
  onReconnectProvider,
  cameraVideoRef,
  screenVideoRef,
  evidenceRejection,
}: {
  phase: string;
  inputs: { camera: boolean; microphone: boolean; screen: boolean };
  cutoffReached: boolean;
  /** Server's typed evidence rejection, shown with the evidence pause badge. */
  evidenceRejection?: { status?: number; code?: string; message?: string };
  onEndSession: () => void;
  onReconnect: (kind: "camera" | "microphone" | "screen") => void;
  onReconnectProvider: () => void;
  cameraVideoRef: RefObject<HTMLVideoElement | null>;
  screenVideoRef: RefObject<HTMLVideoElement | null>;
}) {
  const lossOverlay = phase === "paused_input_loss";
  const disconnectedOverlay = phase === "paused_disconnected" || phase === "paused_reconnect_failed";
  const pauseReasonLabel: Record<string, string> = {
    paused_input_loss: "A required input was lost",
    paused_cutoff: "Spend cutoff reached",
    paused_budget: "Response budget reached",
    paused_frame_cap: "Frame cap reached",
    paused_duration: "Session duration limit reached",
    paused_evidence_rejected: "Evidence could not be confirmed by the server",
    paused_disconnected: "The provider connection was lost",
    paused_reconnect_failed: "Reconnect failed",
  };
  return (
    <section className="max-w-5xl mx-auto p-4 flex flex-col gap-3">
      <div className="grid grid-cols-1 lg:grid-cols-3 gap-2">
        <div className="lg:col-span-2 aspect-video border border-border rounded-md bg-surface flex items-center justify-center relative overflow-hidden">
          <video ref={cameraVideoRef} autoPlay muted playsInline className="w-full h-full object-cover" />
          {lossOverlay && (
            <div className="absolute inset-0 flex flex-col items-center justify-center gap-2 bg-surface-raised">
              <p role="status">{pauseReasonLabel.paused_input_loss}. Active time and evidence collection are paused.</p>
              {!inputs.camera && (
                <button className="rounded-sm bg-accent text-accent-contrast px-2 py-1" onClick={() => onReconnect("camera")}>
                  Reconnect camera & microphone
                </button>
              )}
              {!inputs.screen && (
                <button className="rounded-sm bg-accent text-accent-contrast px-2 py-1" onClick={() => onReconnect("screen")}>
                  Reconnect screen share
                </button>
              )}
            </div>
          )}
          {disconnectedOverlay && (
            <div className="absolute inset-0 flex flex-col items-center justify-center gap-2 bg-surface-raised">
              <p role="status">{pauseReasonLabel[phase]}. Reconnect with a fresh credential, or end the session.</p>
              <div className="flex gap-2">
                <button className="rounded-sm bg-accent text-accent-contrast px-2 py-1" onClick={onReconnectProvider}>
                  Reconnect
                </button>
                <button className="rounded-sm border border-border px-2 py-1" onClick={onEndSession}>
                  End Session
                </button>
              </div>
            </div>
          )}
        </div>
        <div className="flex flex-col gap-2">
          <div className="aspect-video border border-border rounded-md bg-surface flex items-center justify-center overflow-hidden">
            <video ref={screenVideoRef} autoPlay muted playsInline className="w-full h-full object-contain" />
          </div>
          <div className="aspect-video border border-border rounded-md bg-surface flex items-center justify-center">
            <span className="text-text-muted">AI participant (audio)</span>
          </div>
        </div>
      </div>
      <div className="flex items-center gap-2 flex-wrap">
        <span className="text-sm px-2 py-1 rounded-sm border border-border">camera {inputs.camera ? "live" : "lost"}</span>
        <span className="text-sm px-2 py-1 rounded-sm border border-border">
          microphone {inputs.microphone ? "live" : "lost"}
        </span>
        <span className="text-sm px-2 py-1 rounded-sm border border-border">screen {inputs.screen ? "live" : "lost"}</span>
        <span
          className={`text-sm px-2 py-1 rounded-sm border tabular-nums ${cutoffReached ? "border-warning text-warning" : "border-border"}`}
          role="status"
        >
          spend {cutoffReached ? "cutoff reached" : "within bounds"}
        </span>
        {phase in pauseReasonLabel && !lossOverlay && !disconnectedOverlay && (
          <span className="text-sm px-2 py-1 rounded-sm border border-warning text-warning" role="status">
            {pauseReasonLabel[phase]}
            {phase === "paused_evidence_rejected" && evidenceRejection
              ? ` (${[
                  evidenceRejection.status !== undefined ? `HTTP ${evidenceRejection.status}` : undefined,
                  evidenceRejection.code,
                  evidenceRejection.message,
                ]
                  .filter(Boolean)
                  .join(": ")})`
              : ""}
          </span>
        )}
      </div>
      <button className="self-start rounded-md bg-danger text-accent-contrast px-3 py-2" onClick={onEndSession}>
        End Session
      </button>
    </section>
  );
}
