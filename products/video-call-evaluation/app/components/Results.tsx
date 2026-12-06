"use client";
import type { Report } from "@/src/schemas";

function ScoreRing({ score }: { score: number }) {
  const radius = 54;
  const circumference = 2 * Math.PI * radius;
  const offset = circumference * (1 - score / 100);
  return (
    <svg width="140" height="140" viewBox="0 0 140 140" role="img" aria-label={`Overall score ${score} of 100`}>
      <circle cx="70" cy="70" r={radius} fill="none" stroke="var(--color-border)" strokeWidth="10" />
      <circle
        cx="70"
        cy="70"
        r={radius}
        fill="none"
        stroke="var(--color-accent)"
        strokeWidth="10"
        strokeDasharray={circumference}
        strokeDashoffset={offset}
        strokeLinecap="round"
        transform="rotate(-90 70 70)"
      />
      <text x="70" y="76" textAnchor="middle" className="tabular-nums" fill="var(--color-text)" fontSize="28">
        {score}
      </text>
    </svg>
  );
}

export function Results({
  report,
  onCopy,
  onStartNew,
  onRetry,
  failure,
}: {
  report?: Report;
  onCopy: () => void;
  onStartNew: () => void;
  onRetry: () => void;
  failure?: { message: string; code?: string; retryable?: boolean };
}) {
  if (!report) {
    // Spend cutoff is rendered as an explicit, distinct explanation: no
    // further billable work (including a retry) is ever admitted once the
    // session has reached its fail-closed cutoff. Every other evaluation
    // failure offers manual Retry Evaluation only when the server marked
    // it retryable (e.g. a timeout or transient provider error, not a
    // cutoff or an invalid, discarded report).
    const isCutoff = failure?.code === "spend_cutoff";
    const canRetry = !isCutoff && failure?.retryable !== false;
    return (
      <section className="max-w-3xl mx-auto p-4 flex flex-col gap-3">
        <h1 className="text-2xl font-semibold">{isCutoff ? "Spend cutoff reached" : "Evaluation unavailable"}</h1>
        <p className="text-danger">
          {isCutoff
            ? "This session has reached its spend cutoff. No further billable work, including evaluation or retry, is admitted for this session."
            : (failure?.message ?? "Evaluation could not be completed.")}
        </p>
        <div className="flex gap-2">
          {canRetry && (
            <button className="rounded-md bg-accent text-accent-contrast px-3 py-2" onClick={onRetry}>
              Retry Evaluation
            </button>
          )}
          <button className="rounded-md border border-border px-3 py-2" onClick={onStartNew}>
            Start New Session
          </button>
        </div>
      </section>
    );
  }

  const scored = report.categories.filter((c) => c.status === "scored" && c.score !== undefined);
  const overall = scored.length ? Math.round((scored.reduce((sum, c) => sum + (c.score ?? 0), 0) / scored.length) * 10) : 0;

  return (
    <section className="max-w-4xl mx-auto p-4 flex flex-col gap-4">
      <div className="flex items-center gap-4">
        <ScoreRing score={overall} />
        <div>
          <h1 className="text-2xl font-semibold">Session results</h1>
          <p className="text-text-muted">{report.summary}</p>
        </div>
      </div>

      <div className="grid grid-cols-1 sm:grid-cols-2 gap-2">
        {report.categories.map((category) => (
          <div key={category.name} className="border border-border rounded-md p-3 bg-surface">
            <div className="flex items-center justify-between">
              <span className="font-medium">{category.name}</span>
              {category.status === "insufficient_evidence" ? (
                <span className="text-xs px-2 py-0.5 rounded-sm border border-warning text-warning">
                  Insufficient evidence
                </span>
              ) : (
                <span className="tabular-nums text-sm">{category.score}/10</span>
              )}
            </div>
          </div>
        ))}
      </div>

      <div className="grid grid-cols-1 sm:grid-cols-2 gap-3">
        <div>
          <h2 className="font-semibold">Strengths</h2>
          <ul className="list-disc list-inside text-text-muted">
            {report.strengths.map((s, i) => (
              <li key={i}>{s}</li>
            ))}
          </ul>
        </div>
        <div>
          <h2 className="font-semibold">Weaknesses</h2>
          <ul className="list-disc list-inside text-text-muted">
            {report.weaknesses.map((w, i) => (
              <li key={i}>{w}</li>
            ))}
          </ul>
        </div>
      </div>

      <div>
        <h2 className="font-semibold">Timeline</h2>
        <ol className="flex flex-col gap-1">
          {report.observations.map((observation, i) => (
            <li key={i} className="flex gap-2 text-sm">
              <span className="tabular-nums text-text-muted">{Math.floor(observation.timestampMs / 1000)}s</span>
              <span>{observation.text}</span>
            </li>
          ))}
        </ol>
      </div>

      <div>
        <h2 className="font-semibold">Recommendations</h2>
        <ol className="list-decimal list-inside text-text-muted">
          {report.recommendations.map((r, i) => (
            <li key={i}>{r}</li>
          ))}
        </ol>
      </div>

      <div className="flex gap-2">
        <button className="rounded-md border border-border px-3 py-2" onClick={onCopy}>
          Copy report
        </button>
        <button className="rounded-md bg-accent text-accent-contrast px-3 py-2" onClick={onStartNew}>
          Start New Session
        </button>
      </div>
    </section>
  );
}
