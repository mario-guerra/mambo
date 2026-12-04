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
  private acknowledged = new Map<string, CapturedFrame>();
  private pending = new Map<string, CapturedFrame>();
  private stopped = false;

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
      const frame: CapturedFrame = { id, source, timestampMs: this.adapters.now(), ...captured };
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

  acknowledgedFrames(): CapturedFrame[] {
    return [...this.acknowledged.values()];
  }

  /** Selects at most `evaluationFrameCap` representative frames, evenly spaced. */
  selectEvaluationFrames(): CapturedFrame[] {
    const frames = this.acknowledgedFrames().sort((a, b) => a.timestampMs - b.timestampMs);
    if (frames.length <= config.evaluationFrameCap) return frames;
    const step = frames.length / config.evaluationFrameCap;
    const selected: CapturedFrame[] = [];
    for (let i = 0; i < config.evaluationFrameCap; i++) {
      selected.push(frames[Math.floor(i * step)]);
    }
    return selected;
  }
}
