/**
 * Presentational report surface (C1).
 *
 * Renders strengths, opportunities, next actions, limitations, the fairness
 * boundary, the rehearsal-only disclaimer, each report item's allowed kind,
 * and in-page evidence anchors that resolve to the rendered evidence list.
 * The view is props-only: no fetch, storage, or page wiring.
 */

import type {
  EvidenceId,
  EvidenceRecord,
  ReportItem,
  ReportRecord,
} from "../../lib/contracts";
import {
  evidenceKindLabel,
  reportItemKindClass,
  reportItemKindLabel,
  sourceKindLabel,
} from "../states";

export interface ReportViewProps {
  report: ReportRecord;
  evidence: readonly EvidenceRecord[];
}

function evidenceAnchorId(evidenceId: EvidenceId): string {
  return `evidence-${evidenceId}`;
}

function evidenceContent(record: EvidenceRecord): string {
  switch (record.kind) {
    case "statement_summary":
      return record.statementSummary;
    case "lifecycle_event":
      return record.event;
    case "interview_event":
      return record.event;
    case "transmitted_visual_observation":
      return record.observation;
    default:
      return "Evidence content unavailable.";
  }
}

interface ReportItemListProps {
  headingId: string;
  heading: string;
  items: readonly ReportItem[];
  knownEvidenceIds: ReadonlySet<EvidenceId>;
}

function ReportItemList({
  headingId,
  heading,
  items,
  knownEvidenceIds,
}: ReportItemListProps) {
  return (
    <section
      aria-labelledby={headingId}
      className="rounded-xl border border-slate-200 bg-white p-6 shadow-sm"
    >
      <h2 id={headingId} className="text-lg font-semibold text-slate-900">
        {heading}
      </h2>
      <ul className="mt-4 space-y-4">
        {items.map((item) => (
          <li
            key={item.itemId}
            data-report-item={item.itemId}
            data-item-kind={item.kind}
            className="rounded-lg border border-slate-200 p-4"
          >
            <div className="flex flex-wrap items-center gap-2">
              <span
                className={`inline-flex items-center rounded-full border px-2.5 py-0.5 text-xs font-medium ${reportItemKindClass(item.kind)}`}
              >
                {reportItemKindLabel(item.kind)}
              </span>
              <span className="text-xs text-slate-500">{item.itemId}</span>
            </div>
            <p className="mt-2 text-sm text-slate-700">{item.text}</p>
            <div className="mt-3 flex flex-wrap items-center gap-2 text-xs">
              <span className="text-slate-500">Evidence:</span>
              {item.evidenceIds.map((evidenceId) =>
                knownEvidenceIds.has(evidenceId) ? (
                  <a
                    key={evidenceId}
                    href={`#${evidenceAnchorId(evidenceId)}`}
                    data-evidence-link={evidenceId}
                    className="font-medium text-indigo-700 underline underline-offset-2 hover:text-indigo-900 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-indigo-500"
                  >
                    {evidenceId}
                  </a>
                ) : (
                  <span
                    key={evidenceId}
                    data-missing-evidence={evidenceId}
                    className="text-slate-500"
                  >
                    {evidenceId} (not available)
                  </span>
                ),
              )}
            </div>
          </li>
        ))}
      </ul>
    </section>
  );
}

export function ReportView({ report, evidence }: ReportViewProps) {
  const knownEvidenceIds = new Set<EvidenceId>(
    evidence.map((record) => record.evidenceId),
  );

  return (
    <article className="mx-auto flex max-w-4xl flex-col gap-6 p-6">
      <header>
        <p className="text-sm font-medium text-indigo-700">Rehearsal report</p>
        <h1 className="mt-1 text-2xl font-semibold text-slate-900">
          Interview rehearsal report
        </h1>
        <p
          data-section="rehearsal-only-disclaimer"
          className="mt-3 rounded-xl border border-indigo-200 bg-indigo-50 p-4 text-sm text-indigo-900"
        >
          {report.rehearsalOnlyDisclaimer}
        </p>
      </header>

      <section
        aria-labelledby="report-fairness-heading"
        className="rounded-xl border border-slate-200 bg-slate-50 p-5"
      >
        <h2
          id="report-fairness-heading"
          className="text-base font-semibold text-slate-900"
        >
          Fairness boundary
        </h2>
        <p className="mt-2 text-sm text-slate-700">{report.fairnessBoundary}</p>
      </section>

      <ReportItemList
        headingId="report-strengths-heading"
        heading="Strengths"
        items={report.strengths}
        knownEvidenceIds={knownEvidenceIds}
      />
      <ReportItemList
        headingId="report-opportunities-heading"
        heading="Opportunities"
        items={report.opportunities}
        knownEvidenceIds={knownEvidenceIds}
      />
      <ReportItemList
        headingId="report-next-actions-heading"
        heading="Next actions"
        items={report.nextActions}
        knownEvidenceIds={knownEvidenceIds}
      />

      <section
        aria-labelledby="report-limitations-heading"
        className="rounded-xl border border-slate-200 bg-white p-6 shadow-sm"
      >
        <h2
          id="report-limitations-heading"
          className="text-lg font-semibold text-slate-900"
        >
          Limitations
        </h2>
        <ul className="mt-3 list-disc space-y-2 pl-5 text-sm text-slate-700">
          {report.limitations.map((limitation, index) => (
            <li key={`limitation-${index}`}>{limitation}</li>
          ))}
        </ul>
      </section>

      <section
        aria-labelledby="report-evidence-heading"
        className="rounded-xl border border-slate-200 bg-white p-6 shadow-sm"
      >
        <h2
          id="report-evidence-heading"
          className="text-lg font-semibold text-slate-900"
        >
          Evidence
        </h2>
        {evidence.length === 0 ? (
          <p className="mt-3 text-sm text-slate-700">
            No evidence records were supplied.
          </p>
        ) : (
          <ul className="mt-4 space-y-3">
            {evidence.map((record) => (
              <li
                key={record.evidenceId}
                id={evidenceAnchorId(record.evidenceId)}
                data-evidence-id={record.evidenceId}
                className="scroll-mt-4 rounded-lg border border-slate-200 bg-slate-50 p-4"
              >
                <div className="flex flex-wrap items-center gap-2">
                  <span className="text-sm font-semibold text-slate-900">
                    {record.evidenceId}
                  </span>
                  <span className="inline-flex items-center rounded-full border border-slate-200 bg-white px-2.5 py-0.5 text-xs font-medium text-slate-700">
                    {evidenceKindLabel(record.kind)}
                  </span>
                  {record.sourceKind === undefined ? null : (
                    <span className="text-xs text-slate-500">
                      {sourceKindLabel(record.sourceKind)}
                    </span>
                  )}
                </div>
                <p className="mt-1 text-sm text-slate-700">
                  {evidenceContent(record)}
                </p>
                <p className="mt-1 text-xs text-slate-500">
                  Session {record.sessionId} · Recorded{" "}
                  {record.recordedAtServer} · Expires {record.expiresAtServer}
                </p>
              </li>
            ))}
          </ul>
        )}
      </section>
    </article>
  );
}
