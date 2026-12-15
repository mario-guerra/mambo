import { readinessEnvelope } from "@/src/readiness";
import { ReadinessNotice } from "./components/ReadinessNotice";

/**
 * The participant-facing root page. Renders the same canonical readiness
 * decision the `/api/readiness` route serves, consumed as the same
 * versioned `ApiResponse<ReadinessStatus>` envelope the route emits
 * (never reconstructed here) so the page and route can never disagree
 * and so this boundary exercises the same schema-version check the route
 * contract requires. No media permission, capture control, session
 * control, provider branding, authentication control, or optimistic
 * readiness indicator is rendered: this member ships only the fail-closed
 * baseline.
 */
export default function Page() {
  const response = readinessEnvelope();

  return (
    <main className="flex min-h-screen flex-col items-center justify-center p-6">
      <ReadinessNotice response={response} />
    </main>
  );
}
