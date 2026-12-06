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

  it("a late acknowledgement of an earlier-captured frame only ever APPENDS: it never prepends to or rewrites a previously flushed selection", () => {
    const h = makeSampler();
    // Capture 16 frames; with stride freshFrameCap/evaluationFrameCap = 5,
    // the qualifying capture indices are 0, 5, 10, 15.
    for (let i = 0; i < 16; i++) h.tick("camera");

    // Acknowledgements arrive out of capture order: a LATER-captured
    // qualifying frame (index 5) is acknowledged first, and a selection is
    // taken (periodic flush -- the server accepts it at index 0, fixed).
    h.sampler.acknowledge("frame-5");
    const firstSelection = h.sampler.selectEvaluationFrames();
    expect(firstSelection.map((f) => f.id)).toEqual(["frame-5"]);

    // Now the EARLIER-captured qualifying frame (index 0) is acknowledged
    // late. The next selection must preserve the committed prefix at the
    // same indices -- the late frame is withheld, never prepended.
    h.sampler.acknowledge("frame-0");
    const secondSelection = h.sampler.selectEvaluationFrames();
    expect(secondSelection.map((f) => f.id)).toEqual(["frame-5"]);

    // Later-captured qualifying frames still append after the committed
    // prefix, in capture order, even when their acks arrive out of order.
    h.sampler.acknowledge("frame-15");
    h.sampler.acknowledge("frame-10");
    const thirdSelection = h.sampler.selectEvaluationFrames();
    expect(thirdSelection.map((f) => f.id)).toEqual(["frame-5", "frame-10", "frame-15"]);
    // Every selection is a strict prefix-preserving (append-only) extension
    // of the previous one.
    for (let i = 0; i < secondSelection.length; i++) {
      expect(thirdSelection[i].id).toBe(secondSelection[i].id);
    }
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

describe("flushed frames conform to the server's strict evidence schema", () => {
  it("emits frames that parse under frameMetadataSchema with no internal bookkeeping keys", async () => {
    // Regression: selectEvaluationFrames leaked the internal captureIndex
    // field; the strict server schema rejected every evidence flush
    // containing a frame with 400 unrecognized_keys, pausing live sessions
    // as paused_evidence_rejected. Structural typing cannot catch extra
    // properties, so the seam is pinned by the real schema.
    const { frameMetadataSchema } = await import("@/src/schemas");
    const h = makeSampler();
    for (let i = 0; i < 6; i++) h.tick(i % 2 === 0 ? "camera" : "screen");
    h.ackAll();
    const evaluation = h.sampler.selectEvaluationFrames();
    const acknowledged = h.sampler.acknowledgedFrames();
    expect(evaluation.length).toBeGreaterThan(0);
    expect(acknowledged.length).toBeGreaterThan(0);
    for (const frame of [...evaluation, ...acknowledged]) {
      const parsed = frameMetadataSchema.safeParse(frame);
      expect(parsed.success, JSON.stringify(parsed.success ? undefined : parsed.error.issues)).toBe(true);
    }
  });
});
