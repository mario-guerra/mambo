import { config } from "./config";
import { TRANSCRIPT_TURN_TEXT_MAX_CHARS } from "./schemas";
import type { TranscriptTurn } from "./schemas";

/**
 * Bounds one turn's text to the server schema's hard per-turn character
 * cap without splitting a surrogate pair. A single over-cap turn would
 * otherwise invalidate the whole evidence flush (schema 400) and, because
 * snapshots are cumulative, every later flush too.
 */
function capTurnText(text: string): string {
  if (text.length <= TRANSCRIPT_TURN_TEXT_MAX_CHARS) return text;
  let capped = text.slice(0, TRANSCRIPT_TURN_TEXT_MAX_CHARS);
  const last = capped.charCodeAt(capped.length - 1);
  if (last >= 0xd800 && last <= 0xdbff) capped = capped.slice(0, -1);
  return capped;
}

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
  /**
   * The committed evidence transcript: every turn ever returned by
   * `committedTurns()`, frozen at commit time. Once a turn has been
   * returned (and therefore potentially flushed to the evidence store,
   * which accepts only strict append-only extensions of previously
   * accepted evidence -- `isExtensionOf` in `store.ts`), it is immutable:
   * later calls may only append, never reorder, rewrite, or drop it.
   */
  private committed: TranscriptTurn[] = [];
  private committedThroughRegistration = -1;

  /** Clears all retained transcript state (Start New Session). */
  reset(): void {
    this.items.clear();
    this.registrationCounter = 0;
    this.committed = [];
    this.committedThroughRegistration = -1;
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

  /**
   * The flush-safe transcript view for evidence submission. Items complete
   * out of registration order in a live session (a user turn's async ASR
   * transcription routinely completes *after* the assistant's reply to it),
   * and `reconcileFromResponseDone` may overwrite an already-completed
   * assistant turn's text. Either would rewrite an index the server already
   * accepted, which the evidence store rejects as a `conflict` (its
   * append-only `isExtensionOf` invariant) and the controller surfaces as
   * `paused_evidence_rejected`.
   *
   * So each call *commits* a stable prefix: it advances, in registration
   * order, only through items that have reached a terminal status
   * (completed or failed) and stops at the first still-pending item. A
   * committed turn is copied at commit time and never re-read, so later
   * text mutation cannot alter flushed evidence; failed and empty-text
   * items are consumed without emitting a turn. New registrations always
   * receive a higher registration number, so the committed list only ever
   * grows by strict extension.
   */
  committedTurns(): TranscriptTurn[] {
    const ordered = [...this.items.values()].sort((a, b) => a.registration - b.registration);
    for (const item of ordered) {
      if (item.registration <= this.committedThroughRegistration) continue;
      if (item.status === "pending") break;
      this.committedThroughRegistration = item.registration;
      if (item.status === "completed" && item.text.length > 0 && this.committed.length < config.transcriptTurnCap) {
        this.committed.push({ id: item.itemId, timestampMs: item.timestampMs, source: item.source, text: capTurnText(item.text) });
      }
    }
    return [...this.committed];
  }

  size(): number {
    return this.items.size;
  }
}
