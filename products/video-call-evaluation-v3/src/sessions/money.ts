/**
 * Non-negative safe-integer USD-cent validation
 * (MAMBO-69249-04-01 Technical "non-negative safe integer USD-cent
 * validation"; "rejection of absent, negative, fractional, unsafe,
 * malformed, or unsupported values"). Every monetary amount this domain
 * persists (`maxSpendCents`, reservation/settlement cents) is validated
 * through this single function before any mutation: no caller may accept
 * a `number`-typed field at face value without this check, and no caller
 * may accept a `string`/`bigint`/other representation at all.
 */
export type MoneyValidation = { ok: true; value: number } | { ok: false };

export function validateNonNegativeSafeIntegerCents(value: unknown): MoneyValidation {
  // Absent (undefined/null), malformed (non-number), or unsupported
  // (string, bigint, boolean, object) representations are all rejected by
  // this single `typeof` guard.
  if (typeof value !== "number") {
    return { ok: false };
  }
  // Rejects NaN and +/-Infinity before any further check.
  if (!Number.isFinite(value)) {
    return { ok: false };
  }
  // Rejects fractional cent amounts (USD cents are the atomic unit).
  if (!Number.isInteger(value)) {
    return { ok: false };
  }
  // Rejects values outside the range JavaScript can represent exactly as
  // an integer (defense in depth: `Number.isInteger` alone does not catch
  // every unsafe magnitude).
  if (!Number.isSafeInteger(value)) {
    return { ok: false };
  }
  // Rejects negative amounts: a reservation/spend amount is never negative.
  if (value < 0) {
    return { ok: false };
  }
  return { ok: true, value };
}
