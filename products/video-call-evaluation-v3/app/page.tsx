import { blockedReadiness } from "@/src/readiness";
import { ReadinessNotice } from "./components/ReadinessNotice";

/**
 * The participant-facing root page. Renders the same canonical readiness
 * decision the `/api/readiness` route serves, consumed directly from the
 * shared local domain factory (never reconstructed here) so the page and
 * route can never disagree. No media permission, capture control, session
 * control, provider branding, authentication control, or optimistic
 * readiness indicator is rendered: this member ships only the fail-closed
 * baseline.
 */
export default function Page() {
  const readiness = blockedReadiness();

  return (
    <main className="flex min-h-screen flex-col items-center justify-center p-6">
      <ReadinessNotice readiness={readiness} />
    </main>
  );
}
