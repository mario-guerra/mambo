/* MAMBO Pipeline Workbench — read-only API client and live stream ownership.
 *
 * Everything here is GET-only against same-origin `/api/` paths. The overview
 * poller runs every 5s and each active transcript tail runs every 2s, both
 * only while the document is visible. Every stage tail owns exactly one
 * `after_seq` cursor and one `AbortController`; subscribers only receive
 * snapshots and never own cursors or controllers.
 */

export const OVERVIEW_POLL_MS = 5000;
export const TRANSCRIPT_POLL_MS = 2000;
export const REQUEST_TIMEOUT_MS = 10000;

/** Normalized API failure: `kind` is http | network | timeout | aborted | parse. */
export class ApiError extends Error {
  constructor(kind, message, details = {}) {
    super(message || kind);
    this.name = 'ApiError';
    this.kind = kind;
    if (details.status !== undefined) this.status = details.status;
  }
}

export function isAborted(error) {
  return Boolean(error && typeof error === 'object' && error.kind === 'aborted');
}

function abortError() {
  return new ApiError('aborted', 'Request aborted');
}

function isAbortLike(error) {
  return Boolean(error && error.name === 'AbortError');
}

function classifyTransport(error, timedOut, controller, timeoutMs) {
  if (timedOut) return new ApiError('timeout', `Request timed out after ${timeoutMs}ms`);
  if ((controller && controller.signal && controller.signal.aborted) || isAbortLike(error)) {
    return abortError();
  }
  const message = error && error.message ? String(error.message) : 'Network request failed';
  return new ApiError('network', message);
}

/**
 * Fetches one read-only JSON endpoint and normalizes every failure mode into
 * an `ApiError` with a stable `kind`. The optional `controller` is owned by
 * the caller (the stream owns its one controller); a 10s timeout aborts it.
 *
 * @param {string} url same-origin `/api/...` path
 * @param {object} [options]
 * @returns {Promise<unknown>}
 */
export async function getJson(url, options = {}) {
  if (typeof url !== 'string' || !url.startsWith('/api/')) {
    throw new ApiError('network', 'GET target must be a same-origin /api/ path');
  }
  const controller = options.controller && typeof options.controller.abort === 'function'
    ? options.controller
    : new AbortController();
  const timeoutMs = Number.isFinite(options.timeoutMs) && options.timeoutMs > 0
    ? options.timeoutMs
    : REQUEST_TIMEOUT_MS;
  const externalSignal = options.signal && typeof options.signal.addEventListener === 'function'
    ? options.signal
    : null;
  const onExternalAbort = () => controller.abort();

  let timedOut = false;
  const timer = setTimeout(() => {
    timedOut = true;
    controller.abort();
  }, timeoutMs);
  if (externalSignal) {
    if (externalSignal.aborted) controller.abort();
    else externalSignal.addEventListener('abort', onExternalAbort, { once: true });
  }

  try {
    let response;
    try {
      response = await fetch(url, { signal: controller.signal });
    } catch (error) {
      throw classifyTransport(error, timedOut, controller, timeoutMs);
    }
    if (!response || typeof response.ok !== 'boolean') {
      throw new ApiError('network', 'No response from dashboard');
    }
    if (!response.ok) {
      throw new ApiError('http', `HTTP ${response.status}`, { status: response.status });
    }
    try {
      const data = await response.json();
      if (controller && controller.signal && controller.signal.aborted) {
        if (timedOut) throw new ApiError('timeout', `Request timed out after ${timeoutMs}ms`);
        throw abortError();
      }
      return data;
    } catch (error) {
      if (timedOut) throw new ApiError('timeout', `Request timed out after ${timeoutMs}ms`);
      if ((controller && controller.signal && controller.signal.aborted) || isAbortLike(error)) {
        throw abortError();
      }
      throw new ApiError('parse', 'Invalid JSON response');
    }
  } finally {
    clearTimeout(timer);
    if (externalSignal) externalSignal.removeEventListener('abort', onExternalAbort);
  }
}

// ---------------------------------------------------------------------------
// Shared environment and subscriber plumbing
// ---------------------------------------------------------------------------

let pausedAll = false;

function isVisible() {
  if (typeof document === 'undefined') return true;
  return document.visibilityState === 'visible';
}

function normalizeHandlers(handlers) {
  if (typeof handlers === 'function') return { onData: handlers };
  if (handlers && typeof handlers === 'object') return handlers;
  return {};
}

function invoke(handler, name, ...args) {
  if (!handler || typeof handler[name] !== 'function') return;
  try {
    handler[name](...args);
  } catch (error) {
    if (typeof console !== 'undefined' && typeof console.error === 'function') {
      console.error(`workbench: ${name} callback failed`, error);
    }
  }
}

// ---------------------------------------------------------------------------
// Overview polling (5s, visibility aware, one in-flight request at a time)
// ---------------------------------------------------------------------------

const overviewPoll = {
  handlers: null,
  timer: null,
  controller: null,
  inFlight: false,
  token: 0,
  lastData: null,
};

function clearOverviewTimer() {
  if (overviewPoll.timer !== null) {
    clearTimeout(overviewPoll.timer);
    overviewPoll.timer = null;
  }
}

function canPollOverview() {
  return Boolean(overviewPoll.handlers) && !pausedAll && isVisible();
}

function abortOverview(notify) {
  clearOverviewTimer();
  overviewPoll.token += 1;
  const controller = overviewPoll.controller;
  const wasInFlight = overviewPoll.inFlight;
  overviewPoll.controller = null;
  overviewPoll.inFlight = false;
  if (controller) controller.abort();
  if (notify && wasInFlight && overviewPoll.handlers) {
    invoke(overviewPoll.handlers, 'onStatus', 'aborted');
  }
}

function scheduleOverview() {
  clearOverviewTimer();
  if (!canPollOverview()) return;
  overviewPoll.timer = setTimeout(() => {
    overviewPoll.timer = null;
    pollOverview();
  }, OVERVIEW_POLL_MS);
}

function pollOverview() {
  if (!canPollOverview() || overviewPoll.inFlight) return;
  clearOverviewTimer();
  const controller = new AbortController();
  const token = ++overviewPoll.token;
  const handlers = overviewPoll.handlers;
  overviewPoll.controller = controller;
  overviewPoll.inFlight = true;

  getJson('/api/overview', { controller, timeoutMs: REQUEST_TIMEOUT_MS })
    .then((data) => {
      if (overviewPoll.token !== token || overviewPoll.handlers !== handlers) return;
      overviewPoll.lastData = data;
      invoke(handlers, 'onData', data);
      invoke(handlers, 'onStatus', 'live');
    })
    .catch((error) => {
      if (overviewPoll.token !== token || overviewPoll.handlers !== handlers) return;
      if (isAborted(error)) {
        invoke(handlers, 'onStatus', 'aborted');
        return;
      }
      invoke(handlers, 'onStatus', 'error');
      invoke(handlers, 'onError', error);
    })
    .finally(() => {
      if (overviewPoll.controller === controller) overviewPoll.controller = null;
      if (overviewPoll.token !== token) return;
      overviewPoll.inFlight = false;
      if (canPollOverview()) scheduleOverview();
    });
}

/**
 * Starts the shared `/api/overview` poller (every 5 seconds while visible).
 * `handlers` may be a function or `{ onData, onError, onStatus }`.
 *
 * @param {Function|object} handlers
 * @returns {Function} the stop function
 */
export function startOverviewPolling(handlers) {
  if (overviewPoll.handlers || overviewPoll.controller || overviewPoll.timer !== null) {
    stopOverviewPolling();
  }
  overviewPoll.handlers = normalizeHandlers(handlers);
  overviewPoll.lastData = null;
  overviewPoll.inFlight = false;
  if (canPollOverview()) pollOverview();
  return stopOverviewPolling;
}

/** Stops the overview poller and aborts any in-flight request as aborted. */
export function stopOverviewPolling() {
  const handlers = overviewPoll.handlers;
  const hadRequest = overviewPoll.controller !== null || overviewPoll.inFlight;
  overviewPoll.handlers = null;
  overviewPoll.lastData = null;
  abortOverview(false);
  if (hadRequest && handlers) invoke(handlers, 'onStatus', 'aborted');
}

// ---------------------------------------------------------------------------
// Per-stage transcript streams: one cursor + one controller per stage id
// ---------------------------------------------------------------------------

const stageStreams = new Map();

function clearStageTimer(stream) {
  if (stream.timer !== null) {
    clearTimeout(stream.timer);
    stream.timer = null;
  }
}

function canPollStream(stream) {
  return Boolean(stream)
    && !stream.stopped
    && !stream.closed
    && stream.following
    && !pausedAll
    && isVisible();
}

function stageTranscriptUrl(stream) {
  const base = `/api/runs/${encodeURIComponent(stream.requestId)}/transcript/${encodeURIComponent(stream.stageId)}.json`;
  if (stream.cursor === null || stream.cursor === undefined) return base;
  return `${base}?after_seq=${encodeURIComponent(String(stream.cursor))}`;
}

function deliver(stream, entry, response, closed) {
  if (!stream.subscribers.has(entry)) return;
  const initial = !entry.received;
  entry.received = true;
  invoke(entry.handler, 'onData', response, { initial, closed: Boolean(closed) });
}

function broadcastData(stream, response, closed) {
  for (const entry of Array.from(stream.subscribers)) deliver(stream, entry, response, closed);
}

function broadcastStatus(stream, status) {
  for (const entry of Array.from(stream.subscribers)) invoke(entry.handler, 'onStatus', status);
}

function broadcastError(stream, error) {
  for (const entry of Array.from(stream.subscribers)) invoke(entry.handler, 'onError', error);
}

function scheduleStageTimer(stream) {
  clearStageTimer(stream);
  if (!canPollStream(stream)) return;
  stream.timer = setTimeout(() => {
    stream.timer = null;
    runStageFetch(stream);
  }, TRANSCRIPT_POLL_MS);
}

function abortStreamRequest(stream, notify) {
  clearStageTimer(stream);
  const controller = stream.controller;
  const wasInFlight = stream.inFlight;
  stream.controller = null;
  stream.inFlight = false;
  stream.token += 1;
  if (controller) controller.abort();
  if (notify && wasInFlight) broadcastStatus(stream, 'aborted');
}

function runStageFetch(stream) {
  if (!canPollStream(stream) || stream.inFlight) return;
  clearStageTimer(stream);
  const controller = new AbortController();
  const token = ++stream.token;
  stream.controller = controller;
  stream.inFlight = true;
  const url = stageTranscriptUrl(stream);

  getJson(url, { controller, timeoutMs: REQUEST_TIMEOUT_MS })
    .then((data) => {
      if (stream.token !== token || stream.stopped) return;
      if (!data || typeof data !== 'object') {
        throw new ApiError('parse', 'Unreadable transcript page');
      }
      stream.lastResponse = data;
      if (data.next_seq !== null && data.next_seq !== undefined && Number.isFinite(Number(data.next_seq))) {
        stream.cursor = Number(data.next_seq);
      }
      const closed = data.stage_closed === true;
      if (closed) {
        stream.closed = true;
        clearStageTimer(stream);
      }
      broadcastData(stream, data, closed);
      broadcastStatus(stream, closed ? 'closed' : 'live');
    })
    .catch((error) => {
      if (stream.token !== token || stream.stopped) return;
      if (isAborted(error)) {
        broadcastStatus(stream, 'aborted');
        return;
      }
      // Keep the last-good snapshot; the caller paints a calm error state.
      broadcastStatus(stream, 'error');
      broadcastError(stream, error);
    })
    .finally(() => {
      if (stream.controller === controller) stream.controller = null;
      if (stream.token !== token) return;
      stream.inFlight = false;
      if (canPollStream(stream)) scheduleStageTimer(stream);
    });
}

function teardownStream(stream) {
  if (!stream || stream.stopped) return;
  stream.stopped = true;
  stageStreams.delete(stream.stageId);
  clearStageTimer(stream);
  const controller = stream.controller;
  const wasInFlight = stream.inFlight;
  stream.controller = null;
  stream.inFlight = false;
  stream.token += 1;
  if (controller) controller.abort();
  if (wasInFlight) broadcastStatus(stream, 'aborted');
  stream.subscribers.clear();
}

function removeSubscriber(stream, entry) {
  if (!stream || stream.stopped) return;
  stream.subscribers.delete(entry);
  if (stream.subscribers.size === 0) teardownStream(stream);
}

/**
 * Subscribes to the shared stream for one stage. The stream starts with no
 * cursor (newest snapshot) and thereafter polls `?after_seq=<cursor>` every
 * 2 seconds while the stage is open and the document is visible.
 *
 * @param {string} stageId
 * @param {string} requestId
 * @param {Function|object} handlers `{ onData, onError, onStatus }`
 * @returns {Function} unsubscribe callback for this subscriber
 */
export function subscribeStage(stageId, requestId, handlers) {
  if (typeof stageId !== 'string' || stageId === '') {
    throw new TypeError('stageId must be a non-empty string');
  }
  if (typeof requestId !== 'string' || requestId === '') {
    throw new TypeError('requestId must be a non-empty string');
  }
  let stream = stageStreams.get(stageId);
  if (stream && stream.requestId !== requestId) {
    teardownStream(stream);
    stream = undefined;
  }
  if (!stream) {
    stream = {
      stageId,
      requestId,
      cursor: null,
      controller: null,
      timer: null,
      inFlight: false,
      following: true,
      closed: false,
      stopped: false,
      token: 0,
      subscribers: new Set(),
      lastResponse: null,
    };
    stageStreams.set(stageId, stream);
  }
  const entry = { handler: normalizeHandlers(handlers), received: false };
  stream.subscribers.add(entry);
  if (stream.lastResponse) {
    deliver(stream, entry, stream.lastResponse, stream.closed);
  } else if (canPollStream(stream)) {
    runStageFetch(stream);
  }
  return () => removeSubscriber(stream, entry);
}

/**
 * Pauses or resumes tail following for one stage without losing its cursor.
 *
 * @param {string} stageId
 * @param {boolean} following
 */
export function setFollowing(stageId, following) {
  const stream = stageStreams.get(stageId);
  if (!stream) return;
  const next = Boolean(following);
  if (stream.following === next) return;
  stream.following = next;
  if (!next) {
    abortStreamRequest(stream, true);
    broadcastStatus(stream, 'paused');
    return;
  }
  if (stream.closed) return;
  broadcastStatus(stream, 'following');
  if (canPollStream(stream)) runStageFetch(stream);
}

/**
 * Detaches a subscriber (or every subscriber when omitted). When no
 * subscribers remain the stage stream is torn down and its timer/controller
 * are aborted as `aborted`.
 *
 * @param {string} stageId
 * @param {object} [subscriber]
 */
export function unsubscribeStage(stageId, subscriber) {
  const stream = stageStreams.get(stageId);
  if (!stream) return;
  if (subscriber) {
    if (subscriber.handler) {
      removeSubscriber(stream, subscriber);
      return;
    }
    for (const entry of Array.from(stream.subscribers)) {
      if (entry.handler === subscriber || entry.handler.onData === subscriber) {
        stream.subscribers.delete(entry);
      }
    }
    if (stream.subscribers.size === 0) teardownStream(stream);
    return;
  }
  teardownStream(stream);
}

/** Permanently stops polling for one stage, keeping its last snapshot. */
export function stopStage(stageId) {
  const stream = stageStreams.get(stageId);
  if (!stream) return;
  stream.closed = true;
  abortStreamRequest(stream, true);
  clearStageTimer(stream);
}

/**
 * Pauses every overview and transcript stream (document hidden or explicit
 * pause). In-flight requests are aborted and reported as `aborted`.
 */
export function pauseAll() {
  pausedAll = true;
  abortOverview(true);
  for (const stream of stageStreams.values()) {
    abortStreamRequest(stream, true);
  }
}

/**
 * Resumes polling after a pause, but only while the document is visible.
 * A closed stage stays stopped because `canPollStream` excludes it.
 */
export function resumeAll() {
  pausedAll = false;
  if (!isVisible()) return;
  if (overviewPoll.handlers && !overviewPoll.inFlight) pollOverview();
  for (const stream of stageStreams.values()) {
    if (canPollStream(stream) && !stream.inFlight) runStageFetch(stream);
  }
}

if (typeof document !== 'undefined' && typeof document.addEventListener === 'function') {
  document.addEventListener('visibilitychange', () => {
    if (isVisible()) resumeAll();
    else pauseAll();
  });
}
