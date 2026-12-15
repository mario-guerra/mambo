/**
 * Independently precomputed, fixed Ed25519/JCS signature test vectors
 * (MAMBO-69249-02 Technical "Include independently precomputed fixed
 * valid and invalid test vectors; tests must not generate the asserted
 * signature through the adapter under test").
 *
 * These values were generated once, outside this test suite, by a
 * throwaway Node script that called `node:crypto`'s `generateKeyPairSync`
 * and `sign` directly — never through `src/readiness/signature.ts` (the
 * adapter under test) — against the exact JCS-canonical byte string
 * `CANONICAL_PAYLOAD` below (every `FIXTURE_ATTESTATION` field except
 * `signature`, sorted and serialized by hand to the same form
 * `canonicalizeJcs` produces, so a drift in the canonicalizer would be
 * caught by `tests/signatureVectors.test.ts`'s own independent assertion
 * of that canonical string). The private key used to produce `VALID_SIGNATURE`
 * was discarded immediately afterward and is not reproduced or derivable
 * from anything in this repository.
 *
 * This key material is explicitly simulated and non-production: it
 * verifies nothing but these fixed fixture vectors and must never be
 * treated as, or confused with, a deployed provider signing key.
 */

export const FIXTURE_ATTESTATION_FIELDS = Object.freeze({
  organizationId: "org_fixture_1",
  projectId: "proj_fixture_1",
  modelId: "model_fixture_1",
  providerContractVersion: "v1",
  privacyCondition: "zdr",
  issuedAt: "2026-01-01T00:00:00.000Z",
  expiresAt: "2026-01-01T00:05:00.000Z",
  revocationId: "rev_fixture_1",
});

/**
 * The exact JCS-canonical UTF-8 string of `FIXTURE_ATTESTATION_FIELDS`
 * (object keys sorted lexicographically: expiresAt, issuedAt, modelId,
 * organizationId, privacyCondition, projectId, providerContractVersion,
 * revocationId), written out by hand independent of `canonicalizeJcs`.
 */
export const CANONICAL_PAYLOAD =
  '{"expiresAt":"2026-01-01T00:05:00.000Z","issuedAt":"2026-01-01T00:00:00.000Z","modelId":"model_fixture_1","organizationId":"org_fixture_1","privacyCondition":"zdr","projectId":"proj_fixture_1","providerContractVersion":"v1","revocationId":"rev_fixture_1"}';

/** The simulated, non-production Ed25519 public key (JWK `x` member) that verifies `VALID_SIGNATURE`. */
export const FIXTURE_PUBLIC_KEY_JWK_X = "mC-GaApKP8ggDZWFRP4rJC6QWAWg4E3NJgPnwky3pgM";

export const FIXTURE_KEY_ID = "fixture-key-1";

/** A valid, independently precomputed Ed25519 signature of `CANONICAL_PAYLOAD` under the fixture key above. */
export const VALID_SIGNATURE =
  "-I2gRItIKh9iY1sYpCM89VC1h7IYzNBvAM0H_8sKX4UUOzqtYUnQvk0pfzmRT0eGnfEh8AiFe_Kz5G4Z2lYWAg";

/** An independently precomputed signature of the *same* payload produced by a different (discarded) keypair: structurally valid, cryptographically wrong. */
export const WRONG_KEY_SIGNATURE =
  "OXBIaj-Vz-LksxKfVmQb6utprqw0ujkOk8QNYJwvh4ZJYE97fx9CRC2Xq-hAuCofb16j-9bBSiYBL9xhLHaNDw";

/** `VALID_SIGNATURE` with its final character tampered: still a well-formed 64-byte unpadded base64url signature, but cryptographically invalid. */
export const TAMPERED_SIGNATURE =
  "-I2gRItIKh9iY1sYpCM89VC1h7IYzNBvAM0H_8sKX4UUOzqtYUnQvk0pfzmRT0eGnfEh8AiFe_Kz5G4Z2lYWAA";
