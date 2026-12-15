import { createHash, createHmac, randomBytes } from "node:crypto";
import { decodeStrictBase64Url, encodeStrictBase64Url } from "../readiness/base64url";
import type { CapabilityScope } from "./types";

/**
 * Protected, versioned derivation-key seam
 * (MAMBO-69249-04-01 Technical step 6: "inject a protected, versioned
 * derivation-key seam"). A key's `secret` is the only material capable of
 * reproducing a derived capability/recovery-cookie value; it must never be
 * logged, persisted outside this seam, or included in any audit event or
 * API response. `status` distinguishes a key still eligible for issuance
 * (`"active"`) from one retained only so historical hashes remain
 * explainable but no longer eligible to issue or reissue a credential
 * (`"retired"`).
 */
export type DerivationKeyRecord = {
  keyId: string;
  secret: Uint8Array;
  status: "active" | "retired";
};

export interface DerivationKeyProvider {
  /** The current key new issuance must use, or `null` if none is configured. */
  getActiveKey(): DerivationKeyRecord | null;
  /** Look up a specific key by the identifier recorded on a persisted record, for re-derivation. */
  getKey(keyId: string): DerivationKeyRecord | undefined;
}

/**
 * The production derivation-key source. No committed repository
 * authority establishes a deployed derivation-key secret (this ticket's
 * "Live seams" section: "Inject a deterministic test key through the
 * authority interface" — production key provisioning is deferred, the
 * same documented-absence discipline `docs/mambo-69249-02-verified-facts.md`
 * §3.1 established for live provider facts). Returning `null`/`undefined`
 * here means production capability/recovery-cookie issuance always fails
 * closed with `derivation_key_unavailable` rather than inventing a
 * plausible-looking default secret.
 */
export function createProductionDerivationKeyProvider(): DerivationKeyProvider {
  return {
    getActiveKey: () => null,
    getKey: () => undefined,
  };
}

/** A deterministic, test-only key provider (this ticket's "Live seams": "Inject a deterministic test key through the authority interface"). */
export function createInMemoryDerivationKeyProvider(keys: readonly DerivationKeyRecord[]): DerivationKeyProvider {
  const byId = new Map(keys.map((key) => [key.keyId, key]));
  const active = keys.find((key) => key.status === "active") ?? null;
  return {
    getActiveKey: () => active,
    getKey: (keyId) => byId.get(keyId),
  };
}

/** A fixed, deterministic test secret. Never used in production (see `createProductionDerivationKeyProvider`). */
export function createDeterministicTestKey(keyId: string, seed: string, status: DerivationKeyRecord["status"] = "active"): DerivationKeyRecord {
  return { keyId, secret: createHash("sha256").update(`test-derivation-key.${seed}`).digest(), status };
}

export type IssueCredentialResult =
  | { ok: true; value: string; hash: string; derivationKeyId: string }
  | { ok: false; reason: "derivation_key_unavailable" };

/** One-way hash of an opaque bearer value, for repository persistence (never the raw value). */
export function hashOpaqueCredential(value: string): string {
  return `sha256:${createHash("sha256").update(value, "utf8").digest("hex")}`;
}

function canonicalCredentialInput(args: {
  kind: "capability" | "recovery";
  sessionId: string;
  generation: number;
  scope: CapabilityScope | "recovery";
  expiresAt: string;
  derivationKeyId: string;
}): string {
  return [
    "rehearsal-v3-credential.v1",
    args.kind,
    args.sessionId,
    String(args.generation),
    args.scope,
    args.expiresAt,
    args.derivationKeyId,
  ].join(".");
}

function deriveValue(secret: Uint8Array, canonicalInput: string): string {
  const mac = createHmac("sha256", Buffer.from(secret)).update(canonicalInput, "utf8").digest();
  return encodeStrictBase64Url(new Uint8Array(mac.buffer, mac.byteOffset, mac.byteLength));
}

/**
 * The protected credential-derivation authority. Every capability and
 * recovery-cookie value this product ever issues or re-derives is
 * produced by one of these two methods, each of which rejects an unknown
 * or retired derivation-key identifier rather than issuing an
 * unverifiable credential (MAMBO-69249-04-01 Technical step 6).
 */
export interface CredentialAuthority {
  /** Issues a new lifecycle capability value using the current active key. */
  issueCapability(args: { sessionId: string; generation: number; scope: CapabilityScope; expiresAt: string }): IssueCredentialResult;
  /** Issues a new recovery-cookie value using the current active key. */
  issueRecoveryCookie(args: { sessionId: string; expiresAt: string }): IssueCredentialResult;
  /**
   * Deterministically re-derives a previously issued, still-unconsumed
   * capability's exact bearer value from its persisted (non-secret)
   * metadata, for non-consuming recovery. Rejects if the recorded
   * `derivationKeyId` is unknown or retired, exactly as issuance does.
   */
  rederiveCapability(args: {
    sessionId: string;
    generation: number;
    scope: CapabilityScope;
    expiresAt: string;
    derivationKeyId: string;
  }): IssueCredentialResult;
}

export function createCredentialAuthority(keyProvider: DerivationKeyProvider): CredentialAuthority {
  function issueWithActiveKey(canonicalArgs: {
    kind: "capability" | "recovery";
    sessionId: string;
    generation: number;
    scope: CapabilityScope | "recovery";
    expiresAt: string;
  }): IssueCredentialResult {
    const key = keyProvider.getActiveKey();
    if (!key || key.status !== "active") {
      return { ok: false, reason: "derivation_key_unavailable" };
    }
    const canonicalInput = canonicalCredentialInput({ ...canonicalArgs, derivationKeyId: key.keyId });
    const value = deriveValue(key.secret, canonicalInput);
    return { ok: true, value, hash: hashOpaqueCredential(value), derivationKeyId: key.keyId };
  }

  return {
    issueCapability({ sessionId, generation, scope, expiresAt }) {
      return issueWithActiveKey({ kind: "capability", sessionId, generation, scope, expiresAt });
    },
    issueRecoveryCookie({ sessionId, expiresAt }) {
      return issueWithActiveKey({ kind: "recovery", sessionId, generation: 0, scope: "recovery", expiresAt });
    },
    rederiveCapability({ sessionId, generation, scope, expiresAt, derivationKeyId }) {
      const key = keyProvider.getKey(derivationKeyId);
      if (!key || key.status !== "active") {
        return { ok: false, reason: "derivation_key_unavailable" };
      }
      const canonicalInput = canonicalCredentialInput({
        kind: "capability",
        sessionId,
        generation,
        scope,
        expiresAt,
        derivationKeyId: key.keyId,
      });
      const value = deriveValue(key.secret, canonicalInput);
      return { ok: true, value, hash: hashOpaqueCredential(value), derivationKeyId: key.keyId };
    },
  };
}

/** An opaque, unguessable random bearer value (used only for browser-session admission subjects, never for a lifecycle capability or recovery cookie). */
export function generateOpaqueRandomValue(byteLength = 32): string {
  return encodeStrictBase64Url(new Uint8Array(randomBytes(byteLength)));
}

export function isWellFormedOpaqueValue(value: unknown): value is string {
  return typeof value === "string" && decodeStrictBase64Url(value) !== null;
}
