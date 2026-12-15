import { createEd25519SignatureVerificationAdapter } from "@/src/readiness/signature";
import type { VerificationKeyDirectory, VerificationKeyRecord } from "@/src/readiness/signature";
import type { LiveProviderFacts } from "@/src/readiness/liveFacts";
import type { CapturePolicy } from "@/src/readiness/capturePolicy";
import type { VerificationInput } from "@/src/readiness/verify";
import type { ProviderAttestation, RevocationLookup } from "@/src/readiness/types";
import { createFixedClock } from "@/src/readiness/clock";
import {
  CANONICAL_PAYLOAD,
  FIXTURE_ATTESTATION_FIELDS,
  FIXTURE_KEY_ID,
  FIXTURE_PUBLIC_KEY_JWK_X,
  VALID_SIGNATURE,
} from "./signatureVectors";

/** An in-memory, always-answers key directory for test injection only. */
export function createInMemoryKeyDirectory(records: VerificationKeyRecord[]): VerificationKeyDirectory {
  const byId = new Map(records.map((record) => [record.keyId, record]));
  return { lookup: (keyId) => byId.get(keyId) };
}

/** An in-memory, always-answers revocation lookup for test injection only. */
export function createInMemoryRevocationLookup(revokedIds: ReadonlySet<string> = new Set()): RevocationLookup {
  return { isRevoked: (revocationId) => revokedIds.has(revocationId) };
}

/** A revocation lookup that always throws, to exercise the `verification_unavailable` exception path. */
export function createThrowingRevocationLookup(): RevocationLookup {
  return {
    isRevoked() {
      throw new Error("simulated revocation service outage");
    },
  };
}

/**
 * A stub signature-verification adapter that always reports a valid
 * signature, for tests that deliberately mutate an attestation's
 * non-signature fields (timestamps, bindings) to isolate exactly one
 * reason code: signature verification over the real fixture vectors is
 * exercised independently and exhaustively in
 * `tests/signatureVectors.test.ts`.
 */
export const ALWAYS_VALID_SIGNATURE_ADAPTER = { verify: () => true };

export const VALID_FIXTURE_ATTESTATION: ProviderAttestation = Object.freeze({
  ...FIXTURE_ATTESTATION_FIELDS,
  signature: VALID_SIGNATURE,
});

export const MATCHING_DEPLOYED_CONFIG = Object.freeze({
  organizationId: FIXTURE_ATTESTATION_FIELDS.organizationId,
  projectId: FIXTURE_ATTESTATION_FIELDS.projectId,
  modelId: FIXTURE_ATTESTATION_FIELDS.modelId,
  providerContractVersion: FIXTURE_ATTESTATION_FIELDS.providerContractVersion,
  privacyCondition: FIXTURE_ATTESTATION_FIELDS.privacyCondition,
  verificationPublicKeyId: FIXTURE_KEY_ID,
});

export const SUPPORTED_CONTRACT_MANIFEST = Object.freeze({
  supportedContractVersions: [FIXTURE_ATTESTATION_FIELDS.providerContractVersion],
});

export const SUFFICIENT_CAPTURE_POLICY: CapturePolicy = Object.freeze({
  selectedMaxDurationSeconds: 60,
  settlementGraceSeconds: 30,
});

export function createMatchingLiveFacts(overrides: Partial<LiveProviderFacts> = {}): LiveProviderFacts {
  return {
    deployedConfig: MATCHING_DEPLOYED_CONFIG,
    contractManifest: SUPPORTED_CONTRACT_MANIFEST,
    keyDirectory: createInMemoryKeyDirectory([
      { keyId: FIXTURE_KEY_ID, algorithm: "Ed25519", publicKeyJwkX: FIXTURE_PUBLIC_KEY_JWK_X },
    ]),
    revocationLookup: createInMemoryRevocationLookup(),
    ...overrides,
  };
}

/**
 * A fully valid `VerificationInput`, injected entirely through this
 * direct test seam: the fixed clock reads 30 seconds after `issuedAt`
 * and 270 seconds before `expiresAt` (comfortably inside every
 * freshness/staleness/skew/remaining-freshness boundary — the fixture
 * attestation's own 300-second issued-to-expiry lifetime sits exactly at
 * the maximum permitted credential lifetime), and every other field
 * matches the fixture attestation exactly, so `verifyReadiness` on this
 * input alone reports a fully permitted decision.
 */
export function createValidVerificationInput(overrides: Partial<VerificationInput> = {}): VerificationInput {
  return {
    attestation: VALID_FIXTURE_ATTESTATION,
    liveFacts: createMatchingLiveFacts(),
    signatureVerificationAdapter: createEd25519SignatureVerificationAdapter(),
    clock: createFixedClock("2026-01-01T00:00:30.000Z"),
    capturePolicy: SUFFICIENT_CAPTURE_POLICY,
    ...overrides,
  };
}

export { CANONICAL_PAYLOAD };
