/**
 * Rehearsal v5 — POST /api/sessions Next.js route (MAMBO-57569-03-F4).
 *
 * The route entry point delegates to the fail-closed handler bound to the
 * process-scoped global session runtime. Body validation, readiness
 * re-verification, cookie emission, and envelope mapping live in `_lib/`.
 */

import { getGlobalSessionRuntime } from "./_lib/global-runtime";
import { createCreateSessionHandler } from "./_lib/handler";

/** The session repository, capability kernel, and cookies use `node:crypto`. */
export const runtime = "nodejs";

const handlePost = createCreateSessionHandler({
  resolveRuntime: getGlobalSessionRuntime,
});

export async function POST(request: Request): Promise<Response> {
  return handlePost(request);
}
