/**
 * Strict unpadded base64url encoding/decoding
 * (MAMBO-69249-02 Technical "Require unpadded base64url signatures").
 * `decodeStrictBase64Url` is deliberately pickier than Node's
 * `Buffer.from(str, "base64url")`, which silently tolerates padding
 * characters, embedded whitespace, and non-canonical trailing bits: it
 * accepts only the base64url alphabet with no padding, and only a value
 * whose re-encoding reproduces the exact input, so a malformed or
 * non-canonical encoding is rejected rather than silently normalized.
 */
const BASE64URL_ALPHABET = /^[A-Za-z0-9_-]+$/;

export function decodeStrictBase64Url(value: unknown): Uint8Array | null {
  if (typeof value !== "string" || value.length === 0) {
    return null;
  }
  if (!BASE64URL_ALPHABET.test(value)) {
    return null;
  }
  // An unpadded base64 string can never have a length ≡ 1 (mod 4): that
  // would require a dangling 6-bit group with no valid byte boundary.
  if (value.length % 4 === 1) {
    return null;
  }
  const decoded = Buffer.from(value, "base64url");
  if (decoded.toString("base64url") !== value) {
    return null;
  }
  return new Uint8Array(decoded.buffer, decoded.byteOffset, decoded.byteLength);
}

export function encodeStrictBase64Url(bytes: Uint8Array): string {
  return Buffer.from(bytes).toString("base64url");
}
