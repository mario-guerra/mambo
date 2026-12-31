/* MAMBO Pipeline Workbench — application bootstrap.
 *
 * Owns hash routing (Overview, Containers, DAG, Ticket Detail), the quiet
 * 54px topbar, the calm three-band Overview, the full-screen log-reader
 * dialog, visibility handling, and the coordinator that wires the shared
 * per-stage transcript streams from api.js to the surfaces. Every DOM write
 * goes through createElement / textContent; no markup parser is ever fed
 * API data.
 */

import {
  startOverviewPolling,
  stopOverviewPolling,
  subscribeStage,
  setFollowing as setStageFollowing,
  getJson,
  isAborted,
  pauseAll,
  resumeAll,
} from './api.js';
import {
  dom,
  buildTopbar,
  buildBand,
  buildTicketIdentity,
  buildTicketRow,
  buildGlobalToggles,
  buildEmptyState,
  buildIdleState,
  buildErrorState,
} from './components.js';
import {
  formatCallCount,
  formatDuration,
  formatUsd,
  toJsonl,
} from './format.js';
import { createContainersSurface } from './containers.js';
import { createDagSurface } from './dag.js';
import { createDetailSurface } from './detail.js';

export const PRESERVED_SUMMARY_NOTICE =
  'No detailed transcript stored (pruned or not captured) — permanent summary preserved';

/**
 * Parses the hash route into a view descriptor. Unknown hashes fall back to
 * the Overview so a malformed link never blanks the workbench.
 *
 * @param {unknown} hash
 * @returns {{name: string, id?: string}}
 */
export function parseRoute(hash) {
  const raw = typeof hash === 'string' ? hash : '';
  const withoutHash = raw.startsWith('#') ? raw.slice(1) : raw;
  const path = withoutHash.startsWith('/') ? withoutHash : `/${withoutHash}`;
  if (path === '/' || path === '') return { name: 'overview' };
  if (path === '/containers') return { name: 'containers' };
  if (path === '/history') return { name: 'history' };
  const program = path.match(/^\/programs\/([^/?#]+)$/);
  if (program) {
    try {
      return { name: 'program', id: decodeURIComponent(program[1]) };
    } catch {
      return { name: 'program', id: program[1] };
    }
  }
  const ticket = path.match(/^\/(?:tickets|runs)\/([^/?#]+)$/);
  if (ticket) {
    try {
      return { name: 'ticket', id: decodeURIComponent(ticket[1]) };
    } catch {
      return { name: 'ticket', id: ticket[1] };
    }
  }
  return { name: 'overview' };
}

/**
 * Builds a lookup of ticket_summary values keyed by request, program, and
 * ticket names from one overview payload.
 *
 * @param {unknown} overview
 * @returns {Map<string, string>}
 */
export function buildSummaryIndex(overview) {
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

function toneForStatus(status) {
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

function relativeAge(value) {
  if (typeof value !== 'string' || value.trim() === '') return '—';
  const timestamp = Date.parse(value);
  if (!Number.isFinite(timestamp)) return value;
  const seconds = Math.max(0, Math.floor((Date.now() - timestamp) / 1000));
  if (seconds < 60) return 'just now';
  if (seconds < 3600) return `${Math.floor(seconds / 60)}m ago`;
  if (seconds < 86400) return `${Math.floor(seconds / 3600)}h ago`;
  return `${Math.floor(seconds / 86400)}d ago`;
}

function actionRoute(item) {
  if (!item || typeof item !== 'object') return '#/';
  if (item.kind === 'program' && item.program_id) {
    return `#/programs/${encodeURIComponent(item.program_id)}`;
  }
  if (item.request_id) return `#/tickets/${encodeURIComponent(item.request_id)}`;
  if (item.program_id) return `#/programs/${encodeURIComponent(item.program_id)}`;
  return '#/';
}

function buildActionRow(item, navigate) {
  const row = dom('article', 'ticket-row action-row');
  row.appendChild(
    buildTicketIdentity(item?.title || item?.request_id || 'item', item?.subtitle || '')
  );
  const meta = dom('div', 'ticket-row-meta');
  if (item?.kind) meta.appendChild(dom('span', 'mono', item.kind));
  if (item?.age) meta.appendChild(dom('span', 'ticket-age', item.age));
  row.appendChild(meta);
  const controls = dom('div', 'action-controls');
  const inspect = dom('button', 'ghost-btn', 'Inspect');
  inspect.type = 'button';
  inspect.addEventListener('click', (event) => {
    event.stopPropagation();
    if (typeof navigate === 'function') navigate(actionRoute(item));
  });
  controls.appendChild(inspect);
  row.appendChild(controls);
  return row;
}

function buildRunningRow(item, summary, navigate) {
  const row = buildTicketRow({
    ticketId: item.ticket_name || item.request_id || 'run',
    ticketSummary: summary,
    statusLabel: item.stage_name || 'running',
    statusTone: 'active',
    progressLabel:
      item.slice_index && item.slice_total ? `Slice ${item.slice_index}/${item.slice_total}` : '',
    metaLabel: `${formatDuration(item.duration)} · ${formatUsd(item.cost_usd)} · ${formatCallCount(item.calls)}`,
    ageLabel: item.last_beat_age ? `beat ${item.last_beat_age}` : '',
    className: 'running-ticket-row',
    onSelect: () => {
      if (typeof navigate === 'function') {
        navigate(`#/tickets/${encodeURIComponent(item.request_id || '')}`);
      }
    },
  });
  if (item.latest_activity) {
    row.appendChild(dom('div', 'ticket-summary mono', `Latest: ${item.latest_activity}`));
  }
  return row;
}

function matchesFilter(run, filter) {
  if (filter === 'all') return true;
  const status = String(run?.status || '').toLowerCase();
  if (filter === 'merged') return status === 'completed' || status === 'merged' || status === 'done';
  if (filter === 'blocked') {
    return ['failed', 'escalated', 'needs-move', 'blocked', 'abandoned'].includes(status);
  }
  return true;
}

function matchesSearch(run, needle) {
  if (needle === '') return true;
  const haystack = [
    run?.ticket_name,
    run?.ticket_path,
    run?.ticket_summary,
    run?.request_id,
    run?.program_id,
  ]
    .filter((value) => typeof value === 'string')
    .join(' ')
    .toLowerCase();
  return haystack.includes(needle);
}

function overviewSourceRuns(data) {
  const runs = Array.isArray(data?.runs) ? data.runs : [];
  if (runs.length > 0) return runs;
  const out = [];
  for (const program of Array.isArray(data?.programs) ? data.programs : []) {
    if (!program || typeof program !== 'object') continue;
    out.push({
      request_id: program.program_id,
      program_id: program.program_id,
      workflow_type: 'program',
      ticket_name: program.ticket_name,
      ticket_path: program.ticket_path,
      ticket_summary: program.ticket_summary,
      status: program.status,
      status_label: program.status_label,
      spent_usd: program.spent_usd,
      duration: program.duration,
      last_activity_at: program.last_activity_at,
    });
  }
  for (const entry of Array.isArray(data?.standalone) ? data.standalone : []) {
    if (!entry || typeof entry !== 'object') continue;
    out.push({
      request_id: entry.request_id,
      program_id: null,
      workflow_type: 'plan',
      ticket_name: entry.ticket_name,
      ticket_path: entry.ticket_path,
      ticket_summary: entry.ticket_summary,
      status: entry.status,
      status_label: entry.status_label,
      spent_usd: entry.spent_usd,
      duration: entry.duration,
      last_activity_at: entry.last_activity_at,
    });
  }
  return out;
}

function recentRunRows(data, runningRows) {
  const runningKeys = new Set();
  for (const item of runningRows) {
    for (const key of [item?.request_id, item?.parent_request_id, item?.ticket_name]) {
      if (typeof key === 'string' && key !== '') runningKeys.add(key);
    }
  }
  const seen = new Set();
  const out = [];
  for (const run of overviewSourceRuns(data)) {
    if (!run || typeof run !== 'object') continue;
    if (run.request_id && runningKeys.has(run.request_id)) continue;
    if (run.program_id && runningKeys.has(run.program_id)) continue;
    if (run.ticket_name && runningKeys.has(run.ticket_name)) continue;
    const key = run.program_id || run.request_id || `${run.ticket_name}:${run.created_at}`;
    if (seen.has(key)) continue;
    seen.add(key);
    out.push(run);
  }
  return out;
}

function makeScopeTabs(current, onScopeChange) {
  const group = dom('div', 'seg-group');
  group.setAttribute('role', 'group');
  group.setAttribute('aria-label', 'Overview scope');
  for (const [value, label] of [
    ['recent', 'Recent work'],
    ['all', 'All history'],
  ]) {
    const button = dom('button', `seg-btn${current === value ? ' is-active' : ''}`, label);
    button.type = 'button';
    button.dataset.scope = value;
    button.setAttribute('aria-pressed', current === value ? 'true' : 'false');
    button.addEventListener('click', () => {
      if (typeof onScopeChange === 'function') onScopeChange(value);
    });
    group.appendChild(button);
  }
  return group;
}

function makeFilterTabs(current, pausedCount, onFilterChange) {
  const group = dom('div', 'seg-group');
  group.setAttribute('role', 'group');
  group.setAttribute('aria-label', 'Recent work filter');
  for (const [value, label] of [
    ['all', 'All'],
    ['merged', 'Merged'],
    ['blocked', 'Blocked'],
    ['paused', `Paused (${pausedCount})`],
  ]) {
    const button = dom('button', `seg-btn${current === value ? ' is-active' : ''}`, label);
    button.type = 'button';
    button.dataset.filter = value;
    button.setAttribute('aria-pressed', current === value ? 'true' : 'false');
    button.addEventListener('click', () => {
      if (typeof onFilterChange === 'function') onFilterChange(value);
    });
    group.appendChild(button);
  }
  return group;
}

/**
 * Renders the calm three-band Overview into `mount`:
 *   1. Needs your move (hidden at zero, with the single solid amber CTA),
 *   2. Running now (never duplicating Recent work),
 *   3. Recent work / All history (filter tabs, search, clean rows).
 *
 * @param {HTMLElement} mount
 * @param {object} data
 * @param {object} [options]
 * @returns {HTMLElement}
 */
export function renderOverviewView(mount, data, options = {}) {
  const {
    scope = 'recent',
    filter = 'all',
    search = '',
    navigate,
    onScopeChange,
    onFilterChange,
    onSearchChange,
    onCopy,
  } = options;

  const overview = data && typeof data === 'object' ? data : {};
  const summaryIndex = buildSummaryIndex(overview);
  const summaryFor = (item) =>
    summaryIndex.get(item?.request_id) ||
    summaryIndex.get(item?.parent_request_id) ||
    summaryIndex.get(item?.ticket_name) ||
    item?.ticket_summary ||
    '';

  const view = dom('div', 'overview-bands');

  const needs = Array.isArray(overview.needs_move) ? overview.needs_move : [];
  let primaryCta = null;
  if (needs.length > 0) {
    primaryCta = dom('button', 'primary-cta', 'Copy CLI');
    primaryCta.type = 'button';
    primaryCta.addEventListener('click', () => {
      if (typeof onCopy === 'function') onCopy(needs[0]?.command || '');
    });
  }
  const needsChildren = needs.map((item) => buildActionRow(item, navigate));
  const needsBand = buildBand({
    tone: 'needs-move',
    title: 'Needs your move',
    hidden: needs.length === 0,
    headerAction: primaryCta,
    children: needsChildren,
  });
  view.appendChild(needsBand);

  const running = Array.isArray(overview.running_now) ? overview.running_now : [];
  const seenRunning = new Set();
  const runningRows = [];
  for (const item of running) {
    if (!item || typeof item !== 'object') continue;
    const key = item.request_id || `${item.ticket_name}:${item.stage_name}`;
    if (seenRunning.has(key)) continue;
    seenRunning.add(key);
    runningRows.push(item);
  }
  const runningHeader = dom('a', 'ghost-btn', 'Watch live containers →');
  runningHeader.href = '#/containers';
  if (typeof navigate === 'function') {
    runningHeader.addEventListener('click', (event) => {
      event.preventDefault();
      navigate('#/containers');
    });
  }
  const runningChildren =
    runningRows.length > 0
      ? runningRows.map((item) => buildRunningRow(item, summaryFor(item), navigate))
      : [buildIdleState('No active executions right now')];
  const runningBand = buildBand({
    tone: 'running-now',
    title: 'Running now',
    headerAction: runningHeader,
    children: runningChildren,
  });
  view.appendChild(runningBand);

  const pausedItems = Array.isArray(overview.paused_items)
    ? overview.paused_items
    : Array.isArray(overview.paused)
      ? overview.paused
      : [];
  const pausedCount =
    pausedItems.length > 0
      ? pausedItems.length
      : Number.isFinite(Number(overview.counts?.paused))
        ? Number(overview.counts.paused)
        : 0;

  const controls = dom('div', 'overview-band-controls');
  controls.style.display = 'flex';
  controls.style.flexWrap = 'wrap';
  controls.style.gap = '8px';
  controls.style.alignItems = 'center';
  controls.appendChild(makeScopeTabs(scope, onScopeChange));
  controls.appendChild(makeFilterTabs(filter, pausedCount, onFilterChange));
  const searchInput = dom('input', 'search-input');
  searchInput.type = 'search';
  searchInput.id = 'overview-search';
  searchInput.placeholder = 'Search tickets';
  searchInput.setAttribute('aria-label', 'Search tickets');
  searchInput.value = search;
  searchInput.addEventListener('input', (event) => {
    if (typeof onSearchChange === 'function') onSearchChange(event.target.value);
  });
  controls.appendChild(searchInput);

  const needle = String(search || '').trim().toLowerCase();
  let recentChildren;
  if (filter === 'paused') {
    const pausedRows = pausedItems
      .filter((item) => {
        if (needle === '') return true;
        return [item?.title, item?.subtitle]
          .filter((value) => typeof value === 'string')
          .join(' ')
          .toLowerCase()
          .includes(needle);
      })
      .map((item) => buildActionRow(item, navigate));
    recentChildren =
      pausedRows.length > 0 ? pausedRows : [buildEmptyState('No paused items right now.')];
  } else {
    const filtered = recentRunRows(overview, runningRows)
      .filter((run) => matchesFilter(run, filter))
      .filter((run) => matchesSearch(run, needle));
    recentChildren =
      filtered.length > 0
        ? filtered.map((run) =>
            buildTicketRow({
              ticketId: run.program_id || run.request_id || run.ticket_name,
              ticketSummary: run.ticket_summary,
              statusLabel: run.status_label || run.status,
              statusTone: toneForStatus(run.status),
              progressLabel: formatDuration(run.duration),
              metaLabel: formatUsd(run.spent_usd),
              ageLabel: relativeAge(run.last_activity_at),
              onSelect: () => {
                if (typeof navigate !== 'function') return;
                if (run.program_id) {
                  navigate(`#/programs/${encodeURIComponent(run.program_id)}`);
                } else {
                  navigate(`#/tickets/${encodeURIComponent(run.request_id || '')}`);
                }
              },
            })
          )
        : [buildEmptyState(needle !== '' ? 'No runs match this search.' : 'No recent work yet.')];
  }
  const recentBand = buildBand({
    tone: 'recent',
    title: 'Recent work / All history',
    headerAction: controls,
    children: recentChildren,
  });
  view.appendChild(recentBand);

  if (mount) {
    mount.textContent = '';
    mount.appendChild(view);
  }
  return view;
}

/**
 * Coordinates per-stage transcript followers.
 *
 * Each owner (a container card or the log-reader dialog) keeps its own
 * following flag. The shared transport follows while at least one owner
 * follows; changing one owner's flag never mutates another owner's state,
 * and releasing an owner unsubscribes only that owner's subscriber.
 *
 * @param {object} deps `{subscribe, setFollow}`
 * @returns {object}
 */
export function createStreamCoordinator(deps = {}) {
  const subscribe = deps.subscribe;
  const setFollow = deps.setFollow;
  const entries = new Map();
  const ownerStages = new Map();

  function anyFollowing(entry) {
    for (const owner of entry.owners.values()) {
      if (owner.following) return true;
    }
    return false;
  }

  function subscribeOwner(entry, ownerId) {
    const owner = entry.owners.get(ownerId);
    if (!owner || owner.subscribed || typeof subscribe !== 'function') return;
    owner.unsubscribe = subscribe(owner.stageId, entry.requestId, owner.handlers);
    owner.subscribed = true;
    entry.apiStarted = true;
  }

  function sync(entry) {
    if (!entry.apiStarted || typeof setFollow !== 'function') return;
    setFollow(entry.stageId, anyFollowing(entry));
  }

  function follow(ownerId, followOptions = {}) {
    const stageId = followOptions.stageId;
    const requestId = followOptions.requestId;
    if (typeof ownerId !== 'string' || typeof stageId !== 'string' || stageId === '') return () => {};
    release(ownerId);
    let entry = entries.get(stageId);
    if (entry && entry.requestId !== requestId) {
      for (const [id, owner] of entry.owners) {
        if (owner.unsubscribe) owner.unsubscribe();
        ownerStages.delete(id);
      }
      entries.delete(stageId);
      entry = null;
    }
    if (!entry) {
      entry = { stageId, requestId, owners: new Map(), apiStarted: false };
      entries.set(stageId, entry);
    }
    const owner = {
      stageId,
      handlers: followOptions.handlers || {},
      following: followOptions.following !== false,
      subscribed: false,
      unsubscribe: null,
    };
    entry.owners.set(ownerId, owner);
    ownerStages.set(ownerId, stageId);
    if (entry.apiStarted || anyFollowing(entry)) {
      for (const [id, item] of entry.owners) {
        if (!item.subscribed) subscribeOwner(entry, id);
      }
    }
    sync(entry);
    return () => release(ownerId);
  }

  function setOwnerFollowing(ownerId, following) {
    const stageId = ownerStages.get(ownerId);
    if (!stageId) return false;
    const entry = entries.get(stageId);
    if (!entry) return false;
    const owner = entry.owners.get(ownerId);
    if (!owner) return false;
    owner.following = Boolean(following);
    if (anyFollowing(entry)) {
      for (const [id, item] of entry.owners) {
        if (!item.subscribed) subscribeOwner(entry, id);
      }
    }
    sync(entry);
    return true;
  }

  function release(ownerId) {
    const stageId = ownerStages.get(ownerId);
    if (!stageId) return false;
    const entry = entries.get(stageId);
    ownerStages.delete(ownerId);
    if (!entry) return false;
    const owner = entry.owners.get(ownerId);
    if (owner) {
      if (owner.unsubscribe) {
        try {
          owner.unsubscribe();
        } catch {
          // A teardown race is already aborted; nothing further to release.
        }
      }
      entry.owners.delete(ownerId);
    }
    if (entry.owners.size === 0) {
      entries.delete(stageId);
      return true;
    }
    sync(entry);
    return true;
  }

  function releaseAll() {
    for (const ownerId of Array.from(ownerStages.keys())) release(ownerId);
  }

  function isFollowing(ownerId) {
    const stageId = ownerStages.get(ownerId);
    if (!stageId) return false;
    const entry = entries.get(stageId);
    const owner = entry?.owners.get(ownerId);
    return Boolean(owner?.following);
  }

  function stageIds() {
    return Array.from(entries.keys());
  }

  return { follow, setOwnerFollowing, release, releaseAll, isFollowing, stageIds };
}

async function copyText(text) {
  const value = String(text ?? '');
  if (
    typeof navigator !== 'undefined' &&
    navigator.clipboard &&
    typeof navigator.clipboard.writeText === 'function'
  ) {
    try {
      await navigator.clipboard.writeText(value);
      return true;
    } catch {
      // fall through to the selection fallback
    }
  }
  if (typeof document === 'undefined') return false;
  try {
    const area = document.createElement('textarea');
    area.value = value;
    area.setAttribute('readonly', '');
    area.style.position = 'fixed';
    area.style.opacity = '0';
    document.body.appendChild(area);
    area.select();
    const copied = typeof document.execCommand === 'function' ? document.execCommand('copy') : false;
    document.body.removeChild(area);
    return Boolean(copied);
  } catch {
    return false;
  }
}

function pointInsideDialog(dialog, event) {
  if (!dialog || typeof dialog.getBoundingClientRect !== 'function') return false;
  if (typeof event.clientX !== 'number' || typeof event.clientY !== 'number') {
    return event.target !== dialog;
  }
  const rect = dialog.getBoundingClientRect();
  return (
    event.clientX >= rect.left &&
    event.clientX <= rect.right &&
    event.clientY >= rect.top &&
    event.clientY <= rect.bottom
  );
}

/**
 * Builds the native full-screen `<dialog class="console-modal" closedby="any">`
 * log reader. It subscribes to the stage's existing shared stream through the
 * coordinator, keeps its own Clean / Raw JSONL and Following / Paused state,
 * filters lines live, copies the visible log, and closes on Esc or a
 * pointerdown/pointerup light dismiss outside the dialog box.
 *
 * @param {object} options
 * @returns {object}
 */
export function createLogReader(options = {}) {
  const { coordinator, onToast } = options;
  const ownerId = 'log-reader';
  let session = null;
  let ownerActive = false;
  let backdropPress = false;

  const dialog = document.createElement('dialog');
  dialog.className = 'console-modal';
  dialog.setAttribute('closedby', 'any');
  dialog.setAttribute('aria-label', 'Log reader');

  const head = dom('header', 'console-modal-head');
  head.style.display = 'flex';
  head.style.flexWrap = 'wrap';
  head.style.alignItems = 'center';
  head.style.gap = '10px';
  head.style.padding = '12px 16px';
  head.style.borderBottom = '1px solid var(--border)';
  const statusDot = dom('span', 'pill-dot');
  statusDot.setAttribute('aria-hidden', 'true');
  head.appendChild(statusDot);
  const title = dom('h2', 'section-title', 'Log reader');
  head.appendChild(title);
  const container = dom('span', 'console-modal-container mono');
  container.style.fontSize = '11.5px';
  container.style.color = 'var(--ink-dim)';
  head.appendChild(container);

  const filterInput = dom('input', 'search-input');
  filterInput.type = 'search';
  filterInput.placeholder = 'Filter lines...';
  filterInput.setAttribute('aria-label', 'Filter lines');
  head.appendChild(filterInput);

  const togglesMount = dom('div', 'console-modal-toggles');
  head.appendChild(togglesMount);

  const copyButton = dom('button', 'ghost-btn', 'Copy log');
  copyButton.type = 'button';
  head.appendChild(copyButton);

  const closeButton = dom('button', 'ghost-btn', 'Close (Esc)');
  closeButton.type = 'button';
  head.appendChild(closeButton);

  const body = dom('div', 'console-modal-body');
  body.style.padding = '12px 16px';
  body.style.whiteSpace = 'pre-wrap';

  dialog.appendChild(head);
  dialog.appendChild(body);
  if (typeof document !== 'undefined' && document.body) document.body.appendChild(dialog);

  function lineText(line) {
    if (line === null || line === undefined) return '';
    if (typeof line === 'string') return line;
    return typeof line.text === 'string' ? line.text : String(line.text ?? '');
  }

  function displaySource() {
    if (!session) return [];
    if (session.mode === 'raw') {
      if (session.rawLines.length > 0) return session.rawLines.slice();
      const raw = session.lines.length > 0 ? toJsonl(session.lines) : '';
      return raw === '' ? [] : raw.split('\n');
    }
    return session.lines.map(lineText);
  }

  function filteredLines() {
    const source = displaySource();
    const needle = String(session?.filter || '').trim().toLowerCase();
    if (needle === '') return source;
    return source.filter((line) => line.toLowerCase().includes(needle));
  }

  function appendNodes(lines) {
    for (const line of lines) body.appendChild(dom('div', 'log-line', line));
  }

  function rebuildLog() {
    body.textContent = '';
    if (!session) return;
    const source = displaySource();
    if (source.length === 0) {
      body.appendChild(
        dom(
          'div',
          'empty-state',
          session.closed ? PRESERVED_SUMMARY_NOTICE : 'Waiting for transcript lines…'
        )
      );
      return;
    }
    const visible = filteredLines();
    if (visible.length === 0) {
      body.appendChild(dom('div', 'empty-state', 'No lines match the filter.'));
      return;
    }
    appendNodes(visible);
    body.scrollTop = body.scrollHeight;
  }

  function updateToggles() {
    togglesMount.textContent = '';
    const mode = session?.mode || 'clean';
    const following = session?.following !== false;
    togglesMount.appendChild(
      buildGlobalToggles({
        mode,
        following,
        onModeChange: (value) => {
          if (!session) return;
          session.mode = value === 'raw' ? 'raw' : 'clean';
          updateToggles();
          rebuildLog();
        },
        onFollowingChange: (value) => {
          if (!session) return;
          const wasFollowing = session.following;
          session.following = Boolean(value);
          if (coordinator) coordinator.setOwnerFollowing(ownerId, session.following);
          updateToggles();
          if (!wasFollowing && session.following) rebuildLog();
        },
      })
    );
  }

  function appendPage(response) {
    if (!session || !response || typeof response !== 'object') return;
    if (response.container_name) {
      container.textContent = response.container_name;
      container.title = response.proxy_container_name
        ? `Proxy: ${response.proxy_container_name}`
        : '';
    }
    const incomingLines = Array.isArray(response.lines)
      ? response.lines
          .filter((line) => line && typeof line === 'object')
          .slice()
          .sort((left, right) => Number(left.seq) - Number(right.seq))
      : [];
    const newLines = [];
    for (const line of incomingLines) {
      const seq = Number(line.seq);
      if (!Number.isFinite(seq)) continue;
      if (session.lastLineSeq !== null && seq <= session.lastLineSeq) continue;
      newLines.push(line);
      if (session.lastLineSeq === null || seq > session.lastLineSeq) session.lastLineSeq = seq;
    }
    const incomingChunks = Array.isArray(response.chunks)
      ? response.chunks.slice().sort((left, right) => Number(left.seq) - Number(right.seq))
      : [];
    const newChunks = [];
    for (const chunk of incomingChunks) {
      if (!chunk || typeof chunk !== 'object') continue;
      const seq = Number(chunk.seq);
      if (Number.isFinite(seq) && session.lastChunkSeq !== null && seq <= session.lastChunkSeq) {
        continue;
      }
      if (Number.isFinite(seq)) {
        session.lastChunkSeq =
          session.lastChunkSeq === null ? seq : Math.max(session.lastChunkSeq, seq);
      }
      newChunks.push(chunk);
    }
    let newRaw = [];
    if (newChunks.length > 0) {
      newRaw = toJsonl({ chunks: newChunks }).split('\n').filter((line) => line !== '');
    } else if (newLines.length > 0) {
      newRaw = toJsonl(newLines).split('\n').filter((line) => line !== '');
    }
    session.lines.push(...newLines);
    session.rawLines.push(...newRaw);
    const total = Number(response.total_chunks);
    session.totalChunks = Number.isFinite(total) ? total : session.lines.length;
    if (response.stage_closed === true) session.closed = true;

    if (!session.following) return;
    const display = session.mode === 'raw' ? newRaw : newLines.map(lineText);
    const needle = String(session.filter || '').trim().toLowerCase();
    const visibleNew =
      needle === ''
        ? display
        : display.filter((line) => line.toLowerCase().includes(needle));
    if (visibleNew.length > 0) {
      if (session.bodyState !== 'lines') {
        body.textContent = '';
        session.bodyState = 'lines';
      }
      appendNodes(visibleNew);
      body.scrollTop = body.scrollHeight;
    } else if (session.bodyState !== 'lines' && session.closed && session.lines.length === 0) {
      rebuildLog();
    }
  }

  function releaseOwner() {
    if (!ownerActive) return;
    ownerActive = false;
    if (coordinator) coordinator.release(ownerId);
  }

  function cleanup() {
    releaseOwner();
    session = null;
  }

  function close() {
    releaseOwner();
    session = null;
    if (dialog.open) dialog.close();
  }

  function open(openOptions = {}) {
    releaseOwner();
    session = {
      requestId: openOptions.requestId || '',
      stageId: openOptions.stageId || '',
      stageName: openOptions.stageName || 'stage',
      ticketName: openOptions.ticketName || openOptions.requestId || 'run',
      mode: 'clean',
      following: true,
      filter: '',
      lines: [],
      rawLines: [],
      lastLineSeq: null,
      lastChunkSeq: null,
      totalChunks: 0,
      closed: false,
      bodyState: 'placeholder',
    };
    title.textContent = `${session.ticketName} · ${session.stageName}`;
    if (openOptions.summary) title.title = openOptions.summary;
    container.textContent = openOptions.containerName || '—';
    container.title = openOptions.proxyContainerName
      ? `Proxy: ${openOptions.proxyContainerName}`
      : '';
    filterInput.value = '';
    updateToggles();
    rebuildLog();
    if (session.stageId && session.requestId && coordinator) {
      ownerActive = true;
      coordinator.follow(ownerId, {
        stageId: session.stageId,
        requestId: session.requestId,
        following: true,
        handlers: {
          onData: (response) => appendPage(response),
          onError: (error) => {
            if (!session || isAborted(error)) return;
            if (session.lines.length === 0 && session.rawLines.length === 0) {
              body.textContent = '';
              const node = buildErrorState(error);
              if (node) body.appendChild(node);
            }
          },
          onStatus: (status) => {
            if (status === 'closed' && session) session.closed = true;
            if (status === 'error') statusDot.style.background = 'var(--vermilion)';
            else if (status === 'live' || status === 'following') {
              statusDot.style.background = 'var(--emerald)';
            } else if (status === 'paused' || status === 'aborted') {
              statusDot.style.background = 'var(--amber)';
            }
          },
        },
      });
    }
    if (typeof dialog.showModal === 'function') {
      if (!dialog.open) dialog.showModal();
    } else {
      dialog.setAttribute('open', '');
    }
    if (typeof filterInput.focus === 'function') filterInput.focus();
  }

  dialog.addEventListener('cancel', (event) => {
    event.preventDefault();
    close();
  });
  dialog.addEventListener('close', () => {
    cleanup();
  });
  dialog.addEventListener('keydown', (event) => {
    if (event.key === 'Escape') {
      event.preventDefault();
      close();
    }
  });
  dialog.addEventListener('pointerdown', (event) => {
    if (!dialog.open) return;
    backdropPress = !pointInsideDialog(dialog, event);
  });
  dialog.addEventListener('pointerup', (event) => {
    if (!dialog.open) return;
    const wasBackdrop = backdropPress;
    backdropPress = false;
    if (wasBackdrop && !pointInsideDialog(dialog, event)) close();
  });
  dialog.addEventListener('pointercancel', () => {
    backdropPress = false;
  });
  filterInput.addEventListener('input', (event) => {
    if (!session) return;
    session.filter = event.target.value || '';
    rebuildLog();
  });
  closeButton.addEventListener('click', () => close());
  copyButton.addEventListener('click', async () => {
    if (!session) return;
    const text = filteredLines().join('\n');
    const copied = await copyText(text);
    if (typeof onToast === 'function') onToast(copied ? 'Log copied' : 'Copy failed');
  });

  return {
    open,
    close,
    destroy() {
      close();
      if (dialog.parentNode) dialog.parentNode.removeChild(dialog);
    },
    dialog,
    body,
    getSession: () => session,
  };
}

/**
 * Boots the workbench inside the stage shell: topbar, routing, overview
 * polling, visibility handling, surfaces, coordinator, and log reader.
 *
 * @param {object} [options]
 * @returns {object|null}
 */
export function bootstrap(options = {}) {
  if (typeof document === 'undefined') return null;
  const mount = options.mount || document.getElementById('app');
  if (!mount) return null;
  const toastEl = options.toast || document.getElementById('toast');
  let toastTimer = null;

  for (const legacyId of ['running-now', 'paused-items']) {
    const legacy = document.getElementById(legacyId);
    if (legacy) legacy.hidden = true;
  }

  function showToast(message) {
    if (!toastEl) return;
    toastEl.textContent = String(message ?? '');
    toastEl.classList.add('visible');
    if (toastTimer !== null) clearTimeout(toastTimer);
    toastTimer = setTimeout(() => {
      toastEl.classList.remove('visible');
      toastTimer = null;
    }, 2600);
  }

  const coordinator = createStreamCoordinator({
    subscribe: subscribeStage,
    setFollow: setStageFollowing,
  });
  const logReader = createLogReader({ coordinator, onToast: showToast });

  const state = {
    route: parseRoute(typeof window !== 'undefined' ? window.location.hash : '#/'),
    overview: null,
    allData: null,
    allLoading: false,
    allError: null,
    scope: 'recent',
    filter: 'all',
    search: '',
    summaryMap: new Map(),
    surface: null,
    loadedTitle: '',
    routeToken: 0,
    stopPolling: null,
  };

  function navigate(hash) {
    if (typeof window === 'undefined') return;
    if (window.location.hash === hash) handleRouteChange();
    else window.location.hash = hash;
  }

  function breadcrumbs() {
    const route = state.route;
    if (route.name === 'containers') return ['Control Plane', { label: 'Containers' }];
    if (route.name === 'history') return ['Control Plane', { label: 'All history' }];
    if (route.name === 'program') return ['Control Plane', { label: state.loadedTitle || route.id }];
    if (route.name === 'ticket') return ['Control Plane', { label: state.loadedTitle || route.id }];
    return ['Control Plane', { label: 'Overview' }];
  }

  function updateTopbar() {
    const existing = document.querySelector('.topbar');
    const activeTab =
      state.route.name === 'containers'
        ? 'containers'
        : state.route.name === 'history'
          ? 'history'
          : 'overview';
    const runningCount = state.overview?.counts?.running_now ?? (state.overview?.running_now?.length || 0);
    const topbar = buildTopbar({
      overview: state.overview,
      runningCount,
      activeTab,
      breadcrumbs: breadcrumbs(),
      onTabSelect: (selected) => {
        if (selected === 'containers') navigate('#/containers');
        else if (selected === 'history') navigate('#/history');
        else navigate('#/');
      },
    });
    if (existing) existing.replaceWith(topbar);
    else if (document.body) document.body.insertBefore(topbar, document.body.firstChild);
  }

  function renderLoading(label) {
    mount.textContent = '';
    const loading = dom('div', 'loading-state');
    const spinner = dom('div', 'spinner');
    spinner.setAttribute('aria-hidden', 'true');
    loading.appendChild(spinner);
    loading.appendChild(dom('p', null, label));
    mount.appendChild(loading);
  }

  function renderCurrentOverview() {
    if (state.route.name !== 'overview' && state.route.name !== 'history') return;
    if (state.scope === 'all') {
      if (state.allData) {
        renderOverviewView(mount, state.allData, overviewOptions());
      } else if (state.allError) {
        mount.textContent = '';
        const node = buildErrorState(state.allError, {
          message: 'Unable to load all history. Showing the last known state.',
        });
        if (node) mount.appendChild(node);
      } else {
        mount.textContent = '';
        const loading = dom('div', 'loading-state');
        loading.appendChild(dom('p', null, 'Loading all history…'));
        mount.appendChild(loading);
        requestAllData();
      }
      return;
    }
    if (!state.overview) {
      renderLoading('Loading pipeline hierarchy…');
      return;
    }
    const active = document.activeElement;
    const searchFocused = active && active.id === 'overview-search';
    const caret = searchFocused ? active.selectionStart : null;
    renderOverviewView(mount, state.overview, overviewOptions());
    if (searchFocused) {
      const input = document.getElementById('overview-search');
      if (input) {
        input.focus();
        if (caret !== null && typeof input.setSelectionRange === 'function') {
          try {
            input.setSelectionRange(caret, caret);
          } catch {
            // selection range unsupported for this input type
          }
        }
      }
    }
  }

  function overviewOptions() {
    return {
      scope: state.scope,
      filter: state.filter,
      search: state.search,
      navigate,
      onScopeChange: (scope) => {
        state.scope = scope;
        if (scope === 'all') requestAllData();
        renderCurrentOverview();
      },
      onFilterChange: (filter) => {
        state.filter = filter;
        renderCurrentOverview();
      },
      onSearchChange: (value) => {
        state.search = value;
        renderCurrentOverview();
      },
      onCopy: async (command) => {
        const copied = await copyText(command);
        showToast(copied ? 'Command copied' : 'Copy failed');
      },
    };
  }

  function requestAllData() {
    if (state.allLoading) return;
    state.allLoading = true;
    state.allError = null;
    getJson('/api/overview?scope=all&limit=50&offset=0')
      .then((data) => {
        state.allLoading = false;
        state.allData = data;
        if ((state.route.name === 'overview' || state.route.name === 'history') && state.scope === 'all') {
          renderCurrentOverview();
        }
      })
      .catch((error) => {
        state.allLoading = false;
        if (isAborted(error)) return;
        state.allError = error;
        if ((state.route.name === 'overview' || state.route.name === 'history') && state.scope === 'all') {
          renderCurrentOverview();
        }
      });
  }

  function clearSurface() {
    if (state.surface && typeof state.surface.destroy === 'function') state.surface.destroy();
    state.surface = null;
    mount.textContent = '';
  }

  function handleRouteChange() {
    if (typeof window === 'undefined') return;
    const previousName = state.route.name;
    state.route = parseRoute(window.location.hash);
    state.routeToken += 1;
    state.loadedTitle = '';
    clearSurface();
    if (state.route.name === 'history') state.scope = 'all';
    else if (state.route.name === 'overview' && previousName !== 'overview') state.scope = 'recent';
    updateTopbar();

    if (state.route.name === 'containers') {
      const surface = createContainersSurface({
        mount,
        coordinator,
        openLogReader: (opts) => logReader.open(opts),
        navigate,
      });
      state.surface = surface;
      surface.update(state.overview || { running_now: [], runs: [] });
      return;
    }
    if (state.route.name === 'program') {
      const surface = createDagSurface({
        mount,
        programId: state.route.id,
        navigate,
        onLoaded: (program) => {
          state.loadedTitle = program.ticket_name || state.route.id;
          updateTopbar();
        },
      });
      state.surface = surface;
      surface.load();
      return;
    }
    if (state.route.name === 'ticket') {
      const summary = state.summaryMap.get(state.route.id) || '';
      const surface = createDetailSurface({
        mount,
        requestId: state.route.id,
        summary,
        navigate,
        openLogReader: (opts) => logReader.open(opts),
        onToast: showToast,
        onLoaded: (detail) => {
          state.loadedTitle = detail.ticket_name || state.route.id;
          updateTopbar();
        },
      });
      state.surface = surface;
      surface.load();
      return;
    }
    if (state.route.name === 'overview' || state.route.name === 'history') {
      renderCurrentOverview();
      if (state.route.name === 'history' || state.scope === 'all') requestAllData();
    }
  }

  function dismissTransientError(error) {
    if (!error || isAborted(error)) return;
    if (!state.overview && !state.allData) {
      if (state.route.name === 'overview' || state.route.name === 'history') {
        mount.textContent = '';
        const node = buildErrorState(error);
        if (node) mount.appendChild(node);
      }
    }
  }

  state.stopPolling = startOverviewPolling({
    onData: (data) => {
      state.overview = data;
      state.summaryMap = buildSummaryIndex(data);
      updateTopbar();
      if (state.route.name === 'overview' || state.route.name === 'history') {
        if (state.scope !== 'all') renderCurrentOverview();
      } else if (state.route.name === 'containers' && state.surface) {
        state.surface.update(data);
      }
    },
    onError: (error) => dismissTransientError(error),
  });

  const onVisibility = () => {
    if (document.visibilityState === 'visible') resumeAll();
    else pauseAll();
  };
  document.addEventListener('visibilitychange', onVisibility);

  if (typeof window !== 'undefined' && typeof window.addEventListener === 'function') {
    window.addEventListener('hashchange', handleRouteChange);
  }
  handleRouteChange();

  return {
    state,
    coordinator,
    logReader,
    navigate,
    destroy() {
      if (state.stopPolling) stopOverviewPolling();
      cleanUpVisibility();
      if (state.surface && typeof state.surface.destroy === 'function') state.surface.destroy();
      coordinator.releaseAll();
      logReader.destroy();
      if (typeof window !== 'undefined' && typeof window.removeEventListener === 'function') {
        window.removeEventListener('hashchange', handleRouteChange);
      }
    },
  };

  function cleanUpVisibility() {
    document.removeEventListener('visibilitychange', onVisibility);
  }
}
