/* MAMBO Pipeline Workbench — pure formatting helpers.
 *
 * Zero-build browser ES module: every helper is side-effect free and safe to
 * call with untrusted API data. Inline backtick spans become real code
 * elements built with text-safe DOM APIs; no markup string is ever assigned.
 */

/** Placeholder shown when a duration is unknown (never a fake 0s). */
const DURATION_FALLBACK = '—';
const BACKTICK = '\x60';

/**
 * Appends text to parent, turning paired backtick spans into code elements.
 * Text is always assigned through textContent or text nodes. An unpaired
 * backtick stays literal, matching the server-side renderer.
 *
 * @param {Node} parent
 * @param {unknown} text
 * @returns {Node} the parent, for chaining
 */
export function appendInlineCode(parent, text) {
  const doc = (parent && parent.ownerDocument) || document;
  const source = text === null || text === undefined ? '' : String(text);
  const segments = source.split(BACKTICK);
  const allPaired = segments.length % 2 === 1;
  segments.forEach((segment, index) => {
    const inside = index % 2 === 1;
    if (inside && (allPaired || index + 1 < segments.length)) {
      const code = doc.createElement('code');
      code.textContent = segment;
      parent.appendChild(code);
      return;
    }
    if (inside) parent.appendChild(doc.createTextNode(BACKTICK));
    if (segment !== '') parent.appendChild(doc.createTextNode(segment));
  });
  return parent;
}

/**
 * Formats a duration in seconds (or an already formatted duration string).
 * Unknown, zero, or negative durations render as an em dash so the UI never
 * invents a 0s reading for a historical stage.
 *
 * @param {unknown} value seconds as a number, or a server-formatted string
 * @returns {string}
 */
export function formatDuration(value) {
  if (value === null || value === undefined) return DURATION_FALLBACK;
  if (typeof value === 'number') {
    if (!Number.isFinite(value)) return DURATION_FALLBACK;
    const seconds = Math.trunc(value);
    if (seconds <= 0) return DURATION_FALLBACK;
    if (seconds < 60) return `${seconds}s`;
    if (seconds < 3600) {
      return `${Math.floor(seconds / 60)}m ${String(seconds % 60).padStart(2, '0')}s`;
    }
    return `${Math.floor(seconds / 3600)}h ${String(Math.floor((seconds % 3600) / 60)).padStart(2, '0')}m`;
  }
  if (typeof value === 'string') {
    const trimmed = value.trim();
    if (trimmed === '' || trimmed === DURATION_FALLBACK || trimmed === '0s') {
      return DURATION_FALLBACK;
    }
    return trimmed;
  }
  return DURATION_FALLBACK;
}

/**
 * Pluralizes an LLM call count: 0 calls, 1 call, N calls.
 *
 * @param {unknown} count
 * @returns {string}
 */
export function formatCallCount(count) {
  const numeric = Number(count);
  if (!Number.isFinite(numeric) || numeric < 0) return '0 calls';
  const whole = Math.trunc(numeric);
  return whole === 1 ? '1 call' : `${whole} calls`;
}

/**
 * Formats a USD amount with two decimals.
 *
 * @param {unknown} value
 * @returns {string}
 */
export function formatUsd(value) {
  const numeric = Number(value);
  if (!Number.isFinite(numeric)) return '$0.00';
  return `$${numeric.toFixed(2)}`;
}

function transcriptLines(input) {
  if (Array.isArray(input)) return input;
  if (input && Array.isArray(input.lines)) return input.lines;
  return [];
}

function transcriptChunks(input) {
  if (Array.isArray(input)) {
    const looksLikeChunks = input.some(
      (item) => item && typeof item === 'object' && Object.prototype.hasOwnProperty.call(item, 'content')
    );
    return looksLikeChunks ? input : [];
  }
  if (input && Array.isArray(input.chunks)) return input.chunks;
  return [];
}

/**
 * Renders the classified display lines of a transcript page as plain text,
 * one line per entry.
 *
 * @param {unknown} input a transcript tail page or a lines array
 * @returns {string}
 */
export function toCleanText(input) {
  return transcriptLines(input)
    .map((line) => {
      if (line === null || line === undefined) return '';
      if (typeof line === 'string') return line;
      return typeof line.text === 'string' ? line.text : String(line.text ?? '');
    })
    .join('\n');
}

function appendRawLines(content, out) {
  if (typeof content !== 'string' || content === '') return;
  for (const line of content.split(/\r?\n/)) {
    if (line.trim() !== '') out.push(line);
  }
}

/**
 * Renders a transcript page as raw JSON Lines: each stored chunk's original
 * content on its own line. When only classified lines are present, each line
 * is serialized as one JSON object.
 *
 * @param {unknown} input a transcript tail page or a chunks array
 * @returns {string}
 */
export function toJsonl(input) {
  const chunks = transcriptChunks(input);
  if (chunks.length === 0) {
    return transcriptLines(input)
      .map((line) => {
        const entry = line && typeof line === 'object' ? line : { text: String(line ?? '') };
        return JSON.stringify({
          seq: entry.seq === undefined ? null : entry.seq,
          kind: typeof entry.kind === 'string' ? entry.kind : 'text',
          text: typeof entry.text === 'string' ? entry.text : String(entry.text ?? ''),
        });
      })
      .join('\n');
  }
  const out = [];
  for (const chunk of chunks) {
    if (typeof chunk === 'string') {
      appendRawLines(chunk, out);
    } else if (chunk && typeof chunk === 'object') {
      if (typeof chunk.content === 'string') appendRawLines(chunk.content, out);
      else if (typeof chunk.text === 'string') appendRawLines(chunk.text, out);
      else out.push(JSON.stringify(chunk));
    }
  }
  return out.join('\n');
}
