import { NextResponse } from "next/server";
import { readinessEnvelope, verificationUnavailableEnvelope } from "@/src/readiness";

/**
 * GET /api/readiness — a thin adapter over the shared readiness-envelope
 * domain factory. This route makes no provider call, reads no credential,
 * performs no persistence or media operation, and makes no external
 * network request: it is a pure function of the current instant, computed
 * entirely by the local readiness domain module. It must not reconstruct
 * `schemaVersion` or any `ReadinessStatus` field independently of
 * `readinessEnvelope`.
 *
 * `request` is accepted (so the real Next.js route signature and any
 * caller-supplied query parameters, headers, or cookies are structurally
 * present) but deliberately never read: no client-controlled input of any
 * kind may influence this route's decision. The canonical verification
 * function (`verifyReadiness`) and the production sources it is wired to
 * (`src/readiness/liveFacts.ts`, `src/readiness/capturePolicy.ts`) are the
 * only inputs to the decision, and they read nothing from `request`.
 *
 * `readinessEnvelope()` is called inside a failure boundary: if the
 * verification pipeline itself throws (a production source, the
 * signature adapter, or the revocation lookup raising a defect the pure
 * verification function did not already map to `verification_unavailable`),
 * this route must not let that exception escape as an unversioned,
 * unparseable error response. It falls back to the same canonical
 * schema-versioned blocked envelope (`verificationUnavailableEnvelope`)
 * every other failure path in this domain already uses.
 */
export async function GET(_request: Request) {
  try {
    return NextResponse.json(readinessEnvelope());
  } catch {
    return NextResponse.json(verificationUnavailableEnvelope());
  }
}
