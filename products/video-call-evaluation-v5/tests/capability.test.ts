import { createHash } from "node:crypto";
import { describe, expect, it } from "vitest";

import {
  CAPABILITY_HASH_BYTES,
  CAPABILITY_HASH_HEX_LENGTH,
  CAPABILITY_MAX_TTL_MS,
  CAPABILITY_VALUE_BYTES,
  CAPABILITY_VALUE_LENGTH,
  CapabilityKernel,
} from "../lib/capability";
import type {
  CapabilityHash,
  CapabilityRecord,
  CapabilityValue,
} from "../lib/contracts";

const ISSUED_AT = new Date("2026-01-01T00:00:00.000Z");
const EXPIRES_AT = new Date(ISSUED_AT.getTime() + 60 * 60 * 1000);
const SESSION_ID = "session-fixture-1";

function issueFixture(
  kernel = new CapabilityKernel(),
  sessionId = SESSION_ID,
  issuedAtServer = ISSUED_AT,
  expiresAtServer = EXPIRES_AT,
) {
  return kernel.issue({ sessionId, issuedAtServer, expiresAtServer });
}

function cloneRecord(record: CapabilityRecord): CapabilityRecord {
  return { ...record };
}

describe("CapabilityKernel generation", () => {
  it("generates distinct canonical 256-bit base64url capability values", () => {
    const kernel = new CapabilityKernel();
    const values = new Set<string>();
    for (let index = 0; index < 200; index += 1) {
      const value = kernel.generateValue();
      expect(value).toMatch(/^[A-Za-z0-9_-]+$/);
      expect(value).toHaveLength(CAPABILITY_VALUE_LENGTH);
      expect(Buffer.from(value, "base64url")).toHaveLength(
        CAPABILITY_VALUE_BYTES,
      );
      expect(CAPABILITY_VALUE_BYTES * 8).toBe(256);
      expect(kernel.isWellFormedValue(value)).toBe(true);
      values.add(value);
    }
    expect(values.size).toBe(200);
  });

  it("accepts only canonical 256-bit base64url values as well formed", () => {
    const kernel = new CapabilityKernel();
    const valid = kernel.generateValue();

    expect(kernel.isWellFormedValue(valid)).toBe(true);
    expect(kernel.isWellFormedValue("")).toBe(false);
    expect(kernel.isWellFormedValue(valid.slice(0, -1))).toBe(false);
    expect(kernel.isWellFormedValue(`${valid}A`)).toBe(false);
    expect(kernel.isWellFormedValue(`${valid.slice(0, -1)}=`)).toBe(false);
    expect(kernel.isWellFormedValue(`${valid.slice(0, -1)}+`)).toBe(false);
    expect(kernel.isWellFormedValue(123)).toBe(false);
    expect(kernel.isWellFormedValue(null)).toBe(false);
    // 43 base64url characters whose trailing bits are non-zero are not a
    // canonical encoding of 32 bytes.
    expect(kernel.isWellFormedValue("A".repeat(42) + "B")).toBe(false);
  });
});

describe("CapabilityKernel hashing", () => {
  it("hashes with SHA-256 into a 64-character lowercase hex digest", () => {
    const kernel = new CapabilityKernel();
    const value = kernel.generateValue();
    const hash = kernel.hash(value);

    expect(hash).toHaveLength(CAPABILITY_HASH_HEX_LENGTH);
    expect(hash).toMatch(/^[0-9a-f]{64}$/);
    expect(hash).toBe(createHash("sha256").update(value, "utf8").digest("hex"));
    expect(kernel.isWellFormedHash(hash)).toBe(true);
    expect(hash).not.toBe(value);
    expect(hash).not.toContain(value);

    const other = kernel.generateValue();
    expect(other).not.toBe(value);
    expect(kernel.hash(other)).not.toBe(hash);
    expect(kernel.hash(value)).toBe(hash);
  });

  it("refuses to hash a malformed capability value", () => {
    const kernel = new CapabilityKernel();
    expect(() => kernel.hash("short")).toThrow(TypeError);
    expect(() => kernel.hash("A".repeat(42) + "B")).toThrow(TypeError);
    expect(() => kernel.hash(123 as unknown as CapabilityValue)).toThrow(
      TypeError,
    );
  });

  it("accepts only lowercase 64-character hex digests as well formed", () => {
    const kernel = new CapabilityKernel();
    const hash = kernel.hash(kernel.generateValue());

    expect(kernel.isWellFormedHash(hash)).toBe(true);
    expect(kernel.isWellFormedHash(hash.toUpperCase())).toBe(false);
    expect(kernel.isWellFormedHash(hash.slice(0, 63))).toBe(false);
    expect(kernel.isWellFormedHash(`${hash}0`)).toBe(false);
    expect(kernel.isWellFormedHash("g".repeat(64))).toBe(false);
    expect(kernel.isWellFormedHash(null)).toBe(false);
  });
});

describe("CapabilityKernel verification", () => {
  it("verifies a matching capability and rejects a different one", () => {
    const kernel = new CapabilityKernel();
    const first = issueFixture(kernel);
    const second = issueFixture(kernel);

    expect(kernel.verify(first.capability, first.record.capabilityHash)).toBe(
      true,
    );
    expect(kernel.verify(second.capability, first.record.capabilityHash)).toBe(
      false,
    );
    expect(kernel.verify(first.capability, second.record.capabilityHash)).toBe(
      false,
    );
  });

  it("rejects malformed lengths and encodings before comparison without throwing", () => {
    const kernel = new CapabilityKernel();
    const issued = issueFixture(kernel);
    const validHash = issued.record.capabilityHash;
    const validValue = issued.capability;

    const malformedValues = [
      "",
      "short",
      validValue.slice(0, CAPABILITY_VALUE_LENGTH - 1),
      `${validValue}A`,
      `${validValue.slice(0, -1)}=`,
      "A".repeat(42) + "B",
      123 as unknown as CapabilityValue,
      null as unknown as CapabilityValue,
    ];
    for (const malformed of malformedValues) {
      expect(() => kernel.verify(malformed, validHash)).not.toThrow();
      expect(kernel.verify(malformed, validHash)).toBe(false);
    }

    const malformedHashes = [
      "",
      "abc",
      validHash.slice(0, CAPABILITY_HASH_HEX_LENGTH - 1),
      `${validHash}0`,
      validHash.toUpperCase(),
      "g".repeat(64),
      123 as unknown as CapabilityHash,
      null as unknown as CapabilityHash,
    ];
    for (const malformed of malformedHashes) {
      expect(() => kernel.verify(validValue, malformed)).not.toThrow();
      expect(kernel.verify(validValue, malformed)).toBe(false);
    }
    expect(Buffer.from(validHash, "hex")).toHaveLength(CAPABILITY_HASH_BYTES);
  });
});

describe("CapabilityKernel issuance", () => {
  it("issues a hash-only record that never carries the plaintext capability", () => {
    const kernel = new CapabilityKernel();
    const issued = issueFixture(kernel);

    expect(issued.capability).toHaveLength(CAPABILITY_VALUE_LENGTH);
    expect(issued.record).toEqual({
      capabilityHash: kernel.hash(issued.capability),
      sessionId: SESSION_ID,
      issuedAtServer: ISSUED_AT.toISOString(),
      expiresAtServer: EXPIRES_AT.toISOString(),
      consumed: false,
      revoked: false,
    });
    expect(JSON.stringify(issued.record)).not.toContain(issued.capability);
    expect(issued.record.capabilityHash).not.toBe(issued.capability);
    expect(kernel.verify(issued.capability, issued.record.capabilityHash)).toBe(
      true,
    );
  });

  it("issues one distinct successor and refuses consumed, revoked, or cross-session predecessors", () => {
    const kernel = new CapabilityKernel();
    const initial = issueFixture(kernel);
    const successor = kernel.issueSuccessor(initial.record, {
      sessionId: SESSION_ID,
      issuedAtServer: new Date(ISSUED_AT.getTime() + 1000),
      expiresAtServer: EXPIRES_AT,
    });

    expect(successor.capability).not.toBe(initial.capability);
    expect(successor.record.capabilityHash).not.toBe(
      initial.record.capabilityHash,
    );
    expect(successor.record.sessionId).toBe(SESSION_ID);
    expect(successor.record.consumed).toBe(false);
    expect(initial.record.consumed).toBe(false);

    expect(() =>
      kernel.issueSuccessor(
        { ...initial.record, consumed: true },
        {
          sessionId: SESSION_ID,
          issuedAtServer: ISSUED_AT,
          expiresAtServer: EXPIRES_AT,
        },
      ),
    ).toThrow(/consumed/i);

    expect(() =>
      kernel.issueSuccessor(
        { ...initial.record, revoked: true },
        {
          sessionId: SESSION_ID,
          issuedAtServer: ISSUED_AT,
          expiresAtServer: EXPIRES_AT,
        },
      ),
    ).toThrow(/revoked/i);

    expect(() =>
      kernel.issueSuccessor(initial.record, {
        sessionId: "session-other",
        issuedAtServer: ISSUED_AT,
        expiresAtServer: EXPIRES_AT,
      }),
    ).toThrow(/same session/i);

    expect(() =>
      kernel.issueSuccessor(
        { ...initial.record, capabilityHash: "not-a-hash" },
        {
          sessionId: SESSION_ID,
          issuedAtServer: ISSUED_AT,
          expiresAtServer: EXPIRES_AT,
        },
      ),
    ).toThrow(TypeError);
  });

  it("bounds capability lifetime by the 24-hour absolute maximum", () => {
    const kernel = new CapabilityKernel();
    const exactMaximum = kernel.issue({
      sessionId: SESSION_ID,
      issuedAtServer: ISSUED_AT,
      expiresAtServer: new Date(ISSUED_AT.getTime() + CAPABILITY_MAX_TTL_MS),
    });
    expect(exactMaximum.record.expiresAtServer).toBe(
      new Date(ISSUED_AT.getTime() + CAPABILITY_MAX_TTL_MS).toISOString(),
    );

    expect(() =>
      kernel.issue({
        sessionId: SESSION_ID,
        issuedAtServer: ISSUED_AT,
        expiresAtServer: new Date(
          ISSUED_AT.getTime() + CAPABILITY_MAX_TTL_MS + 1,
        ),
      }),
    ).toThrow(RangeError);

    expect(() =>
      kernel.issue({
        sessionId: SESSION_ID,
        issuedAtServer: ISSUED_AT,
        expiresAtServer: ISSUED_AT,
      }),
    ).toThrow(RangeError);

    expect(() =>
      kernel.issue({
        sessionId: SESSION_ID,
        issuedAtServer: new Date("not-a-date"),
        expiresAtServer: EXPIRES_AT,
      }),
    ).toThrow(TypeError);

    expect(() =>
      kernel.issue({
        sessionId: "",
        issuedAtServer: ISSUED_AT,
        expiresAtServer: EXPIRES_AT,
      }),
    ).toThrow(TypeError);
  });
});

describe("CapabilityKernel submission checks", () => {
  it("accepts an unexpired matching capability for its own session", () => {
    const kernel = new CapabilityKernel();
    const issued = issueFixture(kernel);
    const result = kernel.verifySubmission({
      capability: issued.capability,
      sessionId: SESSION_ID,
      record: issued.record,
      serverNow: new Date(ISSUED_AT.getTime() + 1000),
    });

    expect(result.ok).toBe(true);
    if (result.ok) {
      expect(result.record).toBe(issued.record);
    }
  });

  it("fails closed with invalid_capability for every rejected capability class", () => {
    const kernel = new CapabilityKernel();
    const issued = issueFixture(kernel);
    const other = issueFixture(kernel);
    const before = cloneRecord(issued.record);

    const cases: Array<{
      name: string;
      input: Parameters<CapabilityKernel["verifySubmission"]>[0];
      reason: string;
    }> = [
      {
        name: "malformed capability",
        input: {
          capability: "short",
          sessionId: SESSION_ID,
          record: issued.record,
          serverNow: ISSUED_AT,
        },
        reason: "malformed",
      },
      {
        name: "unknown record",
        input: {
          capability: issued.capability,
          sessionId: SESSION_ID,
          record: null,
          serverNow: ISSUED_AT,
        },
        reason: "unknown",
      },
      {
        name: "expired capability",
        input: {
          capability: issued.capability,
          sessionId: SESSION_ID,
          record: issued.record,
          serverNow: EXPIRES_AT,
        },
        reason: "expired",
      },
      {
        name: "revoked capability",
        input: {
          capability: issued.capability,
          sessionId: SESSION_ID,
          record: { ...issued.record, revoked: true },
          serverNow: ISSUED_AT,
        },
        reason: "revoked",
      },
      {
        name: "duplicate capability",
        input: {
          capability: issued.capability,
          sessionId: SESSION_ID,
          record: { ...issued.record, consumed: true },
          serverNow: ISSUED_AT,
        },
        reason: "duplicate",
      },
      {
        name: "cross-session capability",
        input: {
          capability: issued.capability,
          sessionId: "session-other",
          record: issued.record,
          serverNow: ISSUED_AT,
        },
        reason: "cross_session",
      },
      {
        name: "wrong capability value for the stored hash",
        input: {
          capability: other.capability,
          sessionId: SESSION_ID,
          record: issued.record,
          serverNow: ISSUED_AT,
        },
        reason: "malformed",
      },
      {
        name: "malformed stored hash",
        input: {
          capability: issued.capability,
          sessionId: SESSION_ID,
          record: { ...issued.record, capabilityHash: "not-a-hash" },
          serverNow: ISSUED_AT,
        },
        reason: "malformed",
      },
      {
        name: "malformed stored timestamps",
        input: {
          capability: issued.capability,
          sessionId: SESSION_ID,
          record: { ...issued.record, expiresAtServer: "not-a-date" },
          serverNow: ISSUED_AT,
        },
        reason: "malformed",
      },
      {
        name: "invalid server time",
        input: {
          capability: issued.capability,
          sessionId: SESSION_ID,
          record: issued.record,
          serverNow: new Date("not-a-date"),
        },
        reason: "malformed",
      },
      {
        name: "empty session id",
        input: {
          capability: issued.capability,
          sessionId: "",
          record: issued.record,
          serverNow: ISSUED_AT,
        },
        reason: "malformed",
      },
    ];

    for (const testCase of cases) {
      const result = kernel.verifySubmission(testCase.input);
      expect(result, testCase.name).toMatchObject({
        ok: false,
        code: "invalid_capability",
        reason: testCase.reason,
      });
    }
    expect(issued.record).toEqual(before);
  });
});
