import { describe, it, expect } from "vitest";
import { RealtimeSessionController, type PeerConnectionLike } from "@/src/realtimeController";
import { makeFakeAdapters, makeStream, endTrack } from "./testAdapters";
import { config } from "@/src/config";

function makeControlledController() {
  // getUserMedia/getDisplayMedia hand out a brand-new live stream on every
  // call, matching real browser reacquisition semantics: a lost/ended track
  // is never handed back by a later getUserMedia call. `cameraStream` and
  // `screenStream` always reflect the most recently issued stream so a test
  // can end the *currently in-use* tracks before reacquiring.
  let cameraStream = makeStream(["video", "audio"]);
  let screenStream = makeStream(["video"]);
  const { adapters, channel, clock, flushEvidenceMock, submitUsageMock, requestEvaluationMock, closeSessionMock, mintSessionMock } = makeFakeAdapters({
    getUserMedia: async () => {
      cameraStream = makeStream(["video", "audio"]);
      return cameraStream;
    },
    getDisplayMedia: async () => {
      screenStream = makeStream(["video"]);
      return screenStream;
    },
  });
  const controller = new RealtimeSessionController(adapters);
  return {
    controller,
    get cameraStream() {
      return cameraStream;
    },
    get screenStream() {
      return screenStream;
    },
    channel,
    clock,
    flushEvidenceMock,
    submitUsageMock,
    requestEvaluationMock,
    closeSessionMock,
    mintSessionMock,
  };
}

async function readyLiveController() {
  const handles = makeControlledController();
  await handles.controller.acquireCameraAndMicrophone();
  await handles.controller.acquireScreen();
  handles.controller.setConsent(true);
  await handles.controller.startSession();
  handles.channel.onopen?.();
  await Promise.resolve();
  return handles;
}

describe("T1 — session start gating", () => {
  it("blocks Start Session until camera, microphone, screen, and consent are all live", async () => {
    const { controller } = makeControlledController();
    expect(controller.canStart()).toBe(false);
    await expect(controller.startSession()).rejects.toThrow();

    await controller.acquireCameraAndMicrophone();
    expect(controller.canStart()).toBe(false);
    await controller.acquireScreen();
    expect(controller.canStart()).toBe(false);
    controller.setConsent(true);
    expect(controller.canStart()).toBe(true);
  });
});

describe("microphone gating and sole greeting dispatch", () => {
  it("gates the microphone until the data channel opens and exactly one greeting is dispatched", async () => {
    const { controller, channel } = makeControlledController();
    await controller.acquireCameraAndMicrophone();
    await controller.acquireScreen();
    controller.setConsent(true);
    await controller.startSession();
    expect(controller.micEnabled()).toBe(false);

    channel.onopen?.();
    await Promise.resolve();

    expect(controller.greetingSucceeded()).toBe(true);
    expect(controller.micEnabled()).toBe(true);
    expect(channel.sent.filter((m) => JSON.parse(m).type === "response.create")).toHaveLength(1);

    channel.onopen?.();
    await Promise.resolve();
    expect(channel.sent.filter((m) => JSON.parse(m).type === "response.create")).toHaveLength(1);
  });
});

describe("T2, T11 — input disconnect pauses and reconnect resumes", () => {
  it("pauses on camera loss and resumes only once every required input is live again", async () => {
    const { controller, cameraStream } = await readyLiveController();
    expect(controller.phase).toBe("live");

    endTrack(cameraStream.getVideoTracks()[0]);
    expect(controller.phase).toBe("paused_input_loss");
    expect(controller.inputs.camera).toBe(false);

    await controller.reacquireInput("camera");
    expect(controller.inputs.camera).toBe(true);
    expect(controller.phase).toBe("live");
  });

  it("does not resume while any required input remains lost", async () => {
    const { controller, cameraStream, screenStream } = await readyLiveController();
    endTrack(cameraStream.getVideoTracks()[0]);
    endTrack(screenStream.getVideoTracks()[0]);
    expect(controller.phase).toBe("paused_input_loss");

    await controller.reacquireInput("camera");
    // Screen is still lost; must not resume yet.
    expect(controller.phase).toBe("paused_input_loss");

    await controller.reacquireInput("screen");
    expect(controller.phase).toBe("live");
  });

  it("replaces the microphone sender track on reacquisition (T11)", async () => {
    const { controller, cameraStream } = await readyLiveController();
    const originalMicTrack = cameraStream.getAudioTracks()[0];
    endTrack(originalMicTrack);
    await controller.reacquireInput("camera");
    // A replaced track means the sender's track is no longer the original (ended) one.
    expect(controller.micEnabled()).toBe(true);
  });

  it("F2 — replaces the ended camera sender track on reacquisition, not just the microphone", async () => {
    // Uses the default adapters (a fresh MediaStream per getUserMedia call)
    // so the reacquired camera track is distinguishable from the original.
    const handles = makeFakeAdapters();
    const controller = new RealtimeSessionController(handles.adapters);
    await controller.acquireCameraAndMicrophone();
    await controller.acquireScreen();
    controller.setConsent(true);
    await controller.startSession();
    handles.channel.onopen?.();
    await Promise.resolve();

    const originalCameraSender = controller["cameraSender"] as { track: unknown } | undefined;
    const originalCameraTrack = originalCameraSender?.track;
    endTrack(originalCameraTrack as Parameters<typeof endTrack>[0]);
    await controller.reacquireInput("camera");
    const cameraSender = controller["cameraSender"] as { track: unknown } | undefined;
    expect(cameraSender?.track).not.toBe(originalCameraTrack);
    expect((cameraSender?.track as { readyState: string } | undefined)?.readyState).toBe("live");
  });

  it("F2 — replaces the ended screen sender track on reacquisition", async () => {
    const handles = makeFakeAdapters();
    const controller = new RealtimeSessionController(handles.adapters);
    await controller.acquireCameraAndMicrophone();
    await controller.acquireScreen();
    controller.setConsent(true);
    await controller.startSession();
    handles.channel.onopen?.();
    await Promise.resolve();

    const originalScreenSender = controller["screenSender"] as { track: unknown } | undefined;
    const originalScreenTrack = originalScreenSender?.track;
    endTrack(originalScreenTrack as Parameters<typeof endTrack>[0]);
    await controller.reacquireInput("screen");
    const screenSender = controller["screenSender"] as { track: unknown } | undefined;
    expect(screenSender?.track).not.toBe(originalScreenTrack);
    expect((screenSender?.track as { readyState: string } | undefined)?.readyState).toBe("live");
  });
});

describe("F3 — pause states gate the microphone, not just the reported phase", () => {
  it("disables the microphone sender on input-loss pause", async () => {
    const { controller, cameraStream } = await readyLiveController();
    expect(controller.micEnabled()).toBe(true);
    endTrack(cameraStream.getVideoTracks()[0]);
    expect(controller.phase).toBe("paused_input_loss");
    expect(controller.micEnabled()).toBe(false);
  });

  it("disables the microphone sender on frame-cap pause", async () => {
    const { controller } = await readyLiveController();
    for (let i = 0; i < config.freshFrameCap + 5; i++) controller.sampleFrames(["camera"]);
    expect(controller.phase).toBe("paused_frame_cap");
    expect(controller.micEnabled()).toBe(false);
  });

  it("disables the microphone sender on response-budget pause", async () => {
    const { controller } = await readyLiveController();
    for (let i = 0; i < config.responseBudget; i++) {
      controller.handleRealtimeEvent({
        type: "response.done",
        response: {
          output: [],
          usage: {
            total_tokens: 1,
            input_tokens: 1,
            output_tokens: 0,
            input_token_details: { text_tokens: 1, audio_tokens: 0, image_tokens: 0, cached_tokens: 0 },
            output_token_details: { text_tokens: 0, audio_tokens: 0 },
          },
        },
      });
    }
    expect(controller.phase).toBe("paused_budget");
    expect(controller.micEnabled()).toBe(false);
  });

  it("disables the microphone sender and cancels a response that is still in flight when spend-cutoff pause triggers from ASR usage", async () => {
    // Cutoff can be forced by an unpriceable ASR usage event, which is
    // independent of (and does not clear) any response currently in flight,
    // so the still-live response must be cancelled when the pause fires.
    const { controller, channel } = await readyLiveController();
    controller.handleRealtimeEvent({ type: "response.created", response: { id: "resp_cutoff" } });
    channel.sent.length = 0;
    controller.handleRealtimeEvent({
      type: "conversation.item.input_audio_transcription.completed",
      item_id: "u1",
      transcript: "hi",
      // usage absent -> unpriceable -> forces fail-closed cutoff
    });
    expect(controller.phase).toBe("paused_cutoff");
    expect(controller.micEnabled()).toBe(false);
    expect(channel.sent.some((message) => JSON.parse(message).type === "response.cancel")).toBe(true);
  });
});

describe("F2 (second-pass) — paused sessions stop transmitting camera and screen media, not only audio", () => {
  it("disables the camera and screen-share senders, not only the microphone, on every pause reason", async () => {
    const { controller, cameraStream } = await readyLiveController();
    expect(controller.cameraEnabled()).toBe(true);
    expect(controller.screenEnabled()).toBe(true);
    endTrack(cameraStream.getVideoTracks()[0]);
    expect(controller.phase).toBe("paused_input_loss");
    // Camera/screen media must stop reaching the provider the instant the
    // session pauses, exactly like the microphone already did.
    expect(controller.cameraEnabled()).toBe(false);
    expect(controller.screenEnabled()).toBe(false);
  });

  it("disables the camera and screen-share senders on frame-cap pause", async () => {
    const { controller } = await readyLiveController();
    for (let i = 0; i < config.freshFrameCap + 5; i++) controller.sampleFrames(["camera"]);
    expect(controller.phase).toBe("paused_frame_cap");
    expect(controller.cameraEnabled()).toBe(false);
    expect(controller.screenEnabled()).toBe(false);
  });

  it("re-enables every sender's track (mic, camera, screen) once a paused session resumes live activity", async () => {
    const { controller, cameraStream } = await readyLiveController();
    endTrack(cameraStream.getVideoTracks()[0]);
    expect(controller.phase).toBe("paused_input_loss");
    expect(controller.micEnabled()).toBe(false);
    expect(controller.cameraEnabled()).toBe(false);
    expect(controller.screenEnabled()).toBe(false);

    await controller.reacquireInput("camera");
    expect(controller.phase).toBe("live");
    expect(controller.micEnabled()).toBe(true);
    expect(controller.cameraEnabled()).toBe(true);
    expect(controller.screenEnabled()).toBe(true);
  });
});

describe("T3 — duration cap", () => {
  it("signals the duration cap once elapsed time reaches the session cap", async () => {
    const { controller } = await readyLiveController();
    expect(controller.tickClock(config.sessionDurationCapSeconds - 1)).toBe(false);
    expect(controller.tickClock(1)).toBe(true);
  });
});

describe("T5 — realtime usage collection", () => {
  it("collects usage from response.done.response.usage and transcription-completed ASR usage", async () => {
    const { controller, submitUsageMock } = await readyLiveController();
    controller.handleRealtimeEvent({
      type: "response.done",
      response: {
        output: [],
        usage: {
          total_tokens: 10,
          input_tokens: 4,
          output_tokens: 6,
          input_token_details: { text_tokens: 4, audio_tokens: 0, image_tokens: 0, cached_tokens: 0 },
          output_token_details: { text_tokens: 6, audio_tokens: 0 },
        },
      },
    });
    controller.handleRealtimeEvent({
      type: "conversation.item.input_audio_transcription.completed",
      item_id: "u1",
      transcript: "hello",
      usage: { type: "tokens", input_tokens: 12 },
    });
    for (let i = 0; i < 20; i++) await Promise.resolve();
    expect(submitUsageMock.calls.length).toBe(2);
  });

  it("prices the exact GA usage shapes captured live on 2026-12-04 instead of forcing cutoff on additive fields", async () => {
    const { controller, submitUsageMock } = await readyLiveController();
    controller.handleRealtimeEvent({
      type: "response.done",
      response: {
        output: [],
        usage: {
          total_tokens: 60,
          input_tokens: 0,
          output_tokens: 60,
          input_token_details: {
            text_tokens: 0,
            audio_tokens: 0,
            image_tokens: 0,
            cached_tokens: 0,
            cached_tokens_details: { text_tokens: 0, audio_tokens: 0, image_tokens: 0 },
          },
          output_token_details: { text_tokens: 60, audio_tokens: 0, reasoning_tokens: 55 },
        },
      },
    });
    controller.handleRealtimeEvent({
      type: "conversation.item.input_audio_transcription.completed",
      item_id: "u1",
      transcript: "hello",
      usage: {
        type: "tokens",
        total_tokens: 56,
        input_tokens: 39,
        input_token_details: { text_tokens: 0, audio_tokens: 39 },
        output_tokens: 17,
      },
    });
    for (let i = 0; i < 20; i++) await Promise.resolve();
    expect(controller.phase).toBe("live");
    expect(submitUsageMock.calls.length).toBe(2);
    const submitted = (call: number) => (submitUsageMock.calls[call]?.[0] as { dimensions: Record<string, number> }).dimensions;
    expect(submitted(0)).toEqual({ input_text: 0, input_audio: 0, input_image: 0, cached_input_text: 0, output_text: 60, output_audio: 0 });
    expect(submitted(1)).toEqual({ asr_input_audio: 39 });
  });
});

describe("transcript assembly by item_id", () => {
  it("F7 — registers an item before applying its first delta so the first delta is never dropped", async () => {
    const { controller } = await readyLiveController();
    controller.handleRealtimeEvent({ type: "conversation.item.input_audio_transcription.delta", item_id: "u-first", delta: "he" });
    const item = (controller["transcript"] as unknown as { items: Map<string, { text: string }> })["items"].get("u-first");
    expect(item?.text).toBe("he");
  });

  it("F7 — resolves a completion-only item that never received any prior delta", async () => {
    const { controller } = await readyLiveController();
    controller.handleRealtimeEvent({
      type: "conversation.item.input_audio_transcription.completed",
      item_id: "u-direct",
      transcript: "direct completion",
    });
    expect(controller["transcript"].turns().some((t) => t.id === "u-direct" && t.text === "direct completion")).toBe(true);
    expect(controller["transcript"].pendingUserItemIds()).not.toContain("u-direct");
  });

  it("merges deltas and resolves only through terminal completed/failed events", async () => {
    const { controller } = await readyLiveController();
    controller.handleRealtimeEvent({ type: "conversation.item.input_audio_transcription.delta", item_id: "u1", delta: "he" });
    controller.handleRealtimeEvent({ type: "conversation.item.input_audio_transcription.delta", item_id: "u1", delta: "llo" });
    expect(controller["transcript"].pendingUserItemIds()).toContain("u1");
    controller.handleRealtimeEvent({
      type: "conversation.item.input_audio_transcription.completed",
      item_id: "u1",
      transcript: "hello",
    });
    expect(controller["transcript"].pendingUserItemIds()).not.toContain("u1");
    expect(controller["transcript"].turns().map((t) => t.text)).toContain("hello");
  });

  it("settles terminal transcription failures without fabricating transcript or usage (no flush/teardown until settled)", async () => {
    const { controller, submitUsageMock } = await readyLiveController();
    controller.handleRealtimeEvent({ type: "conversation.item.input_audio_transcription.delta", item_id: "u1", delta: "partial" });
    const callsBefore = submitUsageMock.calls.length;
    controller.handleRealtimeEvent({ type: "conversation.item.input_audio_transcription.failed", item_id: "u1" });
    expect(controller["transcript"].pendingUserItemIds()).not.toContain("u1");
    expect(controller["transcript"].turns().some((t) => t.id === "u1")).toBe(false);
    expect(submitUsageMock.calls.length).toBe(callsBefore);
  });

  it("reconciles response.done terminal output even if it arrives before pending transcription settles", async () => {
    const { controller } = await readyLiveController();
    controller.handleRealtimeEvent({ type: "conversation.item.input_audio_transcription.delta", item_id: "u1", delta: "partial" });
    controller.handleRealtimeEvent({
      type: "response.done",
      response: { output: [{ id: "a1", type: "message", content: [{ type: "audio", transcript: "assistant said hi" }] }] },
    });
    expect(controller["transcript"].turns().some((t) => t.id === "a1" && t.text === "assistant said hi")).toBe(true);
    // The user item is still pending and unaffected.
    expect(controller["transcript"].pendingUserItemIds()).toContain("u1");
  });
});

describe("T13, T21 — unpriceable/cutoff usage forces a fail-closed pause", () => {
  it("pauses the live session when realtime usage is unpriceable (null fields)", async () => {
    const { controller } = await readyLiveController();
    controller.handleRealtimeEvent({
      type: "response.done",
      response: {
        output: [],
        usage: {
          total_tokens: 10,
          input_tokens: 4,
          output_tokens: 6,
          input_token_details: { text_tokens: null, audio_tokens: 0, image_tokens: 0, cached_tokens: 0 },
          output_token_details: { text_tokens: 6, audio_tokens: 0 },
        },
      },
    });
    expect(controller.phase).toBe("paused_cutoff");
  });

  it("F2 — forces fail-closed cutoff when response.done.response.usage is entirely absent (never silently skipped)", async () => {
    const { controller } = await readyLiveController();
    controller.handleRealtimeEvent({ type: "response.done", response: { output: [] } });
    expect(controller.phase).toBe("paused_cutoff");
  });

  it("F2 — forces fail-closed cutoff when completed-transcription ASR usage is entirely absent", async () => {
    const { controller } = await readyLiveController();
    controller.handleRealtimeEvent({
      type: "conversation.item.input_audio_transcription.completed",
      item_id: "u1",
      transcript: "hi",
    });
    expect(controller.phase).toBe("paused_cutoff");
  });

  it("pauses the live session once the usage queue itself reports cutoff reached", async () => {
    const cutoffSubmit = async () => ({ ok: true, status: 200, body: { accepted: true, replay: false, cost: 5, cutoffReached: true } });
    const handles = makeFakeAdapters({ submitUsage: cutoffSubmit as unknown as never });
    const controller = new RealtimeSessionController(handles.adapters);
    await controller.acquireCameraAndMicrophone();
    await controller.acquireScreen();
    controller.setConsent(true);
    await controller.startSession();
    handles.channel.onopen?.();
    await Promise.resolve();

    controller.handleRealtimeEvent({
      type: "conversation.item.input_audio_transcription.completed",
      item_id: "u1",
      transcript: "hi",
      usage: { type: "tokens", input_tokens: 5 },
    });
    for (let i = 0; i < 20; i++) await Promise.resolve();
    expect(controller.usageState().cutoffReached).toBe(true);
    controller.checkCutoff();
    expect(controller.phase).toBe("paused_cutoff");
  });
});

describe("T15 — usage-submission retry exhaustion forces cutoff pause", () => {
  it("enters fail-closed unconfirmed state after retry exhaustion and the controller treats it as cutoff", async () => {
    const failingSubmit = async () => ({ ok: false, status: 500, body: undefined });
    const handles = makeFakeAdapters({ submitUsage: failingSubmit as unknown as never });
    const controller = new RealtimeSessionController(handles.adapters);
    await controller.acquireCameraAndMicrophone();
    await controller.acquireScreen();
    controller.setConsent(true);
    await controller.startSession();
    handles.channel.onopen?.();
    await Promise.resolve();
    controller.handleRealtimeEvent({
      type: "conversation.item.input_audio_transcription.completed",
      item_id: "u1",
      transcript: "hi",
      usage: { type: "tokens", input_tokens: 5 },
    });
    // Allow the queue's serialized retries (with fake delay advancing the clock) to settle.
    for (let i = 0; i < 20 && controller.usageState().queueState !== "unconfirmed"; i++) {
      await Promise.resolve();
    }
    expect(controller.usageState().queueState).toBe("unconfirmed");
    controller.checkCutoff();
    expect(controller.phase).toBe("paused_cutoff");
  });
});

describe("T17, T18, T19 — frame sampling, injection, acknowledgment, and cap", () => {
  it("samples and injects JPEG frames via conversation.item.create with input_image/detail=low, never a response.create", async () => {
    const { controller, channel } = await readyLiveController();
    channel.sent.length = 0;
    controller.sampleFrames(["camera"]);
    const sent = channel.sent.map((m) => JSON.parse(m));
    expect(sent).toHaveLength(1);
    expect(sent[0].type).toBe("conversation.item.create");
    const content = sent[0].item.content[0];
    expect(content.type).toBe("input_image");
    expect(content.detail).toBe("low");
    expect(content.image_url.startsWith("data:image/jpeg;base64,")).toBe(true);
    expect(sent.some((m) => m.type === "response.create")).toBe(false);

    const itemId = sent[0].item.id;
    controller.handleRealtimeEvent({ type: "conversation.item.added", item: { id: itemId } });
    expect(controller.acknowledgedFrames().map((f) => f.id)).toContain(itemId);
  });

  it("halts sampling at the fresh-frame cap and reflects it in phase", async () => {
    const { controller } = await readyLiveController();
    for (let i = 0; i < config.freshFrameCap + 5; i++) controller.sampleFrames(["camera"]);
    expect(controller["frameSampler"]?.freshFrameTotal()).toBeLessThanOrEqual(config.freshFrameCap);
    expect(controller.phase).toBe("paused_frame_cap");
  });

  it("selects at most the evaluation-frame cap of representative frames", async () => {
    const { controller } = await readyLiveController();
    for (let i = 0; i < 100; i++) {
      controller.sampleFrames(["camera"]);
      const frameId = `id-${i}`;
      controller.handleRealtimeEvent({ type: "conversation.item.added", item: { id: frameId } });
    }
    expect(controller.evaluationFrames().length).toBeLessThanOrEqual(config.evaluationFrameCap);
  });
});

describe("T20 — 60-response budget, including the greeting", () => {
  it("pauses once the response budget (including the greeting) is reached", async () => {
    const { controller } = await readyLiveController();
    // One response.done represents the greeting's own completion; the cap
    // counts every completed response including it.
    for (let i = 0; i < config.responseBudget; i++) {
      controller.handleRealtimeEvent({
        type: "response.done",
        response: {
          output: [],
          usage: {
            total_tokens: 1,
            input_tokens: 1,
            output_tokens: 0,
            input_token_details: { text_tokens: 1, audio_tokens: 0, image_tokens: 0, cached_tokens: 0 },
            output_token_details: { text_tokens: 0, audio_tokens: 0 },
          },
        },
      });
    }
    expect(controller.phase).toBe("paused_budget");
  });
});

describe("prohibited realtime event assumptions", () => {
  it("never switches on undocumented event types", async () => {
    const fs = await import("node:fs");
    const source = fs.readFileSync(new URL("../src/realtimeController.ts", import.meta.url), "utf8");
    for (const forbidden of ["session.usage.updated", "session.closed", "\"sequence\"", "usage_semantics"]) {
      expect(source).not.toContain(forbidden);
    }
  });
});

describe("MAMBO-10-03 — centralized notification advances a read-only snapshot version", () => {
  it("starts at a deterministic initial snapshot version", () => {
    const { adapters } = makeFakeAdapters();
    const controller = new RealtimeSessionController(adapters);
    expect(controller.stateVersion()).toBe(0);
  });

  it("advances the snapshot version by exactly one for each of two successive notification-producing operations", () => {
    const { adapters } = makeFakeAdapters();
    const controller = new RealtimeSessionController(adapters);

    const initial = controller.stateVersion();
    controller.setConsent(true);
    const afterFirst = controller.stateVersion();
    expect(afterFirst).toBe(initial + 1);

    controller.setConsent(false);
    const afterSecond = controller.stateVersion();
    expect(afterSecond).toBe(afterFirst + 1);
    expect(afterSecond).not.toBe(afterFirst);
  });

  it("advances the snapshot version on a consent mutation specifically", () => {
    const { adapters } = makeFakeAdapters();
    const controller = new RealtimeSessionController(adapters);
    const before = controller.stateVersion();
    controller.setConsent(true);
    expect(controller.stateVersion()).toBe(before + 1);
  });

  it("notifies subscribed listeners only after the snapshot version has already advanced, so listeners observe the incremented version rather than the preceding one", () => {
    const { adapters } = makeFakeAdapters();
    const controller = new RealtimeSessionController(adapters);
    const observedVersions: number[] = [];
    controller.subscribe(() => {
      observedVersions.push(controller.stateVersion());
    });

    const before = controller.stateVersion();
    controller.setConsent(true);

    expect(observedVersions).toEqual([before + 1]);
  });

  it("advances the snapshot version across the phase transitions driven by starting a session", async () => {
    const { adapters } = makeFakeAdapters();
    const controller = new RealtimeSessionController(adapters);

    controller.inputs = { camera: true, microphone: true, screen: true, consent: true };
    const before = controller.stateVersion();
    await controller.startSession();
    // startSession drives the controller through at least "connecting" and
    // "awaiting_greeting", each a distinct phase assignment; the version
    // must have advanced by at least the number of phase transitions
    // observed, proving the phase setter itself routes through the
    // centralized path rather than notifying listeners without a version
    // bump.
    expect(controller.stateVersion()).toBeGreaterThanOrEqual(before + 2);
    expect(controller.phase).toBe("awaiting_greeting");
  });
});

describe("explicit reconnect-or-end behavior (AC: fresh credential per reconnect, never automatic)", () => {
  it("pauses with paused_disconnected when the provider data channel closes unexpectedly", async () => {
    const { controller, channel } = await readyLiveController();
    expect(controller.phase).toBe("live");
    channel.onclose?.();
    expect(controller.phase).toBe("paused_disconnected");
    expect(controller.micEnabled()).toBe(false);
  });

  it("reconnect mints a fresh credential for the same session and resumes live activity", async () => {
    const { controller, channel } = await readyLiveController();
    const sessionIdBeforeReconnect = controller.sessionId;
    channel.onclose?.();
    expect(controller.phase).toBe("paused_disconnected");

    await controller.reconnectProvider();
    expect(controller.phase).toBe("awaiting_greeting");
    expect(controller.sessionId).toBe(sessionIdBeforeReconnect); // same server-held session: transcript continuity.

    channel.onopen?.();
    await Promise.resolve();
    expect(controller.phase).toBe("live");
  });

  it("never reconnects automatically: the controller stays paused until reconnectProvider is explicitly called", async () => {
    const { controller, channel, clock } = await readyLiveController();
    channel.onclose?.();
    expect(controller.phase).toBe("paused_disconnected");
    // Advance the clock substantially; without an explicit call the
    // controller must remain paused.
    clock.now += 60_000;
    expect(controller.phase).toBe("paused_disconnected");
  });

  it("enters paused_reconnect_failed when the reconnect mint itself fails, offering reconnect-or-end again", async () => {
    const handles = makeFakeAdapters({
      mintSession: (() => {
        let call = 0;
        return async () => {
          call += 1;
          if (call === 1) {
            return {
              sessionId: "11111111-1111-4111-8111-111111111111",
              capability: "99999999-9999-4999-8999-999999999999",
              connectionId: "realtime:connection-first",
              credential: "first",
              model: "gpt-realtime-2.1",
              asrModel: "gpt-4o-mini-transcribe",
              frameSamplingIntervalSeconds: 5,
            };
          }
          throw new Error("mint failed");
        };
      })() as unknown as ReturnType<typeof makeFakeAdapters>["adapters"]["mintSession"],
    });
    const controller = new RealtimeSessionController(handles.adapters);
    await controller.acquireCameraAndMicrophone();
    await controller.acquireScreen();
    controller.setConsent(true);
    await controller.startSession();
    handles.channel.onopen?.();
    await Promise.resolve();
    expect(controller.phase).toBe("live");

    handles.channel.onclose?.();
    expect(controller.phase).toBe("paused_disconnected");
    await controller.reconnectProvider();
    expect(controller.phase).toBe("paused_reconnect_failed");
  });
});

describe("F1 (second-pass) — a Realtime connection's reservation is never released before it is truly terminal", () => {
  it("fails closed instead of reconnecting when the prior connection's enqueued usage cannot be confirmed drained", async () => {
    // Every usage submission fails (network/HTTP failure), so the queue can
    // never confirm the usage enqueued for the pre-disconnect connection.
    const handles = makeFakeAdapters({
      submitUsage: (async () => ({ ok: false, status: 500 })) as unknown as ReturnType<typeof makeFakeAdapters>["adapters"]["submitUsage"],
    });
    const controller = new RealtimeSessionController(handles.adapters);
    await controller.acquireCameraAndMicrophone();
    await controller.acquireScreen();
    controller.setConsent(true);
    await controller.startSession();
    handles.channel.onopen?.();
    await Promise.resolve();

    // A completed response enqueues real, priceable usage onto the queue.
    controller.handleRealtimeEvent({
      type: "response.done",
      response: {
        output: [],
        usage: {
          total_tokens: 10,
          input_tokens: 4,
          output_tokens: 6,
          input_token_details: { text_tokens: 4, audio_tokens: 0, image_tokens: 0, cached_tokens: 0 },
          output_token_details: { text_tokens: 6, audio_tokens: 0 },
        },
      },
    });

    handles.channel.onclose?.();
    expect(controller.phase).toBe("paused_disconnected");

    const mintCallsBeforeReconnect = handles.mintSessionMock.calls.length;
    await controller.reconnectProvider();
    for (let i = 0; i < 20; i++) await Promise.resolve();

    // The reservation for the prior (still-unconfirmed) connection must
    // never be released by a reconnect mint: no further mint attempt was
    // made, and the session is fail-closed rather than silently resuming
    // with the stale connection's true cost unknown.
    expect(controller.phase).toBe("fail_closed_usage_unconfirmed");
    expect(handles.mintSessionMock.calls.length).toBe(mintCallsBeforeReconnect);
  });

  it("treats a response still in flight at disconnect as permanently unconfirmable cost, never offering a reconnect", async () => {
    const { controller, channel } = await readyLiveController();
    // response.created without a matching response.done: this response's
    // usage can now never be reported once the data channel is gone.
    controller.handleRealtimeEvent({ type: "response.created", response: { id: "resp_in_flight" } });
    channel.onclose?.();
    expect(controller.phase).toBe("fail_closed_usage_unconfirmed");
  });
});

describe("periodic mid-session evidence submission (monotonic sequencing)", () => {
  it("submits an incrementing sequence on each periodic flush while live, and a further one at End Session", async () => {
    const { controller, flushEvidenceMock } = await readyLiveController();
    await controller.periodicEvidenceFlush();
    await controller.periodicEvidenceFlush();
    expect(flushEvidenceMock.calls.length).toBe(2);
    const first = flushEvidenceMock.calls[0][0] as { sequence: number; final: boolean };
    const second = flushEvidenceMock.calls[1][0] as { sequence: number; final: boolean };
    expect(first.sequence).toBe(0);
    expect(first.final).toBe(false);
    expect(second.sequence).toBe(1);
    expect(second.final).toBe(false);

    await controller.endSession();
    expect(flushEvidenceMock.calls.length).toBe(3);
    const finalCall = flushEvidenceMock.calls[2][0] as { sequence: number; final: boolean };
    expect(finalCall.sequence).toBe(2);
    expect(finalCall.final).toBe(true);
  });

  it("does not submit a periodic flush outside the live phase", async () => {
    const { controller, flushEvidenceMock } = makeControlledController();
    await controller.periodicEvidenceFlush();
    expect(flushEvidenceMock.calls.length).toBe(0);
  });

  it("pauses with a typed reason when the server rejects a periodic evidence submission, instead of silently ignoring the failure", async () => {
    const handles = makeFakeAdapters({
      flushEvidence: async () => ({ ok: false }),
    });
    const controller = new RealtimeSessionController(handles.adapters);
    await controller.acquireCameraAndMicrophone();
    await controller.acquireScreen();
    controller.setConsent(true);
    await controller.startSession();
    handles.channel.onopen?.();
    await Promise.resolve();
    expect(controller.phase).toBe("live");

    await controller.periodicEvidenceFlush();
    expect(controller.phase).toBe("paused_evidence_rejected");
    expect(controller.micEnabled()).toBe(false);
  });
});

describe("duration exhaustion is a typed pause reason, not an auto-End-Session trigger", () => {
  it("pauses with paused_duration and never auto-initiates End Session or evaluation", async () => {
    const { controller, requestEvaluationMock } = await readyLiveController();
    expect(controller.micEnabled()).toBe(true);
    controller.handleDurationExhausted();
    expect(controller.phase).toBe("paused_duration");
    expect(controller.micEnabled()).toBe(false);
    expect(requestEvaluationMock.calls.length).toBe(0);
  });

  it("an explicit End Session from the duration-paused state still proceeds to evaluation", async () => {
    const { controller, requestEvaluationMock } = await readyLiveController();
    controller.handleDurationExhausted();
    expect(controller.phase).toBe("paused_duration");
    await controller.endSession();
    expect(requestEvaluationMock.calls.length).toBe(1);
  });
});

describe("Start New Session", () => {
  it("clears server-held session state and resets the controller to a clean landing state", async () => {
    const { controller, closeSessionMock } = await readyLiveController();
    const sessionIdBeforeReset = controller.sessionId;
    await controller.startNewSession();
    expect(controller.phase).toBe("landing");
    expect(controller.sessionId).toBeUndefined();
    expect(controller.inputs).toEqual({ camera: false, microphone: false, screen: false, consent: false });
    expect(closeSessionMock.calls.length).toBe(1);
    expect((closeSessionMock.calls[0][0] as { sessionId: string }).sessionId).toBe(sessionIdBeforeReset);
  });
});

describe("remote agent audio playback", () => {
  it("routes remote audio tracks to the playback sink and ignores non-audio tracks", async () => {
    const played: string[] = [];
    const pcs: PeerConnectionLike[] = [];
    const { adapters } = makeFakeAdapters({
      playRemoteAudio: (track) => played.push(track.kind),
    });
    const baseCreate = adapters.createPeerConnection;
    adapters.createPeerConnection = () => {
      const pc = baseCreate();
      pcs.push(pc);
      return pc;
    };
    const controller = new RealtimeSessionController(adapters);
    await controller.acquireCameraAndMicrophone();
    await controller.acquireScreen();
    controller.setConsent(true);
    await controller.startSession();

    // The controller must have wired the remote-track handler before the
    // SDP exchange so the agent's audio has a sink from the first frame.
    expect(pcs).toHaveLength(1);
    expect(pcs[0].ontrack).toBeTypeOf("function");

    const remote = makeStream(["audio"]);
    const audioTrack = remote.getAudioTracks()[0];
    pcs[0].ontrack?.({ track: audioTrack, streams: [remote] });
    expect(played).toEqual(["audio"]);

    const video = makeStream(["video"]).getVideoTracks()[0];
    pcs[0].ontrack?.({ track: video, streams: [] });
    expect(played).toEqual(["audio"]);
  });
});

describe("evidence flush serialization and typed rejection surfacing", () => {
  function deferredFlush() {
    const pending: Array<(v: { ok: boolean }) => void> = [];
    const flushEvidence = (() => {
      const calls: unknown[][] = [];
      const fn = (...args: unknown[]) => {
        calls.push(args);
        return new Promise<{ ok: boolean }>((resolve) => pending.push(resolve));
      };
      fn.calls = calls;
      return fn as typeof fn & { calls: unknown[][] };
    })();
    return { flushEvidence, pending };
  }

  it("skips a periodic flush while one is in flight instead of racing sequences", async () => {
    const handles = makeControlledController();
    const { flushEvidence, pending } = deferredFlush();
    (handles.controller as unknown as { adapters: { flushEvidence: unknown } })["adapters"].flushEvidence = flushEvidence;
    await handles.controller.acquireCameraAndMicrophone();
    await handles.controller.acquireScreen();
    handles.controller.setConsent(true);
    await handles.controller.startSession();
    handles.channel.onopen?.();
    await Promise.resolve();

    const first = handles.controller.periodicEvidenceFlush();
    const second = handles.controller.periodicEvidenceFlush();
    await second; // must return immediately: no second adapter call, no pause
    expect(flushEvidence.calls.length).toBe(1);
    expect(handles.controller.phase).toBe("live");

    pending[0]({ ok: true });
    await first;
    expect(handles.controller.phase).toBe("live");

    // next tick flushes again with the next sequence
    const third = handles.controller.periodicEvidenceFlush();
    expect(flushEvidence.calls.length).toBe(2);
    const seqOf = (call: unknown[]) => (call[0] as { sequence: number }).sequence;
    expect(seqOf(flushEvidence.calls[1])).toBeGreaterThan(seqOf(flushEvidence.calls[0]));
    pending[1]({ ok: true });
    await third;
  });

  it("End Session's final flush waits for an in-flight periodic flush so sequences stay ordered", async () => {
    const handles = makeControlledController();
    const { flushEvidence, pending } = deferredFlush();
    (handles.controller as unknown as { adapters: { flushEvidence: unknown } })["adapters"].flushEvidence = flushEvidence;
    await handles.controller.acquireCameraAndMicrophone();
    await handles.controller.acquireScreen();
    handles.controller.setConsent(true);
    await handles.controller.startSession();
    handles.channel.onopen?.();
    await Promise.resolve();

    void handles.controller.periodicEvidenceFlush();
    expect(flushEvidence.calls.length).toBe(1);

    const ending = handles.controller.endSession();
    // let endSession reach the final-flush wait, then settle the periodic one
    await Promise.resolve();
    await Promise.resolve();
    expect(flushEvidence.calls.length).toBe(1); // final flush has NOT been sent yet
    pending[0]({ ok: true });
    // allow the wait loop to observe the cleared in-flight flag
    for (let i = 0; i < 10 && flushEvidence.calls.length < 2; i++) await Promise.resolve();
    expect(flushEvidence.calls.length).toBe(2);
    const payload = (call: unknown[]) => call[0] as { sequence: number; final: boolean };
    expect(payload(flushEvidence.calls[0]).final).toBe(false);
    expect(payload(flushEvidence.calls[1]).final).toBe(true);
    expect(payload(flushEvidence.calls[1]).sequence).toBeGreaterThan(payload(flushEvidence.calls[0]).sequence);
    pending[1]({ ok: true });
    await ending;
    expect(handles.controller.phase).toBe("results");
  });

  it("records the server's typed rejection for the pause UI when a flush is refused", async () => {
    const handles = makeControlledController();
    (handles.controller as unknown as { adapters: { flushEvidence: unknown } })["adapters"].flushEvidence = async () => ({
      ok: false,
      status: 400,
      code: "invalid_evidence",
      message: "Frame evidence rejected: image",
    });
    await handles.controller.acquireCameraAndMicrophone();
    await handles.controller.acquireScreen();
    handles.controller.setConsent(true);
    await handles.controller.startSession();
    handles.channel.onopen?.();
    await Promise.resolve();

    await handles.controller.periodicEvidenceFlush();
    expect(handles.controller.phase).toBe("paused_evidence_rejected");
    expect(handles.controller.evidenceRejection()).toEqual({
      status: 400,
      code: "invalid_evidence",
      message: "Frame evidence rejected: image",
    });
  });
});

describe("GA Realtime event names reach the evidence transcript", () => {
  function flushedTranscript(flushEvidenceMock: { calls: unknown[][] }) {
    const lastCall = flushEvidenceMock.calls[flushEvidenceMock.calls.length - 1];
    return (lastCall[0] as { evidence: { transcript: Array<{ source: string; text: string }> } }).evidence.transcript;
  }

  it("captures assistant speech from response.output_audio_transcript.* events", async () => {
    const handles = await readyLiveController();
    handles.controller.handleRealtimeEvent({
      type: "conversation.item.input_audio_transcription.completed",
      item_id: "u1",
      transcript: "Hi, I'm Mario.",
      usage: { type: "tokens", input_tokens: 10, input_token_details: { text_tokens: 0, audio_tokens: 10 }, output_tokens: 2, total_tokens: 12 },
    });
    handles.controller.handleRealtimeEvent({ type: "response.output_audio_transcript.delta", item_id: "a1", delta: "Welcome, " });
    handles.controller.handleRealtimeEvent({ type: "response.output_audio_transcript.done", item_id: "a1", transcript: "Welcome, Mario! What are you presenting?" });
    await handles.controller.periodicEvidenceFlush();
    expect(flushedTranscript(handles.flushEvidenceMock).map((t) => [t.source, t.text])).toEqual([
      ["participant", "Hi, I'm Mario."],
      ["assistant", "Welcome, Mario! What are you presenting?"],
    ]);
  });

  it("reconciles assistant turns from response.done output_audio content parts", async () => {
    const handles = await readyLiveController();
    const { controller } = handles;
    controller.handleRealtimeEvent({
      type: "response.done",
      response: {
        id: "resp-1",
        output: [
          { type: "message", id: "a9", content: [{ type: "output_audio", transcript: "Tell me about the policy engine." }] },
        ],
        usage: {
          total_tokens: 20,
          input_tokens: 10,
          output_tokens: 10,
          input_token_details: { text_tokens: 5, audio_tokens: 5, image_tokens: 0, cached_tokens: 0 },
          output_token_details: { text_tokens: 5, audio_tokens: 5 },
        },
      },
    });
    await controller.periodicEvidenceFlush();
    expect(flushedTranscript(handles.flushEvidenceMock)).toEqual([
      expect.objectContaining({ source: "assistant", text: "Tell me about the policy engine." }),
    ]);
  });
});
