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
  /**
   * The committed evaluation selection: every frame ever returned by
   * `selectEvaluationFrames()`, in the exact order it was returned. Once a
   * selection has been returned (and therefore potentially flushed to the
   * server, which retains accepted evidence append-only), it is immutable:
   * later calls may only append to it, never reorder, replace, or drop an
   * entry.
   */
  private committedSelection: IndexedFrame[] = [];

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

  /**
   * Strips the internal `captureIndex` bookkeeping field before a frame
   * crosses the evidence seam. The server's frame schema is strict
   * (`frameMetadataSchema`), so leaking any extra key rejects the entire
   * evidence flush with 400 `unrecognized_keys` -- and because retained
   * evidence is cumulative, every later flush too. Structural typing does
   * not catch this (IndexedFrame is assignable to CapturedFrame), so the
   * narrowing must be explicit.
   */
  private static toCapturedFrame({ captureIndex: _captureIndex, ...frame }: IndexedFrame): CapturedFrame {
    return frame;
  }

  acknowledgedFrames(): CapturedFrame[] {
    return this.acknowledgedIndexedFrames().map(FrameSampler.toCapturedFrame);
  }

  /**
   * Selects at most `evaluationFrameCap` representative frames, evenly
   * spaced across the session by capture index rather than by how many
   * frames happen to be acknowledged right now. A frame qualifies exactly
   * once, forever, based on its own `captureIndex` (`captureIndex %
   * evaluationStride === 0`).
   *
   * Acknowledgements can arrive out of capture order, and every returned
   * selection may be flushed immediately to the evidence store, which
   * accepts only strict append-only extensions of previously accepted
   * evidence (`isExtensionOf` in `store.ts`). So each call *commits* the
   * selection it returns: subsequent calls may only APPEND qualifying
   * frames whose capture index is strictly greater than the last committed
   * frame's -- a late acknowledgement of an earlier-captured frame is
   * permanently withheld rather than prepended or inserted, because the
   * committed prefix (potentially already accepted by the server at fixed
   * indices) must never be rewritten. Newly appended frames are ordered by
   * capture index, so the committed list stays capture-ordered (and, with
   * a monotonic clock, timestamp-ordered) end to end.
   */
  selectEvaluationFrames(): CapturedFrame[] {
    const lastCommittedIndex =
      this.committedSelection.length > 0 ? this.committedSelection[this.committedSelection.length - 1].captureIndex : -1;
    const additions = this.acknowledgedIndexedFrames()
      .filter((frame) => frame.captureIndex % this.evaluationStride === 0 && frame.captureIndex > lastCommittedIndex)
      .sort((a, b) => a.captureIndex - b.captureIndex);
    for (const frame of additions) {
      if (this.committedSelection.length >= config.evaluationFrameCap) break;
      this.committedSelection.push(frame);
    }
    return this.committedSelection.map(FrameSampler.toCapturedFrame);
  }
}
