import type { ReadinessStatus } from "@/src/readiness";

const REASON_COPY: Record<string, string> = {
  missing_attestation:
    "No provider verification attestation has been recorded yet.",
  invalid_signature: "The provider attestation signature could not be validated.",
  stale: "The provider attestation is no longer fresh.",
  revoked: "The provider attestation has been revoked.",
  binding_mismatch: "The provider attestation does not match this session binding.",
  unsupported_contract: "The provider contract is not supported.",
  insufficient_remaining_freshness:
    "The provider attestation does not have enough remaining freshness.",
};

/**
 * Renders the canonical blocked readiness decision for the participant.
 * This component never claims that microphone, camera, screen share,
 * capture, interview, provider, or session functionality is available: it
 * exposes exactly the `ReadinessStatus` it is given, with no action, link,
 * or control that would start or imply any such functionality.
 */
export function ReadinessNotice({ readiness }: { readiness: ReadinessStatus }) {
  const isBlocked = readiness.state === "blocked";

  return (
    <section
      role="status"
      aria-live="polite"
      className="max-w-xl rounded-md border border-border bg-surface p-6 text-text"
    >
      <p className="text-sm font-medium uppercase tracking-wide text-danger">
        {isBlocked ? "Blocked" : readiness.state}
      </p>
      <h1 className="mt-2 text-xl font-semibold">
        Provider verification is required before interview features are available
      </h1>
      <p className="mt-3 text-text-muted">
        This application cannot start an interview, record audio or video, or
        connect to an AI interviewer until a provider verification
        attestation has been confirmed. No microphone, camera, screen
        share, or session capability is enabled at this time.
      </p>
      <dl className="mt-4 space-y-1 text-sm">
        <div className="flex gap-2">
          <dt className="font-medium text-text-muted">Reason:</dt>
          <dd data-testid="readiness-reasons">
            {readiness.reasons.map((reason) => (
              <span key={reason} className="block">
                {REASON_COPY[reason] ?? reason}{" "}
                <code className="text-xs text-text-muted">({reason})</code>
              </span>
            ))}
          </dd>
        </div>
        <div className="flex gap-2">
          <dt className="font-medium text-text-muted">Checked at:</dt>
          <dd data-testid="readiness-checked-at">{readiness.checkedAt}</dd>
        </div>
      </dl>
    </section>
  );
}
