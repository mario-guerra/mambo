import { NextRequest, NextResponse } from "next/server";
import { readinessEnvelope, systemClock, verificationUnavailableEnvelope } from "@/src/readiness";
import { BROWSER_ADMISSION_COOKIE_NAME, bootstrapBrowserAdmissionSubject } from "@/src/sessions";
import { productionDependencies } from "@/src/sessions/productionSingletons";

/**
 * GET /api/readiness — a thin adapter over the shared readiness-envelope
 * domain factory, now additionally the browser-session admission
 * bootstrap boundary (MAMBO-69249-04-01 Technical step 8): the first
 * public, unauthenticated endpoint the browser calls (`spec.md`'s
 * "Readiness and Capture Flow" step 2), and therefore the only existing
 * place `POST /api/sessions` can rely on having minted an admission
 * subject before session creation ever runs. `POST /api/sessions` itself
 * never mints one (see `src/sessions/sessionService.ts`).
 *
 * The readiness *decision* itself is completely unchanged by this: it is
 * still computed with no client-controlled input of any kind, inside the
 * same failure boundary as before. Admission-subject bootstrapping is a
 * second, independent concern layered on top of the same response, in
 * its own failure boundary: a bootstrap failure (e.g. a malformed
 * presented cookie that cannot be read) must never turn the readiness
 * response itself into an unparseable error.
 */
export async function GET(request: NextRequest) {
  let response: NextResponse;
  try {
    response = NextResponse.json(readinessEnvelope());
  } catch {
    response = NextResponse.json(verificationUnavailableEnvelope());
  }

  try {
    const presented = request.cookies.get(BROWSER_ADMISSION_COOKIE_NAME)?.value;
    const bootstrap = bootstrapBrowserAdmissionSubject(
      presented,
      productionDependencies.browserAdmissionRepository,
      systemClock,
    );
    if (bootstrap.minted) {
      response.cookies.set(BROWSER_ADMISSION_COOKIE_NAME, bootstrap.cookieValue, {
        httpOnly: true,
        secure: true,
        sameSite: "strict",
        path: "/",
        expires: new Date(bootstrap.expiresAt),
      });
    }
  } catch {
    // See docstring: a bootstrap failure never affects the readiness
    // response above. A browser presenting no/invalid admission subject
    // on a later `POST /api/sessions` simply gets the documented
    // `unauthenticated_admission` rejection, not a broken readiness page.
  }

  return response;
}
