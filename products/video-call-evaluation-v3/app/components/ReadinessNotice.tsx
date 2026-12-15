import { READINESS_SCHEMA_VERSION } from "@/src/readiness";
import type { ReadinessStatus, VerificationReason } from "@/src/readiness";

const REASON_COPY: Record<VerificationReason, string> = {
  missing_attestation: "No provider verification attestation has been recorded yet.",
  live_provider_facts_absent: "No live provider deployment configuration has been established yet.",
  invalid_timestamp: "The provider attestation has a missing or invalid timestamp.",
  invalid_signature: "The provider attestation signature could not be validated.",
  binding_mismatch: "The provider attestation does not match this deployment's organization, project, model, or contract binding.",
  privacy_mismatch: "The provider attestation's privacy condition does not match this deployment's required privacy condition.",
  unsupported_contract: "The provider contract version is not supported.",
  verification_unavailable: "Provider verification is temporarily unavailable.",
  future_issued: "The provider attestation was issued further in the future than is permitted.",
  stale: "The provider attestation is no longer fresh.",
  expired: "The provider attestation has expired.",
  credential_lifetime_exceeded: "The provider attestation's credential lifetime exceeds the permitted maximum.",
  revoked: "The provider attestation has been revoked.",
  insufficient_remaining_freshness: "The provider attestation does not have enough remaining freshness for this session.",
};

/**
 * A loosened envelope shape — `schemaVersion` typed as `string` rather
 * than the server's `"rehearsal-v3.v1"` literal — so this boundary can
 * actually detect and reject an unsupported schema version at runtime
 * instead of relying solely on a compile-time literal that could never
 * represent the mismatch it needs to render around. A real
 * `ApiResponse<ReadinessStatus>` (whose `schemaVersion` literal is a
 * subtype of `string`) is always assignable here.
 */
type ReadinessApiResponse = { schemaVersion: string; data: ReadinessStatus };

/**
 * Renders the canonical readiness decision for the participant from the
 * versioned response envelope (MAMBO-69249-02: "Parse the response
 * envelope. Respect the supported schema version. Use
 * `data.capturePermitted` as the sole eligibility signal."). This
 * component reads only `response.data.state`, `response.data.capturePermitted`,
 * and `response.data.reasons` exactly as the server computed them: it
 * never independently infers eligibility from reason-code presence, and
 * it never claims that microphone, camera, screen share, capture,
 * interview, provider, or session functionality is available beyond what
 * `capturePermitted` (the sole eligibility signal) reports.
 *
 * If `response.schemaVersion` is not the one supported schema version,
 * this renders a generic blocked notice and does not read any field of
 * `response.data`: an envelope version this boundary does not recognize
 * cannot be trusted to carry the shape it expects.
 */
export function ReadinessNotice({ response }: { response: ReadinessApiResponse }) {
  if (response.schemaVersion !== READINESS_SCHEMA_VERSION) {
    return (
      <section
        role="status"
        aria-live="polite"
        className="max-w-xl rounded-md border border-border bg-surface p-6 text-text"
      >
        <p className="text-sm font-medium uppercase tracking-wide text-danger">Blocked</p>
        <h1 className="mt-2 text-xl font-semibold">
          Provider verification is required before interview features are available
        </h1>
        <p className="mt-3 text-text-muted">
          This application cannot start an interview, record audio or video, or
          connect to an AI interviewer: the readiness response uses an
          unsupported schema version and cannot be trusted. No microphone,
          camera, screen share, or session capability is enabled at this
          time.
        </p>
      </section>
    );
  }

  const readiness = response.data;
  const isPermitted = readiness.capturePermitted;

  return (
    <section
      role="status"
      aria-live="polite"
      className="max-w-xl rounded-md border border-border bg-surface p-6 text-text"
    >
      <p className="text-sm font-medium uppercase tracking-wide text-danger">
        {isPermitted ? "Ready" : "Blocked"}
      </p>
      <h1 className="mt-2 text-xl font-semibold">
        {isPermitted
          ? "Provider verification is confirmed"
          : "Provider verification is required before interview features are available"}
      </h1>
      <p className="mt-3 text-text-muted">
        {isPermitted
          ? "Provider verification has confirmed capture eligibility for this deployment. This page does not itself start an interview, record audio or video, or connect to an AI interviewer: session creation and media capture are implemented separately."
          : "This application cannot start an interview, record audio or video, or connect to an AI interviewer until a provider verification attestation has been confirmed. No microphone, camera, screen share, or session capability is enabled at this time."}
      </p>
      <dl className="mt-4 space-y-1 text-sm">
        <div className="flex gap-2">
          <dt className="font-medium text-text-muted">Reason:</dt>
          <dd data-testid="readiness-reasons">
            {readiness.reasons.length === 0 ? (
              <span className="block">No blocking reasons.</span>
            ) : (
              readiness.reasons.map((reason) => (
                <span key={reason} className="block">
                  {REASON_COPY[reason] ?? reason}{" "}
                  <code className="text-xs text-text-muted">({reason})</code>
                </span>
              ))
            )}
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
