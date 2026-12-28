/**
 * Rehearsal v5 — bounded JSON request body reader (MAMBO-57569-03-F4).
 *
 * Control request bodies are bounded at 2 MiB and relay envelopes at 4 MiB.
 * The reader enforces the bound while streaming so an oversized body is
 * cancelled and rejected before JSON parsing, validation, or any state
 * mutation. Any unreadable, non-UTF-8, empty, or non-JSON body fails closed
 * with the same `malformed_request` outcome.
 */

/** Maximum bytes for `POST /api/sessions` and `.../commands` control bodies. */
export const MAX_CONTROL_BODY_BYTES = 2 * 1024 * 1024;

/** Maximum bytes for `POST /api/sessions/{id}/relay` envelopes. */
export const MAX_RELAY_BODY_BYTES = 4 * 1024 * 1024;

export type JsonBodyResult =
  | { readonly ok: true; readonly value: unknown }
  | { readonly ok: false };

function isPlainRecordValue(value: unknown): value is Record<string, unknown> {
  if (typeof value !== "object" || value === null || Array.isArray(value)) {
    return false;
  }
  const prototype = Object.getPrototypeOf(value);
  return prototype === Object.prototype || prototype === null;
}

/** True only for a non-array plain JSON object. */
export function isPlainObject(value: unknown): value is Record<string, unknown> {
  return isPlainRecordValue(value);
}

function declaredContentLength(request: Request): number | null {
  try {
    const raw = request.headers.get("content-length");
    if (raw === null) {
      return null;
    }
    const trimmed = raw.trim();
    if (!/^\d+$/.test(trimmed)) {
      return null;
    }
    const value = Number(trimmed);
    return Number.isSafeInteger(value) ? value : null;
  } catch {
    return null;
  }
}

async function cancelQuietly(
  reader: ReadableStreamDefaultReader<Uint8Array>,
): Promise<void> {
  try {
    await reader.cancel();
  } catch {
    // The body is already being discarded; cancellation errors are ignored.
  }
}

async function readBoundedText(
  request: Request,
  maxBytes: number,
): Promise<string | null> {
  const declared = declaredContentLength(request);
  if (declared !== null && declared > maxBytes) {
    return null;
  }

  let body: ReadableStream<Uint8Array> | null = null;
  try {
    body = request.body;
  } catch {
    body = null;
  }

  if (body !== null && typeof body.getReader === "function") {
    const reader = body.getReader();
    const chunks: Uint8Array[] = [];
    let total = 0;
    try {
      for (;;) {
        const { done, value } = await reader.read();
        if (done) {
          break;
        }
        if (!(value instanceof Uint8Array)) {
          await cancelQuietly(reader);
          return null;
        }
        total += value.byteLength;
        if (total > maxBytes) {
          await cancelQuietly(reader);
          return null;
        }
        chunks.push(value);
      }
    } catch {
      await cancelQuietly(reader);
      return null;
    }

    const combined = new Uint8Array(total);
    let offset = 0;
    for (const chunk of chunks) {
      combined.set(chunk, offset);
      offset += chunk.byteLength;
    }
    try {
      return new TextDecoder("utf-8", { fatal: true }).decode(combined);
    } catch {
      return null;
    }
  }

  if (typeof request.text === "function") {
    try {
      const text = await request.text();
      if (new TextEncoder().encode(text).byteLength > maxBytes) {
        return null;
      }
      return text;
    } catch {
      return null;
    }
  }

  return null;
}

/**
 * Reads and parses one bounded JSON request body. Oversized, unreadable,
 * empty, invalid-UTF-8, or non-JSON bodies return `{ ok: false }` without
 * mutating any server state.
 */
export async function readJsonBody(
  request: Request,
  maxBytes: number,
): Promise<JsonBodyResult> {
  const text = await readBoundedText(request, maxBytes);
  if (text === null || text.trim().length === 0) {
    return { ok: false };
  }
  try {
    return { ok: true, value: JSON.parse(text) as unknown };
  } catch {
    return { ok: false };
  }
}
