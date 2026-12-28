/**
 * Rehearsal v5 — POST /api/sessions/{id}/commands Next.js route
 * (MAMBO-57569-03-F4).
 */

import { internalErrorResponse } from "../../_lib/envelope";
import { getGlobalSessionRuntime } from "../../_lib/global-runtime";
import { createSessionCommandHandler } from "../../_lib/handler";

export const runtime = "nodejs";

const handlePost = createSessionCommandHandler({
  resolveRuntime: getGlobalSessionRuntime,
});

export async function POST(
  request: Request,
  context: { params: Promise<{ id: string }> },
): Promise<Response> {
  try {
    const { id } = await context.params;
    return await handlePost(request, typeof id === "string" ? id : "");
  } catch {
    return internalErrorResponse();
  }
}
