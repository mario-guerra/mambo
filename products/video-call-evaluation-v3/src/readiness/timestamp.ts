/**
 * Strict RFC 3339 UTC millisecond-precision timestamp parsing
 * (MAMBO-69249-02 Technical "Implement strict timestamp parsing before all
 * timestamp arithmetic..."). Every timestamp this domain consumes
 * (attestation `issuedAt`/`expiresAt`, the server clock's own reading)
 * goes through this single parser before any temporal comparison or
 * arithmetic: callers must never subtract, compare, or otherwise reason
 * about a timestamp that failed this check.
 *
 * Canonical form required: exactly `YYYY-MM-DDTHH:mm:ss.sssZ` (four-digit
 * year, two-digit month/day/hour/minute/second, three-digit millisecond,
 * literal uppercase `T` and `Z`, no timezone offset, no fractional-second
 * digit count other than three). Anything else — missing, non-string,
 * wrong separators, a numeric offset instead of `Z`, lowercase `t`/`z`,
 * a different millisecond-digit count — is rejected as malformed/
 * non-canonical before the calendar/range checks below ever run.
 */

const STRICT_RFC3339_UTC_MS = /^(\d{4})-(\d{2})-(\d{2})T(\d{2}):(\d{2}):(\d{2})\.(\d{3})Z$/;

export type StrictTimestampResult =
  | { ok: true; epochMs: number }
  | { ok: false };

export function parseStrictTimestamp(value: unknown): StrictTimestampResult {
  if (typeof value !== "string") {
    return { ok: false };
  }
  const match = STRICT_RFC3339_UTC_MS.exec(value);
  if (!match) {
    return { ok: false };
  }
  const [, yearStr, monthStr, dayStr, hourStr, minuteStr, secondStr, msStr] = match;
  const year = Number(yearStr);
  const month = Number(monthStr);
  const day = Number(dayStr);
  const hour = Number(hourStr);
  const minute = Number(minuteStr);
  const second = Number(secondStr);
  const ms = Number(msStr);

  // Build the instant via setUTCFullYear/setUTC* (never the Date(...)
  // constructor or Date.UTC(...)): both of those apply the legacy
  // "year 0-99 means 1900+year" special case to a four-digit "0000"-"0099"
  // calendar year, which would silently corrupt it. setUTCFullYear has no
  // such special case.
  const date = new Date(0);
  date.setUTCFullYear(year, month - 1, day);
  date.setUTCHours(hour, minute, second, ms);

  const epochMs = date.getTime();
  // "Runtime-out-of-range": outside the Date-representable instant range.
  if (!Number.isFinite(epochMs)) {
    return { ok: false };
  }
  // "Invalid-calendar": round-trip every field; Date silently rolls over
  // out-of-range components (e.g. month 13, day 32, Feb 30), so a field
  // mismatch after the round trip proves the input was not a real
  // calendar instant.
  if (
    date.getUTCFullYear() !== year ||
    date.getUTCMonth() !== month - 1 ||
    date.getUTCDate() !== day ||
    date.getUTCHours() !== hour ||
    date.getUTCMinutes() !== minute ||
    date.getUTCSeconds() !== second ||
    date.getUTCMilliseconds() !== ms
  ) {
    return { ok: false };
  }
  // "Non-finite"/"unsafe-integer": defense in depth even though the
  // four-digit year format cannot itself produce a value outside the
  // safe-integer range.
  if (!Number.isSafeInteger(epochMs)) {
    return { ok: false };
  }
  return { ok: true, epochMs };
}
