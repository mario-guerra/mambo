/**
 * Detects a lone (unmatched/isolated) UTF-16 surrogate code unit in a
 * string: a high surrogate (U+D800–U+DBFF) not immediately followed by a
 * low surrogate (U+DC00–U+DFFF), or a low surrogate not immediately
 * preceded by a consumed high surrogate. Such code-unit sequences do not
 * correspond to any valid Unicode scalar value, so `JSON.stringify`
 * (which happily round-trips them as bare `\udXXX` escapes) is not a
 * conforming JCS string serializer for them: RFC 8785 canonicalization
 * assumes valid Unicode input and must not proceed over invalid
 * Unicode, since doing so would let a signature be computed or verified
 * over bytes `JSON.parse`/other implementations may not reproduce
 * identically.
 */
function hasLoneSurrogate(value: string): boolean {
  for (let i = 0; i < value.length; i += 1) {
    const unit = value.charCodeAt(i);
    if (unit >= 0xd800 && unit <= 0xdbff) {
      const next = value.charCodeAt(i + 1);
      if (Number.isNaN(next) || next < 0xdc00 || next > 0xdfff) {
        return true;
      }
      i += 1; // valid surrogate pair consumed; skip the matched low surrogate
    } else if (unit >= 0xdc00 && unit <= 0xdfff) {
      return true;
    }
  }
  return false;
}

/**
 * RFC 8785 JSON Canonicalization Scheme (JCS) serialization, scoped to the
 * plain JSON value shapes this domain ever canonicalizes (the attestation
 * fields other than `signature`: strings, and the generic object/array/
 * number/boolean/null cases for defense in depth). Per RFC 8785 §3.2.3,
 * object members are ordered by the UTF-16 code-unit value of their
 * names — exactly what `Array.prototype.sort()`'s default string
 * comparator does — and serialized with no insignificant whitespace.
 */
export function canonicalizeJcs(value: unknown): string {
  if (value === null) {
    return "null";
  }
  if (typeof value === "boolean") {
    return value ? "true" : "false";
  }
  if (typeof value === "number") {
    if (!Number.isFinite(value)) {
      throw new TypeError("JCS: cannot canonicalize a non-finite number");
    }
    return Object.is(value, -0) ? "0" : String(value);
  }
  if (typeof value === "string") {
    if (hasLoneSurrogate(value)) {
      throw new TypeError("JCS: cannot canonicalize a string containing an unmatched UTF-16 surrogate");
    }
    return JSON.stringify(value);
  }
  if (Array.isArray(value)) {
    return `[${value.map(canonicalizeJcs).join(",")}]`;
  }
  if (typeof value === "object") {
    const record = value as Record<string, unknown>;
    const keys = Object.keys(record).sort();
    const members = keys.map((key) => `${canonicalizeJcs(key)}:${canonicalizeJcs(record[key])}`);
    return `{${members.join(",")}}`;
  }
  throw new TypeError(`JCS: unsupported value type ${typeof value}`);
}

/** The UTF-8 byte encoding of a value's JCS canonical serialization. */
export function jcsUtf8Bytes(value: unknown): Uint8Array {
  return new TextEncoder().encode(canonicalizeJcs(value));
}
