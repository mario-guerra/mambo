import { describe, it, expect } from "vitest";
import { createFixedClock } from "@/src/readiness/clock";
import { createEd25519SignatureVerificationAdapter } from "@/src/readiness/signature";
import {
  ALWAYS_VALID_SIGNATURE_ADAPTER,
  MATCHING_DEPLOYED_CONFIG,
  SUPPORTED_CONTRACT_MANIFEST,
  VALID_FIXTURE_ATTESTATION,
  createInMemoryKeyDirectory,
  createInMemoryRevocationLookup,
  createMatchingLiveFacts,
} from "../fixtures/verificationInput";
import { FIXTURE_ATTESTATION_FIELDS, FIXTURE_KEY_ID, FIXTURE_PUBLIC_KEY_JWK_X } from "../fixtures/signatureVectors";
import { evaluateSessionAdmission, type AdmissionSources } from "@/src/sessions/admission";

/**
 * The fixture attestation's own `issuedAt`/`expiresAt` window
 * (`tests/fixtures/signatureVectors.ts`) is exactly the maximum permitted
 * credential lifetime (300 seconds), with the fixed clock reading 30
 * seconds after `issuedAt`: 270 seconds of remaining validity.
 */
function buildSources(overrides: Partial<AdmissionSources> = {}): AdmissionSources {
  return {
    signatureVerificationAdapter: ALWAYS_VALID_SIGNATURE_ADAPTER,
    loadLiveProviderFacts: () => createMatchingLiveFacts(),
    loadRuntimeAttestation: () => VALID_FIXTURE_ATTESTATION,
    clock: createFixedClock("2026-01-01T00:00:30.000Z"),
    settlementGraceSeconds: 30,
    ...overrides,
  };
}

describe("evaluateSessionAdmission", () => {
  it("admits when the requested duration plus settlement grace fits within remaining verification validity", () => {
    const readiness = evaluateSessionAdmission(60, buildSources({ settlementGraceSeconds: 30 }));
    expect(readiness.capturePermitted).toBe(true);
    expect(readiness.reasons).toEqual([]);
    expect(readiness.expiresAt).toBe(FIXTURE_ATTESTATION_FIELDS.expiresAt);
  });

  it("rejects when requested duration plus settlement grace exceeds remaining verification validity (insufficient_remaining_freshness)", () => {
    // 270s remaining; 250 + 30 = 280 > 270.
    const readiness = evaluateSessionAdmission(250, buildSources({ settlementGraceSeconds: 30 }));
    expect(readiness.capturePermitted).toBe(false);
    expect(readiness.reasons).toContain("insufficient_remaining_freshness");
  });

  it("rejects a decision that was valid earlier but is expired at creation time", () => {
    const sources = buildSources({ clock: createFixedClock("2026-01-01T00:05:01.000Z") }); // 1s after expiresAt
    const readiness = evaluateSessionAdmission(1, sources);
    expect(readiness.capturePermitted).toBe(false);
    expect(readiness.reasons).toContain("expired");
  });

  it("never accepts a client-provided readiness decision: the decision is always recomputed from server-assembled inputs", () => {
    // Even if a caller tries to widen the duration to something absurd,
    // the function still only ever derives its answer from
    // `verifyReadiness` over the server-assembled `VerificationInput` —
    // there is no parameter through which a caller can inject
    // `capturePermitted` directly.
    const readiness = evaluateSessionAdmission(Number.MAX_SAFE_INTEGER, buildSources());
    expect(readiness.capturePermitted).toBe(false);
  });

  it("production admission sources fail closed: no live provider deployment authority exists yet", async () => {
    const { createProductionAdmissionSources } = await import("@/src/sessions/admission");
    const sources = createProductionAdmissionSources(createFixedClock("2026-01-01T00:00:00.000Z"));
    const readiness = evaluateSessionAdmission(60, sources);
    expect(readiness.capturePermitted).toBe(false);
    expect(readiness.reasons).toEqual(["live_provider_facts_absent"]);
  });

  it("uses the real Ed25519 adapter identically to the readiness route when invoked with the real fixture vectors", () => {
    const sources = buildSources({
      signatureVerificationAdapter: createEd25519SignatureVerificationAdapter(),
      loadLiveProviderFacts: () =>
        createMatchingLiveFacts({
          keyDirectory: createInMemoryKeyDirectory([
            { keyId: FIXTURE_KEY_ID, algorithm: "Ed25519", publicKeyJwkX: FIXTURE_PUBLIC_KEY_JWK_X },
          ]),
        }),
    });
    const readiness = evaluateSessionAdmission(60, sources);
    expect(readiness.capturePermitted).toBe(true);
  });

  it("rejects when the deployment revocation lookup reports the attestation revoked", () => {
    const sources = buildSources({
      loadLiveProviderFacts: () =>
        createMatchingLiveFacts({ revocationLookup: createInMemoryRevocationLookup(new Set([FIXTURE_ATTESTATION_FIELDS.revocationId])) }),
    });
    const readiness = evaluateSessionAdmission(60, sources);
    expect(readiness.capturePermitted).toBe(false);
    expect(readiness.reasons).toContain("revoked");
  });

  it("rejects unsupported privacy/contract/binding combinations the same way the readiness route does", () => {
    const sources = buildSources({
      loadLiveProviderFacts: () =>
        createMatchingLiveFacts({ contractManifest: { supportedContractVersions: ["some-other-version"] } }),
    });
    const readiness = evaluateSessionAdmission(60, sources);
    expect(readiness.capturePermitted).toBe(false);
    expect(readiness.reasons).toContain("unsupported_contract");
  });

  it("sanity-checks the fixtures: MATCHING_DEPLOYED_CONFIG/SUPPORTED_CONTRACT_MANIFEST are actually consistent with the fixture attestation", () => {
    expect(MATCHING_DEPLOYED_CONFIG.organizationId).toBe(FIXTURE_ATTESTATION_FIELDS.organizationId);
    expect(SUPPORTED_CONTRACT_MANIFEST.supportedContractVersions).toContain(FIXTURE_ATTESTATION_FIELDS.providerContractVersion);
  });
});
