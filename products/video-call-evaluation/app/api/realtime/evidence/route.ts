import { NextRequest, NextResponse } from "next/server";
import { evidenceFlushRequestSchema } from "@/src/schemas";
import { sessionExists, finalizeEvidence } from "@/src/store";
import { acceptFrame } from "@/src/evidence";

/**
 * Finalizes a session's bounded, server-owned evidence exactly once.
 * Authenticates the request by requiring the body's sessionId to match a
 * known in-memory session, strictly validates the final evidence envelope
 * (including per-frame JPEG format and encoded-byte-budget enforcement via
 * acceptFrame), atomically transitions only active sessions to finalized,
 * persists accepted evidence before acknowledging, and acknowledges only
 * exact replays after finalization without ever replacing stored evidence.
 */
export async function POST(request: NextRequest) {
  let parsed;
  try {
    const raw = await request.json();
    parsed = evidenceFlushRequestSchema.safeParse(raw);
  } catch {
    return NextResponse.json(
      { error: { code: "invalid_evidence", message: "Evidence payload was malformed", retryable: false } },
      { status: 400 },
    );
  }
  if (!parsed.success) {
    return NextResponse.json(
      { error: { code: "invalid_evidence", message: "Evidence payload failed validation", retryable: false } },
      { status: 400 },
    );
  }

  const { sessionId, evidence } = parsed.data;
  if (!sessionExists(sessionId)) {
    return NextResponse.json(
      { error: { code: "unknown_session", message: "Unknown session", retryable: false } },
      { status: 404 },
    );
  }

  const perSourceCounts: Record<string, number> = {};
  let usedBytes = 0;
  for (const frame of evidence.frames) {
    const countForSource = perSourceCounts[frame.source] ?? 0;
    const acceptance = acceptFrame(frame, usedBytes, countForSource);
    if (!acceptance.accepted) {
      return NextResponse.json(
        { error: { code: "invalid_evidence", message: `Frame evidence rejected: ${acceptance.reason}`, retryable: false } },
        { status: 400 },
      );
    }
    perSourceCounts[frame.source] = countForSource + 1;
    usedBytes += acceptance.bytes;
  }

  const result = finalizeEvidence(sessionId, { sessionId, ...evidence });
  if (result.status === "conflict") {
    return NextResponse.json(
      { error: { code: "evidence_conflict", message: "Evidence has already been finalized with different content", retryable: false } },
      { status: 409 },
    );
  }

  return NextResponse.json({ acknowledged: true, replay: result.status === "replayed" });
}
