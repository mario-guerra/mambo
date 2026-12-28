/**
 * Rehearsal v5 — GET /api/sessions/{id}/report Next.js route
 * (MAMBO-57569-05-INTEGRATION).
 */

import { internalErrorResponse } from "../../_lib/envelope";
import { getGlobalSessionRuntime } from "../../_lib/global-runtime";
import { createSessionReportHandler } from "../../_lib/report";

export const runtime = "nodejs";

const handleGet = createSessionReportHandler({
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
