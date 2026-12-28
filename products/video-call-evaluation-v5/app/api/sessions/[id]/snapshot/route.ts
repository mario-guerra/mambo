/**
 * Rehearsal v5 — GET /api/sessions/{id}/snapshot Next.js route
 * (MAMBO-57569-03-F4).
 */

import { internalErrorResponse } from "../../_lib/envelope";
import { getGlobalSessionRuntime } from "../../_lib/global-runtime";
import { createSessionSnapshotHandler } from "../../_lib/handler";

export const runtime = "nodejs";

const handleGet = createSessionSnapshotHandler({
  resolveRuntime: getGlobalSessionRuntime,
});

export async function GET(
  request: Request,
  context: { params: Promise<{ id: string }> },
): Promise<Response> {
  try {
    const { id } = await context.params;
    return await handleGet(request, typeof id === "string" ? id : "");
  } catch {
    return internalErrorResponse();
  }
}
