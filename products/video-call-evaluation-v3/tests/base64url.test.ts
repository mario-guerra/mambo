import { describe, it, expect } from "vitest";
import { decodeStrictBase64Url, encodeStrictBase64Url } from "@/src/readiness";

describe("decodeStrictBase64Url — strict unpadded base64url", () => {
  it("round-trips arbitrary bytes", () => {
    const bytes = new Uint8Array([0, 1, 2, 253, 254, 255]);
    const encoded = encodeStrictBase64Url(bytes);
    expect(decodeStrictBase64Url(encoded)).toEqual(bytes);
  });

  it("rejects a padded value", () => {
    expect(decodeStrictBase64Url("YQ==")).toBeNull();
    expect(decodeStrictBase64Url("YQ=")).toBeNull();
  });

  it("rejects standard-alphabet characters (+ and /)", () => {
    expect(decodeStrictBase64Url("a+b/c")).toBeNull();
  });

  it("rejects an empty string", () => {
    expect(decodeStrictBase64Url("")).toBeNull();
  });

  it("rejects a non-string value", () => {
    expect(decodeStrictBase64Url(undefined)).toBeNull();
    expect(decodeStrictBase64Url(12345)).toBeNull();
  });

  it("rejects a structurally impossible length (length mod 4 === 1)", () => {
    expect(decodeStrictBase64Url("A")).toBeNull();
    expect(decodeStrictBase64Url("ABCDE")).toBeNull();
  });

  it("rejects embedded whitespace", () => {
    expect(decodeStrictBase64Url("AB CD")).toBeNull();
  });
});
