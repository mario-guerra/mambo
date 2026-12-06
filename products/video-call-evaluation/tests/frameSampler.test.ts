import { describe, it, expect } from "vitest";
import { FrameSampler } from "@/src/frameSampler";
import { config } from "@/src/config";

function makeSampler() {
  let now = 0;
  let idCounter = 0;
  const sent: Record<string, unknown>[] = [];
  const sampler = new FrameSampler({
    captureJpeg: () => ({ jpegBase64: "AAAA", width: 10, height: 10 }),
    sendConversationItem: (item) => sent.push(item),
    now: () => now,
    generateId: () => `frame-${idCounter++}`,
  });
  return {
    sampler,
    sent,
    tick(source: "camera" | "screen" = "camera") {
      now += 1000;
      sampler.sampleTick([source]);
    },
    ackAll() {
      for (const item of sent) {
        sampler.acknowledge((item.item as { id: string }).id);
      }
    },
  };
}

describe("F3 (second-pass) — frame evaluation selection is a strict append-only extension", () => {
  it("never reorders, replaces, or drops a previously-selected frame as more frames are captured and acknowledged", () => {
    const h = makeSampler();
    // Acknowledge in small batches, checking after each that the
    // previously returned selection is an exact prefix of the new one.
    let previousSelection = h.sampler.selectEvaluationFrames();
    for (let batch = 0; batch < 24; batch++) {
      for (let i = 0; i < 10; i++) h.tick("camera");
      h.ackAll();
      const selection = h.sampler.selectEvaluationFrames();
      expect(selection.length).toBeGreaterThanOrEqual(previousSelection.length);
      for (let i = 0; i < previousSelection.length; i++) {
        expect(selection[i].id).toBe(previousSelection[i].id);
      }
      previousSelection = selection;
    }
    // Eventually exactly evaluationFrameCap frames are selected out of the
    // full freshFrameCap pool.
    expect(previousSelection.length).toBe(config.evaluationFrameCap);
  });

  it("never selects more than evaluationFrameCap frames", () => {
    const h = makeSampler();
    for (let i = 0; i < config.freshFrameCap + 10; i++) h.tick("camera");
    h.ackAll();
    expect(h.sampler.selectEvaluationFrames().length).toBeLessThanOrEqual(config.evaluationFrameCap);
  });

  it("acknowledging frames out of capture order still yields a timestamp-ordered, stable selection", () => {
    const h = makeSampler();
    for (let i = 0; i < 20; i++) h.tick("camera");
    // Acknowledge in reverse order.
    for (const item of [...h.sent].reverse()) {
      h.sampler.acknowledge((item.item as { id: string }).id);
    }
    const selection = h.sampler.selectEvaluationFrames();
    for (let i = 1; i < selection.length; i++) {
      expect(selection[i].timestampMs).toBeGreaterThanOrEqual(selection[i - 1].timestampMs);
    }
  });
});
