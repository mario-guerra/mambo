import { describe, expect, it } from "vitest";
import { TranscriptAssembler } from "@/src/transcript";

/**
 * committedTurns() is the flush-safe evidence view: every snapshot it
 * returns must be a strict append-only extension of every earlier snapshot
 * (the evidence store rejects anything else as a conflict, which pauses the
 * live session as `paused_evidence_rejected`).
 */
const isExtension = (prior: { id: string; text: string }[], next: { id: string; text: string }[]) =>
  prior.length <= next.length && prior.every((turn, i) => JSON.stringify(turn) === JSON.stringify(next[i]));

describe("TranscriptAssembler.committedTurns append-only evidence view", () => {
  it("withholds later-completed turns while an earlier registration is still pending, then extends", () => {
    const t = new TranscriptAssembler();
    // Live ordering: user speaks first (async ASR still pending) while the
    // assistant's reply completes immediately.
    t.registerUserTranscription("u1", 1000);
    t.registerAssistantItem("a1", 2000);
    t.completeAssistantItem("a1", "assistant reply");

    const first = t.committedTurns();
    expect(first).toEqual([]); // a1 withheld behind pending u1

    t.completeUserTranscription("u1", "user question", 1500);
    const second = t.committedTurns();
    expect(second.map((turn) => turn.id)).toEqual(["u1", "a1"]);
    expect(isExtension(first, second)).toBe(true);
  });

  it("freezes committed turns against later reconciliation overwrites", () => {
    const t = new TranscriptAssembler();
    t.registerAssistantItem("a1", 1000);
    t.completeAssistantItem("a1", "original text");
    const flushed = t.committedTurns();
    expect(flushed[0]?.text).toBe("original text");

    t.reconcileFromResponseDone([{ itemId: "a1", text: "rewritten text", timestampMs: 2000 }]);
    const after = t.committedTurns();
    expect(after[0]?.text).toBe("original text");
    expect(isExtension(flushed, after)).toBe(true);
  });

  it("consumes failed and empty-text items without blocking or emitting turns", () => {
    const t = new TranscriptAssembler();
    t.registerUserTranscription("u-fail", 1000);
    t.registerUserTranscription("u-empty", 1100);
    t.registerAssistantItem("a1", 1200);
    t.failUserTranscription("u-fail");
    t.completeUserTranscription("u-empty", "", 1150);
    t.completeAssistantItem("a1", "assistant reply");

    expect(t.committedTurns().map((turn) => turn.id)).toEqual(["a1"]);
  });

  it("reset clears the committed prefix for a new session", () => {
    const t = new TranscriptAssembler();
    t.registerAssistantItem("a1", 1000);
    t.completeAssistantItem("a1", "hello");
    expect(t.committedTurns()).toHaveLength(1);
    t.reset();
    expect(t.committedTurns()).toEqual([]);
  });
});

describe("per-turn text cap at the evidence seam", () => {
  it("bounds an over-cap turn to the schema limit without splitting a surrogate pair", async () => {
    const { transcriptTurnSchema, TRANSCRIPT_TURN_TEXT_MAX_CHARS } = await import("@/src/schemas");
    const t = new TranscriptAssembler();
    t.registerAssistantItem("a1", 1000);
    // Pad so an astral (2-unit) emoji straddles the cap boundary.
    t.completeAssistantItem("a1", "x".repeat(TRANSCRIPT_TURN_TEXT_MAX_CHARS - 1) + "\u{1F600}".repeat(50));
    const [turn] = t.committedTurns();
    expect(turn.text.length).toBeLessThanOrEqual(TRANSCRIPT_TURN_TEXT_MAX_CHARS);
    expect(transcriptTurnSchema.safeParse(turn).success).toBe(true);
    // no lone surrogate at the cut
    expect(turn.text.charCodeAt(turn.text.length - 1)).toBeLessThan(0xd800);
  });
});
