/* MAMBO Pipeline Workbench — safe DOM builders.
 *
 * Every builder creates nodes with `document.createElement` and fills text
 * through `textContent` or text nodes. API-driven strings never reach a
 * markup parser, so a ticket title or summary cannot become script.
 */

import { appendInlineCode, formatUsd } from './format.js';

/**
 * Creates an element with an optional class name and text content.
 *
 * @param {string} tag
 * @param {string|null} [className]
 * @param {unknown} [text]
 * @returns {HTMLElement}
 */
export function dom(tag, className, text) {
  const node = document.createElement(tag);
  if (className) node.className = className;
  if (text !== undefined && text !== null) node.textContent = String(text);
  return node;
}

function appendChild(parent, child) {
  if (child === null || child === undefined) return;
  if (typeof child === 'string' || typeof child === 'number') {
    parent.appendChild(document.createTextNode(String(child)));
    return;
  }
  parent.appendChild(child);
}

function safeLink(value) {
  if (typeof value !== 'string' || value === '') return null;
  if (value.startsWith('#')) {
    return /^#[A-Za-z0-9_/?=&.%\-]*$/.test(value) ? value : null;
  }
  return value.startsWith('/') && !value.startsWith('//') ? value : null;
}

function quietStatus(overview, runningCount) {
  if (overview && typeof overview === 'object') {
    const running = Number(overview.counts && overview.counts.running_now);
    const count = Number.isFinite(running) ? running : 0;
    if (count <= 0) return 'Idle';
    const spend = overview.spend && typeof overview.spend === 'object' ? overview.spend : {};
    const today = Number(spend.today_attributed_usd);
    const ceiling = Number(spend.daily_ceiling_usd);
    const todayLabel = spend.today_attributed_usd !== null && spend.today_attributed_usd !== undefined && Number.isFinite(today)
      ? formatUsd(today)
      : '—';
    if (spend.daily_ceiling_usd !== null && spend.daily_ceiling_usd !== undefined && Number.isFinite(ceiling)) {
      return `● ${count} running · ${todayLabel} / ${formatUsd(ceiling)} today`;
    }
    return `● ${count} running · ${todayLabel} today`;
  }
  return runningCount > 0 ? `● ${runningCount} running` : 'Idle';
}

/**
 * Builds the quiet 54px topbar: tilted MAMBO stamp, breadcrumb trail, single
 * status string, and the three-tab view switcher.
 *
 * @param {object} [options]
 * @returns {HTMLElement}
 */
export function buildTopbar(options = {}) {
  const {
    statusText,
    overview = null,
    runningCount = 0,
    activeTab = 'overview',
    breadcrumbs = [],
    onTabSelect,
  } = options;

  const topbar = dom('header', 'topbar');
  const left = dom('div', 'topbar-left');

  const brand = dom('a', 'brand');
  brand.href = '#/';
  const mark = dom('span', 'brand-mark', 'M');
  mark.setAttribute('aria-hidden', 'true');
  brand.appendChild(mark);
  brand.appendChild(dom('span', 'brand-name', 'MAMBO'));
  left.appendChild(brand);

  const crumbs = dom('nav', 'breadcrumbs', null);
  crumbs.setAttribute('aria-label', 'Breadcrumb');
  const items = Array.isArray(breadcrumbs) && breadcrumbs.length > 0 ? breadcrumbs : ['Control Plane'];
  items.forEach((crumb, index) => {
    if (index > 0) {
      const sep = dom('span', 'crumb-sep', '/');
      sep.setAttribute('aria-hidden', 'true');
      crumbs.appendChild(sep);
    }
    const isLast = index === items.length - 1;
    const label = typeof crumb === 'string' ? crumb : crumb && crumb.label !== undefined ? String(crumb.label) : '';
    const href = crumb && typeof crumb === 'object' ? safeLink(crumb.href) : null;
    if (href) {
      const link = dom('a', isLast ? 'crumb-current' : '', label);
      link.href = href;
      crumbs.appendChild(link);
    } else {
      crumbs.appendChild(dom('span', isLast ? 'crumb-current' : '', label));
    }
  });
  left.appendChild(crumbs);

  const right = dom('div', 'topbar-right');
  const resolvedStatus = statusText !== undefined && statusText !== null
    ? String(statusText)
    : quietStatus(overview, Number(runningCount) || 0);
  right.appendChild(dom('span', 'topbar-status mono', resolvedStatus));

  const tabs = dom('nav', 'topbar-tabs', null);
  tabs.setAttribute('aria-label', 'Views');
  const tabLabels = [
    ['overview', 'Overview'],
    ['containers', `Containers (${Number(runningCount) || 0})`],
    ['history', 'History'],
  ];
  for (const [tab, label] of tabLabels) {
    const button = dom('button', `seg-btn${activeTab === tab ? ' is-active' : ''}`, label);
    button.type = 'button';
    button.dataset.tab = tab;
    button.setAttribute('aria-pressed', activeTab === tab ? 'true' : 'false');
    button.addEventListener('click', () => {
      if (typeof onTabSelect === 'function') onTabSelect(tab);
    });
    tabs.appendChild(button);
  }
  right.appendChild(tabs);

  topbar.appendChild(left);
  topbar.appendChild(right);
  return topbar;
}

/**
 * Builds a calm overview band container. The Needs-your-move band is hidden
 * whenever it has no rows, and any band honours an explicit `hidden` flag.
 *
 * @param {object} [options]
 * @returns {HTMLElement}
 */
export function buildBand(options = {}) {
  const { tone = '', title = '', hidden = false, headerAction = null, children = [] } = options;
  const band = dom('section', `overview-band${tone ? ` overview-band-${tone}` : ''}`);
  const list = Array.isArray(children) ? children : [children];
  if (title) {
    const head = dom('div', 'overview-band-head');
    head.appendChild(dom('h2', 'section-title', title));
    appendChild(head, headerAction);
    band.appendChild(head);
  }
  const body = dom('div', 'overview-band-body');
  for (const child of list) appendChild(body, child);
  band.appendChild(body);
  const empty = list.every((child) => child === null || child === undefined);
  band.hidden = Boolean(hidden) || (tone === 'needs-move' && empty);
  return band;
}

export const buildBandContainer = buildBand;

/**
 * Ticket or epic identity block: the ID on its own line with the
 * `ticket_summary` rendered directly beneath it when the API supplies one.
 *
 * @param {unknown} ticketId
 * @param {unknown} ticketSummary
 * @returns {HTMLElement}
 */
export function buildTicketIdentity(ticketId, ticketSummary) {
  const identity = dom('div', 'ticket-identity');
  const id = dom('div', 'ticket-id mono');
  appendInlineCode(id, ticketId);
  identity.appendChild(id);
  if (ticketSummary !== null && ticketSummary !== undefined && String(ticketSummary).trim() !== '') {
    const summary = dom('div', 'ticket-summary');
    appendInlineCode(summary, ticketSummary);
    identity.appendChild(summary);
  }
  return identity;
}

/**
 * Builds one clean row: identity + ticket_summary, progress, status, and
 * rolled-up spend/age. Inline backticks render as real <code> nodes.
 *
 * @param {object} [options]
 * @returns {HTMLElement}
 */
export function buildTicketRow(options = {}) {
  const {
    ticketId,
    ticketSummary,
    statusLabel,
    statusTone = 'muted',
    progressLabel,
    progressPercent,
    spendLabel,
    metaLabel,
    ageLabel,
    onSelect,
    href,
    className = '',
  } = options;

  const row = dom('article', `ticket-row${className ? ` ${className}` : ''}`);
  row.appendChild(buildTicketIdentity(ticketId, ticketSummary));

  const progress = dom('div', 'ticket-progress');
  if (progressLabel !== undefined && progressLabel !== null) {
    progress.appendChild(dom('span', 'mono', progressLabel));
  }
  if (typeof progressPercent === 'number' && Number.isFinite(progressPercent)) {
    const pct = Math.max(0, Math.min(100, progressPercent));
    const bar = dom('div', 'progress-bar');
    bar.setAttribute('aria-hidden', 'true');
    const segment = dom('div', 'progress-seg active');
    segment.style.width = `${pct}%`;
    bar.appendChild(segment);
    progress.appendChild(bar);
  }
  row.appendChild(progress);

  const status = dom('div', 'ticket-status');
  if (statusLabel !== undefined && statusLabel !== null) {
    const pill = dom('span', `pill ${statusTone}`);
    pill.appendChild(dom('span', 'pill-dot'));
    pill.appendChild(document.createTextNode(String(statusLabel)));
    status.appendChild(pill);
  }
  row.appendChild(status);

  const meta = dom('div', 'ticket-row-meta');
  if (spendLabel !== undefined && spendLabel !== null) meta.appendChild(dom('span', 'mono', spendLabel));
  if (metaLabel !== undefined && metaLabel !== null) meta.appendChild(dom('span', 'mono', metaLabel));
  if (ageLabel !== undefined && ageLabel !== null) meta.appendChild(dom('span', 'ticket-age', ageLabel));
  row.appendChild(meta);

  const safe = safeLink(href);
  if (safe) {
    const link = dom('a', 'ticket-row-link', 'Open');
    link.href = safe;
    row.appendChild(link);
  }

  if (typeof onSelect === 'function') {
    row.tabIndex = 0;
    row.setAttribute('role', 'link');
    row.addEventListener('click', () => onSelect());
    row.addEventListener('keydown', (event) => {
      if (event.key === 'Enter' || event.key === ' ') {
        event.preventDefault();
        onSelect();
      }
    });
  }
  return row;
}

/**
 * Builds an epic row with the epic ID and its ticket_summary beneath it.
 *
 * @param {object} [options]
 * @returns {HTMLElement}
 */
export function buildEpicRow(options = {}) {
  const epicId = options.epicId !== undefined ? options.epicId : options.ticketId;
  const className = options.className ? `epic-row ${options.className}` : 'epic-row';
  return buildTicketRow({ ...options, ticketId: epicId, className });
}

/**
 * Builds the shared Clean / Raw JSONL and Following / Paused toggles.
 *
 * @param {object} [options]
 * @returns {HTMLElement}
 */
export function buildGlobalToggles(options = {}) {
  const { mode = 'clean', following = true, onModeChange, onFollowingChange } = options;
  const wrap = dom('div', 'global-toggles');

  const modeGroup = dom('div', 'seg-group');
  modeGroup.setAttribute('role', 'group');
  modeGroup.setAttribute('aria-label', 'Log format');
  for (const [value, label] of [['clean', 'Clean'], ['raw', 'Raw JSONL']]) {
    const active = mode === value;
    const button = dom('button', `seg-btn${active ? ' is-active' : ''}`, label);
    button.type = 'button';
    button.dataset.mode = value;
    button.setAttribute('aria-pressed', active ? 'true' : 'false');
    button.addEventListener('click', () => {
      if (typeof onModeChange === 'function') onModeChange(value);
    });
    modeGroup.appendChild(button);
  }
  wrap.appendChild(modeGroup);

  const followGroup = dom('div', 'seg-group');
  followGroup.setAttribute('role', 'group');
  followGroup.setAttribute('aria-label', 'Tail following');
  for (const [value, label] of [[true, 'Following'], [false, 'Paused']]) {
    const active = Boolean(following) === value;
    const button = dom('button', `seg-btn${active ? ' is-active' : ''}`, label);
    button.type = 'button';
    button.dataset.following = value ? 'true' : 'false';
    button.setAttribute('aria-pressed', active ? 'true' : 'false');
    button.addEventListener('click', () => {
      if (typeof onFollowingChange === 'function') onFollowingChange(value);
    });
    followGroup.appendChild(button);
  }
  wrap.appendChild(followGroup);

  return wrap;
}

/**
 * Builds the `Expand ⤢` control used by container cards, stage logs, and the
 * full-screen log reader trigger.
 *
 * @param {object} [options]
 * @returns {HTMLElement}
 */
export function buildExpandButton(options = {}) {
  const { onClick, label = 'Expand ⤢' } = options;
  const button = dom('button', 'ghost-btn expand-btn', label);
  button.type = 'button';
  button.setAttribute('aria-label', 'Expand log');
  if (typeof onClick === 'function') {
    button.addEventListener('click', (event) => {
      if (event && typeof event.stopPropagation === 'function') event.stopPropagation();
      onClick(event);
    });
  }
  return button;
}

/**
 * Calm empty-state block for a section with no matching rows.
 *
 * @param {unknown} message
 * @returns {HTMLElement}
 */
export function buildEmptyState(message) {
  const node = dom('div', 'empty-state');
  node.appendChild(dom('p', null, message));
  return node;
}

/**
 * Calm single muted line for an idle section (zero active containers/rows).
 *
 * @param {unknown} message
 * @returns {HTMLElement}
 */
export function buildIdleState(message) {
  const node = dom('div', 'idle-state');
  const dot = dom('span', 'idle-dot');
  dot.setAttribute('aria-hidden', 'true');
  node.appendChild(dot);
  node.appendChild(dom('span', null, message));
  return node;
}

/**
 * Calm error state that preserves the last-good DOM elsewhere on screen.
 * A pause/teardown abort (`kind === 'aborted'`) is not an error and returns
 * null so callers never paint a calm error for an intentional abort.
 *
 * @param {unknown} error normalized error from api.js
 * @param {object} [options]
 * @returns {HTMLElement|null}
 */
export function buildErrorState(error, options = {}) {
  if (error && typeof error === 'object' && error.kind === 'aborted') return null;
  const kind = error && typeof error === 'object' && error.kind ? String(error.kind) : 'network';
  let text = options.message;
  if (!text) {
    if (kind === 'timeout') {
      text = 'Live updates timed out. Showing the last known state.';
    } else if (kind === 'http') {
      const status = error && error.status !== undefined ? ` ${error.status}` : '';
      text = `Request failed (HTTP${status}). Showing the last known state.`;
    } else if (kind === 'parse') {
      text = 'The response could not be read. Showing the last known state.';
    } else {
      text = 'Connection interrupted. Showing the last known state.';
    }
  }
  const node = dom('div', 'calm-error');
  node.setAttribute('role', 'status');
  node.dataset.kind = kind;
  node.appendChild(dom('p', null, text));
  return node;
}
