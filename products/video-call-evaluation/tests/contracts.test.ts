import { describe, it, expect } from "vitest";
import { FAIRNESS_PROMPT, CATEGORIES, validateReport, evaluationPrompt, REPORT_OUTPUT_CONTRACT, extractReportJsonText } from "@/src/contracts";
import type { EvidenceEnvelope, Category } from "@/src/schemas";

type CategoryReport = { name: Category; status: "scored" | "insufficient_evidence"; score?: number; citations: string[] };

const evidence: EvidenceEnvelope = {
  sessionId: "11111111-1111-4111-8111-111111111111",
  transcript: [
    { id: "t1", timestampMs: 1000, source: "participant", text: "Hello" },
    { id: "t2", timestampMs: 2000, source: "assistant", text: "Hi there" },
    { id: "t3", timestampMs: 3000, source: "participant", text: "Let's begin" },
  ],
  frames: [],
};

function fullReport(overrides: Partial<ReturnType<typeof baseReport>> = {}) {
  return { ...baseReport(), ...overrides };
}

function baseReport() {
  return {
    summary: "Overall solid performance.",
    strengths: ["Clear speech"],
    weaknesses: ["Low eye contact"],
    categories: CATEGORIES.map(
      (name): CategoryReport => ({
        name,
        status: "scored",
        score: 7,
        citations: ["t1"],
      }),
    ),
    observations: [
      { timestampMs: 1000, citation: "t1", text: "Greeted clearly" },
      { timestampMs: 2000, citation: "t2", text: "Assistant responded" },
      { timestampMs: 3000, citation: "t3", text: "Participant proceeded" },
    ],
    recommendations: ["Maintain eye contact", "Reduce filler words", "Summarize key points"],
  };
}

describe("evaluation prompt and report contracts", () => {
  it("preserves the exact fairness prompt sentence verbatim", () => {
    expect(FAIRNESS_PROMPT).toBe(
      "Evaluations must be evidence-based, avoid judgments about physical attractiveness, protected characteristics, personality or inferred emotions, and flag insufficient evidence.",
    );
  });

  it("includes the fairness prompt verbatim in the constructed evaluation prompt", () => {
    expect(evaluationPrompt(evidence)).toContain(FAIRNESS_PROMPT);
  });

  it("tells the model the exact JSON report shape it must return", () => {
    const prompt = evaluationPrompt(evidence);
    expect(prompt).toContain(REPORT_OUTPUT_CONTRACT);
    // json_object output mode requires the word JSON in the input, and the
    // contract must name every reportSchema key so the strict schema can
    // validate what comes back.
    expect(prompt).toContain("single JSON object");
    for (const key of ["summary", "strengths", "weaknesses", "categories", "observations", "recommendations"]) {
      expect(REPORT_OUTPUT_CONTRACT).toContain(`"${key}"`);
    }
    expect(REPORT_OUTPUT_CONTRACT).toContain("insufficient_evidence");
  });

  it("extracts report JSON from bare and fenced output but leaves prose to fail parsing", () => {
    expect(extractReportJsonText('{"a":1}')).toBe('{"a":1}');
    expect(extractReportJsonText(' {"a":1} ')).toBe('{"a":1}');
    expect(extractReportJsonText('```json\n{"a":1}\n```')).toBe('{"a":1}');
    expect(extractReportJsonText('```\n{"a":1}\n```')).toBe('{"a":1}');
    const prose = 'Here is the report: {"a":1}';
    expect(() => JSON.parse(extractReportJsonText(prose))).toThrow();
  });

  it("has exactly ten categories", () => {
    expect(CATEGORIES).toHaveLength(10);
  });

  it("accepts a complete, valid report", () => {
    expect(() => validateReport(fullReport(), evidence)).not.toThrow();
  });

  it("rejects a report missing categories", () => {
    expect(() => validateReport(fullReport({ categories: fullReport().categories.slice(0, 9) }), evidence)).toThrow();
  });

  it("rejects fewer than three observations", () => {
    const report = fullReport();
    expect(() =>
      validateReport({ ...report, observations: report.observations.slice(0, 2) }, evidence),
    ).toThrow();
  });

  it("rejects fewer than three recommendations", () => {
    const report = fullReport();
    expect(() =>
      validateReport({ ...report, recommendations: report.recommendations.slice(0, 2) }, evidence),
    ).toThrow();
  });

  it("rejects a scored category with no score or citations", () => {
    const report = fullReport();
    report.categories[0] = { name: report.categories[0].name, status: "scored", citations: [] };
    expect(() => validateReport(report, evidence)).toThrow();
  });

  it("rejects citations that do not resolve to real evidence", () => {
    const report = fullReport();
    report.categories[0] = { ...report.categories[0], citations: ["does-not-exist"] };
    expect(() => validateReport(report, evidence)).toThrow();
  });

  it("rejects observation timestamps that do not match the cited evidence", () => {
    const report = fullReport();
    report.observations[0] = { ...report.observations[0], timestampMs: 9999 };
    expect(() => validateReport(report, evidence)).toThrow();
  });
});
