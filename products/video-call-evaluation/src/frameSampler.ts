import { config } from "./config";

export type FrameSource = "camera" | "screen";

export type CapturedFrame = {
  id: string;
  source: FrameSource;
  timestampMs: number;
  jpegBase64: string;
  width: number;
  height: number;
};

type IndexedFrame = CapturedFrame & { captureIndex: number };

export type FrameSamplerAdapters = {
  captureJpeg: (source: FrameSource) => { jpegBase64: string; width: number; height: number } | undefined;
  sendConversationItem: (item: Record<string, unknown>) => void;
  now: () => number;
  generateId: () => string;
};

/**
 * Samples camera and screen streams at the configured interval, recompresses
 * accepted samples to JPEG, and injects them as `conversation.item.create`
 * input_image items with `detail: "low"`. Enforces the fresh-frame cap (240)
 * by visibly stopping sampling at the cap, and never dispatches a per-frame
 * `response.create`.
 */
export class FrameSampler {
  private freshFrameCount = 0;
  private acknowledged = new Map<string, IndexedFrame>();
  private pending = new Map<string, IndexedFrame>();
  private stopped = false;
  /**
   * Fixed stride (fresh-frame cap / evaluation-frame cap, e.g. 240/48 = 5)
   * used to decide, once and for all at capture time, whether a given
   * frame is one of the (up to) `evaluationFrameCap` representative frames
   * attached to evaluation. Because the decision depends only on a frame's
   * own immutable capture index -- never on how many frames are currently
   * acknowledged -- a frame that qualifies today still qualifies, at the
   * same relative position, after more frames are captured and
   * acknowledged later. This keeps `selectEvaluationFrames()` a strict
   * append-only extension of every previous call, matching the evidence
   * store's append-only ingestion invariant (`isExtensionOf` in
   * `store.ts`), instead of re-choosing an entirely different evenly-spaced
   * subset out of a growing pool on every periodic flush.
   */
  private readonly evaluationStride = Math.max(1, Math.ceil(config.freshFrameCap / config.evaluationFrameCap));

  constructor(private readonly adapters: FrameSamplerAdapters) {}

  isStopped(): boolean {
    return this.stopped;
  }

  freshFrameTotal(): number {
    return this.freshFrameCount;
  }

  /** Samples one frame per configured source; a no-op once the cap is hit. */
  sampleTick(sources: FrameSource[]): void {
    if (this.stopped) return;
    for (const source of sources) {
      if (this.freshFrameCount >= config.freshFrameCap) {
        this.stopped = true;
        return;
      }
      const captured = this.adapters.captureJpeg(source);
      if (!captured) continue;
      const id = this.adapters.generateId();
      const captureIndex = this.freshFrameCount;
      const frame: IndexedFrame = { id, source, timestampMs: this.adapters.now(), captureIndex, ...captured };
      this.freshFrameCount++;
      this.pending.set(id, frame);
      this.adapters.sendConversationItem({
        type: "conversation.item.create",
        item: {
          id,
          type: "message",
          role: "user",
          content: [
            {
              type: "input_image",
              image_url: `data:image/jpeg;base64,${captured.jpegBase64}`,
              detail: "low",
            },
          ],
        },
      });
    }
  }

  /** Marks a frame acknowledged via conversation.item.added/done. */
  acknowledge(itemId: string): void {
    const frame = this.pending.get(itemId);
    if (!frame) return;
    this.pending.delete(itemId);
    this.acknowledged.set(itemId, frame);
  }

  private acknowledgedIndexedFrames(): IndexedFrame[] {
    return [...this.acknowledged.values()];
  }

  acknowledgedFrames(): CapturedFrame[] {
    return this.acknowledgedIndexedFrames();
  }

  /**
   * Selects at most `evaluationFrameCap` representative frames, evenly
   * spaced across the session by capture index rather than by how many
   * frames happen to be acknowledged right now. A frame qualifies exactly
   * once, forever, based on its own `captureIndex` (`captureIndex %
   * evaluationStride === 0`); later calls can only append newly-qualifying,
   * later-timestamped frames to the end of the previously returned list --
   * never reorder, replace, or drop an already-returned frame. This keeps
   * every periodic submission a strict extension of the last, satisfying
   * the evidence store's append-only ingestion invariant.
   */
  selectEvaluationFrames(): CapturedFrame[] {
    const qualifying = this.acknowledgedIndexedFrames()
      .filter((frame) => frame.captureIndex % this.evaluationStride === 0)
      .sort((a, b) => a.timestampMs - b.timestampMs);
    return qualifying.slice(0, config.evaluationFrameCap);
  }
}
