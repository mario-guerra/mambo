import { NextRequest, NextResponse } from "next/server";
import { BROWSER_ADMISSION_COOKIE_NAME, createSession } from "@/src/sessions";
import { productionDependencies } from "@/src/sessions/productionSingletons";

/**
 * POST /api/sessions (MAMBO-69249-04-01 Technical step 9). A thin adapter
 * over `createSession` (`src/sessions/sessionService.ts`), which owns
 * every ordering/authorization rule: admission-subject validation (never
 * minting), request-body/schema-version validation, server-side
 * provider-verification admission, exact reservation creation, and
 * hash-only capability/recovery-cookie issuance. This route only
 * translates that result into the transport-level response: status code,
 * JSON body, and the `Set-Cookie` recovery-cookie header.
 *
 * The request body is parsed defensively: malformed JSON is treated as a
 * generic invalid request, never an unhandled exception.
 */
export async function POST(request: NextRequest) {
  let rawBody: unknown;
  try {
    const text = await request.text();
    rawBody = text.length > 0 ? JSON.parse(text) : {};
  } catch {
    rawBody = null;
  }

  const admissionCookieValue = request.cookies.get(BROWSER_ADMISSION_COOKIE_NAME)?.value;

  const result = createSession(rawBody, admissionCookieValue, {
    repository: productionDependencies.repository,
    browserAdmissionRepository: productionDependencies.browserAdmissionRepository,
    admissionSources: productionDependencies.admissionSources,
  });

  const response = NextResponse.json(result.body, { status: result.status });
  if (result.ok) {
    response.cookies.set(result.recoveryCookie.name, result.recoveryCookie.value, {
      httpOnly: true,
      secure: true,
      sameSite: "strict",
      path: result.recoveryCookie.path,
      expires: new Date(result.recoveryCookie.expiresAt),
    });
  }
  return response;
}
