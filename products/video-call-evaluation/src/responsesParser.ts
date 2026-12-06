import { z } from "zod";

/**
 * Forward-compatible parsing for the OpenAI Responses API. Only the
 * discriminants and fields this product actually consumes are validated;
 * unrelated and forward-compatible fields on provider response/message/
 * content objects are explicitly permitted (passthrough), per MAMBO-10-02-01
 * section "Contracts, configuration, and validation" item 4.
 *
 * Text is always read by walking output[] -> message items -> content parts
 * of type output_text. The raw top-level `output_text` convenience field is
 * never used, matching the documented payload shape at
 * https://platform.openai.com/docs/api-reference/responses/object.
 */

const outputTextPartSchema = z
  .object({ type: z.literal("output_text"), text: z.string() })
  .passthrough();

const refusalPartSchema = z
  .object({ type: z.literal("refusal"), refusal: z.string() })
  .passthrough();

const contentPartSchema = z.union([
  outputTextPartSchema,
  refusalPartSchema,
  z.object({ type: z.string() }).passthrough(),
]);

const messageOutputItemSchema = z
  .object({
    type: z.literal("message"),
    status: z.string().optional(),
    content: z.array(contentPartSchema),
  })
  .passthrough();

const otherOutputItemSchema = z.object({ type: z.string() }).passthrough();

const outputItemSchema = z.union([messageOutputItemSchema, otherOutputItemSchema]);

export const responsesPayloadSchema = z
  .object({
    id: z.string().optional(),
    status: z.string().optional(),
    error: z.object({ message: z.string().optional() }).passthrough().nullable().optional(),
    incomplete_details: z
      .object({ reason: z.string().optional() })
      .passthrough()
      .nullable()
      .optional(),
    output: z.array(outputItemSchema).optional(),
  })
  .passthrough();

export type ResponsesPayload = z.infer<typeof responsesPayloadSchema>;

export type EvaluationFailureReason =
  | "provider_error"
  | "provider_unavailable"
  | "refusal"
  | "incomplete"
  | "truncated"
  | "not_completed"
  | "no_output_text"
  | "invalid_json"
  | "invalid_report"
  | "oversized_evidence"
  | "timeout"
  | "spend_cutoff";

export type ParsedResponses =
  | { ok: true; text: string }
  | { ok: false; reason: EvaluationFailureReason; message: string };

/**
 * Walks output[] -> message items -> output_text content parts. Never reads
 * a raw top-level `output_text` convenience field.
 */
export function parseResponsesOutputText(raw: unknown): ParsedResponses {
  const payload = responsesPayloadSchema.safeParse(raw);
  if (!payload.success) {
    return { ok: false, reason: "provider_error", message: "Malformed provider response" };
  }
  const data = payload.data;

  if (data.error) {
    return { ok: false, reason: "provider_error", message: data.error.message ?? "Provider error" };
  }
  // An absent status is never treated as an implicit success: only an
  // explicit "completed" status is accepted as a completed response.
  if (data.status !== "completed") {
    if (data.status === "incomplete") {
      const truncatedByOutputCap = data.incomplete_details?.reason === "max_output_tokens";
      return {
        ok: false,
        reason: truncatedByOutputCap ? "truncated" : "incomplete",
        message: `Response incomplete: ${data.incomplete_details?.reason ?? "unknown"}`,
      };
    }
    return { ok: false, reason: "not_completed", message: `Response status: ${data.status ?? "missing"}` };
  }

  const messages = (data.output ?? []).filter(
    (item): item is z.infer<typeof messageOutputItemSchema> => item.type === "message",
  );

  for (const message of messages) {
    for (const part of message.content) {
      if (part.type === "refusal") {
        return { ok: false, reason: "refusal", message: (part as z.infer<typeof refusalPartSchema>).refusal };
      }
    }
  }

  const textParts: string[] = [];
  for (const message of messages) {
    for (const part of message.content) {
      if (part.type === "output_text") {
        textParts.push((part as z.infer<typeof outputTextPartSchema>).text);
      }
    }
  }

  const text = textParts.join("");
  if (!text) {
    return { ok: false, reason: "no_output_text", message: "No output_text content was returned" };
  }
  return { ok: true, text };
}
