import { describe, it, expect } from "vitest";
import { validateNonNegativeSafeIntegerCents } from "@/src/sessions/money";

describe("validateNonNegativeSafeIntegerCents", () => {
  it("accepts zero", () => {
    expect(validateNonNegativeSafeIntegerCents(0)).toEqual({ ok: true, value: 0 });
  });

  it("accepts a positive safe integer", () => {
    expect(validateNonNegativeSafeIntegerCents(5000)).toEqual({ ok: true, value: 5000 });
  });

  it("rejects an absent (undefined) value", () => {
    expect(validateNonNegativeSafeIntegerCents(undefined)).toEqual({ ok: false });
  });

  it("rejects null", () => {
    expect(validateNonNegativeSafeIntegerCents(null)).toEqual({ ok: false });
  });

  it("rejects a negative value", () => {
    expect(validateNonNegativeSafeIntegerCents(-1)).toEqual({ ok: false });
  });

  it("rejects a fractional value", () => {
    expect(validateNonNegativeSafeIntegerCents(100.5)).toEqual({ ok: false });
  });

  it("rejects an unsafe integer", () => {
    expect(validateNonNegativeSafeIntegerCents(Number.MAX_SAFE_INTEGER + 2)).toEqual({ ok: false });
  });

  it("rejects NaN", () => {
    expect(validateNonNegativeSafeIntegerCents(Number.NaN)).toEqual({ ok: false });
  });

  it("rejects Infinity", () => {
    expect(validateNonNegativeSafeIntegerCents(Number.POSITIVE_INFINITY)).toEqual({ ok: false });
  });

  it("rejects a malformed string representation", () => {
    expect(validateNonNegativeSafeIntegerCents("5000")).toEqual({ ok: false });
  });

  it("rejects an unsupported bigint representation", () => {
    expect(validateNonNegativeSafeIntegerCents(5000n)).toEqual({ ok: false });
  });

  it("rejects a boolean", () => {
    expect(validateNonNegativeSafeIntegerCents(true)).toEqual({ ok: false });
  });

  it("rejects an object", () => {
    expect(validateNonNegativeSafeIntegerCents({ cents: 5000 })).toEqual({ ok: false });
  });
});
