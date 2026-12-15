/**
 * Canonical Rehearsal v3 readiness domain types.
 *
 * These types are the architecture-defined readiness contract (see
 * docs/tickets/01a272c9-1aaa-7d78-a58d-8a4c3962b161/spec.md, "Readiness
 * domain" / "Provider Verification Gate" sections,
 * docs/tickets/01a272c9-1aaa-7d78-a58d-8a4c3962b161/MAMBO-69249-02.md)
 * implemented locally by this product. Nothing in this module reads
 * provider credentials, calls a provider, persists state, or touches
 * browser media: it is a pure typed contract and the pure decision
 * function in `verify.ts` that owns every boolean/state derivation.
 */

/**
 * The provider attestation presented to the gate. Field shape matches
 * `spec.md:225` (`ProviderAttestation`) exactly: binding identifiers, the
 * privacy condition, issuance/expiry instants, a revocation identifier,
 * and the Ed25519 signature over the JCS-canonicalized form of every
 * other field (see `signature.ts`).
 */
export type ProviderAttestation = {
  organizationId: string;
  projectId: string;
  modelId: string;
  providerContractVersion: string;
  privacyCondition: string;
  issuedAt: string;
  expiresAt: string;
  revocationId: string;
  signature: string;
};

/**
 * The deployment's own configuration, matching `spec.md:226`
 * (`DeployedProviderConfig`): the bindings and privacy condition this
 * deployment expects an attestation to match, plus the opaque
 * verification-key identifier used to look up the Ed25519 public key
 * that must have produced the attestation's signature.
 */
export type DeployedProviderConfig = {
  organizationId: string;
  projectId: string;
  modelId: string;
  providerContractVersion: string;
  privacyCondition: string;
  verificationPublicKeyId: string;
};

/** The provider contract versions this deployment is able to verify. */
export type ProviderContractManifest = {
  supportedContractVersions: readonly string[];
};

/**
 * Revocation authority. `isRevoked` may throw (simulating a revocation
 * service outage); the pure verification function maps any such
 * exception to `verification_unavailable`, never to `revoked`.
 */
export interface RevocationLookup {
  isRevoked(revocationId: string): boolean;
}

/** The reason(s) a readiness decision is not able to permit capture. */
export type VerificationReason =
  | "missing_attestation"
  | "live_provider_facts_absent"
  | "invalid_timestamp"
  | "invalid_signature"
  | "binding_mismatch"
  | "privacy_mismatch"
  | "unsupported_contract"
  | "verification_unavailable"
  | "future_issued"
  | "stale"
  | "expired"
  | "credential_lifetime_exceeded"
  | "revoked"
  | "insufficient_remaining_freshness";

/**
 * Every `VerificationReason` literal, in the exact order declared above.
 * This exists so a runtime boundary that receives an untyped/unknown
 * value (e.g. a mocked module in a test, or any future network
 * boundary) can validate that a candidate reason string is one of the
 * architecture-defined reasons without re-declaring the list a second
 * time (MAMBO-69249-03-01: "fail closed for ... malformed ... readiness
 * decisions"). Kept directly beside the `VerificationReason` union so
 * the two can never silently drift apart; `readinessRuntimeContract.test.ts`
 * asserts the count matches the union's own declared cardinality.
 */
export const ALL_VERIFICATION_REASONS = [
  "missing_attestation",
  "live_provider_facts_absent",
  "invalid_timestamp",
  "invalid_signature",
  "binding_mismatch",
  "privacy_mismatch",
  "unsupported_contract",
  "verification_unavailable",
  "future_issued",
  "stale",
  "expired",
  "credential_lifetime_exceeded",
  "revoked",
  "insufficient_remaining_freshness",
] as const satisfies readonly VerificationReason[];

/**
 * The canonical verification decision. Only `verifyReadiness` (see
 * `verify.ts`) may construct a value of this type: the route, UI, and
 * tests must treat `supported`, `fresh`, `capturePermitted`, and `state`
 * as opaque fields read from that function's output, never re-derive
 * them from `reasons` independently.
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

/**
 * The single schema version this product's readiness envelope currently
 * emits, and the only version its consumers (route tests, page, UI) are
 * implemented to trust. Declared once here so the route, the UI boundary,
 * and tests all compare against the same literal rather than each
 * hardcoding it independently.
 */
export const READINESS_SCHEMA_VERSION = "rehearsal-v3.v1" as const;

/** The versioned response envelope every API route in this product returns. */
export type ApiResponse<T> = {
  schemaVersion: typeof READINESS_SCHEMA_VERSION;
  data: T;
};
