import { NextResponse } from "next/server";
import { readinessEnvelope } from "@/src/readiness";

/**
 * GET /api/readiness — a thin adapter over the shared readiness-envelope
 * domain factory. This route makes no provider call, reads no credential,
 * performs no persistence or media operation, and makes no external
 * network request: it is a pure function of the current instant, computed
 * entirely by the local readiness domain module. It must not reconstruct
 * `schemaVersion` or any `ReadinessStatus` field independently of
 * `readinessEnvelope`.
 */
export async function GET() {
  return NextResponse.json(readinessEnvelope());
}
