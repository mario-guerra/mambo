import { NextRequest, NextResponse } from "next/server";
import { usageSubmissionSchema } from "@/src/schemas";
import { applyUsage, sessionExists, capabilityMatches } from "@/src/store";

/**
 * Idempotent usage accounting keyed by deterministic session-ID plus
 * monotonic-sequence idempotency keys. Rejects malformed, unknown-session,
 * duplicate-conflicting, and unpriceable (unknown-dimension) input. Replays
 * original results for exact duplicates and accounts exactly once for newly
 * accepted submissions, returning cutoff reached whenever usage cannot be
 * safely priced.
 */
export async function POST(request: NextRequest) {
  let body: unknown;
  try {
    const raw = await request.text();
    if (raw.length > 20_000) throw new Error("payload too large");
    body = JSON.parse(raw);
  } catch {
    return NextResponse.json(
      { error: { code: "invalid_usage", message: "Usage event was malformed", retryable: false } },
      { status: 400 },
    );
  }

  const parsed = usageSubmissionSchema.safeParse(body);
  if (!parsed.success) {
    return NextResponse.json(
      { error: { code: "invalid_usage", message: "Usage event failed validation", retryable: false } },
      { status: 400 },
    );
  }

  if (!sessionExists(parsed.data.sessionId)) {
    return NextResponse.json(
      { error: { code: "unknown_session", message: "Unknown session", retryable: false } },
      { status: 404 },
    );
  }
  if (!capabilityMatches(parsed.data.sessionId, parsed.data.capability)) {
    return NextResponse.json(
      { error: { code: "unauthorized", message: "Capability does not match this session", retryable: false } },
      { status: 401 },
    );
  }

  try {
    const result = applyUsage(parsed.data.sessionId, parsed.data);
    return NextResponse.json(result);
  } catch (error) {
    const code = (error as { code?: string }).code;
    if (code === "unknown_dimension") {
      return NextResponse.json(
        { error: { code: "unpriceable_usage", message: "Usage dimension cannot be priced", retryable: false } },
        { status: 400 },
      );
    }
    return NextResponse.json(
      { error: { code: "conflicting_usage", message: "Usage submission conflicts with a prior submission", retryable: false } },
      { status: 409 },
    );
  }
}
