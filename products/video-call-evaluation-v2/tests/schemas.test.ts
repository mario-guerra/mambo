import { describe, it, expect } from "vitest";
import {
  sessionIdSchema,
  capabilityTokenSchema,
  idempotencyKeySchema,
  lifecycleStateSchema,
  capabilityActionSchema,
  expiresAtMsSchema,
  operationIdSchema,
  redactCapability,
  type CapabilityRecord,
} from "@/src/authority";

describe("repository-local validated schemas", () => {
  it("accepts only UUID session identifiers", () => {
    expect(sessionIdSchema.safeParse("11111111-1111-4111-8111-111111111111").success).toBe(true);
    expect(sessionIdSchema.safeParse("not-a-uuid").success).toBe(false);
    expect(sessionIdSchema.safeParse(42).success).toBe(false);
    expect(sessionIdSchema.safeParse(undefined).success).toBe(false);
  });

  it("accepts only the ratified lifecycle states", () => {
    expect(lifecycleStateSchema.safeParse("Flushing").success).toBe(true);
    expect(lifecycleStateSchema.safeParse("Draining").success).toBe(false);
    expect(lifecycleStateSchema.safeParse("results").success).toBe(false);
  });

  it("accepts only the ratified capability actions", () => {
    expect(capabilityActionSchema.safeParse("flush-complete").success).toBe(true);
    expect(capabilityActionSchema.safeParse("delete-session").success).toBe(false);
  });

  it("requires capability tokens to be non-trivial opaque strings", () => {
    expect(capabilityTokenSchema.safeParse("short").success).toBe(false);
    expect(capabilityTokenSchema.safeParse("a".repeat(32)).success).toBe(true);
    expect(capabilityTokenSchema.safeParse("a".repeat(600)).success).toBe(false);
  });

  it("bounds idempotency keys to a sane non-empty length", () => {
    expect(idempotencyKeySchema.safeParse("").success).toBe(false);
    expect(idempotencyKeySchema.safeParse("k-1").success).toBe(true);
    expect(idempotencyKeySchema.safeParse("x".repeat(201)).success).toBe(false);
  });

  it("requires expiry and operation identifiers to be well-formed", () => {
    expect(expiresAtMsSchema.safeParse(-1).success).toBe(false);
    expect(expiresAtMsSchema.safeParse(1_000)).toMatchObject({ success: true });
    expect(operationIdSchema.safeParse("not-a-uuid").success).toBe(false);
  });

  it("redacts a capability record: the redacted projection never carries `token`", () => {
    const record: CapabilityRecord = {
      token: "a".repeat(40),
      sessionId: "11111111-1111-4111-8111-111111111111",
      action: "primary-mint",
      issuedAtMs: 0,
      expiresAtMs: 60_000,
      consumed: false,
      source: "production",
    };
    const redacted = redactCapability(record);
    expect(redacted).not.toHaveProperty("token");
    expect(redacted.tokenRedacted).toBe(true);
    expect(JSON.stringify(redacted)).not.toContain(record.token);
  });
});
