import { NextRequest, NextResponse } from "next/server";
import { recoverSession, recoveryCookieName } from "@/src/sessions";
import { productionDependencies } from "@/src/sessions/productionSingletons";

/**
 * GET /api/sessions/{id}/recovery (MAMBO-69249-04-01 Technical step 7,
 * 9). A read-only adapter: `recoverSession`
 * (`src/sessions/sessionService.ts`) performs every validation
 * (binding/expiry/revocation/integrity) and never mutates lifecycle
 * state. This route reads only the one session-scoped recovery cookie
 * this session's creation response set (`recoveryCookieName`); it never
 * reads the browser-session admission-subject cookie, which authorizes
 * only session *creation*, not recovery.
 */
export async function GET(request: NextRequest, context: { params: Promise<{ id: string }> }) {
  const { id: sessionId } = await context.params;
  const cookieValue = request.cookies.get(recoveryCookieName(sessionId))?.value;

  // Reuses the exact same server-clock seam `admissionSources.clock`
  // already injects (see `src/sessions/sessionService.ts`'s
  // `createProductionDependencies`): one shared clock seam for every
  // route in this domain, not a second independently-imported one.
  const result = recoverSession(sessionId, cookieValue, {
    repository: productionDependencies.repository,
    clock: productionDependencies.admissionSources.clock,
  });

  return NextResponse.json(result.body, { status: result.status });
}
