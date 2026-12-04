import { describe, it, expect } from "vitest";
import { parseResponsesOutputText } from "@/src/responsesParser";

describe("Responses API parsing (T4)", () => {
  it("walks output[] -> message -> output_text content parts, ignoring unrelated forward-compatible fields", () => {
    const payload = {
      id: "resp_1",
      status: "completed",
      unrelated_future_field: { nested: true },
      output: [
        { type: "reasoning", unrelated: 1 },
        {
          type: "message",
          role: "assistant",
          unrelated_message_field: "x",
          content: [
            { type: "output_text", text: "hello ", unrelated_part_field: 1 },
            { type: "output_text", text: "world" },
          ],
        },
      ],
    };
    const result = parseResponsesOutputText(payload);
    expect(result).toEqual({ ok: true, text: "hello world" });
  });

  it("never reads a raw top-level output_text field", () => {
    const payload = { status: "completed", output_text: "should be ignored", output: [] };
    const result = parseResponsesOutputText(payload);
    expect(result.ok).toBe(false);
    if (!result.ok) expect(result.reason).toBe("no_output_text");
  });

  it("treats refusal content as an explicit failure", () => {
    const payload = {
      status: "completed",
      output: [{ type: "message", content: [{ type: "refusal", refusal: "cannot comply" }] }],
    };
    const result = parseResponsesOutputText(payload);
    expect(result).toEqual({ ok: false, reason: "refusal", message: "cannot comply" });
  });

  it("treats non-completed status as an explicit failure", () => {
    const result = parseResponsesOutputText({ status: "in_progress", output: [] });
    expect(result.ok).toBe(false);
    if (!result.ok) expect(result.reason).toBe("not_completed");
  });

  it("treats provider error as an explicit failure", () => {
    const result = parseResponsesOutputText({ error: { message: "rate limited" } });
    expect(result).toEqual({ ok: false, reason: "provider_error", message: "rate limited" });
  });

  it("treats incomplete output as an explicit failure", () => {
    const result = parseResponsesOutputText({ status: "incomplete", incomplete_details: { reason: "content_filter" }, output: [] });
    expect(result.ok).toBe(false);
    if (!result.ok) expect(result.reason).toBe("incomplete");
  });

  it("treats max_output_tokens truncation as an explicit truncated failure", () => {
    const result = parseResponsesOutputText({ status: "incomplete", incomplete_details: { reason: "max_output_tokens" }, output: [] });
    expect(result.ok).toBe(false);
    if (!result.ok) expect(result.reason).toBe("truncated");
  });
});
