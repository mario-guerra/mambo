import { describe, it, expect } from "vitest";
import { RealtimeSessionController } from "@/src/realtimeController";
import { makeFakeAdapters, makeStream } from "./testAdapters";
import { config } from "@/src/config";

async function readyLiveController(overrides: Parameters<typeof makeFakeAdapters>[0] = {}) {
  const handles = makeFakeAdapters(overrides);
  const controller = new RealtimeSessionController(handles.adapters);
  await controller.acquireCameraAndMicrophone();
  await controller.acquireScreen();
  controller.setConsent(true);
  await controller.startSession();
  handles.channel.onopen?.();
  await Promise.resolve();
  return { controller, ...handles };
}

describe("T6 — End Session dependency order", () => {
  it("settles pending transcription, drains usage, flushes evidence, tears down, then evaluates", async () => {
    const { controller, flushEvidenceMock, requestEvaluationMock, submitUsageMock } = await readyLiveController();

    controller.handleRealtimeEvent({
      type: "conversation.item.input_audio_transcription.delta",
      item_id: "u1",
      delta: "hello",
    });

    const endPromise = controller.endSession();
    // Pending transcription is still outstanding; evidence must not be flushed yet.
    await Promise.resolve();
    expect(flushEvidenceMock.calls.length).toBe(0);

    controller.handleRealtimeEvent({
      type: "conversation.item.input_audio_transcription.completed",
      item_id: "u1",
      transcript: "hello",
      usage: { type: "tokens", input_tokens: 3 },
    });

    await endPromise;

    expect(flushEvidenceMock.calls.length).toBe(1);
    expect(requestEvaluationMock.calls.length).toBe(1);
    expect(controller.phase).toBe("results");

    const flushedEvidence = (flushEvidenceMock.calls[0][0] as { evidence: { transcript: Array<{ text: string }> } }).evidence;
    expect(flushedEvidence.transcript.some((t) => t.text === "hello")).toBe(true);
    // Usage confirmed before evidence flush.
    expect(submitUsageMock.calls.length).toBeGreaterThan(0);
  });

  it("enters fail-closed state on transcription-settlement timeout without flush, teardown, or evaluation", async () => {
    const { controller, flushEvidenceMock, requestEvaluationMock } = await readyLiveController();
    controller.handleRealtimeEvent({
      type: "conversation.item.input_audio_transcription.delta",
      item_id: "stuck",
      delta: "never completes",
    });

    await controller.endSession();

    expect(controller.phase).toBe("fail_closed_transcription_timeout");
    expect(flushEvidenceMock.calls.length).toBe(0);
    expect(requestEvaluationMock.calls.length).toBe(0);
  });

  it("remains fail-closed without flush/teardown/evaluation when the usage queue fails to drain", async () => {
    const failingSubmit = async () => ({ ok: false, status: 500, body: undefined });
    const { controller, flushEvidenceMock, requestEvaluationMock } = await readyLiveController({
      submitUsage: failingSubmit as unknown as never,
    });
    controller.handleRealtimeEvent({
      type: "conversation.item.input_audio_transcription.completed",
      item_id: "u1",
      transcript: "hi",
      usage: { type: "tokens", input_tokens: 2 },
    });

    await controller.endSession();

    expect(controller.phase).toBe("fail_closed_usage_unconfirmed");
    expect(flushEvidenceMock.calls.length).toBe(0);
    expect(requestEvaluationMock.calls.length).toBe(0);
  });
});

describe("F1 — End Session tracks, cancels, and awaits an in-flight response", () => {
  it("sends response.cancel and withholds evidence flush until the cancelled response settles via response.done", async () => {
    const { controller, channel, flushEvidenceMock } = await readyLiveController();
    controller.handleRealtimeEvent({ type: "response.created", response: { id: "resp_1" } });

    const endPromise = controller.endSession();
    await Promise.resolve();
    expect(flushEvidenceMock.calls.length).toBe(0);
    expect(channel.sent.some((message) => JSON.parse(message).type === "response.cancel")).toBe(true);

    controller.handleRealtimeEvent({ type: "response.done", response: { output: [] } });
    await endPromise;

    expect(flushEvidenceMock.calls.length).toBe(1);
  });

  it("enters fail-closed transcription-settlement-timeout state without flush/teardown/evaluation when the in-flight response never settles", async () => {
    const { controller, flushEvidenceMock, requestEvaluationMock } = await readyLiveController();
    controller.handleRealtimeEvent({ type: "response.created", response: { id: "resp_stuck" } });

    await controller.endSession();

    expect(controller.phase).toBe("fail_closed_transcription_timeout");
    expect(flushEvidenceMock.calls.length).toBe(0);
    expect(requestEvaluationMock.calls.length).toBe(0);
  });
});

describe("T7 — retry uses preserved evidence", () => {
  it("retries using the same server-owned evidence without re-flushing it", async () => {
    const evaluationCalls: Array<{ sessionId: string; retry: boolean }> = [];
    const failingEvaluation = async (payload: { sessionId: string; retry: boolean }) => {
      evaluationCalls.push(payload);
      return { ok: false, status: 502, body: { error: { message: "provider error", attemptId: "a1" } } };
    };
    const { controller, flushEvidenceMock } = await readyLiveController({
      requestEvaluation: failingEvaluation as unknown as never,
    });

    await controller.endSession();
    expect(controller.phase).toBe("error");
    expect(flushEvidenceMock.calls.length).toBe(1);
    expect(evaluationCalls.length).toBe(1);
    expect(evaluationCalls[0].retry).toBe(false);

    await controller.retryEvaluation();
    expect(evaluationCalls.length).toBe(2);
    expect(evaluationCalls[1].retry).toBe(true);
    expect(evaluationCalls[1].sessionId).toBe(evaluationCalls[0].sessionId);
    // Evidence is not re-flushed on retry.
    expect(flushEvidenceMock.calls.length).toBe(1);
  });
});

describe("T8 — failed retry clears the finishing guard and remains dispatchable", () => {
  it("allows another retry attempt after a failed retry", async () => {
    const failingEvaluation = async () => ({ ok: false, status: 502, body: { error: { message: "still failing" } } });
    const { controller } = await readyLiveController({ requestEvaluation: failingEvaluation as unknown as never });

    await controller.endSession();
    expect(controller.isFinishing()).toBe(false);

    await controller.retryEvaluation();
    expect(controller.phase).toBe("error");
    expect(controller.isFinishing()).toBe(false);

    // The guard was cleared; another retry is dispatchable.
    await controller.retryEvaluation();
    expect(controller.isFinishing()).toBe(false);
  });
});

describe("T16 — reset and second sequential session", () => {
  it("supports starting a brand new controller/session after one completes", async () => {
    const { controller } = await readyLiveController();
    await controller.endSession();
    expect(controller.phase).toBe("results");

    const second = (await readyLiveController()).controller;
    expect(second.sessionId).toBeTruthy();
    expect(second.phase).toBe("live");
  });
});
