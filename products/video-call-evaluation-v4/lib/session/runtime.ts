/**
 * Process-local C4/C5 authority composition — shared by the C7 session routes.
 *
 * Session creation (`POST /api/sessions`), lifecycle mutation
 * (`POST /api/sessions/{id}/lifecycle`) and the read-only recovery/snapshot
 * endpoints must operate on the same in-memory session repository, capability
 * chain and recovery authority: a capability minted at admission is only
 * meaningful to the chain that holds its hash, and a recovery cookie issued at
 * admission is only meaningful to the authority that stored its hash. All C7
 * session route handlers therefore import these process-local singletons from
 * this module.
 *
 * The singletons live exactly as long as the server module instance (one
 * long-lived Node process, matching architecture risk R-02). They are driven
 * by one injected server clock; no ambient or client-supplied time is read.
 * Outside production the route-local test seams may pin that clock so route
 * tests are deterministic:
 * - `__MAMBO_4752_CREATE_SESSION_TEST_SEAMS__` (create-route seam),
 * - `__MAMBO_4752_LIFECYCLE_TEST_SEAMS__` (lifecycle-route seam), and
 * - the recovery/snapshot route seam keys exported below.
 */

import { CapabilityChain } from "../capability/chain";
import { RecoveryAuthority, type RateLimiter } from "../capability/recovery";
import { requestEvaluation } from "../evaluation/engine";
import { EvidenceStore } from "../evidence/store";
import { SessionRepository } from "./repository";

export { requestEvaluation };

type UnknownRecord = Record<string, unknown>;

type RouteClockTestSeams = {
  readonly nowMs?: () => unknown;
};

const CREATE_ROUTE_TEST_SEAMS_GLOBAL_KEY =
  "__MAMBO_4752_CREATE_SESSION_TEST_SEAMS__";
const LIFECYCLE_ROUTE_TEST_SEAMS_GLOBAL_KEY =
  "__MAMBO_4752_LIFECYCLE_TEST_SEAMS__";

/**
 * Route-local test-seam keys installed by the read-only recovery and snapshot
 * route suites. Each route reads its own hook; the shared server clock honors
 * all of them so injected time drives C4/C5 expiry deterministically. Both
 * route suites also accept the shared product-level key pairings below.
 */
export const RECOVERY_ROUTE_TEST_SEAMS_GLOBAL_KEYS: readonly string[] =
  Object.freeze([
    "__MAMBO_4752_RECOVERY_TEST_SEAMS__",
    "__MAMBO_4752_RECOVERY_ROUTE_TEST_SEAMS__",
    "__MAMBO_4752_RECOVERYSNAPSHOT_TEST_SEAMS__",
    "__MAMBO_4752_RECOVERYSNAPSHOT_ROUTE_TEST_SEAMS__",
    "__MAMBO_4752_RECOVERY_SNAPSHOT_TEST_SEAMS__",
    "__MAMBO_4752_RECOVERY_SNAPSHOT_ROUTE_TEST_SEAMS__",
  ]);

export const SNAPSHOT_ROUTE_TEST_SEAMS_GLOBAL_KEYS: readonly string[] =
  Object.freeze([
    "__MAMBO_4752_SNAPSHOT_TEST_SEAMS__",
    "__MAMBO_4752_SNAPSHOT_ROUTE_TEST_SEAMS__",
    "__MAMBO_4752_RECOVERYSNAPSHOT_TEST_SEAMS__",
    "__MAMBO_4752_RECOVERYSNAPSHOT_ROUTE_TEST_SEAMS__",
    "__MAMBO_4752_RECOVERY_SNAPSHOT_TEST_SEAMS__",
    "__MAMBO_4752_RECOVERY_SNAPSHOT_ROUTE_TEST_SEAMS__",
  ]);

/**
 * Route-local test-seam keys installed by the C14 retrieval route suites
 * (report and evidence retrieval). The shared server clock honors these keys
 * alongside the recovery/snapshot/create/lifecycle route seams so an injected
 * deterministic instant drives C4 session expiry and retention expiry alike.
 */
export const RETRIEVAL_ROUTE_TEST_SEAMS_GLOBAL_KEYS: readonly string[] =
  Object.freeze([
    "__MAMBO_4752_RETRIEVAL_TEST_SEAMS__",
    "__MAMBO_4752_RETRIEVAL_ROUTE_TEST_SEAMS__",
    "__MAMBO_4752_RETENTION_TEST_SEAMS__",
    "__MAMBO_4752_RETENTION_ROUTE_TEST_SEAMS__",
  ]);

/** Fixed-window recovery attempts used by the shared recovery authority. */
const SHARED_RECOVERY_RATE_LIMIT_MAX_ATTEMPTS = 10;

const RATE_LIMIT_WINDOW_MS = 60_000;
const RATE_LIMIT_MAX_LIVE_KEYS = 1_000;

type FixedWindowBucket = {
  readonly windowIndex: number;
  count: number;
};

const sharedRecoveryRateLimitBuckets = new Map<string, FixedWindowBucket>();

function checkSharedRecoveryRateLimit(sessionId: string, nowMs: number): boolean {
  const windowIndex = Math.floor(nowMs / RATE_LIMIT_WINDOW_MS);
  for (const [key, bucket] of sharedRecoveryRateLimitBuckets) {
    if (bucket.windowIndex !== windowIndex) {
      sharedRecoveryRateLimitBuckets.delete(key);
    }
  }

  const key = `session:${sessionId}`;
  const bucket = sharedRecoveryRateLimitBuckets.get(key);
  if (bucket !== undefined) {
    if (bucket.count >= SHARED_RECOVERY_RATE_LIMIT_MAX_ATTEMPTS) return false;
    bucket.count += 1;
    return true;
  }

  if (sharedRecoveryRateLimitBuckets.size >= RATE_LIMIT_MAX_LIVE_KEYS) {
    return false;
  }
  sharedRecoveryRateLimitBuckets.set(key, { windowIndex, count: 1 });
  return true;
}

const sharedRecoveryRateLimiter: RateLimiter = Object.freeze({
  admit(sessionId: string): boolean {
    return checkSharedRecoveryRateLimit(sessionId, runtimeNowMs());
  },
});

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
    if (typeof value === "string") {
      const parsed = Date.parse(value);
      if (Number.isFinite(parsed)) return parsed;
    }
  } catch {
    // A broken test seam falls back to the next seam / real process clock.
  }
  return undefined;
}

function readSeamNowMsFromKeys(globalKeys: readonly string[]): number | undefined {
  for (const globalKey of globalKeys) {
    const nowMs = readSeamNowMs(globalKey);
    if (nowMs !== undefined) return nowMs;
  }
  return undefined;
}

/**
 * Single server clock for the shared C4/C5 authorities. Production always
 * reads the process clock; non-production honors the route-local test hooks.
 */
export function runtimeNowMs(): number {
  return (
    readSeamNowMsFromKeys(RECOVERY_ROUTE_TEST_SEAMS_GLOBAL_KEYS) ??
    readSeamNowMsFromKeys(SNAPSHOT_ROUTE_TEST_SEAMS_GLOBAL_KEYS) ??
    readSeamNowMsFromKeys(RETRIEVAL_ROUTE_TEST_SEAMS_GLOBAL_KEYS) ??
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

/**
 * Process-local C5 recovery authority shared by `POST /api/sessions` (cookie
 * issuance), `POST /api/sessions/[id]/recovery` and
 * `GET /api/sessions/[id]/snapshot` (read-only cookie verification), so a
 * cookie issued at admission is meaningful to every read-only route in the
 * same server process.
 */
export const recoveryAuthority = new RecoveryAuthority({
  chain: capabilityChain,
  authorityReader: (sessionId) => {
    const result = sessionRepository.getSession(sessionId);
    if (!result.ok) return null;
    const { phase } = result.session;
    return {
      phase,
      recoverable:
        phase !== "unsettled" && phase !== "expired" && phase !== "lost",
    };
  },
  rateLimiter: sharedRecoveryRateLimiter,
  clock: { now: runtimeNowIso },
});

/** Process-local C12 evidence store bound to the shared server clock. */
export const evidenceStore = new EvidenceStore({
  now: runtimeNowIso,
});
