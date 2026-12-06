"use client";
import type { ControllerAdapters, MediaStreamLike, PeerConnectionLike } from "@/src/realtimeController";
import type { FrameSource } from "@/src/frameSampler";

/**
 * Real browser implementations of the controller's adapter seams. Never
 * imported by Vitest (node environment); only used client-side by page.tsx.
 * The long-lived provider API key is never referenced here -- only the
 * server-minted ephemeral credential is used for WebRTC.
 */
export function createBrowserAdapters(elements: {
  cameraVideo: () => HTMLVideoElement | null;
  screenVideo: () => HTMLVideoElement | null;
}): ControllerAdapters {
  const canvas = typeof document !== "undefined" ? document.createElement("canvas") : undefined;
  // Provider SDP exchange endpoint; the session mint overrides it with the
  // server's configured (possibly regional) provider host.
  let sdpUrl = "https://api.openai.com/v1/realtime/calls";
  // Hidden playback sink for the agent's remote audio track. Kept in the
  // DOM and reused across reconnects; playback starts from the Start
  // Session click's user activation, satisfying autoplay policy.
  let remoteAudioElement: HTMLAudioElement | undefined;

  return {
    getUserMedia: (constraints) => navigator.mediaDevices.getUserMedia(constraints) as unknown as Promise<MediaStreamLike>,
    getDisplayMedia: (constraints) => navigator.mediaDevices.getDisplayMedia(constraints) as unknown as Promise<MediaStreamLike>,
    createPeerConnection: () => new RTCPeerConnection({ iceServers: [] }) as unknown as PeerConnectionLike,
    playRemoteAudio: (track, streams) => {
      if (typeof document === "undefined") return;
      if (!remoteAudioElement) {
        remoteAudioElement = document.createElement("audio");
        remoteAudioElement.autoplay = true;
        remoteAudioElement.style.display = "none";
        document.body.appendChild(remoteAudioElement);
      }
      const stream =
        (streams[0] as unknown as MediaStream | undefined) ??
        new MediaStream([track as unknown as MediaStreamTrack]);
      remoteAudioElement.srcObject = stream;
      void remoteAudioElement.play().catch(() => {
        // Autoplay rejection: retry on the next user gesture.
        const resume = () => {
          void remoteAudioElement?.play();
          document.removeEventListener("click", resume);
        };
        document.addEventListener("click", resume);
      });
    },
    mintSession: async (existing) => {
      const response = await fetch("/api/realtime/session", {
        method: "POST",
        headers: existing ? { "Content-Type": "application/json" } : undefined,
        body: existing ? JSON.stringify(existing) : undefined,
      });
      if (!response.ok) throw new Error("Could not start realtime session");
      const minted = (await response.json()) as import("../realtimeController").MintedSession;
      // Region-pinned keys mint credentials only their regional host accepts;
      // the server names the matching SDP exchange endpoint on the mint.
      if (minted.sdpUrl) sdpUrl = minted.sdpUrl;
      return minted;
    },
    exchangeSdp: async (credential, offer) => {
      const response = await fetch(sdpUrl, {
        method: "POST",
        headers: { Authorization: `Bearer ${credential}`, "Content-Type": "application/sdp" },
        body: offer.sdp,
      });
      if (!response.ok) throw new Error("SDP exchange failed");
      const sdp = await response.text();
      return { sdp, type: "answer" };
    },
    submitUsage: async (payload) => {
      const response = await fetch("/api/realtime/usage", {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify(payload),
      });
      const body = await response.json().catch(() => undefined);
      return { ok: response.ok, status: response.status, body };
    },
    flushEvidence: async (payload) => {
      const response = await fetch("/api/realtime/evidence", {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify(payload),
      });
      if (!response.ok) return { ok: false };
      const body = await response.json();
      return { ok: true, replay: body.replay };
    },
    requestEvaluation: async (payload) => {
      const response = await fetch("/api/evaluate", {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify(payload),
      });
      const body = await response.json().catch(() => undefined);
      return { ok: response.ok, status: response.status, body };
    },
    closeSession: async (payload) => {
      await fetch("/api/realtime/session", {
        method: "DELETE",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify(payload),
      });
    },
    captureJpeg: (source: FrameSource) => {
      const video = source === "camera" ? elements.cameraVideo() : elements.screenVideo();
      if (!video || !canvas || video.videoWidth === 0) return undefined;
      canvas.width = Math.min(video.videoWidth, 640);
      canvas.height = Math.min(video.videoHeight, 360);
      const ctx = canvas.getContext("2d");
      if (!ctx) return undefined;
      ctx.drawImage(video, 0, 0, canvas.width, canvas.height);
      const dataUrl = canvas.toDataURL("image/jpeg", 0.7);
      const jpegBase64 = dataUrl.split(",")[1] ?? "";
      return { jpegBase64, width: canvas.width, height: canvas.height };
    },
    now: () => Date.now(),
    // Frame evidence ids double as Realtime conversation item ids, which the
    // provider caps at 32 characters (verified live 2026-12-06: a 36-char
    // UUID is rejected with string_above_max_length and the frame is never
    // added). A dash-free UUID is exactly 32 hex chars.
    generateId: () => crypto.randomUUID().replaceAll("-", ""),
    delay: (ms: number) => new Promise((resolve) => setTimeout(resolve, ms)),
  };
}
