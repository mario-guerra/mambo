import { config } from "./config";
import type { TranscriptTurn } from "./schemas";

type PendingStatus = "pending" | "completed" | "failed";

type TranscriptItem = {
  itemId: string;
  source: "participant" | "assistant";
  text: string;
  timestampMs: number;
  status: PendingStatus;
  registration: number;
};

/**
 * Assembles the Realtime transcript by `item_id`, not arrival order. User
 * transcription items are registered when an outstanding completion is
 * established and resolved only through terminal completed/failed events.
 * Assistant items accumulate deltas and are reconciled against the
 * authoritative text in `response.done`. The 200-turn cap is enforced
 * deterministically: once reached, further registrations are dropped so the
 * evidence sent for evaluation never exceeds the cap.
 */
export class TranscriptAssembler {
  private items = new Map<string, TranscriptItem>();
  private registrationCounter = 0;

  /** Clears all retained transcript state (Start New Session). */
  reset(): void {
    this.items.clear();
    this.registrationCounter = 0;
  }

  registerUserTranscription(itemId: string, timestampMs: number): void {
    if (this.items.has(itemId)) return;
    if (this.items.size >= config.transcriptTurnCap) return;
    this.items.set(itemId, {
      itemId,
      source: "participant",
      text: "",
      timestampMs,
      status: "pending",
      registration: this.registrationCounter++,
    });
  }

  mergeUserDelta(itemId: string, delta: string): void {
    const item = this.items.get(itemId);
    if (!item) return;
    item.text += delta;
  }

  completeUserTranscription(itemId: string, finalText: string, timestampMs?: number): void {
    const item = this.items.get(itemId);
    if (!item) return;
    item.text = finalText;
    item.status = "completed";
    if (timestampMs !== undefined) item.timestampMs = timestampMs;
  }

  failUserTranscription(itemId: string): void {
    const item = this.items.get(itemId);
    if (!item) return;
    item.status = "failed";
  }

  registerAssistantItem(itemId: string, timestampMs: number): void {
    if (this.items.has(itemId)) return;
    if (this.items.size >= config.transcriptTurnCap) return;
    this.items.set(itemId, {
      itemId,
      source: "assistant",
      text: "",
      timestampMs,
      status: "pending",
      registration: this.registrationCounter++,
    });
  }

  mergeAssistantDelta(itemId: string, delta: string): void {
    const item = this.items.get(itemId);
    if (!item) return;
    item.text += delta;
  }

  completeAssistantItem(itemId: string, finalText: string): void {
    const item = this.items.get(itemId);
    if (!item) return;
    item.text = finalText;
    item.status = "completed";
  }

  /**
   * Reconciles assistant text against the authoritative `response.done`
   * output, overwriting any partially-assembled delta text for the same
   * item id(s).
   */
  reconcileFromResponseDone(outputs: Array<{ itemId: string; text: string; timestampMs: number }>): void {
    for (const output of outputs) {
      const existing = this.items.get(output.itemId);
      if (existing) {
        existing.text = output.text;
        existing.status = "completed";
      } else if (this.items.size < config.transcriptTurnCap) {
        this.items.set(output.itemId, {
          itemId: output.itemId,
          source: "assistant",
          text: output.text,
          timestampMs: output.timestampMs,
          status: "completed",
          registration: this.registrationCounter++,
        });
      }
    }
  }

  pendingUserItemIds(): string[] {
    return [...this.items.values()]
      .filter((item) => item.source === "participant" && item.status === "pending")
      .map((item) => item.itemId);
  }

  turns(): TranscriptTurn[] {
    return [...this.items.values()]
      .filter((item) => item.status === "completed" && item.text.length > 0)
      .sort((a, b) => a.registration - b.registration)
      .slice(0, config.transcriptTurnCap)
      .map((item) => ({ id: item.itemId, timestampMs: item.timestampMs, source: item.source, text: item.text }));
  }

  size(): number {
    return this.items.size;
  }
}
