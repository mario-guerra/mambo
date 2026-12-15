import { createPublicKey, verify as nodeVerify } from "node:crypto";

/**
 * Fixed signature contract (MAMBO-69249-02 Technical "Implement the fixed
 * signature contract"): Ed25519 only. This constant is the single
 * supported value; a `VerificationKeyRecord` whose `algorithm` differs is
 * a deliberate "wrong algorithm" test/configuration seam that
 * `verify.ts` rejects before ever calling the adapter below.
 */
export const ED25519_ALGORITHM = "Ed25519";

/**
 * A recognized, configuration-selected opaque verification key. Only the
 * Ed25519 public key (its JWK `x` member, RFC 8037) is ever held here —
 * never a private key. Simulated key records in tests are explicitly
 * labeled non-production and confined to test fixtures.
 */
export type VerificationKeyRecord = {
  keyId: string;
  algorithm: string;
  publicKeyJwkX: string;
};

/** The deployment's recognized key directory, keyed by the deployed config's `verificationPublicKeyId`. */
export interface VerificationKeyDirectory {
  lookup(keyId: string): VerificationKeyRecord | undefined;
}

export interface SignatureVerificationAdapter {
  verify(args: { keyRecord: VerificationKeyRecord; message: Uint8Array; signature: Uint8Array }): boolean;
}

/**
 * The production Ed25519 signature-verification adapter. It never
 * constructs or reads a private key: Ed25519 signature verification
 * needs only the public key carried on the already-looked-up
 * `VerificationKeyRecord`. No key material of any kind is embedded in
 * this module; the key directory it is called with is supplied entirely
 * by the caller (production: the absent live-facts source; tests: a
 * direct injected fixture).
 */
export function createEd25519SignatureVerificationAdapter(): SignatureVerificationAdapter {
  return {
    verify({ keyRecord, message, signature }) {
      const publicKey = createPublicKey({
        key: { kty: "OKP", crv: "Ed25519", x: keyRecord.publicKeyJwkX },
        format: "jwk",
      });
      return nodeVerify(null, Buffer.from(message), publicKey, Buffer.from(signature));
    },
  };
}
