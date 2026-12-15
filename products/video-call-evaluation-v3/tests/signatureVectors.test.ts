import { describe, it, expect } from "vitest";
import { createEd25519SignatureVerificationAdapter, jcsUtf8Bytes, decodeStrictBase64Url } from "@/src/readiness";
import {
  CANONICAL_PAYLOAD,
  FIXTURE_ATTESTATION_FIELDS,
  FIXTURE_PUBLIC_KEY_JWK_X,
  VALID_SIGNATURE,
  WRONG_KEY_SIGNATURE,
  TAMPERED_SIGNATURE,
} from "./fixtures/signatureVectors";

/**
 * Exercises the Ed25519/JCS signature-verification adapter against fixed,
 * independently precomputed vectors (MAMBO-69249-02 Technical "Include
 * independently precomputed fixed valid and invalid test vectors; tests
 * must not generate the asserted signature through the adapter under
 * test"). `VALID_SIGNATURE`/`WRONG_KEY_SIGNATURE`/`TAMPERED_SIGNATURE`
 * were produced once by a throwaway script calling `node:crypto` signing
 * primitives directly, never by calling
 * `createEd25519SignatureVerificationAdapter` (the adapter under test
 * here) or `canonicalizeJcs` to generate the payload bytes it signs.
 */
describe("Ed25519/JCS signature adapter — fixed precomputed vectors", () => {
  it("the attestation fields canonicalize to the exact independently-written canonical payload the fixed vectors sign", () => {
    expect(new TextDecoder().decode(jcsUtf8Bytes(FIXTURE_ATTESTATION_FIELDS))).toBe(CANONICAL_PAYLOAD);
  });

  it("accepts the fixed valid vector", () => {
    const adapter = createEd25519SignatureVerificationAdapter();
    const message = new TextEncoder().encode(CANONICAL_PAYLOAD);
    const signature = decodeStrictBase64Url(VALID_SIGNATURE);
    expect(signature).not.toBeNull();
    const result = adapter.verify({
      keyRecord: { keyId: "fixture-key-1", algorithm: "Ed25519", publicKeyJwkX: FIXTURE_PUBLIC_KEY_JWK_X },
      message,
      signature: signature as Uint8Array,
    });
    expect(result).toBe(true);
  });

  it("rejects the fixed wrong-key vector (structurally valid signature, wrong signing key)", () => {
    const adapter = createEd25519SignatureVerificationAdapter();
    const message = new TextEncoder().encode(CANONICAL_PAYLOAD);
    const signature = decodeStrictBase64Url(WRONG_KEY_SIGNATURE) as Uint8Array;
    const result = adapter.verify({
      keyRecord: { keyId: "fixture-key-1", algorithm: "Ed25519", publicKeyJwkX: FIXTURE_PUBLIC_KEY_JWK_X },
      message,
      signature,
    });
    expect(result).toBe(false);
  });

  it("rejects the fixed tampered-signature vector (one tampered character, same decoded length)", () => {
    const adapter = createEd25519SignatureVerificationAdapter();
    const message = new TextEncoder().encode(CANONICAL_PAYLOAD);
    const signature = decodeStrictBase64Url(TAMPERED_SIGNATURE) as Uint8Array;
    expect(signature.length).toBe(64);
    const result = adapter.verify({
      keyRecord: { keyId: "fixture-key-1", algorithm: "Ed25519", publicKeyJwkX: FIXTURE_PUBLIC_KEY_JWK_X },
      message,
      signature,
    });
    expect(result).toBe(false);
  });

  it("rejects the valid vector when the message bytes do not match (binds the signature to the exact signed payload)", () => {
    const adapter = createEd25519SignatureVerificationAdapter();
    const tamperedMessage = new TextEncoder().encode(CANONICAL_PAYLOAD.replace("v1", "v2"));
    const signature = decodeStrictBase64Url(VALID_SIGNATURE) as Uint8Array;
    const result = adapter.verify({
      keyRecord: { keyId: "fixture-key-1", algorithm: "Ed25519", publicKeyJwkX: FIXTURE_PUBLIC_KEY_JWK_X },
      message: tamperedMessage,
      signature,
    });
    expect(result).toBe(false);
  });
});
