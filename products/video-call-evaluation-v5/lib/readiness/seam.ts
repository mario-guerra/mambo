/**
 * Rehearsal v5 — A1-internal readiness seams (MAMBO-57569-02-F1).
 *
 * These synchronous seams keep the readiness verifier deterministic and
 * credential-free: the fact source supplies a transient snapshot for the
 * supplied server time, and the signature verifier checks an attestation
 * payload/signature pair. Neither seam caches results; every `verify` call
 * reads the source again.
 */

/** Result of checking a provider attestation signature. */
export type SignatureVerificationResult = "valid" | "invalid" | "missing";

/**
 * Synchronous signature-verification seam. `signature` is absent or empty when
 * the attestation carried no signature, which must yield `"missing"`.
 */
export interface SignatureVerifier {
  verify(payload: string, signature: string | null | undefined): SignatureVerificationResult;
}

/** Signed provider attestation fields verified against deployment configuration. */
export interface ReadinessAttestation {
  /** Opaque signed payload; never logged. */
  payload: string;
  /** Opaque signature; absent when the provider did not sign. Never logged. */
  signature?: string;
  organizationId: string;
  projectId: string;
  modelId: string;
  transport: string;
  privacyPosture: string;
  /** Provider issue time as an ISO timestamp. */
  issuedAt: string;
  /** Provider expiry time as an ISO timestamp. */
  expiresAt: string;
}

/** Deployment configuration the attestation must match. */
export interface ReadinessExpectedConfiguration {
  organizationId: string;
  projectId: string;
  modelId: string;
  transport: string;
  privacyPosture: string;
  /** Capability identifier that must be enabled in the provider fact registry. */
  requiredCapability: string;
}

/**
 * Transient readiness facts for one server instant. The verifier reads a fresh
 * snapshot on every invocation and never retains or reuses it.
 */
export interface ReadinessFactsSnapshot {
  /** False when deployment configuration or attestation is absent/unreadable. */
  configurationVerifiable: boolean;
  attestation: ReadinessAttestation | null;
  expectedConfiguration: ReadinessExpectedConfiguration | null;
  /** Capability identifiers enabled by the provider fact registry. */
  supportedCapabilities: readonly string[];
  /** True when the provider transport has revoked the attestation. */
  revoked: boolean;
}

/** Synchronous A1-internal fact source seam. */
export interface ReadinessFactSource {
  read(serverNow: Date): ReadinessFactsSnapshot;
}

/** Injected dependencies for `createReadinessVerifier`. */
export interface ReadinessDependencies {
  factSource: ReadinessFactSource;
  signatureVerifier: SignatureVerifier;
}
