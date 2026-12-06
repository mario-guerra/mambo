import { NextRequest, NextResponse } from "next/server";
import { usageDimensionsSchema, usageEnvelopeSchema } from "@/src/schemas";
import { applyUsage, markUsageUnpriceable, sessionExists, capabilityMatches } from "@/src/store";

/**
 * Idempotent usage accounting keyed by deterministic session-ID plus
 * monotonic-sequence idempotency keys. Authentication (session existence,
 * capability match) is checked against a loose structural envelope *before*
 * priced quantities are strictly validated, so a missing, null, malformed,
 * negative, non-finite, or empty `dimensions` payload from an authenticated
 * session is never merely rejected -- it drives that session fail-closed
 * (uncertain exposure retained, future billable work prohibited) rather
 * than leaving its spend exposure untracked. Replays original results for
 * exact duplicates and accounts exactly once for newly accepted
 * submissions, returning cutoff reached whenever usage cannot be safely
 * priced.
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

  const envelope = usageEnvelopeSchema.safeParse(body);
  if (!envelope.success) {
    // Truly unauthenticatable: no known session can be attributed to this
    // request, so there is nothing to drive fail-closed.
    return NextResponse.json(
      { error: { code: "invalid_usage", message: "Usage event failed validation", retryable: false } },
      { status: 400 },
    );
  }

  if (!sessionExists(envelope.data.sessionId)) {
    return NextResponse.json(
      { error: { code: "unknown_session", message: "Unknown session", retryable: false } },
      { status: 404 },
    );
  }
  if (!capabilityMatches(envelope.data.sessionId, envelope.data.capability)) {
    return NextResponse.json(
      { error: { code: "unauthorized", message: "Capability does not match this session", retryable: false } },
      { status: 401 },
    );
  }

  const dimensions = usageDimensionsSchema.safeParse(envelope.data.dimensions);
  if (!dimensions.success) {
    // Authenticated, but the priced quantities are missing, null,
    // malformed, negative, non-finite, or empty: never treat as zero cost.
    // Force the session fail-closed and retain its existing (uncertain)
    // reservations rather than releasing them.
    markUsageUnpriceable(envelope.data.sessionId);
    return NextResponse.json(
      { error: { code: "unpriceable_usage", message: "Usage event could not be priced", retryable: false }, cutoffReached: true },
      { status: 400 },
    );
  }

  try {
    const result = applyUsage(envelope.data.sessionId, {
      sessionId: envelope.data.sessionId,
      capability: envelope.data.capability,
      idempotencyKey: envelope.data.idempotencyKey,
      operationId: envelope.data.operationId,
      source: envelope.data.source,
      dimensions: dimensions.data,
    });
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
