/**
 * Rehearsal v5 — POST /api/readiness Next.js route (MAMBO-57569-02-F2).
 *
 * The route entry point delegates every request to the single default
 * fail-closed handler instance built from the production readiness verifier
 * wiring. Input validation, server-time invocation, no-store headers, and
 * fail-closed error mapping all live in `_lib/handler.ts`; this file owns the
 * Next.js route surface only.
 */

import { createDefaultReadinessPost } from "./_lib/handler";

/** The readiness verifier signs/verifies with `node:crypto`. */
export const runtime = "nodejs";

const handlePost = createDefaultReadinessPost();

export async function POST(request: Request): Promise<Response> {
  return handlePost(request);
}
