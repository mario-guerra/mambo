/* MAMBO Pipeline Workbench — live containers surface.
 *
 * Renders the active-container grid from the overview projection. Each card
 * subscribes through the app's stream coordinator, which owns the single
 * shared per-stage stream from api.js; the stream's `?after_seq=N` cursor
 * yields delta pages that are appended to the DOM node by node, never
 * re-rendered. Every API string reaches the document through textContent.
 */

import {
  dom,
  buildTicketIdentity,
  buildTicketRow,
  buildGlobalToggles,
  buildExpandButton,
  buildIdleState,
  buildErrorState,
} from './components.js';
import { formatCallCount, formatDuration, formatUsd, toJsonl } from './format.js';

export const PRESERVED_SUMMARY_NOTICE =
  'No detailed transcript stored (pruned or not captured) — permanent summary preserved';

/**
 * Column template for the active grid: two columns for two or more live
 * containers, one column for exactly one, and null for the calm idle state.
 *
 * @param {unknown} activeCount
 * @returns {string|null}
 */
export function gridColumnTemplate(activeCount) {
  const count = Number(activeCount);
  if (!Number.isFinite(count) || count <= 0) return null;
  return count === 1 ? 'minmax(0, 1fr)' : 'repeat(2, minmax(0, 1fr))';
}

/**
 * Whether a classified transcript line is newer than the last rendered
 * cursor. The shared stream pages with `seq > after_seq`, so a line is
 * appended only once even when a snapshot is replayed to a new subscriber.
 *
 * @param {number|null} previousSeq
 * @param {unknown} line
 * @returns {boolean}
 */
export function isNewTranscriptLine(previousSeq, line) {
  if (!line || typeof line !== 'object') return false;
  const seq = Number(line.seq);
  if (!Number.isFinite(seq)) return false;
  if (previousSeq === null || previousSeq === undefined) return true;
  return seq > previousSeq;
}

function lineText(line) {
  if (line === null || line === undefined) return '';
  if (typeof line === 'string') return line;
  return typeof line.text === 'string' ? line.text : String(line.text ?? '');
}

function summaryFromOverview(overview) {
  const map = new Map();
  const remember = (key, value) => {
    if (typeof key !== 'string' || key === '') return;
    if (typeof value !== 'string' || value.trim() === '') return;
    if (!map.has(key)) map.set(key, value);
  };
  const record = (entry) => {
    if (!entry || typeof entry !== 'object') return;
    remember(entry.request_id, entry.ticket_summary);
    remember(entry.program_id, entry.ticket_summary);
    remember(entry.ticket_name, entry.ticket_summary);
  };
  for (const entry of Array.isArray(overview?.runs) ? overview.runs : []) record(entry);
  for (const entry of Array.isArray(overview?.programs) ? overview.programs : []) record(entry);
  for (const entry of Array.isArray(overview?.standalone) ? overview.standalone : []) record(entry);
  return map;
}

function toneForRun(status) {
  switch (String(status || '').toLowerCase()) {
    case 'completed':
    case 'merged':
    case 'done':
    case 'pass':
      return 'done';
    case 'active':
    case 'running':
    case 'planning':
    case 'in-flight':
      return 'active';
    case 'needs-move':
    case 'paused':
    case 'attention':
      return 'attention';
    case 'failed':
    case 'escalated':
    case 'blocked':
    case 'abandoned':
    case 'rejected':
      return 'danger';
    default:
      return 'muted';
  }
}

/**
 * Creates the live containers surface bound to `mount`.
 *
 * @param {object} options
 * @returns {{update: Function, destroy: Function, setMode: Function, setFollowing: Function, state: object}}
 */
export function createContainersSurface(options = {}) {
  const { mount, coordinator, openLogReader, navigate } = options;

  const state = {
    mode: 'clean',
    following: true,
    cards: new Map(),
    overview: null,
    summaryMap: new Map(),
    destroyed: false,
  };

  const root = dom('section', 'containers-view');
  const header = dom('div', 'section-head');
  const heading = dom('h2', 'section-title', 'Live Containers');
  const countLabel = dom('span', 'section-subtitle mono');
  header.appendChild(heading);
  header.appendChild(countLabel);
  const controlsMount = dom('div', 'containers-controls');
  header.appendChild(controlsMount);
  root.appendChild(header);

  const grid = dom('div', 'containers-grid');
  grid.style.display = 'none';
  root.appendChild(grid);

  const idleMount = dom('div', 'containers-idle');
  root.appendChild(idleMount);

  const recentSection = dom('section', 'containers-recent');
  root.appendChild(recentSection);

  if (mount) {
    mount.textContent = '';
    mount.appendChild(root);
  }

  function rebuildControls() {
    controlsMount.textContent = '';
    controlsMount.appendChild(
      buildGlobalToggles({
        mode: state.mode,
        following: state.following,
        onModeChange: (value) => setMode(value),
        onFollowingChange: (value) => setFollowing(value),
      })
    );
  }
  rebuildControls();

  function summaryFor(item) {
    if (!item || typeof item !== 'object') return '';
    return (
      state.summaryMap.get(item.request_id) ||
      state.summaryMap.get(item.parent_request_id) ||
      state.summaryMap.get(item.ticket_name) ||
      item.ticket_summary ||
      ''
    );
  }

  function setMode(mode) {
    const next = mode === 'raw' ? 'raw' : 'clean';
    if (state.mode === next) return;
    state.mode = next;
    rebuildControls();
    for (const card of state.cards.values()) rebuildCardBody(card);
  }

  function setFollowing(following) {
    const next = Boolean(following);
    if (state.following === next) return;
    const wasFollowing = state.following;
    state.following = next;
    rebuildControls();
    for (const card of state.cards.values()) {
      if (card.ownerId && coordinator) coordinator.setOwnerFollowing(card.ownerId, next);
    }
    if (!wasFollowing && next) {
      for (const card of state.cards.values()) rebuildCardBody(card);
    }
  }

  function displayLines(card) {
    if (state.mode === 'raw') {
      if (card.rawLines.length > 0) return card.rawLines.slice();
      const raw = card.lines.length > 0 ? toJsonl(card.lines) : '';
      return raw === '' ? [] : raw.split('\n');
    }
    return card.lines.map(lineText);
  }

  function renderNotice(card, message) {
    card.refs.log.textContent = '';
    card.bodyState = 'notice';
    card.noticeEl = dom('div', 'empty-state', message);
    card.refs.log.appendChild(card.noticeEl);
  }

  function renderPlaceholder(card) {
    card.refs.log.textContent = '';
    card.bodyState = 'placeholder';
    card.noticeEl = null;
    card.refs.log.appendChild(dom('div', 'empty-state', 'Waiting for transcript lines…'));
  }

  function appendLineNodes(card, lines) {
    const log = card.refs.log;
    for (const text of lines) {
      log.appendChild(dom('div', 'log-line', text));
    }
  }

  function rebuildCardBody(card) {
    const lines = displayLines(card);
    if (lines.length === 0) {
      if (card.closed) renderNotice(card, PRESERVED_SUMMARY_NOTICE);
      else renderPlaceholder(card);
      return;
    }
    card.refs.log.textContent = '';
    card.bodyState = 'lines';
    card.noticeEl = null;
    appendLineNodes(card, lines);
  }

  function updateCardHeader(card) {
    const item = card.item || {};
    const identity = card.refs.identity;
    identity.textContent = '';
    identity.appendChild(
      buildTicketIdentity(item.ticket_name || item.request_id || 'run', summaryFor(item))
    );
    const slice =
      item.slice_index && item.slice_total ? `Slice ${item.slice_index}/${item.slice_total} · ` : '';
    const stageName = item.stage_name || 'stage';
    card.refs.stageLabel.textContent = `${slice}${stageName}`;
    if (item.attempt && item.attempt > 1) {
      card.refs.stageLabel.textContent += ` · attempt ${item.attempt}`;
    }
    card.refs.containerName.textContent = item.container_name || '—';
    card.refs.containerName.title = item.proxy_container_name
      ? `Proxy: ${item.proxy_container_name}`
      : '';
    card.refs.elapsed.textContent = formatDuration(item.duration);
    card.refs.cursor.textContent = `seq ${card.lastLineSeq === null ? '—' : card.lastLineSeq}`;
    card.refs.spend.textContent = formatUsd(item.cost_usd);
    card.refs.calls.textContent = formatCallCount(item.calls);
    card.refs.activity.textContent = item.latest_activity
      ? `Latest activity: ${item.latest_activity}`
      : '';
    card.refs.chunkCount.textContent = `${card.totalChunks} chunk${card.totalChunks === 1 ? '' : 's'}`;
    card.refs.retention.textContent = card.closed ? 'closed · preserved' : 'live';
  }

  function createCard(item) {
    const key = item.stage_id || `${item.request_id}:${item.stage_name || ''}`;
    const card = {
      key,
      item,
      ownerId: `containers:${key}`,
      lines: [],
      rawLines: [],
      lastLineSeq: null,
      lastChunkSeq: null,
      totalChunks: 0,
      closed: false,
      ownerReleased: false,
      bodyState: 'placeholder',
      noticeEl: null,
      refs: {},
    };

    const article = dom('article', 'container-card');
    article.dataset.stageKey = key;
    card.element = article;

    const head = dom('div', 'container-card-head');
    head.style.display = 'flex';
    head.style.alignItems = 'center';
    head.style.gap = '8px';
    head.style.flexWrap = 'wrap';
    const liveDot = dom('span', 'pill-dot');
    liveDot.setAttribute('aria-hidden', 'true');
    head.appendChild(liveDot);
    const identity = dom('div', 'container-identity');
    head.appendChild(identity);
    const stageLabel = dom('span', 'container-stage mono');
    head.appendChild(stageLabel);
    const expand = buildExpandButton({
      onClick: () => {
        if (typeof openLogReader !== 'function') return;
        openLogReader({
          requestId: card.item.request_id,
          stageId: card.item.stage_id,
          stageName: card.item.stage_name || 'stage',
          ticketName: card.item.ticket_name || card.item.request_id,
          summary: summaryFor(card.item),
          containerName: card.item.container_name || '',
          proxyContainerName: card.item.proxy_container_name || '',
          runtime: card.item.runtime || '',
        });
      },
    });
    head.appendChild(expand);
    const ticketLink = dom('a', 'ghost-btn container-ticket-link', 'Ticket →');
    ticketLink.href = `#/tickets/${encodeURIComponent(card.item.request_id || '')}`;
    if (typeof navigate === 'function') {
      ticketLink.addEventListener('click', (event) => {
        event.preventDefault();
        navigate(`#/tickets/${encodeURIComponent(card.item.request_id || '')}`);
      });
    }
    head.appendChild(ticketLink);
    article.appendChild(head);
    card.refs.identity = identity;
    card.refs.stageLabel = stageLabel;

    const sub = dom('div', 'container-card-sub mono');
    sub.style.display = 'flex';
    sub.style.flexWrap = 'wrap';
    sub.style.gap = '10px';
    sub.style.fontSize = '11.5px';
    sub.style.color = 'var(--ink-muted)';
    const containerName = dom('span', 'container-name');
    const elapsed = dom('span', 'container-elapsed');
    const cursor = dom('span', 'container-cursor');
    const spend = dom('span', 'container-spend');
    const calls = dom('span', 'container-calls');
    sub.appendChild(containerName);
    sub.appendChild(elapsed);
    sub.appendChild(cursor);
    sub.appendChild(spend);
    sub.appendChild(calls);
    article.appendChild(sub);
    card.refs.containerName = containerName;
    card.refs.elapsed = elapsed;
    card.refs.cursor = cursor;
    card.refs.spend = spend;
    card.refs.calls = calls;

    const activity = dom('div', 'container-activity mono');
    activity.style.fontSize = '11.5px';
    activity.style.color = 'var(--ink-dim)';
    article.appendChild(activity);
    card.refs.activity = activity;

    const log = dom('div', 'container-log');
    log.style.height = '360px';
    log.style.overflow = 'auto';
    log.style.overscrollBehavior = 'contain';
    log.style.background = 'var(--term-bg)';
    log.style.fontFamily = 'var(--font-mono)';
    log.style.fontVariantNumeric = 'tabular-nums';
    log.style.fontSize = '12.5px';
    log.style.lineHeight = '1.55';
    log.style.padding = '10px 12px';
    log.style.whiteSpace = 'pre-wrap';
    log.style.borderTop = '1px solid var(--border)';
    log.style.borderBottom = '1px solid var(--border)';
    article.appendChild(log);
    card.refs.log = log;

    const foot = dom('div', 'container-card-foot mono');
    foot.style.display = 'flex';
    foot.style.gap = '10px';
    foot.style.fontSize = '11px';
    foot.style.color = 'var(--ink-dim)';
    const chunkCount = dom('span', 'container-chunk-count');
    const cap = dom('span', 'container-cap', '8 MiB cap');
    const retention = dom('span', 'container-retention');
    foot.appendChild(chunkCount);
    foot.appendChild(cap);
    foot.appendChild(retention);
    article.appendChild(foot);
    card.refs.chunkCount = chunkCount;
    card.refs.retention = retention;

    updateCardHeader(card);
    renderPlaceholder(card);
    return card;
  }

  function updateCardStatus(card, status) {
    if (card.closed) return;
    if (status === 'live' || status === 'following') card.refs.retention.textContent = 'live';
    else if (status === 'paused') card.refs.retention.textContent = 'paused';
    else if (status === 'closed') card.refs.retention.textContent = 'closed · preserved';
    else if (status === 'error') card.refs.retention.textContent = 'reconnecting';
  }

  function appendPage(card, response) {
    if (!response || typeof response !== 'object' || state.destroyed) return;
    if (response.container_name) card.item.container_name = response.container_name;
    if (response.proxy_container_name) card.item.proxy_container_name = response.proxy_container_name;
    const incomingLines = Array.isArray(response.lines)
      ? response.lines
          .filter((line) => line && typeof line === 'object')
          .slice()
          .sort((left, right) => Number(left.seq) - Number(right.seq))
      : [];
    const newLines = [];
    for (const line of incomingLines) {
      if (isNewTranscriptLine(card.lastLineSeq, line)) {
        newLines.push(line);
        const seq = Number(line.seq);
        if (card.lastLineSeq === null || seq > card.lastLineSeq) card.lastLineSeq = seq;
      }
    }
    const incomingChunks = Array.isArray(response.chunks)
      ? response.chunks.slice().sort((left, right) => Number(left.seq) - Number(right.seq))
      : [];
    const newChunks = [];
    for (const chunk of incomingChunks) {
      if (!chunk || typeof chunk !== 'object') continue;
      const seq = Number(chunk.seq);
      if (Number.isFinite(seq) && card.lastChunkSeq !== null && seq <= card.lastChunkSeq) continue;
      if (Number.isFinite(seq)) {
        card.lastChunkSeq = card.lastChunkSeq === null ? seq : Math.max(card.lastChunkSeq, seq);
      }
      newChunks.push(chunk);
    }
    let newRaw = [];
    if (newChunks.length > 0) {
      newRaw = toJsonl({ chunks: newChunks }).split('\n').filter((line) => line !== '');
    } else if (newLines.length > 0) {
      newRaw = toJsonl(newLines).split('\n').filter((line) => line !== '');
    }
    card.lines.push(...newLines);
    card.rawLines.push(...newRaw);
    const total = Number(response.total_chunks);
    card.totalChunks = Number.isFinite(total) ? total : card.lines.length;
    const closed = response.stage_closed === true;
    if (closed) card.closed = true;

    const log = card.refs.log;
    if (state.following) {
      const atBottom = log.scrollHeight - log.scrollTop - log.clientHeight < 24;
      const display = state.mode === 'raw' ? newRaw : newLines.map(lineText);
      if (display.length > 0) {
        if (card.bodyState !== 'lines') {
          log.textContent = '';
          card.bodyState = 'lines';
          card.noticeEl = null;
        }
        appendLineNodes(card, display);
      }
      if (card.bodyState !== 'lines' && card.lines.length === 0 && card.rawLines.length === 0) {
        if (card.closed) renderNotice(card, PRESERVED_SUMMARY_NOTICE);
        else if (card.bodyState !== 'placeholder') renderPlaceholder(card);
      }
      if (atBottom) log.scrollTop = log.scrollHeight;
    }
    updateCardHeader(card);
    if (card.closed && !card.ownerReleased && coordinator) {
      card.ownerReleased = true;
      coordinator.release(card.ownerId);
    }
  }

  function showCardError(card, error) {
    const node = buildErrorState(error);
    if (!node) return;
    if (card.lines.length === 0 && card.rawLines.length === 0) {
      card.refs.log.textContent = '';
      card.bodyState = 'notice';
      card.noticeEl = node;
      card.refs.log.appendChild(node);
    }
    card.refs.retention.textContent = 'reconnecting';
  }

  function layoutGrid() {
    const count = state.cards.size;
    countLabel.textContent = `${count} active`;
    if (count === 0) {
      grid.style.display = 'none';
      idleMount.textContent = '';
      idleMount.appendChild(buildIdleState('No active containers right now'));
      return;
    }
    grid.style.display = 'grid';
    grid.style.gridTemplateColumns = gridColumnTemplate(count);
    grid.style.gap = '16px';
    grid.style.alignItems = 'start';
    idleMount.textContent = '';
  }

  function renderRecent() {
    recentSection.textContent = '';
    const overview = state.overview || {};
    const running = Array.isArray(overview.running_now) ? overview.running_now : [];
    const runningIds = new Set(running.map((item) => item.request_id));
    const runs = Array.isArray(overview.runs) ? overview.runs : [];
    const recent = runs.filter((run) => run && !runningIds.has(run.request_id)).slice(0, 6);
    if (recent.length === 0) return;
    const title = dom('h2', 'section-title', 'Recent transcripts');
    recentSection.appendChild(title);
    const list = dom('div', 'recent-transcript-list');
    for (const run of recent) {
      const row = buildTicketRow({
        ticketId: run.program_id || run.request_id || run.ticket_name,
        ticketSummary: run.ticket_summary,
        statusLabel: run.status_label || run.status,
        statusTone: toneForRun(run.status),
        metaLabel: formatUsd(run.spent_usd),
        onSelect: () => {
          if (typeof navigate !== 'function') return;
          if (run.program_id) navigate(`#/programs/${encodeURIComponent(run.program_id)}`);
          else navigate(`#/tickets/${encodeURIComponent(run.request_id)}`);
        },
      });
      list.appendChild(row);
    }
    recentSection.appendChild(list);
  }

  function update(overview) {
    if (state.destroyed) return;
    state.overview = overview && typeof overview === 'object' ? overview : {};
    state.summaryMap = summaryFromOverview(state.overview);
    const items = Array.isArray(state.overview.running_now) ? state.overview.running_now : [];
    const activeKeys = new Set();
    for (const item of items) {
      if (!item || typeof item !== 'object') continue;
      const key = item.stage_id || `${item.request_id}:${item.stage_name || ''}`;
      if (activeKeys.has(key)) continue;
      activeKeys.add(key);
      let card = state.cards.get(key);
      if (!card) {
        card = createCard(item);
        state.cards.set(key, card);
        grid.appendChild(card.element);
        if (item.stage_id && item.request_id && coordinator) {
          const ownerId = card.ownerId;
          coordinator.follow(ownerId, {
            stageId: item.stage_id,
            requestId: item.request_id,
            following: state.following,
            handlers: {
              onData: (response) => appendPage(card, response),
              onError: (error) => showCardError(card, error),
              onStatus: (status) => updateCardStatus(card, status),
            },
          });
        }
      } else {
        card.item = item;
        updateCardHeader(card);
      }
    }
    for (const [key, card] of Array.from(state.cards.entries())) {
      if (activeKeys.has(key)) continue;
      if (coordinator) coordinator.release(card.ownerId);
      if (card.element && card.element.parentNode) card.element.parentNode.removeChild(card.element);
      state.cards.delete(key);
    }
    layoutGrid();
    renderRecent();
  }

  function destroy() {
    if (state.destroyed) return;
    state.destroyed = true;
    for (const card of state.cards.values()) {
      if (coordinator) coordinator.release(card.ownerId);
    }
    state.cards.clear();
    if (root.parentNode) root.parentNode.removeChild(root);
  }

  return { update, destroy, setMode, setFollowing, state };
}
