import { z } from "zod";

/**
 * Repository-local, strict Zod schemas and types for every concept the
 * session authority domain boundary reasons about: session identifiers,
 * lifecycle states, capability actions, expiration values, capability
 * records, operation identifiers, and idempotency keys (MAMBO-7528-02-01
 * "Define validated schemas and types").
 */

// ---------------------------------------------------------------------------
// Session identifiers
// ---------------------------------------------------------------------------

export const sessionIdSchema = z.string().uuid();
export type SessionId = z.infer<typeof sessionIdSchema>;

// ---------------------------------------------------------------------------
// Lifecycle states
// ---------------------------------------------------------------------------

export const LIFECYCLE_STATES = [
  "Prepared",
  "Authorized",
  "Active",
  "Flushing",
  "Evaluating",
  "Results",
  "TerminalFailure",
] as const;
export const lifecycleStateSchema = z.enum(LIFECYCLE_STATES);
export type LifecycleState = z.infer<typeof lifecycleStateSchema>;

/** Results and TerminalFailure are terminal: no transition ever leaves them. */
export const TERMINAL_LIFECYCLE_STATES: ReadonlySet<LifecycleState> = new Set(["Results", "TerminalFailure"]);

export function isTerminalLifecycleState(state: LifecycleState): boolean {
  return TERMINAL_LIFECYCLE_STATES.has(state);
}

/**
 * The exclusive, ratified set of permitted lifecycle transitions
 * (MAMBO-7528-02-01 Technical section): `Prepared → Authorized → Active →
 * Flushing → Evaluating → Results`, plus the two failure exits
 * `Flushing → TerminalFailure` and `Evaluating → TerminalFailure`. Any
 * transition not present here is rejected.
 */
export const PERMITTED_TRANSITIONS: ReadonlyMap<LifecycleState, ReadonlySet<LifecycleState>> = new Map([
  ["Prepared", new Set<LifecycleState>(["Authorized"])],
  ["Authorized", new Set<LifecycleState>(["Active"])],
  ["Active", new Set<LifecycleState>(["Flushing"])],
  ["Flushing", new Set<LifecycleState>(["Evaluating", "TerminalFailure"])],
  ["Evaluating", new Set<LifecycleState>(["Results", "TerminalFailure"])],
  ["Results", new Set<LifecycleState>()],
  ["TerminalFailure", new Set<LifecycleState>()],
]);

// ---------------------------------------------------------------------------
// Capability actions
// ---------------------------------------------------------------------------

export const CAPABILITY_ACTIONS = [
  "primary-mint",
  "fallback-mint",
  "evaluation",
  "record-usage",
  "record-evidence",
  "settle-outstanding-reservation",
  "release-outstanding-reservation",
  "flush-complete",
] as const;
export const capabilityActionSchema = z.enum(CAPABILITY_ACTIONS);
export type CapabilityAction = z.infer<typeof capabilityActionSchema>;

/**
 * Drain actions: the narrowly-scoped bounded-finalization action set
 * permitted only in `Flushing` (MAMBO-7528-02-01 "Permit drain actions
 * only in Flushing"). None of these may authorize reservation creation,
 * chargeable work, primary minting, fallback minting, or evaluation --
 * enforced structurally below via `CHARGEABLE_ACTIONS` being disjoint from
 * `DRAIN_ACTIONS` and every authorization check being exact-action-scoped.
 */
export const DRAIN_ACTIONS: ReadonlySet<CapabilityAction> = new Set([
  "record-usage",
  "record-evidence",
  "settle-outstanding-reservation",
  "release-outstanding-reservation",
  "flush-complete",
]);

/** Chargeable actions: single-use, synchronously compare-and-consumed. */
export const CHARGEABLE_ACTIONS: ReadonlySet<CapabilityAction> = new Set(["primary-mint", "fallback-mint", "evaluation"]);

/** The lifecycle state each non-drain action may be authorized/issued in. */
export const CHARGEABLE_ACTION_LIFECYCLE: ReadonlyMap<CapabilityAction, LifecycleState> = new Map([
  ["primary-mint", "Authorized"],
  ["fallback-mint", "Authorized"],
  ["evaluation", "Evaluating"],
]);

// ---------------------------------------------------------------------------
// Expiration values
// ---------------------------------------------------------------------------

/**
 * Hard ceiling, operator-stated (MAMBO-7528-02 Functional Requirement 4):
 * no server-issued capability may expire later than session start plus
 * 900 seconds, regardless of what a caller requests.
 */
export const MAX_CAPABILITY_LIFETIME_MS = 900_000;

/** Default requested capability lifetime when a caller specifies none. */
export const DEFAULT_CAPABILITY_LIFETIME_MS = 60_000;

export const expiresAtMsSchema = z.number().int().positive();
export type ExpiresAtMs = z.infer<typeof expiresAtMsSchema>;

// ---------------------------------------------------------------------------
// Operation identifiers and idempotency keys
// ---------------------------------------------------------------------------

export const operationIdSchema = z.string().uuid();
export type OperationId = z.infer<typeof operationIdSchema>;

export const idempotencyKeySchema = z.string().min(1).max(200);
export type IdempotencyKey = z.infer<typeof idempotencyKeySchema>;

// ---------------------------------------------------------------------------
// Capability records
// ---------------------------------------------------------------------------

/** Server-issued, unguessable capability secret. Never serialized externally. */
export const capabilityTokenSchema = z.string().min(16).max(512);
export type CapabilityToken = z.infer<typeof capabilityTokenSchema>;

export const capabilitySourceSchema = z.enum(["production", "fixture"]);
export type CapabilitySource = z.infer<typeof capabilitySourceSchema>;

export const capabilityRecordSchema = z
  .object({
    token: capabilityTokenSchema,
    sessionId: sessionIdSchema,
    action: capabilityActionSchema,
    issuedAtMs: z.number().int().nonnegative(),
    expiresAtMs: expiresAtMsSchema,
    consumed: z.boolean(),
    source: capabilitySourceSchema,
  })
  .strict();
export type CapabilityRecord = z.infer<typeof capabilityRecordSchema>;

/**
 * Capability-redacted projection: every typed authorization/diagnostic
 * result exposes this shape (or less), never `token`
 * (MAMBO-7528-02-01 "Return typed, capability-redacted authorization
 * results").
 */
export const redactedCapabilitySchema = capabilityRecordSchema.omit({ token: true }).extend({
  tokenRedacted: z.literal(true),
});
export type RedactedCapability = z.infer<typeof redactedCapabilitySchema>;

export function redactCapability(record: CapabilityRecord): RedactedCapability {
  const { token: _token, ...rest } = record;
  return redactedCapabilitySchema.parse({ ...rest, tokenRedacted: true });
}

// ---------------------------------------------------------------------------
// Denial taxonomy
// ---------------------------------------------------------------------------

/**
 * The sanitized denial vocabulary every authorization/administrative
 * function returns externally. `invalid-credential` is the single
 * collapsed category for missing, malformed, and unknown credentials
 * (MAMBO-7528-02-01 "Externally collapse malformed and unknown
 * credentials to the same sanitized denial category"); every other
 * reason stays distinct because the ticket requires each to be
 * independently testable (expiry, cross-session, action mismatch,
 * consumed, terminal invalidation, lifecycle gating, fallback
 * ineligibility, singleton unavailability).
 */
export const DENIAL_REASONS = [
  "invalid-credential",
  "expired",
  "cross-session",
  "action-mismatch",
  "consumed",
  "lifecycle-not-permitted",
  "session-terminal",
  "fallback-ineligible",
  "singleton-unavailable",
  "unknown-session",
  "invalid-transition",
  "transition-not-permitted",
  "invalid-outcome",
  "invalid-idempotency-key",
] as const;
export const denialReasonSchema = z.enum(DENIAL_REASONS);
export type DenialReason = z.infer<typeof denialReasonSchema>;

/** `flush-complete`-specific operation-bound outcomes, layered atop `DenialReason`. */
export const FLUSH_DENIAL_REASONS = [
  "operation-in-progress",
  "conflicting-key",
  "operation-already-completed",
  "ambiguous-operation",
  "operation-not-in-progress",
] as const;
export const flushDenialReasonSchema = z.enum(FLUSH_DENIAL_REASONS);
export type FlushDenialReason = z.infer<typeof flushDenialReasonSchema>;

// ---------------------------------------------------------------------------
// Generation-seam invariant enforcement
// ---------------------------------------------------------------------------

/**
 * Validates a value produced by an injected generation seam (the random
 * source's session id / capability token / operation id, or a computed
 * capability expiry) against its declared schema before the caller is
 * permitted to store or return it. Every one of these schemas already
 * exists to describe what a valid value looks like; a value that reaches
 * storage only because it came from "the random seam" or "a computed
 * expiry" without ever being checked against its own declared schema is
 * exactly the gap this closes. Throws rather than returning a denial
 * reason: an invariant violation here means a `RandomSource`/`Clock`
 * implementation (production or injected) broke its own contract, which
 * is a programming error to fail loudly on, not a user-facing
 * authorization outcome to classify.
 */
export function assertValidGenerated<T>(schema: z.ZodType<T>, value: unknown, context: string): T {
  const parsed = schema.safeParse(value);
  if (!parsed.success) {
    throw new Error(`session-authority invariant violation: ${context} failed its declared schema (${parsed.error.message})`);
  }
  return parsed.data;
}
