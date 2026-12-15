import { readinessEnvelope, verificationUnavailableEnvelope } from "@/src/readiness";
import { ReadinessNotice } from "./components/ReadinessNotice";
import { CaptureSetup } from "./components/CaptureSetup";

/**
 * Forces this route segment to render dynamically, on every request,
 * rather than being statically prerendered once at build time
 * (MAMBO-69249-03-01 remediation: a `readinessEnvelope()` decision,
 * especially a `capturePermitted: true` one, is only ever valid for a
 * bounded window — see `src/readiness/verify.ts`'s
 * `MAX_CREDENTIAL_LIFETIME_MS`/`expiresAt` derivation — so a build-time
 * static render would bake a single decision into the served HTML for
 * every participant indefinitely, silently bypassing the freshness/
 * staleness fail-closed guarantee this ticket requires). This is the
 * standard Next.js App Router route-segment config for "never statically
 * cache this route": https://nextjs.org/docs/app/api-reference/file-conventions/route-segment-config#dynamic.
 */
export const dynamic = "force-dynamic";

/**
 * The participant-facing root page — this product's one production
 * "setup route" (MAMBO-69249-03-01). Renders the same canonical
 * readiness decision the `/api/readiness` route serves, consumed as the
 * same versioned `ApiResponse<ReadinessStatus>` envelope the route emits
 * (never reconstructed here) so the page and route can never disagree
 * and so this boundary exercises the same schema-version check the route
 * contract requires. Computed fresh on every request (see `dynamic`
 * above), and wrapped in the identical fail-closed failure boundary
 * `app/api/readiness/route.ts` applies around the same call
 * (`readinessEnvelope()` throwing, however unlikely today, must never
 * surface as a broken page any more than it may surface as a broken API
 * response): both consumers fall back to the same schema-stable
 * `verificationUnavailableEnvelope()`.
 *
 * `ReadinessNotice` (MAMBO-69249-02) continues to render the
 * participant-readable ready/blocked status banner, unchanged.
 * `CaptureSetup` (MAMBO-69249-03-01) adds the disclosure-first setup
 * surface: the six required privacy/retention disclosures, always
 * visible, followed by capture-source selection controls that are
 * mounted only when the rendered readiness decision is coherently
 * `capturePermitted === true`. Neither component performs any media
 * permission request, session control, provider branding, or
 * authentication control: no `getUserMedia`/`getDisplayMedia` call,
 * session creation, or relay integration is introduced by this member.
 */
export default function Page() {
  let response;
  try {
    response = readinessEnvelope();
  } catch {
    response = verificationUnavailableEnvelope();
  }

  return (
    <main className="flex min-h-screen flex-col items-center justify-center p-6">
      <ReadinessNotice response={response} />
      <CaptureSetup response={response} />
    </main>
  );
}
