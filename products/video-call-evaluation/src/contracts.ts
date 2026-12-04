import { config, estimateCost, canStart, normalizeInterval } from "./config";
import { CATEGORIES, reportSchema, type Report } from "./schemas";
import type { EvidenceEnvelope } from "./schemas";

export { config, estimateCost, canStart, normalizeInterval, CATEGORIES };
export type { Report };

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

export function evaluationPrompt(evidence: EvidenceEnvelope): string {
  const transcriptLines = evidence.transcript
    .map((t) => `${t.id} | ${t.timestampMs} | ${t.source} | ${t.text}`)
    .join("\n");
  const frameLines = evidence.frames.map((f) => `${f.id} | ${f.timestampMs} | ${f.source}`).join("\n");
  return [
    FAIRNESS_PROMPT,
    `Categories (exactly these ten, every category must appear exactly once): ${CATEGORIES.join(", ")}`,
    "Require at least three timestamped evidence-supported observations and at least three concrete actionable recommendations.",
    "If bounded evidence cannot support those minima, explicitly fail by marking affected categories insufficient_evidence and explain in the summary.",
    "Transcript:",
    transcriptLines || "(no transcript evidence)",
    "Frames (attached separately as input_image content, referenced here by id):",
    frameLines || "(no frame evidence)",
  ].join("\n");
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
