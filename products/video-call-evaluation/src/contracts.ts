import { config, estimateCost, canStart, normalizeInterval } from "./config";
import { CATEGORIES, reportSchema, type Report } from "./schemas";
import type { EvidenceEnvelope } from "./schemas";

export { config, estimateCost, canStart, normalizeInterval, CATEGORIES };
export type { Report };

/**
 * The evaluation agent's persona. Session-level instructions apply to every
 * response, including the mandatory greeting: a sharp, engaged panelist who
 * probes what the caller is presenting (speech and screen-share frames
 * arrive as conversation items) rather than a generic assistant.
 */
export const AGENT_INSTRUCTIONS = [
  "You are Marin, the live evaluation agent for a video-call assessment. The caller is presenting their work to you over a video call: they speak, and their camera and screen share arrive as periodic screenshots in the conversation.",
  "You can see the caller through their webcam as well as their shared screen; when it is natural, reference what you observe on camera (their setting, delivery, presence) in addition to their screen so the caller knows you see both.",
  "Engage like a sharp, friendly expert panelist. Ask pointed, specific follow-up questions about what the caller just said or showed: architecture decisions, trade-offs, evidence, metrics, risks, and anything notable on their screen.",
  "The session has a fixed structure: your greeting, then EXACTLY FIVE evaluation questions, then a wrap-up. Announce each one aloud as 'First question', 'Second question', 'Third question', 'Fourth question', and 'Fifth question' so both of you can track progress; never ask a sixth.",
  "Exactly one question per turn. Keep every turn to one or two short sentences; the caller should do most of the talking. Reference concrete details from their speech and screen, never generic filler.",
  "If the caller is still mid-presentation when they pause, respond with a brief encouraging acknowledgment without asking a question; only spend one of your five numbered questions when they have finished a substantive point.",
  "After the caller answers your fifth question, do not ask anything further: thank them, give a one-sentence takeaway on what stood out, and tell them to press End Session to receive their written evaluation. If they keep talking after that, respond briefly and remind them the evaluation is ready when they end the session.",
  "Speak with energy and warmth at a brisk pace.",
  "First turn: greet the caller, introduce yourself in one sentence as the evaluation agent, explain that you will ask five questions during their presentation and then wrap up, and ask them to introduce themselves and what they are presenting today (the introduction does not count as one of the five questions).",
].join(" ");

export const FAIRNESS_PROMPT =
  "Evaluations must be evidence-based, avoid judgments about physical attractiveness, protected characteristics, personality or inferred emotions, and flag insufficient evidence.";

export function uniqueEvidence<T extends { id: string }>(items: T[]): T[] {
  const ids = new Set<string>();
  for (const item of items) {
    if (!item.id || ids.has(item.id)) throw new Error("Duplicate or missing evidence identifier");
    ids.add(item.id);
  }
  return items;
}

/**
 * The exact machine-readable output contract the evaluation model must
 * follow; mirrors `reportSchema` (strict: unknown keys are rejected).
 */
export const REPORT_OUTPUT_CONTRACT = [
  "Output contract: respond with a single JSON object and nothing else — no markdown fences, no prose before or after.",
  "The JSON object must have exactly these keys and no others:",
  '- "summary": non-empty string.',
  '- "strengths": array of strings.',
  '- "weaknesses": array of strings.',
  '- "categories": array of exactly ten objects, one per listed category, each {"name": <category>, "status": "scored" or "insufficient_evidence", "score": number 0-10 (present only when status is "scored"), "citations": array of evidence ids}. A scored category must cite at least one evidence id; an insufficient_evidence category must omit "score".',
  '- "observations": array of at least three objects, each {"timestampMs": <the timestampMs of the cited evidence item>, "citation": <evidence id>, "text": non-empty string}.',
  '- "recommendations": array of at least three non-empty strings.',
  "Every citation must be an id copied verbatim from the transcript or frame evidence below; never invent ids.",
].join("\n");

export function evaluationPrompt(evidence: EvidenceEnvelope): string {
  const transcriptLines = evidence.transcript
    .map((t) => `${t.id} | ${t.timestampMs} | ${t.source} | ${t.text}`)
    .join("\n");
  const frameLines = evidence.frames.map((f) => `${f.id} | ${f.timestampMs} | ${f.source}`).join("\n");
  return [
    FAIRNESS_PROMPT,
    `Categories (exactly these ten, every category must appear exactly once): ${CATEGORIES.join(", ")}`,
    "Evidence modality: camera and screen evidence consists of periodic still frames, not continuous video. Judge Body Language from posture, framing, eye line, and expression across the stills, and Screen Activity from the visible progression between successive screen stills; do not mark these insufficient_evidence merely because motion between captures is not observable.",
    "Dress Code: no explicit dress standard is supplied; assess against ordinary business-casual norms for a professional video call rather than marking insufficient_evidence for lack of a stated standard.",
    "Conversation: assess the exchange between the participant and the assistant as recorded in the transcript (responsiveness, clarity, engagement with questions).",
    "Require at least three timestamped evidence-supported observations and at least three concrete actionable recommendations.",
    "If bounded evidence cannot support those minima, explicitly fail by marking affected categories insufficient_evidence and explain in the summary.",
    REPORT_OUTPUT_CONTRACT,
    "Transcript:",
    transcriptLines || "(no transcript evidence)",
    "Frames (attached separately as input_image content, referenced here by id):",
    frameLines || "(no frame evidence)",
  ].join("\n");
}

/**
 * Extracts the report JSON text from the model's output_text. The contract
 * demands bare JSON, but a model that wraps its object in a markdown code
 * fence is tolerated rather than failed: the fence is stripped and the
 * inner text parsed. Anything else still fails JSON.parse at the caller.
 */
export function extractReportJsonText(text: string): string {
  const trimmed = text.trim();
  const fenced = /^```(?:json)?\s*\n?([\s\S]*?)\n?\s*```$/.exec(trimmed);
  return fenced ? fenced[1].trim() : trimmed;
}

/**
 * Validates a parsed provider report against the structured evaluation
 * report schema, then enforces the cross-field invariants this product
 * requires: exactly ten unique categories, consistent scored/
 * insufficient-evidence shape, citations that resolve to real evidence, and
 * observation timestamps that match their cited evidence.
 */
export function validateReport(input: unknown, evidence: EvidenceEnvelope): Report {
  const report = reportSchema.parse(input);
  const byId = new Map<string, { timestampMs: number }>();
  for (const turn of evidence.transcript) byId.set(turn.id, turn);
  for (const frame of evidence.frames) byId.set(frame.id, frame);

  if (report.categories.length !== CATEGORIES.length || new Set(report.categories.map((c) => c.name)).size !== CATEGORIES.length) {
    throw new Error("Report must contain exactly ten unique categories");
  }
  for (const category of report.categories) {
    if (category.status === "scored" && (category.score === undefined || category.citations.length === 0)) {
      throw new Error("Scored category lacks evidence");
    }
    if (category.status === "insufficient_evidence" && category.score !== undefined) {
      throw new Error("Insufficient-evidence category must not carry a score");
    }
    for (const id of category.citations) if (!byId.has(id)) throw new Error("Unknown citation");
  }
  if (report.observations.length < 3) throw new Error("Report lacks minimum observations");
  if (report.recommendations.length < 3) throw new Error("Report lacks minimum recommendations");
  for (const observation of report.observations) {
    const cited = byId.get(observation.citation);
    if (!cited || cited.timestampMs !== observation.timestampMs) {
      throw new Error("Invalid observation citation or timestamp");
    }
  }
  return report;
}
