/**
 * Process-local C4/C5 authority composition — shared by the C7 session routes.
 *
 * Session creation (`POST /api/sessions`) and lifecycle mutation
 * (`POST /api/sessions/{id}/lifecycle`) must operate on the same in-memory
 * session repository and capability chain: a capability minted at admission is
 * only meaningful to the chain that holds its hash, and the lifecycle route
 * can only mutate a session the repository admitted. Both route handlers
 * therefore import these two process-local singletons from this module.
 *
 * The singletons live exactly as long as the server module instance (one
 * long-lived Node process, matching architecture risk R-02). They are driven
 * by one injected server clock; no ambient or client-supplied time is read.
 * Outside production the route-local test seams may pin that clock so route
 * tests are deterministic:
 * - `__MAMBO_4752_CREATE_SESSION_TEST_SEAMS__` (existing create-route seam), and
 * - `__MAMBO_4752_LIFECYCLE_TEST_SEAMS__` (lifecycle-route seam).
 */

import { CapabilityChain } from "../capability/chain";
import { SessionRepository } from "./repository";

type UnknownRecord = Record<string, unknown>;

type RouteClockTestSeams = {
  readonly nowMs?: () => unknown;
};

const CREATE_ROUTE_TEST_SEAMS_GLOBAL_KEY =
  "__MAMBO_4752_CREATE_SESSION_TEST_SEAMS__";
const LIFECYCLE_ROUTE_TEST_SEAMS_GLOBAL_KEY =
  "__MAMBO_4752_LIFECYCLE_TEST_SEAMS__";

function readSeamNowMs(globalKey: string): number | undefined {
  if (process.env.NODE_ENV === "production") return undefined;
  const candidate = (globalThis as UnknownRecord)[globalKey];
  if (typeof candidate !== "object" || candidate === null) return undefined;
  const nowMs = (candidate as RouteClockTestSeams).nowMs;
  if (typeof nowMs !== "function") return undefined;
  try {
    const value = nowMs();
    if (
      typeof value === "number" &&
      Number.isFinite(value) &&
      Number.isFinite(new Date(value).getTime())
    ) {
      return value;
    }
  } catch {
    // A broken test seam falls back to the next seam / real process clock.
  }
  return undefined;
}

/**
 * Single server clock for the shared C4/C5 authorities. Production always
 * reads the process clock; non-production honors the route-local test hooks.
 */
export function runtimeNowMs(): number {
  return (
    readSeamNowMs(CREATE_ROUTE_TEST_SEAMS_GLOBAL_KEY) ??
    readSeamNowMs(LIFECYCLE_ROUTE_TEST_SEAMS_GLOBAL_KEY) ??
    Date.now()
  );
}

export function runtimeNowIso(): string {
  return new Date(runtimeNowMs()).toISOString();
}

/** Process-local C4 session repository bound to the shared server clock. */
export const sessionRepository = new SessionRepository({
  now: runtimeNowIso,
});

/** Process-local C5 capability chain bound to the shared server clock. */
export const capabilityChain = new CapabilityChain({
  now: runtimeNowIso,
});
