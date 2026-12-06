import { config, normalizeInterval } from "./config";
import { TranscriptAssembler } from "./transcript";
import { UsageQueue, type UsageDimensions, type UsageSource } from "./usageQueue";
import { FrameSampler, type FrameSource, type CapturedFrame } from "./frameSampler";
import { realtimeResponseUsageSchema, transcriptionCompletedUsageSchema } from "./schemas";

export type MediaTrackLike = {
  kind: "audio" | "video";
  enabled: boolean;
  readyState: "live" | "ended";
  stop: () => void;
  onended: (() => void) | null;
};

export type MediaStreamLike = {
  getTracks: () => MediaTrackLike[];
  getAudioTracks: () => MediaTrackLike[];
  getVideoTracks: () => MediaTrackLike[];
};

export type RtpSenderLike = { track: MediaTrackLike | null; replaceTrack: (track: MediaTrackLike | null) => Promise<void> };

export type DataChannelLike = {
  readyState: "connecting" | "open" | "closed";
  onopen: (() => void) | null;
  onmessage: ((event: { data: string }) => void) | null;
  /** Fires when the Realtime data channel closes, including an unexpected
   * provider-side disconnect. Never fired by the controller's own
   * intentional teardown (End Session), which ignores it via a finishing
   * guard. */
  onclose: (() => void) | null;
  send: (data: string) => void;
};

export type PeerConnectionLike = {
  addTrack: (track: MediaTrackLike, stream: MediaStreamLike) => RtpSenderLike;
  /** Fires when the provider adds a remote track to the call; the agent's
   * spoken audio arrives here and must be attached to an audio sink or the
   * session is silent. */
  ontrack: ((event: { track: MediaTrackLike; streams: MediaStreamLike[] }) => void) | null;
  createDataChannel: (label: string) => DataChannelLike;
  createOffer: () => Promise<{ sdp: string; type: string }>;
  setLocalDescription: (desc: { sdp: string; type: string }) => Promise<void>;
  setRemoteDescription: (desc: { sdp: string; type: string }) => Promise<void>;
  close: () => void;
};

export type SdpExchangeResult = { sdp: string; type: string };

export type MintedSession = {
  sessionId: string;
  capability: string;
  /** The reserved operation identity for this Realtime connection; every
   * usage submission this connection produces must carry it as
   * `operationId` so the server can settle it incrementally against the
   * matching reservation. The reservation itself is only released at a
   * terminal boundary (End Session finalization, reconnect supersession,
   * Start New Session), never on an individual usage event. */
  connectionId: string;
  credential: string;
  model: string;
  asrModel: string;
  /** Provider WebRTC SDP exchange endpoint for this credential; the server
   * derives it from its configured provider host so region-pinned keys
   * exchange SDP against the same regional host that minted them. */
  sdpUrl?: string;
  frameSamplingIntervalSeconds: number;
};

/**
 * Result of one evidence flush. On rejection the adapter surfaces the
 * server's typed rejection (HTTP status plus the error body's code/message)
 * so the pause UI and console can say exactly why evidence was refused
 * instead of a blind "could not be confirmed".
 */
export type EvidenceFlushOutcome = { ok: boolean; replay?: boolean; status?: number; code?: string; message?: string };

export type ControllerAdapters = {
  getUserMedia: (constraints: { video?: boolean; audio?: boolean }) => Promise<MediaStreamLike>;
  getDisplayMedia: (constraints: { video?: boolean }) => Promise<MediaStreamLike>;
  createPeerConnection: () => PeerConnectionLike;
  /**
   * Mints a Realtime ephemeral credential. With no argument, mints for a
   * brand-new session (Start Session). With `{sessionId, capability}` (an
   * explicit reconnect), mints only a fresh credential for that existing
   * session -- evidence, usage, and transcript state are preserved
   * server-side, and the prior credential is never reused.
   */
  mintSession: (existing?: { sessionId: string; capability: string }) => Promise<MintedSession>;
  exchangeSdp: (credential: string, offer: { sdp: string; type: string }) => Promise<SdpExchangeResult>;
  submitUsage: UsageQueueAdaptersSubmit;
  flushEvidence: (payload: {
    sessionId: string;
    capability: string;
    sequence: number;
    final: boolean;
    evidence: { transcript: unknown[]; frames: unknown[] };
  }) => Promise<EvidenceFlushOutcome>;
  requestEvaluation: (payload: {
    sessionId: string;
    capability: string;
    retry: boolean;
  }) => Promise<{ ok: boolean; status: number; body: unknown }>;
  /** Start New Session: clears server-held state for this session. */
  closeSession: (payload: { sessionId: string; capability: string }) => Promise<void>;
  /** Attaches the provider's remote audio track to a playback sink so the
   * agent is audible. Called on every remote audio track (initial call and
   * each reconnect's fresh peer connection). */
  playRemoteAudio: (track: MediaTrackLike, streams: MediaStreamLike[]) => void;
  captureJpeg: (source: FrameSource) => { jpegBase64: string; width: number; height: number } | undefined;
  now: () => number;
  generateId: () => string;
  delay: (ms: number) => Promise<void>;
};

type UsageQueueAdaptersSubmit = import("./usageQueue").UsageQueueAdapters["submit"];

export type ControllerPhase =
  | "landing"
  | "connecting"
  | "awaiting_greeting"
  | "live"
  | "paused_input_loss"
  | "paused_cutoff"
  | "paused_budget"
  | "paused_frame_cap"
  | "paused_duration"
  | "paused_evidence_rejected"
  | "paused_disconnected"
  | "paused_reconnect_failed"
  | "ending"
  | "fail_closed_transcription_timeout"
  | "fail_closed_usage_unconfirmed"
  | "evaluating"
  | "results"
  | "error";

export type RequiredInputs = { camera: boolean; microphone: boolean; screen: boolean; consent: boolean };

/**
 * Browser-side Realtime session controller. All DOM/WebRTC/media/network
 * access is routed through injected adapters so the full lifecycle --
 * gating, greeting-before-audio, transcript assembly, usage accounting,
 * guardrails, End Session sequencing, and input-loss recovery -- can be
 * exercised deterministically offline.
 */
export class RealtimeSessionController {
  private _phase: ControllerPhase = "landing";
  private listeners = new Set<() => void>();
  /**
   * Monotonically increasing snapshot version. Every centralized
   * notification (`notifyChange`) increments this exactly once, before
   * listeners are invoked, so React's `useSyncExternalStore` snapshot
   * comparison observes a change for every rendered-state mutation --
   * not only the subset of mutations that happen to also change `phase`.
   */
  private _stateVersion = 0;
  inputs: RequiredInputs = { camera: false, microphone: false, screen: false, consent: false };

  get phase(): ControllerPhase {
    return this._phase;
  }

  set phase(value: ControllerPhase) {
    this._phase = value;
    this.notifyChange();
  }

  /** Read-only monotonically increasing snapshot version; advances exactly once per `notifyChange()` call. */
  stateVersion(): number {
    return this._stateVersion;
  }

  subscribe(listener: () => void): () => void {
    this.listeners.add(listener);
    return () => this.listeners.delete(listener);
  }

  /**
   * The single centralized notification path. Every rendered-state mutation
   * (phase, consent, media readiness, transcript, usage/spend, evaluation
   * results, error-banner state, …) must route through this method rather
   * than invoking `listeners` directly, so one notification always yields
   * exactly one version advance.
   */
  notifyChange(): void {
    this._stateVersion += 1;
    for (const listener of this.listeners) listener();
  }

  sessionId?: string;
  private capability?: string;
  /** Operation identity of the current Realtime connection's reservation (see `MintedSession.connectionId`). */
  private connectionId?: string;
  private evidenceSequence = 0;
  /**
   * Serializes evidence flushes: periodic flushes are fire-and-forget from
   * a setInterval, so without a guard two can overlap whenever the server
   * is slow (dev recompiles, load) and their sequences can arrive out of
   * order -- the server then rejects the earlier one as stale and the
   * session pauses spuriously. While a flush is in flight, periodic ticks
   * skip (the next tick carries a strictly newer cumulative snapshot) and
   * the final End Session flush waits.
   */
  private evidenceFlushInFlight = false;
  /** Last server evidence rejection, surfaced in the pause UI for diagnosis. */
  private lastEvidenceRejection?: { status?: number; code?: string; message?: string };
  private pc?: PeerConnectionLike;
  private dataChannel?: DataChannelLike;
  private micSender?: RtpSenderLike;
  private cameraSender?: RtpSenderLike;
  private screenSender?: RtpSenderLike;
  private cameraStream?: MediaStreamLike;
  private screenStream?: MediaStreamLike;
  private greetingSent = false;
  private greetingDispatchSucceeded = false;

  readonly transcript = new TranscriptAssembler();
  private usageQueue?: UsageQueue;
  private frameSampler?: FrameSampler;

  private elapsedSeconds = 0;
  private secondsSinceLastFrameSample = 0;
  frameIntervalSeconds: number = config.frameSamplingIntervalSeconds;
  private responseCount = 0;
  private inFlightResponseId: string | undefined;
  private finishing = false;
  private lastFailure: { message: string; attemptId?: string; code?: string; retryable?: boolean } | undefined;
  lastReport: unknown;

  constructor(private readonly adapters: ControllerAdapters) {}

  canStart(): boolean {
    return this.inputs.camera && this.inputs.microphone && this.inputs.screen && this.inputs.consent;
  }

  setConsent(consent: boolean): void {
    this.inputs.consent = consent;
    this.notifyChange();
  }

  async acquireCameraAndMicrophone(): Promise<void> {
    const stream = await this.adapters.getUserMedia({ video: true, audio: true });
    this.cameraStream = stream;
    this.watchTracks(stream, ["camera", "microphone"]);
    this.inputs.camera = true;
    this.inputs.microphone = true;
    this.notifyChange();
  }

  /** Returns the live camera/microphone MediaStream for rendering in the UI's camera tile. */
  getCameraStream(): MediaStreamLike | undefined {
    return this.cameraStream;
  }

  /** Returns the live screen-share MediaStream for rendering in the UI's screen tile. */
  getScreenStream(): MediaStreamLike | undefined {
    return this.screenStream;
  }

  async acquireScreen(): Promise<void> {
    const stream = await this.adapters.getDisplayMedia({ video: true });
    this.screenStream = stream;
    this.watchTracks(stream, ["screen"]);
    this.inputs.screen = true;
    this.notifyChange();
  }

  private watchTracks(stream: MediaStreamLike, kinds: Array<"camera" | "microphone" | "screen">): void {
    for (const track of stream.getTracks()) {
      const kind = track.kind === "audio" ? "microphone" : kinds.find((k) => k !== "microphone") ?? "camera";
      track.onended = () => this.handleInputLoss(kind);
    }
  }

  private handleInputLoss(kind: "camera" | "microphone" | "screen"): void {
    this.inputs[kind] = false;
    this.pauseLiveActivity("paused_input_loss");
    this.notifyChange();
  }

  /**
   * Shared live-activity pause used by every guardrail/pause trigger
   * (input loss, response budget, frame cap, spend cutoff, unconfirmed
   * accounting): gates the microphone, camera, and screen-share senders so
   * no further audio or video media reaches the provider, and cancels any
   * in-flight response so response activity actually stops rather than
   * merely changing the reported phase. A no-op outside the `live` phase.
   */
  private pauseLiveActivity(nextPhase: ControllerPhase): void {
    if (this.phase !== "live") return;
    if (this.micSender?.track) this.micSender.track.enabled = false;
    if (this.cameraSender?.track) this.cameraSender.track.enabled = false;
    if (this.screenSender?.track) this.screenSender.track.enabled = false;
    if (this.inFlightResponseId) {
      this.sendDataChannelMessage({ type: "response.cancel" });
    }
    this.phase = nextPhase;
  }

  /**
   * Reacquires a lost required input via getUserMedia/getDisplayMedia and
   * replaces the corresponding RTCRtpSender's track (camera, microphone, and
   * screen senders are each replaced through RTCRtpSender.replaceTrack) so a
   * resumed session never continues sending an ended track. Resume is
   * permitted only once every required input is live again.
   */
  async reacquireInput(kind: "camera" | "microphone" | "screen"): Promise<void> {
    if (kind === "screen") {
      const stream = await this.adapters.getDisplayMedia({ video: true });
      this.screenStream = stream;
      this.watchTracks(stream, ["screen"]);
      this.inputs.screen = true;
      if (this.screenSender) {
        const screenTrack = stream.getVideoTracks()[0];
        if (screenTrack) await this.screenSender.replaceTrack(screenTrack);
      }
    } else {
      const stream = await this.adapters.getUserMedia({ video: true, audio: true });
      this.cameraStream = stream;
      this.watchTracks(stream, ["camera", "microphone"]);
      this.inputs.camera = true;
      this.inputs.microphone = true;
      if (this.micSender) {
        const micTrack = stream.getAudioTracks()[0];
        if (micTrack) await this.micSender.replaceTrack(micTrack);
      }
      if (this.cameraSender) {
        const cameraTrack = stream.getVideoTracks()[0];
        if (cameraTrack) await this.cameraSender.replaceTrack(cameraTrack);
      }
    }
    if (this.canStart() && this.phase === "paused_input_loss") {
      // Resuming live activity: re-enable every sender's track, including
      // ones not replaced by this particular reacquisition, so a prior
      // pause never leaves an unrelated track permanently muted.
      if (this.micSender?.track) this.micSender.track.enabled = true;
      if (this.cameraSender?.track) this.cameraSender.track.enabled = true;
      if (this.screenSender?.track) this.screenSender.track.enabled = true;
      this.phase = "live";
    }
    this.notifyChange();
  }

  /**
   * Starts the Realtime session: mints the ephemeral credential server-side,
   * establishes WebRTC with only that credential, and gates the microphone
   * until the data channel opens and the sole greeting dispatch succeeds.
   */
  async startSession(): Promise<void> {
    if (!this.canStart()) throw new Error("Start Session requires live camera, microphone, screen, and consent");
    this.phase = "connecting";

    const minted = await this.adapters.mintSession();
    this.sessionId = minted.sessionId;
    this.capability = minted.capability;
    this.connectionId = minted.connectionId;
    this.frameIntervalSeconds = normalizeInterval(minted.frameSamplingIntervalSeconds);

    this.usageQueue = new UsageQueue(minted.sessionId, minted.capability, {
      submit: this.adapters.submitUsage,
      delay: this.adapters.delay,
    });
    this.frameSampler = new FrameSampler({
      captureJpeg: this.adapters.captureJpeg,
      sendConversationItem: (item) => this.sendDataChannelMessage(item),
      now: this.adapters.now,
      generateId: this.adapters.generateId,
    });

    await this.establishCall(minted.credential);
  }

  /**
   * Builds a fresh RTCPeerConnection + data channel against the given
   * ephemeral credential, re-attaching the already-acquired camera,
   * microphone, and screen tracks. Used by both the initial Start Session
   * and every explicit reconnect, so a reconnect never reuses the prior
   * credential, peer connection, or data channel.
   */
  private async establishCall(credential: string): Promise<void> {
    this.greetingSent = false;
    this.greetingDispatchSucceeded = false;
    const pc = this.adapters.createPeerConnection();
    this.pc = pc;

    // The agent's spoken audio arrives as a remote track; without a
    // playback sink the session is silent even though the call is healthy.
    pc.ontrack = (event) => {
      if (event.track.kind === "audio") this.adapters.playRemoteAudio(event.track, event.streams);
    };

    const cameraVideo = this.cameraStream?.getVideoTracks()[0];
    const micAudio = this.cameraStream?.getAudioTracks()[0];
    const screenVideo = this.screenStream?.getVideoTracks()[0];
    if (cameraVideo && this.cameraStream) this.cameraSender = pc.addTrack(cameraVideo, this.cameraStream);
    if (screenVideo && this.screenStream) this.screenSender = pc.addTrack(screenVideo, this.screenStream);
    if (micAudio && this.cameraStream) {
      this.micSender = pc.addTrack(micAudio, this.cameraStream);
      micAudio.enabled = false; // gated until greeting dispatch succeeds
    }

    const channel = pc.createDataChannel("oai-events");
    this.dataChannel = channel;
    this.phase = "awaiting_greeting";
    channel.onopen = () => {
      void this.onDataChannelOpen();
    };
    channel.onmessage = (event) => this.handleRawEvent(event.data);
    channel.onclose = () => this.handleProviderDisconnect();

    const offer = await pc.createOffer();
    await pc.setLocalDescription(offer);
    const answer = await this.adapters.exchangeSdp(credential, offer);
    await pc.setRemoteDescription(answer);
  }

  /**
   * Handles an unexpected Realtime data-channel closure (provider
   * disconnect) while the session is otherwise active: stops capture of new
   * activity, closes the now-dead peer connection, and pauses with a typed
   * reason that exposes explicit reconnect-or-end controls. A no-op during
   * the controller's own intentional teardown (End Session) or once the
   * session has already left a connected phase.
   *
   * A response that was still in flight when the channel closed can never
   * produce its `response.done` usage report now (no further data-channel
   * messages are possible) -- that operation's true cost is permanently
   * unconfirmable, not zero. Per the reservation-retention requirement
   * ("preserve reservations until the corresponding provider operation can
   * no longer produce billable usage"), this is treated the same as any
   * other unconfirmable-usage outcome: fail-closed, with the connection's
   * reservation left intact (never released) and no reconnect permitted.
   */
  private handleProviderDisconnect(): void {
    if (this.finishing) return;
    const unrecoverablePhases: ControllerPhase[] = [
      "landing",
      "paused_disconnected",
      "paused_reconnect_failed",
      "paused_cutoff",
      "ending",
      "fail_closed_transcription_timeout",
      "fail_closed_usage_unconfirmed",
      "evaluating",
      "results",
      "error",
    ];
    if (unrecoverablePhases.includes(this.phase)) return;
    if (this.micSender?.track) this.micSender.track.enabled = false;
    this.pc?.close();
    if (this.inFlightResponseId !== undefined) {
      this.phase = "fail_closed_usage_unconfirmed";
      return;
    }
    this.phase = "paused_disconnected";
  }

  /**
   * Explicit reconnect: mints a fresh ephemeral credential for the *same*
   * server-held session (never reusing the prior credential), establishes a
   * brand-new RTCPeerConnection/data channel, and resumes live activity.
   * Transcript continuity is preserved because the server-side session (and
   * its accepted evidence/usage) is untouched -- only the WebRTC call is
   * rebuilt. Never invoked automatically; only an explicit user action
   * (or an explicit automated retry path under test) calls this.
   *
   * Before minting a new connection (which supersedes the prior connection
   * and releases its residual reservation server-side, see
   * `store.reserveRealtimeConnection` -- a terminal boundary for the prior
   * connection), the prior connection's usage queue must be fully drained
   * and confirmed -- otherwise any usage already enqueued but not yet
   * durably accepted by the server would have its residual reservation
   * released while its true cost is still unknown. If the
   * drain cannot confirm (retry exhaustion / submission failure), the
   * prior connection's cost is unconfirmable and the session fails closed
   * rather than reconnecting with a silently-released reservation.
   */
  async reconnectProvider(): Promise<void> {
    if (this.phase !== "paused_disconnected" && this.phase !== "paused_reconnect_failed") return;
    if (!this.sessionId || !this.capability) return;
    this.phase = "connecting";
    if (this.usageQueue) {
      const drainResult = await this.usageQueue.drain();
      if (drainResult === "failed") {
        this.phase = "fail_closed_usage_unconfirmed";
        return;
      }
    }
    try {
      const minted = await this.adapters.mintSession({ sessionId: this.sessionId, capability: this.capability });
      this.connectionId = minted.connectionId;
      this.frameIntervalSeconds = normalizeInterval(minted.frameSamplingIntervalSeconds);
      await this.establishCall(minted.credential);
    } catch {
      this.phase = "paused_reconnect_failed";
    }
  }

  private sendDataChannelMessage(payload: Record<string, unknown>): void {
    this.dataChannel?.send(JSON.stringify(payload));
  }

  /**
   * Sends exactly one greeting `response.create` once the data channel
   * opens, enabling the microphone sender only after dispatch succeeds. If
   * dispatch fails the session remains paused/fail-closed; this path is
   * never re-entered from recovery, sampling, evaluation, retry, reconnect,
   * or End Session.
   */
  private async onDataChannelOpen(): Promise<void> {
    if (this.greetingSent) return;
    this.greetingSent = true;
    try {
      this.sendDataChannelMessage({ type: "response.create" });
      this.greetingDispatchSucceeded = true;
      // The response budget (including the greeting) is counted once each
      // response actually completes via `response.done`, not at dispatch
      // time, so the greeting is never counted twice.
      if (this.micSender?.track) this.micSender.track.enabled = true;
      this.phase = "live";
    } catch {
      this.greetingDispatchSucceeded = false;
      this.phase = "error";
    }
  }

  greetingSucceeded(): boolean {
    return this.greetingDispatchSucceeded;
  }

  micEnabled(): boolean {
    return this.micSender?.track?.enabled ?? false;
  }

  cameraEnabled(): boolean {
    return this.cameraSender?.track?.enabled ?? false;
  }

  screenEnabled(): boolean {
    return this.screenSender?.track?.enabled ?? false;
  }

  /** Advances the elapsed-time guardrail; the caller must call `handleDurationExhausted()` when this returns true. */
  tickClock(seconds: number): boolean {
    if (this.phase !== "live") return false;
    this.elapsedSeconds += seconds;
    if (this.elapsedSeconds >= config.sessionDurationCapSeconds) return true;
    return false;
  }

  /**
   * Duration exhaustion is a typed pause reason like any other guardrail
   * (budget, frame cap, cutoff): it stops new live activity (microphone,
   * in-flight response) immediately, but it does not itself end the
   * session or initiate evaluation -- a paused session must never
   * initiate evaluation on its own. The operator ends the session
   * explicitly (End Session) from the paused state, exactly like every
   * other pause reason.
   */
  handleDurationExhausted(): void {
    this.pauseLiveActivity("paused_duration");
  }

  sampleFrames(sources: FrameSource[] = ["camera", "screen"]): void {
    if (this.phase !== "live" || !this.frameSampler) return;
    this.frameSampler.sampleTick(sources);
    if (this.frameSampler.isStopped() && this.phase === "live") this.pauseLiveActivity("paused_frame_cap");
  }

  acknowledgedFrames(): CapturedFrame[] {
    return this.frameSampler?.acknowledgedFrames() ?? [];
  }

  evaluationFrames(): CapturedFrame[] {
    return this.frameSampler?.selectEvaluationFrames() ?? [];
  }

  /** Handles a single parsed Realtime server event. */
  handleRealtimeEvent(event: Record<string, unknown>): void {
    const type = event.type as string;
    switch (type) {
      case "conversation.item.input_audio_transcription.delta": {
        // Register before merging: an item must be registered before its
        // first delta is applied, or that first delta is silently dropped.
        this.transcript.registerUserTranscription(event.item_id as string, this.adapters.now());
        this.transcript.mergeUserDelta(event.item_id as string, (event.delta as string) ?? "");
        break;
      }
      case "conversation.item.input_audio_transcription.completed": {
        // A completion can be the first and only event for an item (no
        // deltas preceded it); register it before completing so
        // completion-only items are never silently discarded.
        this.transcript.registerUserTranscription(event.item_id as string, this.adapters.now());
        this.transcript.completeUserTranscription(event.item_id as string, (event.transcript as string) ?? "", this.adapters.now());
        // Only the documented transcription-completed ASR usage shape is
        // collected; an absent `usage` field is itself anomalous for a
        // completed transcription and must force cutoff, never be silently
        // skipped (see collectAsrUsage / projectAsrUsage).
        this.collectAsrUsage(event.usage);
        break;
      }
      case "conversation.item.input_audio_transcription.failed": {
        this.transcript.failUserTranscription(event.item_id as string);
        break;
      }
      // The GA Realtime API emits `response.output_audio_transcript.*`;
      // the beta emitted `response.audio_transcript.*`. Handle both, or
      // assistant speech silently vanishes from the evidence transcript
      // and the evaluation sees a one-speaker conversation.
      case "response.audio_transcript.delta":
      case "response.output_audio_transcript.delta": {
        this.transcript.registerAssistantItem(event.item_id as string, this.adapters.now());
        this.transcript.mergeAssistantDelta(event.item_id as string, (event.delta as string) ?? "");
        break;
      }
      case "response.audio_transcript.done":
      case "response.output_audio_transcript.done": {
        this.transcript.registerAssistantItem(event.item_id as string, this.adapters.now());
        this.transcript.completeAssistantItem(event.item_id as string, (event.transcript as string) ?? "");
        break;
      }
      case "response.created": {
        const response = event.response as Record<string, unknown> | undefined;
        const responseId = response?.id as string | undefined;
        if (responseId) this.inFlightResponseId = responseId;
        break;
      }
      case "response.done": {
        this.handleResponseDone(event);
        break;
      }
      case "conversation.item.added":
      case "conversation.item.done": {
        const itemId = (event.item as Record<string, unknown> | undefined)?.id as string | undefined;
        if (itemId) this.frameSampler?.acknowledge(itemId);
        break;
      }
      case "error": {
        // Provider-rejected client events (e.g. an invalid conversation
        // item) were previously swallowed here, which hid a total frame
        // delivery failure. Keep the session running but never hide the
        // rejection. No credentials or payloads: the typed error fields only.
        const err = event.error as Record<string, unknown> | undefined;
        console.error(
          `realtime provider error: code=${String(err?.code)} param=${String(err?.param)} message=${String(err?.message)}`,
        );
        break;
      }
      default:
        break;
    }
  }

  private handleRawEvent(data: string): void {
    try {
      this.handleRealtimeEvent(JSON.parse(data));
    } catch {
      // malformed event frames are ignored; they never fabricate state.
    }
  }

  private handleResponseDone(event: Record<string, unknown>): void {
    const response = event.response as Record<string, unknown> | undefined;
    this.inFlightResponseId = undefined;
    this.responseCount += 1;
    if (this.responseCount >= config.responseBudget && this.phase === "live") this.pauseLiveActivity("paused_budget");

    const outputs = (response?.output as Array<Record<string, unknown>> | undefined) ?? [];
    const reconciled: Array<{ itemId: string; text: string; timestampMs: number }> = [];
    for (const item of outputs) {
      if (item.type !== "message") continue;
      const content = (item.content as Array<Record<string, unknown>> | undefined) ?? [];
      // GA content part types are `output_audio`/`output_text`; the beta
      // used `audio`/`text`. Accept all four so `response.done` remains an
      // authoritative reconcile source for assistant turns.
      const text = content
        .filter((part) => part.type === "audio" || part.type === "text" || part.type === "output_audio" || part.type === "output_text")
        .map((part) => (part.transcript as string) ?? (part.text as string) ?? "")
        .join("");
      if (text) reconciled.push({ itemId: item.id as string, text, timestampMs: this.adapters.now() });
    }
    if (reconciled.length) this.transcript.reconcileFromResponseDone(reconciled);

    // Only the documented `response.done.response.usage` shape is collected.
    // An entirely absent `usage` field is itself anomalous for a completed
    // response and must force cutoff, never be silently skipped (see
    // collectResponseUsage / projectRealtimeUsage).
    this.collectResponseUsage(response?.usage);
  }

  private collectResponseUsage(usage: unknown): void {
    const dimensions = this.projectRealtimeUsage(usage);
    this.accountUsage(dimensions, "realtime_response");
  }

  private collectAsrUsage(usage: unknown): void {
    const dimensions = this.projectAsrUsage(usage);
    this.accountUsage(dimensions, "transcription");
  }

  /**
   * Strictly validates `response.done.response.usage` against the
   * documented schema before projecting it to priced dimensions. Absent,
   * malformed, or null-valued fields are unpriceable and never defaulted
   * to zero; they yield `null`, which forces fail-closed cutoff.
   */
  private projectRealtimeUsage(usage: unknown): UsageDimensions | null {
    const parsed = realtimeResponseUsageSchema.safeParse(usage);
    if (!parsed.success) return null;
    const { input_token_details: inputDetails, output_token_details: outputDetails } = parsed.data;
    const text = inputDetails?.text_tokens;
    const audio = inputDetails?.audio_tokens;
    const image = inputDetails?.image_tokens;
    const cached = inputDetails?.cached_tokens;
    const outText = outputDetails?.text_tokens;
    const outAudio = outputDetails?.audio_tokens;
    if ([text, audio, image, cached, outText, outAudio].some((v) => v === null)) return null;
    const dimensions: UsageDimensions = {};
    if (typeof text === "number") dimensions.input_text = text;
    if (typeof audio === "number") dimensions.input_audio = audio;
    if (typeof image === "number") dimensions.input_image = image;
    if (typeof cached === "number") dimensions.cached_input_text = cached;
    if (typeof outText === "number") dimensions.output_text = outText;
    if (typeof outAudio === "number") dimensions.output_audio = outAudio;
    return Object.keys(dimensions).length ? dimensions : null;
  }

  /**
   * Strictly validates completed-transcription ASR usage against the
   * documented schema. Absent, malformed, or null `input_tokens` is
   * unpriceable and forces fail-closed cutoff rather than being skipped or
   * defaulted to zero.
   */
  private projectAsrUsage(usage: unknown): UsageDimensions | null {
    const parsed = transcriptionCompletedUsageSchema.safeParse(usage);
    if (!parsed.success) return null;
    if (typeof parsed.data.input_tokens !== "number") return null;
    return { asr_input_audio: parsed.data.input_tokens };
  }

  private accountUsage(dimensions: UsageDimensions | null, source: UsageSource): void {
    if (!this.usageQueue || !this.connectionId) return;
    if (dimensions === null) {
      // Unpriceable/missing/null usage must never count as below cutoff:
      // fail closed immediately rather than silently treating it as zero.
      // The server rejects an empty `dimensions` payload as unpriceable and
      // forces the session fail-closed on receipt (see
      // app/api/realtime/usage/route.ts).
      this.usageQueue.enqueue({}, this.connectionId, source);
      this.forceCutoff();
      return;
    }
    this.usageQueue.enqueue(dimensions, this.connectionId, source);
  }

  private forceCutoff(): void {
    this.pauseLiveActivity("paused_cutoff");
  }

  /**
   * Submits the current cumulative, authoritative evidence snapshot
   * (transcript + bounded evaluation frames) through the authenticated
   * evidence-ingestion route with a monotonically increasing sequence
   * number. `final: true` (End Session) finalizes the session's evidence
   * for evaluation; `final: false` (periodic, mid-session) keeps the
   * session active while giving the server an up-to-date bounded evidence
   * snapshot throughout the live session.
   */
  private async flushEvidenceSnapshot(final: boolean): Promise<EvidenceFlushOutcome> {
    if (!this.sessionId || !this.capability) return { ok: false };
    if (final) {
      // The final flush must not race an in-flight periodic flush: wait for
      // it to settle so sequences are assigned and delivered in order.
      const settled = await this.waitForCondition(() => !this.evidenceFlushInFlight, config.transcriptionSettlementTimeoutMs);
      if (!settled) return { ok: false };
    }
    this.evidenceFlushInFlight = true;
    try {
      const sequence = this.evidenceSequence++;
      const result = await this.adapters.flushEvidence({
        sessionId: this.sessionId,
        capability: this.capability,
        sequence,
        final,
        evidence: { transcript: this.transcript.committedTurns(), frames: this.evaluationFrames() },
      });
      if (!result.ok) {
        this.lastEvidenceRejection = { status: result.status, code: result.code, message: result.message };
        // Typed rejection fields only; never payloads or credentials.
        console.error(
          `evidence flush rejected: sequence=${sequence} final=${final} status=${String(result.status)} code=${String(result.code)} message=${String(result.message)}`,
        );
      }
      return result;
    } finally {
      this.evidenceFlushInFlight = false;
    }
  }

  /** Last server evidence rejection (status/code/message), for the pause UI. */
  evidenceRejection(): { status?: number; code?: string; message?: string } | undefined {
    return this.lastEvidenceRejection;
  }

  /**
   * Periodic mid-session evidence submission, called alongside frame
   * sampling so the server holds an up-to-date bounded evidence snapshot
   * throughout the live session rather than only at End Session. A no-op
   * outside `live` (paused/ending/landing sessions do not submit further
   * evidence). The server's acknowledgement is the sole authority over
   * retained evidence bounds: an ingestion failure (rejected sequence,
   * conflict, oversized aggregate transcript, or transport failure) means
   * the server no longer has an up-to-date, trustworthy snapshot, so
   * continuing to accumulate further unacknowledged evidence is pointless
   * and risks an End Session flush that only surfaces the same rejection
   * much later. Pause immediately with a typed reason instead.
   */
  async periodicEvidenceFlush(): Promise<void> {
    if (this.phase !== "live") return;
    // Skip the tick while a flush is in flight: snapshots are cumulative,
    // so the next tick's flush carries everything this one would have.
    if (this.evidenceFlushInFlight) return;
    const result = await this.flushEvidenceSnapshot(false);
    if (!result.ok && this.phase === "live") this.pauseLiveActivity("paused_evidence_rejected");
  }

  usageState() {
    return {
      queueState: this.usageQueue?.getState() ?? "idle",
      cutoffReached: this.usageQueue?.isCutoffReached() ?? false,
    };
  }

  checkCutoff(): void {
    if (this.usageQueue?.isCutoffReached() && this.phase === "live") this.pauseLiveActivity("paused_cutoff");
    if (this.usageQueue?.getState() === "unconfirmed" && this.phase === "live") this.pauseLiveActivity("paused_cutoff");
  }

  /**
   * Ends the session in the exact dependency order required: stop new
   * activity, cancel/settle any in-flight response, settle pending
   * transcriptions, drain usage, flush evidence, tear down, then evaluate.
   */
  async endSession(): Promise<void> {
    if (this.finishing) return;
    this.finishing = true;
    try {
      this.phase = "ending";
      if (this.micSender?.track) this.micSender.track.enabled = false;

      if (this.inFlightResponseId) {
        this.sendDataChannelMessage({ type: "response.cancel" });
        const settled = await this.waitForCondition(() => this.inFlightResponseId === undefined, config.transcriptionSettlementTimeoutMs);
        if (!settled) {
          this.phase = "fail_closed_transcription_timeout";
          return;
        }
      }

      const pendingSettled = await this.waitForCondition(
        () => this.transcript.pendingUserItemIds().length === 0,
        config.transcriptionSettlementTimeoutMs,
      );
      if (!pendingSettled) {
        this.phase = "fail_closed_transcription_timeout";
        return;
      }

      const drainResult = await this.usageQueue?.drain();
      if (drainResult === "failed") {
        this.phase = "fail_closed_usage_unconfirmed";
        return;
      }

      const flushResult = await this.flushEvidenceSnapshot(true);
      if (!flushResult.ok) {
        this.phase = "error";
        return;
      }

      this.pc?.close();
      this.phase = "evaluating";
      await this.runEvaluation(false);
    } finally {
      this.finishing = false;
    }
  }

  private async waitForCondition(predicate: () => boolean, timeoutMs: number): Promise<boolean> {
    const deadline = this.adapters.now() + timeoutMs;
    while (!predicate()) {
      if (this.adapters.now() >= deadline) return false;
      await this.adapters.delay(10);
    }
    return true;
  }

  async retryEvaluation(): Promise<void> {
    await this.runEvaluation(true);
  }

  private async runEvaluation(retry: boolean): Promise<void> {
    this.phase = "evaluating";
    const result = await this.adapters.requestEvaluation({ sessionId: this.sessionId!, capability: this.capability!, retry });
    if (result.ok) {
      this.lastReport = (result.body as { report?: unknown }).report;
      this.lastFailure = undefined;
      this.phase = "results";
    } else {
      const body = result.body as { error?: { message?: string; attemptId?: string; code?: string; retryable?: boolean } };
      this.lastFailure = {
        message: body.error?.message ?? "Evaluation failed",
        attemptId: body.error?.attemptId,
        code: body.error?.code,
        retryable: body.error?.retryable,
      };
      this.phase = "error";
    }
    this.finishing = false;
  }

  getFailure() {
    return this.lastFailure;
  }

  isFinishing(): boolean {
    return this.finishing;
  }

  /**
   * Start New Session: clears server-held state for this session (evidence,
   * usage, reservations, evaluation state) and resets all client-side
   * session-scoped state, returning the controller to a clean `landing`
   * phase. Safe to call from `results` or `error`.
   */
  async startNewSession(): Promise<void> {
    if (this.sessionId && this.capability) {
      try {
        await this.adapters.closeSession({ sessionId: this.sessionId, capability: this.capability });
      } catch {
        // Best-effort server cleanup; the client still resets regardless.
      }
    }
    this.pc?.close();
    this.pc = undefined;
    this.dataChannel = undefined;
    this.micSender = undefined;
    this.cameraSender = undefined;
    this.screenSender = undefined;
    this.cameraStream = undefined;
    this.screenStream = undefined;
    this.sessionId = undefined;
    this.capability = undefined;
    this.connectionId = undefined;
    this.greetingSent = false;
    this.greetingDispatchSucceeded = false;
    this.usageQueue = undefined;
    this.frameSampler = undefined;
    this.elapsedSeconds = 0;
    this.secondsSinceLastFrameSample = 0;
    this.responseCount = 0;
    this.inFlightResponseId = undefined;
    this.finishing = false;
    this.evidenceSequence = 0;
    this.lastFailure = undefined;
    this.lastReport = undefined;
    this.inputs = { camera: false, microphone: false, screen: false, consent: false };
    this.transcript.reset();
    this.phase = "landing";
  }
}
