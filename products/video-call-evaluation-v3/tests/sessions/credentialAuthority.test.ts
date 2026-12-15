import { describe, it, expect } from "vitest";
import {
  createCredentialAuthority,
  createDeterministicTestKey,
  createInMemoryDerivationKeyProvider,
  createProductionDerivationKeyProvider,
  hashOpaqueCredential,
} from "@/src/sessions/credentialAuthority";

const ACTIVE_KEY = createDeterministicTestKey("key-1", "seed-a", "active");
const RETIRED_KEY = createDeterministicTestKey("key-0", "seed-b", "retired");

describe("createCredentialAuthority", () => {
  it("issues a capability deterministically from its fixed inputs", () => {
    const authority = createCredentialAuthority(createInMemoryDerivationKeyProvider([ACTIVE_KEY]));
    const first = authority.issueCapability({
      sessionId: "session-1",
      generation: 0,
      scope: "active_control",
      expiresAt: "2026-01-01T00:05:00.000Z",
    });
    const second = authority.issueCapability({
      sessionId: "session-1",
      generation: 0,
      scope: "active_control",
      expiresAt: "2026-01-01T00:05:00.000Z",
    });
    expect(first.ok).toBe(true);
    expect(second.ok).toBe(true);
    if (first.ok && second.ok) {
      expect(first.value).toBe(second.value);
      expect(first.hash).toBe(second.hash);
    }
  });

  it("derives a different value for a different generation", () => {
    const authority = createCredentialAuthority(createInMemoryDerivationKeyProvider([ACTIVE_KEY]));
    const gen0 = authority.issueCapability({ sessionId: "s", generation: 0, scope: "active_control", expiresAt: "2026-01-01T00:05:00.000Z" });
    const gen1 = authority.issueCapability({ sessionId: "s", generation: 1, scope: "active_control", expiresAt: "2026-01-01T00:05:00.000Z" });
    expect(gen0.ok && gen1.ok && gen0.value !== gen1.value).toBe(true);
  });

  it("derives a different value for a different session", () => {
    const authority = createCredentialAuthority(createInMemoryDerivationKeyProvider([ACTIVE_KEY]));
    const a = authority.issueCapability({ sessionId: "session-a", generation: 0, scope: "active_control", expiresAt: "2026-01-01T00:05:00.000Z" });
    const b = authority.issueCapability({ sessionId: "session-b", generation: 0, scope: "active_control", expiresAt: "2026-01-01T00:05:00.000Z" });
    expect(a.ok && b.ok && a.value !== b.value).toBe(true);
  });

  it("never issues a capability or recovery cookie whose raw value equals its own stored hash", () => {
    const authority = createCredentialAuthority(createInMemoryDerivationKeyProvider([ACTIVE_KEY]));
    const issued = authority.issueCapability({ sessionId: "s", generation: 0, scope: "active_control", expiresAt: "2026-01-01T00:05:00.000Z" });
    expect(issued.ok).toBe(true);
    if (issued.ok) {
      expect(issued.hash).toBe(hashOpaqueCredential(issued.value));
      expect(issued.hash).not.toBe(issued.value);
    }
  });

  it("rejects issuance when no active derivation key is configured", () => {
    const authority = createCredentialAuthority(createProductionDerivationKeyProvider());
    const result = authority.issueCapability({ sessionId: "s", generation: 0, scope: "active_control", expiresAt: "2026-01-01T00:05:00.000Z" });
    expect(result).toEqual({ ok: false, reason: "derivation_key_unavailable" });
  });

  it("rejects issuance with a retired derivation key", () => {
    const authority = createCredentialAuthority(createInMemoryDerivationKeyProvider([RETIRED_KEY]));
    const result = authority.issueCapability({ sessionId: "s", generation: 0, scope: "active_control", expiresAt: "2026-01-01T00:05:00.000Z" });
    expect(result).toEqual({ ok: false, reason: "derivation_key_unavailable" });
  });

  it("rederives the exact same capability value from the recorded metadata", () => {
    const authority = createCredentialAuthority(createInMemoryDerivationKeyProvider([ACTIVE_KEY]));
    const issued = authority.issueCapability({ sessionId: "s", generation: 2, scope: "active_control", expiresAt: "2026-01-01T00:05:00.000Z" });
    expect(issued.ok).toBe(true);
    if (!issued.ok) return;
    const rederived = authority.rederiveCapability({
      sessionId: "s",
      generation: 2,
      scope: "active_control",
      expiresAt: "2026-01-01T00:05:00.000Z",
      derivationKeyId: issued.derivationKeyId,
    });
    expect(rederived).toEqual(issued);
  });

  it("rejects rederivation against an unknown derivation-key identifier", () => {
    const authority = createCredentialAuthority(createInMemoryDerivationKeyProvider([ACTIVE_KEY]));
    const result = authority.rederiveCapability({
      sessionId: "s",
      generation: 0,
      scope: "active_control",
      expiresAt: "2026-01-01T00:05:00.000Z",
      derivationKeyId: "unknown-key",
    });
    expect(result).toEqual({ ok: false, reason: "derivation_key_unavailable" });
  });

  it("rejects rederivation against a retired derivation-key identifier", () => {
    const authority = createCredentialAuthority(createInMemoryDerivationKeyProvider([ACTIVE_KEY, RETIRED_KEY]));
    const result = authority.rederiveCapability({
      sessionId: "s",
      generation: 0,
      scope: "active_control",
      expiresAt: "2026-01-01T00:05:00.000Z",
      derivationKeyId: RETIRED_KEY.keyId,
    });
    expect(result).toEqual({ ok: false, reason: "derivation_key_unavailable" });
  });

  it("issues a recovery cookie distinct from any capability value for the same session/expiry", () => {
    const authority = createCredentialAuthority(createInMemoryDerivationKeyProvider([ACTIVE_KEY]));
    const capability = authority.issueCapability({ sessionId: "s", generation: 0, scope: "active_control", expiresAt: "2026-01-01T00:05:00.000Z" });
    const recovery = authority.issueRecoveryCookie({ sessionId: "s", expiresAt: "2026-01-01T00:05:00.000Z" });
    expect(capability.ok && recovery.ok && capability.value !== recovery.value).toBe(true);
  });
});

describe("createProductionDerivationKeyProvider", () => {
  it("records absence precisely: no active key and no known key id in production", () => {
    const provider = createProductionDerivationKeyProvider();
    expect(provider.getActiveKey()).toBeNull();
    expect(provider.getKey("anything")).toBeUndefined();
  });
});
