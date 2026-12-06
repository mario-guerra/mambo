import type { ControllerAdapters, MediaStreamLike, MediaTrackLike, PeerConnectionLike, DataChannelLike, RtpSenderLike } from "@/src/realtimeController";

export function makeTrack(kind: "audio" | "video"): MediaTrackLike {
  const track: MediaTrackLike = {
    kind,
    enabled: true,
    readyState: "live",
    stop: () => {
      track.readyState = "ended";
    },
    onended: null,
  };
  return track;
}

export function endTrack(track: MediaTrackLike): void {
  track.readyState = "ended";
  track.onended?.();
}

export function makeStream(kinds: Array<"audio" | "video">): MediaStreamLike {
  const tracks = kinds.map(makeTrack);
  return {
    getTracks: () => tracks,
    getAudioTracks: () => tracks.filter((t) => t.kind === "audio"),
    getVideoTracks: () => tracks.filter((t) => t.kind === "video"),
  };
}

export function makeDataChannel(): DataChannelLike & { sent: string[] } {
  const channel = {
    readyState: "connecting" as "connecting" | "open" | "closed",
    onopen: null as (() => void) | null,
    onmessage: null as ((event: { data: string }) => void) | null,
    onclose: null as (() => void) | null,
    sent: [] as string[],
    send(data: string) {
      channel.sent.push(data);
    },
  };
  return channel;
}

export function makePeerConnection(channel: DataChannelLike): PeerConnectionLike {
  return {
    addTrack: (track): RtpSenderLike => {
      const sender: RtpSenderLike = {
        track,
        replaceTrack: async (newTrack) => {
          sender.track = newTrack;
        },
      };
      return sender;
    },
    ontrack: null,
    createDataChannel: () => channel,
    createOffer: async () => ({ sdp: "offer-sdp", type: "offer" }),
    setLocalDescription: async () => {},
    setRemoteDescription: async () => {},
    close: () => {},
  };
}

export type FakeAdapterHandles = {
  adapters: ControllerAdapters;
  channel: DataChannelLike & { sent: string[] };
  clock: { now: number };
  flushEvidenceMock: ReturnType<typeof makeAsyncMock>;
  requestEvaluationMock: ReturnType<typeof makeAsyncMock>;
  submitUsageMock: ReturnType<typeof makeAsyncMock>;
  mintSessionMock: ReturnType<typeof makeAsyncMock>;
  closeSessionMock: ReturnType<typeof makeAsyncMock>;
};

function makeAsyncMock<T>(impl: (...args: unknown[]) => Promise<T>) {
  const calls: unknown[][] = [];
  const fn = (...args: unknown[]) => {
    calls.push(args);
    return impl(...args);
  };
  fn.calls = calls;
  return fn as typeof fn & { calls: unknown[][] };
}

export function makeFakeAdapters(
  overrides: Partial<ControllerAdapters> = {},
): FakeAdapterHandles {
  const channel = makeDataChannel();
  const clock = { now: 0 };
  let idCounter = 0;

  const submitUsageMock = makeAsyncMock(async () => ({ ok: true, status: 200, body: { accepted: true, replay: false, cost: 0.01, cutoffReached: false } }));
  const flushEvidenceMock = makeAsyncMock(async () => ({ ok: true, replay: false }));
  const requestEvaluationMock = makeAsyncMock(async () => ({ ok: true, status: 200, body: { report: { summary: "ok" }, replay: false } }));
  const mintSessionMock = makeAsyncMock(async () => ({
    sessionId: "11111111-1111-4111-8111-111111111111",
    capability: "99999999-9999-4999-8999-999999999999",
    connectionId: `realtime:connection-${idCounter++}`,
    credential: `ephemeral-${idCounter++}`,
    model: "gpt-realtime-2.1",
    asrModel: "gpt-4o-mini-transcribe",
    frameSamplingIntervalSeconds: 5,
  }));
  const closeSessionMock = makeAsyncMock(async () => undefined);

  const adapters: ControllerAdapters = {
    getUserMedia: async () => makeStream(["video", "audio"]),
    getDisplayMedia: async () => makeStream(["video"]),
    createPeerConnection: () => makePeerConnection(channel),
    mintSession: mintSessionMock as unknown as ControllerAdapters["mintSession"],
    exchangeSdp: async () => ({ sdp: "answer-sdp", type: "answer" }),
    submitUsage: submitUsageMock as unknown as ControllerAdapters["submitUsage"],
    flushEvidence: flushEvidenceMock as unknown as ControllerAdapters["flushEvidence"],
    requestEvaluation: requestEvaluationMock as unknown as ControllerAdapters["requestEvaluation"],
    closeSession: closeSessionMock as unknown as ControllerAdapters["closeSession"],
    playRemoteAudio: () => {},
    captureJpeg: () => ({ jpegBase64: "/9j/" + "A".repeat(50), width: 640, height: 360 }),
    now: () => clock.now,
    generateId: () => `id-${idCounter++}`,
    delay: async (ms: number) => {
      clock.now += ms;
    },
    ...overrides,
  };

  return { adapters, channel, clock, flushEvidenceMock, submitUsageMock, requestEvaluationMock, mintSessionMock, closeSessionMock };
}
