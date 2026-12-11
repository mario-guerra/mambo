import { describe, it, expect } from "vitest";
import { createSession, getOrCreateOperationRecord } from "@/src/authority";
import { resetAuthorityBeforeEachTest } from "./testHelpers";

resetAuthorityBeforeEachTest();

function mustOk<T extends { ok: true } | { ok: false }>(result: T): Extract<T, { ok: true }> {
  expect(result.ok).toBe(true);
  return result as Extract<T, { ok: true }>;
}

describe("stable operation records keyed by session, action, and idempotency key", () => {
  it("resolves the same idempotency key to the same operation id on every call", () => {
    const created = mustOk(createSession());
    const first = mustOk(getOrCreateOperationRecord(created.sessionId, "record-usage", "seq-1"));
    const second = mustOk(getOrCreateOperationRecord(created.sessionId, "record-usage", "seq-1"));
    expect(first.operationId).toBe(second.operationId);
    expect(first.created).toBe(true);
    expect(second.created).toBe(false);
  });

  it("resolves different idempotency keys (same session + action) to different operation ids", () => {
    const created = mustOk(createSession());
    const first = mustOk(getOrCreateOperationRecord(created.sessionId, "record-usage", "seq-1"));
    const second = mustOk(getOrCreateOperationRecord(created.sessionId, "record-usage", "seq-2"));
    expect(first.operationId).not.toBe(second.operationId);
  });

  it("resolves the same idempotency key for different actions (same session) to different operation ids", () => {
    const created = mustOk(createSession());
    const usage = mustOk(getOrCreateOperationRecord(created.sessionId, "record-usage", "seq-1"));
    const evidence = mustOk(getOrCreateOperationRecord(created.sessionId, "record-evidence", "seq-1"));
    expect(usage.operationId).not.toBe(evidence.operationId);
  });

  it("rejects a malformed idempotency key instead of silently coercing it", () => {
    const created = mustOk(createSession());
    expect(getOrCreateOperationRecord(created.sessionId, "record-usage", "")).toEqual({ ok: false, reason: "invalid-idempotency-key" });
  });
});
