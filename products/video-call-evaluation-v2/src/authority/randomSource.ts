import { randomBytes, randomUUID } from "node:crypto";

/**
 * Server-side cryptographic random source abstraction. Production code
 * uses `systemRandomSource`, which is backed by Node's `node:crypto`
 * module -- the same approved cryptographically-secure source already
 * relied on by the approved v1 product for session ids and capabilities
 * (see products/video-call-evaluation/src/store.ts:2,64-65,370,418, cited
 * in docs/mambo-7528-02-verified-facts.md). No `Math.random()` or other
 * non-cryptographic source is used anywhere in the authority domain.
 */
export interface RandomSource {
  sessionId(): string;
  capabilityToken(): string;
  operationId(): string;
}

export const systemRandomSource: RandomSource = {
  sessionId: () => randomUUID(),
  // 256 bits of entropy, base64url-encoded: unguessable and URL/header-safe.
  capabilityToken: () => randomBytes(32).toString("base64url"),
  operationId: () => randomUUID(),
};
