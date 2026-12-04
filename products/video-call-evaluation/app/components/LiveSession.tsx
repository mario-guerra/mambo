"use client";
import type { RefObject } from "react";

export function LiveSession({
  phase,
  inputs,
  onEndSession,
  onReconnect,
  cameraVideoRef,
  screenVideoRef,
}: {
  phase: string;
  inputs: { camera: boolean; microphone: boolean; screen: boolean };
  onEndSession: () => void;
  onReconnect: (kind: "camera" | "microphone" | "screen") => void;
  cameraVideoRef: RefObject<HTMLVideoElement | null>;
  screenVideoRef: RefObject<HTMLVideoElement | null>;
}) {
  const lossOverlay = phase === "paused_input_loss";
  return (
    <section className="max-w-5xl mx-auto p-4 flex flex-col gap-3">
      <div className="grid grid-cols-1 lg:grid-cols-3 gap-2">
        <div className="lg:col-span-2 aspect-video border border-border rounded-md bg-surface flex items-center justify-center relative overflow-hidden">
          <video ref={cameraVideoRef} autoPlay muted playsInline className="w-full h-full object-cover" />
          {lossOverlay && (
            <div className="absolute inset-0 flex flex-col items-center justify-center gap-2 bg-surface-raised">
              <p>A required input was lost. Active time and evidence collection are paused.</p>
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
      <div className="flex items-center gap-2">
        <span className="text-sm px-2 py-1 rounded-sm border border-border">camera {inputs.camera ? "live" : "lost"}</span>
        <span className="text-sm px-2 py-1 rounded-sm border border-border">
          microphone {inputs.microphone ? "live" : "lost"}
        </span>
        <span className="text-sm px-2 py-1 rounded-sm border border-border">screen {inputs.screen ? "live" : "lost"}</span>
      </div>
      <button className="self-start rounded-md bg-danger text-accent-contrast px-3 py-2" onClick={onEndSession}>
        End Session
      </button>
    </section>
  );
}
