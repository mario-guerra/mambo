import { config } from "./config";
import type { FrameMetadata, TranscriptTurn } from "./schemas";

/** Server-side bounded-evidence helpers shared by the evidence and evaluate routes. */

export type FrameAcceptance =
  | { accepted: true; bytes: number }
  | { accepted: false; reason: "source" | "cap" | "image" | "budget" };

const STRICT_BASE64_RE = /^[A-Za-z0-9+/]*={0,2}$/;
const JPEG_SOI_0 = 0xff;
const JPEG_SOI_1 = 0xd8;
const JPEG_EOI_0 = 0xff;
const JPEG_EOI_1 = 0xd9;

/**
 * Strictly decodes a base64 string: rejects non-alphabet characters,
 * incorrect padding length, and any input `Buffer.from` would otherwise
 * silently truncate or mangle (Node's base64 decoder is lenient by
 * default, so a round-trip re-encode is required to confirm the input was
 * exact canonical base64).
 */
export function decodeStrictBase64(value: string): Buffer | null {
  if (value.length === 0 || value.length % 4 !== 0 || !STRICT_BASE64_RE.test(value)) return null;
  const buf = Buffer.from(value, "base64");
  if (buf.toString("base64").replace(/=+$/, "") !== value.replace(/=+$/, "")) return null;
  return buf;
}

/** Verifies the decoded bytes begin with a JPEG SOI marker and end with an EOI marker. */
export function isWellFormedJpeg(buf: Buffer): boolean {
  return (
    buf.length >= 4 &&
    buf[0] === JPEG_SOI_0 &&
    buf[1] === JPEG_SOI_1 &&
    buf[buf.length - 2] === JPEG_EOI_0 &&
    buf[buf.length - 1] === JPEG_EOI_1
  );
}

/**
 * Validates a submitted frame before it is ever finalized as server-owned
 * evidence: the source, per-source fresh-frame cap, and the actual decoded
 * JPEG payload (strict base64 decode plus SOI/EOI marker verification, not
 * merely a prefix string and an estimated byte length) are all checked, so
 * a malformed or non-JPEG string can never be finalized as evidence.
 */
export function acceptFrame(frame: FrameMetadata, usedBytes: number, countForSource: number): FrameAcceptance {
  if (frame.source !== "camera" && frame.source !== "screen") return { accepted: false, reason: "source" };
  if (countForSource >= config.freshFrameCap) return { accepted: false, reason: "cap" };
  const decoded = decodeStrictBase64(frame.jpegBase64);
  if (
    !decoded ||
    !isWellFormedJpeg(decoded) ||
    decoded.length > config.maxEncodedFrameBytes ||
    frame.width > config.imageMaxWidth ||
    frame.height > config.imageMaxHeight
  ) {
    return { accepted: false, reason: "image" };
  }
  if (usedBytes + decoded.length > config.maxEvaluationRequestBytes) return { accepted: false, reason: "budget" };
  return { accepted: true, bytes: decoded.length };
}

export function utf8ByteLength(text: string): number {
  return Buffer.byteLength(text, "utf8");
}

/**
 * Deterministically truncates transcript text to at most `maxBytes` UTF-8
 * bytes, cutting only on a Unicode code-point boundary. Never splits a
 * surrogate pair / multi-byte code point.
 */
export function truncateToUtf8ByteBudget(text: string, maxBytes: number): string {
  if (utf8ByteLength(text) <= maxBytes) return text;
  let bytes = 0;
  let result = "";
  for (const codePoint of text) {
    const pointBytes = Buffer.byteLength(codePoint, "utf8");
    if (bytes + pointBytes > maxBytes) break;
    bytes += pointBytes;
    result += codePoint;
  }
  return result;
}

export type TranscriptBoundingResult =
  | { ok: true; turns: TranscriptTurn[]; bytes: number }
  | { ok: false; reason: "oversized" };

/**
 * Deterministically bounds an ordered transcript to the evaluation transcript
 * byte cap (6000 UTF-8 bytes), truncating the earliest turns' text on a
 * Unicode code-point boundary while keeping full turn/citation integrity for
 * the turns that remain. Guarantees no aggregate transcript text exceeding
 * the cap reaches the evaluation-provider seam.
 */
export function boundTranscriptForEvaluation(
  turns: TranscriptTurn[],
  maxBytes: number = config.evaluationTranscriptByteCap,
): TranscriptBoundingResult {
  let budget = maxBytes;
  const bounded: TranscriptTurn[] = [];
  let bytes = 0;
  for (const turn of turns) {
    const turnBytes = utf8ByteLength(turn.text);
    if (turnBytes <= budget) {
      bounded.push(turn);
      budget -= turnBytes;
      bytes += turnBytes;
      continue;
    }
    if (budget <= 0) break;
    const truncatedText = truncateToUtf8ByteBudget(turn.text, budget);
    if (truncatedText.length > 0) {
      bounded.push({ ...turn, text: truncatedText });
      const truncatedBytes = utf8ByteLength(truncatedText);
      bytes += truncatedBytes;
      budget -= truncatedBytes;
    }
    break;
  }
  if (bytes > maxBytes) return { ok: false, reason: "oversized" };
  return { ok: true, turns: bounded, bytes };
}
