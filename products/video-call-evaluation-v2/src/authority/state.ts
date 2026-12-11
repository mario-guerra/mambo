import "server-only";
import type { CapabilityAction, CapabilityToken, LifecycleState, SessionId } from "./schemas";

/**
 * The ONLY cross-route mutable authority state in this product
 * (MAMBO-7528-02-01 "Ensure the authority implementation contains the only
 * cross-route mutable authority state"). Nothing outside this file reads
 * or writes `AuthorityGlobalState` directly -- every other module in
 * `src/authority/` (and every future route) reaches it exclusively through
 * `getAuthorityState()` below, and this module is never re-exported from
 * `src/authority/index.ts`. Mirrors the rationale of
 * products/video-call-evaluation/src/store.ts:46-57: Next.js route modules
 * may not share a module graph, so a plain module-scoped `Map` would give
 * every route handler a private, empty copy (MAMBO-20-01 epic §4 fact 5,
 * docs/tickets/program-20/MAMBO-20-01-rehearsal-v2-epic.md:119-120).
 * Anchoring on `globalThis` makes every module instance share the one
 * per-process authority state instead.
 */

export interface CapabilityRecordInternal {
  token: CapabilityToken;
  sessionId: SessionId;
  action: CapabilityAction;
  issuedAtMs: number;
  expiresAtMs: number;
  consumed: boolean;
  source: "production" | "fixture";
}

export type FlushOperationStatus = "in-progress" | "retryable" | "ambiguous" | "succeeded";

export interface FlushOperationRecord {
  operationId: string;
  /** The idempotency key that first bound this operation; every later
   *  presentation must match it exactly or be rejected as `conflicting-key`. */
  boundIdempotencyKey: string;
  status: FlushOperationStatus;
  /** The specific `flush-complete` capability token bound to this operation. */
  capabilityToken: string;
  createdAtMs: number;
  updatedAtMs: number;
}

export interface GenericOperationRecord {
  operationId: string;
  sessionId: SessionId;
  action: CapabilityAction;
  idempotencyKey: string;
  createdAtMs: number;
}

export interface FallbackEvidence {
  /** Set only by `recordPrimaryMintOutcome` observing a server-side 5xx. */
  qualifyingPrimaryMint5xx: boolean;
  /** Set only by `recordServerObservedSdpNegotiationFailure`. */
  qualifyingSdpNegotiationFailure: boolean;
}

export interface SessionRecord {
  sessionId: SessionId;
  lifecycle: LifecycleState;
  /** Frozen at session creation; every capability's expiry is capped at
   *  `sessionStartMs + MAX_CAPABILITY_LIFETIME_MS`. */
  sessionStartMs: number;
  /** Per-session view of every capability record this session owns;
   *  every entry is deleted (not merely marked) on terminal invalidation. */
  capabilitiesByToken: Map<CapabilityToken, CapabilityRecordInternal>;
  /** Per-action index of outstanding (not necessarily unconsumed) tokens;
   *  cleared entirely on terminal invalidation. */
  capabilityIndexByAction: Map<CapabilityAction, Set<CapabilityToken>>;
  /** Stable `(session, action, idempotencyKey)`-keyed operation identities. */
  operations: Map<string, GenericOperationRecord>;
  flushOperation?: FlushOperationRecord;
  fallbackEvidence: FallbackEvidence;
}

export interface AuthorityGlobalState {
  sessions: Map<SessionId, SessionRecord>;
  /** Global token index: makes cross-session use of a valid token from a
   *  different session's scope detectable in O(1), distinct from an
   *  unknown/malformed/missing token. */
  capabilitiesByToken: Map<CapabilityToken, CapabilityRecordInternal>;
}

const SINGLETON_KEY = "__mambo_7528_02__rehearsal_v2_session_authority_state__";

declare global {
  // eslint-disable-next-line no-var -- ambient global augmentation requires `var`.
  var __mambo_7528_02__rehearsal_v2_session_authority_state__: AuthorityGlobalState | undefined;
}

function createEmptyState(): AuthorityGlobalState {
  return { sessions: new Map(), capabilitiesByToken: new Map() };
}

/**
 * Startup-only singleton omission (MAMBO-7528-02-01 "Implement
 * startup-only singleton omission through a documented test-only
 * environment setting read once during process initialization"). This
 * `const` is computed exactly once, at module-evaluation time, the moment
 * this module is first imported in the process -- it is never re-read.
 * No request field, query parameter, header, body, browser input, or
 * runtime route input is ever consulted here or anywhere else in this
 * module: the only way to make the singleton unavailable is to set
 * `REHEARSAL_V2_TEST_OMIT_AUTHORITY_SINGLETON=1` in the process
 * environment before the process starts (documented in
 * docs/mambo-7528-02-verified-facts.md and exercised by
 * tests/singleton.test.ts), and even that is irreversible for the
 * lifetime of the process: it cannot be toggled back on by anything that
 * runs after process start.
 */
const SINGLETON_OMITTED_FOR_TESTS: boolean = process.env.REHEARSAL_V2_TEST_OMIT_AUTHORITY_SINGLETON === "1";

/**
 * The sole accessor for the process-wide authority state. Returns
 * `undefined` only when the test-only omission setting above is active,
 * in which case every caller must fail every affected session truthfully
 * (deny with `singleton-unavailable`) rather than silently falling back to
 * private, unshared state.
 */
export function getAuthorityState(): AuthorityGlobalState | undefined {
  if (SINGLETON_OMITTED_FOR_TESTS) return undefined;
  const scope = globalThis;
  if (!scope[SINGLETON_KEY]) {
    scope[SINGLETON_KEY] = createEmptyState();
  }
  return scope[SINGLETON_KEY];
}

/** Eagerly creates the singleton. Called once from the production startup path (instrumentation.ts). */
export function initializeAuthorityState(): void {
  getAuthorityState();
}

/** Test-only / process-only reset hook; never exposed over a route. Mirrors
 *  products/video-call-evaluation/src/store.ts `__resetStoreForTests`. */
export function __resetAuthorityStateForTests(): void {
  if (SINGLETON_OMITTED_FOR_TESTS) return;
  const scope = globalThis;
  scope[SINGLETON_KEY] = createEmptyState();
}

/** Test-only introspection of whether the singleton is currently omitted. */
export function __isSingletonOmittedForTests(): boolean {
  return SINGLETON_OMITTED_FOR_TESTS;
}
