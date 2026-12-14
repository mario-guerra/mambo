/**
 * Canonical Rehearsal v3 readiness domain types.
 *
 * These types are the architecture-defined readiness contract (see
 * docs/tickets/01a272c9-1aaa-7d78-a58d-8a4c3962b161/spec.md, "Readiness
 * domain" / "Domain types and state" sections) implemented locally by this
 * product. They are intentionally minimal and provider-agnostic: nothing
 * in this module reads provider credentials, calls a provider, persists
 * state, or touches browser media.
 */

/**
 * The reason(s) a readiness decision is not able to permit capture. This
 * member only ever produces `"missing_attestation"` (no provider
 * attestation integration exists yet), but the full enumerated reason set
 * from the architecture is declared here so downstream members can extend
 * the decision without widening this shared contract.
 */
export type VerificationReason =
  | "missing_attestation"
  | "invalid_signature"
  | "stale"
  | "revoked"
  | "binding_mismatch"
  | "unsupported_contract"
  | "insufficient_remaining_freshness";

/**
 * The canonical verification decision. `state: "ready"` and
 * `capturePermitted: true` are part of this type's shape for future
 * members, but this product's baseline factory (see `readiness.ts`) never
 * produces them: every decision this member can emit is fail-closed.
 */
export type ReadinessStatus = {
  state: "ready" | "blocked";
  supported: boolean;
  fresh: boolean;
  capturePermitted: boolean;
  reasons: VerificationReason[];
  checkedAt: string;
  expiresAt?: string;
};

/** The versioned response envelope every API route in this product returns. */
export type ApiResponse<T> = {
  schemaVersion: "rehearsal-v3.v1";
  data: T;
};
