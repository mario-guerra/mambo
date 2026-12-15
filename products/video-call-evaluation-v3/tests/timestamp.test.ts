import { describe, it, expect } from "vitest";
import { parseStrictTimestamp } from "@/src/readiness";

describe("parseStrictTimestamp — strict RFC 3339 UTC millisecond-precision parsing", () => {
  it("accepts a canonical timestamp", () => {
    expect(parseStrictTimestamp("2026-01-01T00:00:00.000Z")).toEqual({ ok: true, epochMs: Date.UTC(2026, 0, 1) });
  });

  it("rejects a missing value", () => {
    expect(parseStrictTimestamp(undefined)).toEqual({ ok: false });
    expect(parseStrictTimestamp(null)).toEqual({ ok: false });
  });

  it("rejects a non-string value", () => {
    expect(parseStrictTimestamp(1767225600000)).toEqual({ ok: false });
    expect(parseStrictTimestamp(new Date())).toEqual({ ok: false });
    expect(parseStrictTimestamp({})).toEqual({ ok: false });
  });

  it("rejects a malformed string", () => {
    expect(parseStrictTimestamp("not a timestamp")).toEqual({ ok: false });
    expect(parseStrictTimestamp("")).toEqual({ ok: false });
  });

  it("rejects non-canonical forms (numeric offset, lowercase letters, missing/wrong-precision milliseconds)", () => {
    expect(parseStrictTimestamp("2026-01-01T00:00:00+00:00")).toEqual({ ok: false });
    expect(parseStrictTimestamp("2026-01-01t00:00:00.000z")).toEqual({ ok: false });
    expect(parseStrictTimestamp("2026-01-01T00:00:00Z")).toEqual({ ok: false });
    expect(parseStrictTimestamp("2026-01-01T00:00:00.00Z")).toEqual({ ok: false });
    expect(parseStrictTimestamp("2026-01-01T00:00:00.0000Z")).toEqual({ ok: false });
    expect(parseStrictTimestamp("2026-01-01 00:00:00.000Z")).toEqual({ ok: false });
  });

  it("rejects non-finite / unsafe-integer-producing input", () => {
    expect(parseStrictTimestamp("Infinity")).toEqual({ ok: false });
    expect(parseStrictTimestamp("NaN")).toEqual({ ok: false });
  });

  it("rejects invalid-calendar dates even though every field is individually well-formed", () => {
    expect(parseStrictTimestamp("2026-02-30T00:00:00.000Z")).toEqual({ ok: false }); // February has no 30th
    expect(parseStrictTimestamp("2023-02-29T00:00:00.000Z")).toEqual({ ok: false }); // not a leap year
    expect(parseStrictTimestamp("2026-13-01T00:00:00.000Z")).toEqual({ ok: false }); // month 13
    expect(parseStrictTimestamp("2026-01-01T25:00:00.000Z")).toEqual({ ok: false }); // hour 25
    expect(parseStrictTimestamp("2026-01-01T00:61:00.000Z")).toEqual({ ok: false }); // minute 61
  });

  it("accepts a valid leap-day date", () => {
    expect(parseStrictTimestamp("2024-02-29T00:00:00.000Z").ok).toBe(true);
  });

  it("rejects a four-digit year that round-trips to a different runtime instant (defense in depth against the legacy two-digit-year quirk)", () => {
    // "0000" must not silently become 1900 via the Date(year<100) special case.
    const result = parseStrictTimestamp("0000-01-01T00:00:00.000Z");
    expect(result.ok).toBe(true);
    if (result.ok) {
      expect(new Date(result.epochMs).getUTCFullYear()).toBe(0);
    }
  });
});
