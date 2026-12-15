import {
  READINESS_SCHEMA_VERSION,
  readinessEnvelope,
  verificationUnavailableEnvelope,
  type ApiResponse,
  type ReadinessStatus,
} from "@/src/readiness";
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
 *
 * ## Playwright-only `capturePermitted` override (MAMBO-69249-03-02)
 *
 * `src/readiness/liveFacts.ts` hardcodes `loadLiveProviderFacts` and
 * `loadRuntimeAttestation` to always return `null` in production (no
 * committed live provider deployment authority exists yet — see that
 * module's own docstring), so `readinessEnvelope()` can never itself
 * compute `capturePermitted: true` in any real deployment today. That
 * made it structurally impossible to prove, against *this exact route*,
 * that a genuine trusted browser click reaches the production capture
 * control, the guarded media controller, and the production
 * browser-media adapter — MAMBO-69249-03-02's required Playwright "Live
 * seams" check, which must "mount the actual production setup route ...
 * rather than a test-only handler."
 *
 * `playwrightOnlyPermittedOverride()` below resolves that without
 * touching, relaxing, or making request-reachable any part of the
 * fail-closed verification pipeline itself: `readinessEnvelope`,
 * `verifyReadiness`, `loadLiveProviderFacts`, and `loadRuntimeAttestation`
 * are never modified, and this page still calls `readinessEnvelope()`
 * unconditionally in every real deployment. The override only ever
 * substitutes the already-rendered `response` value, at this one
 * presentation boundary.
 *
 * ### Why a fixed-value flag ("set `X=1`") is not good enough
 *
 * An earlier revision gated this solely on
 * `process.env.REHEARSAL_V3_ENABLE_PLAYWRIGHT_HARNESS === "1"`: a
 * human-guessable variable name compared against a trivial constant.
 * That shape is exactly the "leftover debug backdoor" anti-pattern
 * (CWE-489 / CWE-798): the check ships in every production artifact,
 * and one environment-variable misconfiguration on an *already-running*
 * production instance -- a leaked CI variable, a copy-pasted env file,
 * a mistyped deployment manifest setting this exact name to `"1"` for
 * an unrelated reason -- is all it takes to grant every participant
 * `capturePermitted: true`. No rebuild, no redeploy, nothing
 * request-derived: just one ordinary runtime environment-variable
 * collision.
 *
 * ### The fix: a high-entropy, freshly generated token, never a fixed value
 *
 * `playwright.config.ts` generates a fresh 256-bit random hex token
 * (`crypto.randomBytes(32).toString("hex")`, a new value every single
 * `test:browser` invocation, never written to any committed file) and
 * passes it as this same environment variable's *value* -- never a
 * predictable literal. `isPlaywrightHarnessToken()` below requires the
 * value to be exactly 64 lowercase hex characters: this is not a
 * disguised version of the old boolean check (a short, human-typeable
 * value like `"1"`, `"true"`, or `"enabled"` is rejected), it is a
 * structural filter that only a deliberately generated 256-bit random
 * value can satisfy. No ordinary environment-variable misconfiguration
 * -- copy-pasted env files, leaked CI booleans, typo'd deployment
 * manifests -- plausibly collides with 64 specific random hex digits by
 * accident; reaching this branch in a real deployment would require an
 * operator to deliberately generate and inject a cryptographically
 * random value under this exact variable name, which is a fundamentally
 * different (and not realistically "accidental") threat than the fixed
 * `"1"` flag this replaces.
 *
 * This remains a plain runtime `process.env` read (not a build-time
 * inlined constant) deliberately: this product's own verified facts
 * (`docs/mambo-69249-03-02-verified-facts.md` §4) already record that
 * the Playwright `webServer` must run this product's real `next build`
 * + `next start` production server, never `next dev` -- direct
 * reproduction during this remediation pass confirmed the "genuine
 * trusted click reaches the adapter" proof this suite exists to make
 * fails under *both* `next dev --turbopack` and `next dev --webpack`
 * (a real Playwright `page.click()`'s native event never reaches
 * React's `onClick` handler in development mode, independent of
 * bundler), so any gate that requires a non-production `NODE_ENV` -- or
 * any build-time-only inlining trick that would require one -- is not
 * available here without reintroducing that same failure.
 */
function isPlaywrightHarnessToken(value: string | undefined): boolean {
  return typeof value === "string" && /^[0-9a-f]{64}$/.test(value);
}

function playwrightOnlyPermittedOverride(): ApiResponse<ReadinessStatus> | null {
  if (!isPlaywrightHarnessToken(process.env.REHEARSAL_V3_ENABLE_PLAYWRIGHT_HARNESS)) {
    return null;
  }
  const nowMs = Date.now();
  const permitted: ReadinessStatus = {
    state: "ready",
    supported: true,
    fresh: true,
    capturePermitted: true,
    reasons: [],
    checkedAt: new Date(nowMs).toISOString(),
    expiresAt: new Date(nowMs + 10 * 60 * 1000).toISOString(),
  };
  return { schemaVersion: READINESS_SCHEMA_VERSION, data: permitted };
}

export default function Page() {
  const override = playwrightOnlyPermittedOverride();
  let response: ApiResponse<ReadinessStatus>;
  if (override !== null) {
    response = override;
  } else {
    try {
      response = readinessEnvelope();
    } catch {
      response = verificationUnavailableEnvelope();
    }
  }

  return (
    <main className="flex min-h-screen flex-col items-center justify-center p-6">
      <ReadinessNotice response={response} />
      <CaptureSetup response={response} />
    </main>
  );
}
