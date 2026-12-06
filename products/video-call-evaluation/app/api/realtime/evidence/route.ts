import { NextRequest, NextResponse } from "next/server";
import { evidenceFlushRequestSchema } from "@/src/schemas";
import { sessionExists, capabilityMatches, submitEvidence } from "@/src/store";
import { acceptFrame } from "@/src/evidence";

/**
 * Accepts one monotonically-sequenced, cumulative, authoritative evidence
 * snapshot for an authenticated, capability-matched session. Authenticates
 * the request by requiring a known session ID and its exact unguessable
 * capability (rejecting unknown-session, missing, malformed, mismatched, or
 * cross-session capabilities without mutating retained state), strictly
 * validates the envelope (including per-frame JPEG format and encoded-byte
 * budget enforcement via `acceptFrame`), enforces monotonic sequencing
 * (duplicate/stale/out-of-order submissions are rejected without mutation),
 * appends only accepted bounded evidence to server-held state, and
 * atomically finalizes the session's evidence when `final: true` (End
 * Session). Exact replays of an already-accepted sequence/envelope, even
 * after finalization, are acknowledged without replacing stored evidence.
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

  const { sessionId, capability, sequence, final, evidence } = parsed.data;
  if (!sessionExists(sessionId)) {
    return NextResponse.json(
      { error: { code: "unknown_session", message: "Unknown session", retryable: false } },
      { status: 404 },
    );
  }
  if (!capabilityMatches(sessionId, capability)) {
    return NextResponse.json(
      { error: { code: "unauthorized", message: "Capability does not match this session", retryable: false } },
      { status: 401 },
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

  const result = submitEvidence(sessionId, sequence, { sessionId, ...evidence }, final);
  if (result.status === "conflict") {
    return NextResponse.json(
      {
        error: {
          code: "evidence_conflict",
          message: "Evidence submission conflicts with previously accepted evidence (already finalized, or not a valid append-only extension)",
          retryable: false,
        },
      },
      { status: 409 },
    );
  }
  if (result.status === "stale") {
    return NextResponse.json(
      { error: { code: "stale_sequence", message: "Evidence sequence is not newer than the last accepted sequence", retryable: false } },
      { status: 409 },
    );
  }
  if (result.status === "oversized") {
    return NextResponse.json(
      {
        error: {
          code: "oversized_evidence",
          message: "Aggregate transcript evidence exceeds the 6000 UTF-8 byte evaluation cap",
          retryable: false,
        },
      },
      { status: 409 },
    );
  }
  if (result.status === "not_active") {
    return NextResponse.json(
      { error: { code: "not_active", message: "Session is no longer active", retryable: false } },
      { status: 409 },
    );
  }

  return NextResponse.json({ acknowledged: true, replay: result.status === "replayed", sequence: result.sequence, finalized: final });
}
