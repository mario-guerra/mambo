import { describe, it, expect } from "vitest";
import { canonicalizeJcs, jcsUtf8Bytes } from "@/src/readiness";

describe("canonicalizeJcs — RFC 8785 JSON Canonicalization Scheme", () => {
  it("sorts object member names lexicographically by UTF-16 code unit", () => {
    expect(canonicalizeJcs({ b: 1, a: 2, c: 3 })).toBe('{"a":2,"b":1,"c":3}');
  });

  it("emits no insignificant whitespace", () => {
    expect(canonicalizeJcs({ a: [1, 2, { b: "x" }] })).toBe('{"a":[1,2,{"b":"x"}]}');
  });

  it("canonicalizes the exact attestation-signing payload shape (string-valued fields only)", () => {
    const canonical = canonicalizeJcs({
      expiresAt: "2026-01-01T00:05:00.000Z",
      issuedAt: "2026-01-01T00:00:00.000Z",
      modelId: "model_fixture_1",
      organizationId: "org_fixture_1",
      privacyCondition: "zdr",
      projectId: "proj_fixture_1",
      providerContractVersion: "v1",
      revocationId: "rev_fixture_1",
    });
    expect(canonical).toBe(
      '{"expiresAt":"2026-01-01T00:05:00.000Z","issuedAt":"2026-01-01T00:00:00.000Z","modelId":"model_fixture_1","organizationId":"org_fixture_1","privacyCondition":"zdr","projectId":"proj_fixture_1","providerContractVersion":"v1","revocationId":"rev_fixture_1"}',
    );
  });

  it("serializes -0 as 0", () => {
    expect(canonicalizeJcs(-0)).toBe("0");
  });

  it("throws on a non-finite number rather than silently producing invalid JSON", () => {
    expect(() => canonicalizeJcs(Number.POSITIVE_INFINITY)).toThrow();
    expect(() => canonicalizeJcs(Number.NaN)).toThrow();
  });

  it("jcsUtf8Bytes encodes the canonical string as UTF-8", () => {
    const bytes = jcsUtf8Bytes({ a: "é" });
    expect(new TextDecoder().decode(bytes)).toBe(canonicalizeJcs({ a: "é" }));
  });

  it("throws on a lone (unmatched) high surrogate rather than silently emitting invalid Unicode", () => {
    const loneHighSurrogate = "prefix-\uD800-suffix";
    expect(() => canonicalizeJcs(loneHighSurrogate)).toThrow();
    expect(() => canonicalizeJcs({ modelId: loneHighSurrogate })).toThrow();
    expect(() => jcsUtf8Bytes({ modelId: loneHighSurrogate })).toThrow();
  });

  it("throws on a lone (unmatched) low surrogate rather than silently emitting invalid Unicode", () => {
    const loneLowSurrogate = "prefix-\uDC00-suffix";
    expect(() => canonicalizeJcs(loneLowSurrogate)).toThrow();
  });

  it("throws on a lone surrogate used as an object key", () => {
    expect(() => canonicalizeJcs({ "\uD800": 1 })).toThrow();
  });

  it("does not throw for a valid surrogate pair (a supplementary-plane character)", () => {
    const emoji = "😀"; // U+1F600 GRINNING FACE, a valid surrogate pair
    expect(() => canonicalizeJcs(emoji)).not.toThrow();
    expect(canonicalizeJcs(emoji)).toBe(JSON.stringify(emoji));
  });
});
