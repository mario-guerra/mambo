/* MAMBO Pipeline Workbench — full-width two-column Ticket Detail surface.
 *
 * Left column: the planned-slice grid and the clickable proportional Stage
 * Timeline. Right sticky rail: the selected Stage Log and Run Provenance.
 * Every API string is inserted through textContent / appendInlineCode;
 * durations unknown to the server render as an em dash, never a fake 0s,
 * call counts are properly pluralized, and no emoji is used.
 */

import {
  dom,
  buildTicketIdentity,
  buildExpandButton,
  buildErrorState,
  buildEmptyState,
} from './components.js';
import {
  appendInlineCode,
  formatDuration,
  formatCallCount,
  formatUsd,
  toCleanText,
  toJsonl,
} from './format.js';
import { getJson, isAborted } from './api.js';

export const PRESERVED_SUMMARY_NOTICE =
  'No detailed transcript stored (pruned or not captured) — permanent summary preserved';

export const SLICE_GRID_COLUMNS = '82px minmax(0, 1fr) 98px 118px';

/**
 * Parses a server-formatted duration into seconds for proportional bar
 * math. Unknown values (an em dash, empty, or zero) are 0 seconds; the
 * caller still renders the server's honest text.
 *
 * @param {unknown} value
 * @returns {number}
 */
export function parseDurationSeconds(value) {
  if (typeof value === 'number') return Number.isFinite(value) && value > 0 ? value : 0;
  if (typeof value !== 'string') return 0;
  const text = value.trim();
  if (text === '' || text === '—' || text === '-' || text === '0s') return 0;
  const hours = text.match(/^(\d+)h(?:\s+(\d+)m)?$/);
  if (hours) {
    const h = Number(hours[1]);
    const m = hours[2] === undefined ? 0 : Number(hours[2]);
    return h * 3600 + m * 60;
  }
  const minutes = text.match(/^(\d+)m(?:\s+(\d+)s)?$/);
  if (minutes) {
    const m = Number(minutes[1]);
    const s = minutes[2] === undefined ? 0 : Number(minutes[2]);
    return m * 60 + s;
  }
  const seconds = text.match(/^(\d+)s$/);
  if (seconds) return Number(seconds[1]);
  return 0;
}

/**
 * Proportional width percentage for a stage duration against the longest
 * stage in the timeline. Unknown or zero durations get no bar.
 *
 * @param {unknown} duration
 * @param {unknown} longest
 * @returns {number}
 */
export function barWidthPercent(duration, longest) {
  const seconds = typeof duration === 'number' ? duration : parseDurationSeconds(duration);
  const max = typeof longest === 'number' ? longest : parseDurationSeconds(longest);
  if (!Number.isFinite(seconds) || !Number.isFinite(max) || seconds <= 0 || max <= 0) return 0;
  const pct = (seconds / max) * 100;
  return Math.max(0, Math.min(100, Math.round(pct * 10) / 10));
}

function toneForStage(stage) {
  const status = String(stage?.status || '').toLowerCase();
  if (status === 'pass' || status === 'passed' || status === 'done') return 'done';
  if (status === 'active' || status === 'running') return 'active';
  if (status === 'fail' || status === 'failed' || status === 'escalated') return 'danger';
  return 'muted';
}

function toneForSlice(slice) {
  const status = String(slice?.status || '').toLowerCase();
  if (status === 'completed' || status === 'accepted' || status === 'merged') return 'done';
  if (status === 'active' || status === 'running' || status === 'in-flight') return 'active';
  if (status === 'failed' || status === 'escalated' || status === 'rejected') return 'danger';
  if (status === 'needs-move' || status === 'paused') return 'attention';
  return 'muted';
}

async function copyToClipboard(text) {
  const value = String(text ?? '');
  if (typeof navigator !== 'undefined' && navigator.clipboard && typeof navigator.clipboard.writeText === 'function') {
    try {
      await navigator.clipboard.writeText(value);
      return true;
    } catch {
      // fall through to the textarea fallback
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

function provenanceRow(label, value) {
  const row = dom('div', 'provenance-row');
  row.style.display = 'grid';
  row.style.gridTemplateColumns = '120px minmax(0, 1fr)';
  row.style.gap = '10px';
  row.style.padding = '3px 0';
  row.appendChild(dom('span', 'provenance-label', label));
  const val = dom('span', 'provenance-value mono', value);
  val.style.wordBreak = 'break-all';
  row.appendChild(val);
  return row;
}

/**
 * Creates the Ticket Detail surface bound to `mount`.
 *
 * @param {object} options
 * @returns {{load: Function, destroy: Function, selectStage: Function}}
 */
export function createDetailSurface(options = {}) {
  const { mount, requestId, navigate, openLogReader, summary = '', onToast, onLoaded } = options;
  let destroyed = false;
  let token = 0;
  let root = null;
  let data = null;
  let selectedStage = null;
  let stageMode = 'clean';
  let transcriptResponse = null;
  let transcriptToken = 0;
  let refs = {};

  function clearRoot() {
    if (root && root.parentNode) root.parentNode.removeChild(root);
    root = null;
    refs = {};
  }

  function renderLoading() {
    clearRoot();
    root = dom('div', 'detail-view');
    const loading = dom('div', 'loading-state');
    const spinner = dom('div', 'spinner');
    spinner.setAttribute('aria-hidden', 'true');
    loading.appendChild(spinner);
    loading.appendChild(dom('p', null, 'Loading ticket detail…'));
    root.appendChild(loading);
    if (mount) {
      mount.textContent = '';
      mount.appendChild(root);
    }
  }

  function sliceCell(text, className = '') {
    const cell = dom('div', `slice-cell${className ? ` ${className}` : ''}`);
    cell.style.minWidth = '0';
    if (text !== undefined && text !== null) cell.textContent = String(text);
    return cell;
  }

  function renderSlices(slices) {
    const section = dom('section', 'detail-slices');
    section.appendChild(dom('h2', 'section-title', `Planned Slices (${slices.length})`));
    if (slices.length === 0) {
      section.appendChild(buildEmptyState('No planned slices recorded for this run.'));
      return section;
    }
    const head = dom('div', 'slice-grid-head mono');
    head.style.display = 'grid';
    head.style.gridTemplateColumns = SLICE_GRID_COLUMNS;
    head.style.gap = '8px 12px';
    head.style.padding = '4px 0';
    head.style.color = 'var(--ink-dim)';
    for (const label of ['Slice', 'Planned slice', 'Stage', 'Spend / duration']) {
      head.appendChild(sliceCell(label));
    }
    section.appendChild(head);

    for (const slice of slices) {
      const row = dom('div', 'slice-grid-row');
      row.style.display = 'grid';
      row.style.gridTemplateColumns = SLICE_GRID_COLUMNS;
      row.style.gap = '8px 12px';
      row.style.alignItems = 'center';
      row.style.padding = '6px 0';
      row.style.borderBottom = '1px solid var(--border)';

      row.appendChild(sliceCell(`#${slice.index}`, 'mono'));

      const titleCell = dom('div', 'slice-title-cell');
      titleCell.style.minWidth = '0';
      appendInlineCode(titleCell, slice.title || slice.slice_id || '—');
      if (slice.slice_id && slice.title) {
        const id = dom('div', 'slice-id mono', slice.slice_id);
        id.style.fontSize = '11px';
        id.style.color = 'var(--ink-dim)';
        titleCell.appendChild(id);
      }
      row.appendChild(titleCell);

      const stageCell = dom('div', 'slice-stage-cell');
      const pill = dom('span', `pill ${toneForSlice(slice)}`);
      const dot = dom('span', 'pill-dot');
      dot.setAttribute('aria-hidden', 'true');
      pill.appendChild(dot);
      pill.appendChild(document.createTextNode(slice.status || 'pending'));
      stageCell.appendChild(pill);
      if (slice.stage) {
        const stage = dom('div', 'slice-stage mono', slice.stage);
        stage.style.fontSize = '11px';
        stage.style.color = 'var(--ink-dim)';
        stageCell.appendChild(stage);
      }
      row.appendChild(stageCell);

      const spendCell = dom('div', 'slice-spend mono');
      spendCell.appendChild(
        dom('div', null, `${formatUsd(slice.spent_usd)} · ${formatDuration(slice.duration)}`)
      );
      if (slice.request_id) {
        const link = dom('a', 'slice-link', 'Open →');
        link.href = `#/tickets/${encodeURIComponent(slice.request_id)}`;
        if (typeof navigate === 'function') {
          link.addEventListener('click', (event) => {
            event.preventDefault();
            navigate(`#/tickets/${encodeURIComponent(slice.request_id)}`);
          });
        }
        spendCell.appendChild(link);
      }
      row.appendChild(spendCell);
      section.appendChild(row);
    }
    section.style.marginBottom = '22px';
    return section;
  }

  function renderTimeline(stages) {
    const section = dom('section', 'detail-timeline');
    section.appendChild(dom('h2', 'section-title', `Stage Timeline (${stages.length})`));
    if (stages.length === 0) {
      section.appendChild(buildEmptyState('No stage records yet.'));
      return section;
    }
    const longest = stages.reduce(
      (max, stage) => Math.max(max, parseDurationSeconds(stage.duration)),
      0
    );
    const rows = [];
    for (const stage of stages) {
      const row = dom('button', 'stage-timeline-row');
      row.type = 'button';
      row.style.display = 'grid';
      row.style.gridTemplateColumns = 'minmax(130px, 1.2fr) 88px minmax(120px, 1.4fr) 96px';
      row.style.gap = '10px';
      row.style.alignItems = 'center';
      row.style.width = '100%';
      row.style.textAlign = 'left';
      row.style.background = 'transparent';
      row.style.border = '0';
      row.style.borderLeft = '3px solid transparent';
      row.style.padding = '8px 8px';
      row.style.cursor = 'pointer';
      row.style.color = 'inherit';

      const nameCell = dom('div', 'stage-timeline-name');
      nameCell.appendChild(dom('span', 'mono', stage.stage_name || 'stage'));
      if (stage.attempt && stage.attempt > 1) {
        const attempt = dom('span', 'mono', ` · attempt ${stage.attempt}`);
        attempt.style.color = 'var(--ink-dim)';
        nameCell.appendChild(attempt);
      }
      if (stage.model) {
        const model = dom('div', 'mono', stage.model);
        model.style.fontSize = '11px';
        model.style.color = 'var(--ink-dim)';
        nameCell.appendChild(model);
      }
      row.appendChild(nameCell);

      const statusCell = dom('div', 'stage-timeline-status');
      const pill = dom('span', `pill ${toneForStage(stage)}`);
      const dot = dom('span', 'pill-dot');
      dot.setAttribute('aria-hidden', 'true');
      pill.appendChild(dot);
      pill.appendChild(document.createTextNode(stage.verdict || stage.status || 'queued'));
      statusCell.appendChild(pill);
      row.appendChild(statusCell);

      const durationCell = dom('div', 'stage-timeline-duration');
      const durationText = dom('span', 'mono', formatDuration(stage.duration));
      durationCell.appendChild(durationText);
      const track = dom('div', 'progress-bar');
      track.style.marginTop = '4px';
      track.setAttribute('aria-hidden', 'true');
      const bar = dom('div', 'progress-seg active');
      const pct = barWidthPercent(stage.duration, longest);
      bar.style.width = `${pct}%`;
      track.appendChild(bar);
      durationCell.appendChild(track);
      row.appendChild(durationCell);

      const metaCell = dom('div', 'stage-timeline-meta mono');
      metaCell.style.fontSize = '11.5px';
      metaCell.style.color = 'var(--ink-muted)';
      metaCell.appendChild(dom('div', null, formatCallCount(stage.calls)));
      metaCell.appendChild(dom('div', null, formatUsd(stage.cost_usd)));
      row.appendChild(metaCell);

      row.addEventListener('click', () => selectStage(stage));
      rows.push({ row, stage });
    }
    for (const entry of rows) section.appendChild(entry.row);
    refs.timelineRows = rows;
    return section;
  }

  function updateTimelineHighlight() {
    if (!Array.isArray(refs.timelineRows)) return;
    for (const entry of refs.timelineRows) {
      const active = selectedStage && entry.stage === selectedStage;
      entry.row.style.borderLeft = active ? '3px solid var(--amber)' : '3px solid transparent';
      entry.row.setAttribute('aria-pressed', active ? 'true' : 'false');
    }
  }

  function transcriptLinesForMode(response, mode) {
    if (!response || typeof response !== 'object') return [];
    const text = mode === 'raw' ? toJsonl(response) : toCleanText(response);
    if (text === '') return [];
    return text.split('\n');
  }

  function renderStageLogBody() {
    const body = refs.stageLogBody;
    if (!body) return;
    body.textContent = '';
    if (!selectedStage) {
      body.appendChild(buildEmptyState('Select a stage to view its log.'));
      return;
    }
    if (!selectedStage.stage_id) {
      body.appendChild(buildEmptyState(PRESERVED_SUMMARY_NOTICE));
      return;
    }
    if (!transcriptResponse) {
      body.appendChild(buildEmptyState('Loading stage log…'));
      return;
    }
    const lines = transcriptLinesForMode(transcriptResponse, stageMode);
    const hasChunks =
      (Array.isArray(transcriptResponse.chunks) && transcriptResponse.chunks.length > 0) ||
      (Array.isArray(transcriptResponse.lines) && transcriptResponse.lines.length > 0);
    if (!hasChunks && lines.length === 0) {
      body.appendChild(buildEmptyState(PRESERVED_SUMMARY_NOTICE));
      return;
    }
    if (lines.length === 0) {
      body.appendChild(buildEmptyState('No lines match the current view.'));
      return;
    }
    for (const line of lines) {
      body.appendChild(dom('div', 'log-line', line));
    }
    body.scrollTop = body.scrollHeight;
  }

  function updateModeButtons() {
    if (!refs.modeButtons) return;
    for (const button of refs.modeButtons) {
      const active = button.dataset.mode === stageMode;
      button.classList.toggle('is-active', active);
      button.setAttribute('aria-pressed', active ? 'true' : 'false');
    }
  }

  function selectStage(stage) {
    selectedStage = stage || null;
    transcriptResponse = null;
    updateTimelineHighlight();
    if (refs.stageLogTitle) {
      refs.stageLogTitle.textContent = selectedStage
        ? `${selectedStage.stage_name || 'stage'}${selectedStage.attempt > 1 ? ` · attempt ${selectedStage.attempt}` : ''}`
        : 'No stage selected';
    }
    if (refs.stageLogContainer) {
      refs.stageLogContainer.textContent = '';
    }
    if (refs.expandButton) {
      refs.expandButton.disabled = !(selectedStage && selectedStage.stage_id);
    }
    renderStageLogBody();
    if (!selectedStage || !selectedStage.stage_id) return;
    const stageId = selectedStage.stage_id;
    const fetchToken = ++transcriptToken;
    getJson(
      `/api/runs/${encodeURIComponent(requestId)}/transcript/${encodeURIComponent(stageId)}.json`
    )
      .then((response) => {
        if (destroyed || fetchToken !== transcriptToken || selectedStage?.stage_id !== stageId) return;
        transcriptResponse = response && typeof response === 'object' ? response : null;
        if (refs.stageLogContainer && transcriptResponse?.container_name) {
          refs.stageLogContainer.textContent = transcriptResponse.container_name;
          refs.stageLogContainer.title = transcriptResponse.proxy_container_name
            ? `Proxy: ${transcriptResponse.proxy_container_name}`
            : '';
        }
        renderStageLogBody();
      })
      .catch((error) => {
        if (destroyed || fetchToken !== transcriptToken) return;
        if (isAborted(error)) return;
        transcriptResponse = null;
        if (!refs.stageLogBody) return;
        refs.stageLogBody.textContent = '';
        const node = buildErrorState(error, {
          message: 'Stage log unavailable. Showing the preserved summary state.',
        });
        if (node) refs.stageLogBody.appendChild(node);
      });
  }

  function renderStageLogPanel() {
    const panel = dom('section', 'stage-log-panel');
    panel.style.background = 'var(--surface)';
    panel.style.border = '1px solid var(--border)';
    panel.style.borderRadius = 'var(--radius-md)';
    panel.style.padding = '14px 16px';
    const head = dom('div', 'stage-log-head');
    head.style.display = 'flex';
    head.style.alignItems = 'center';
    head.style.gap = '8px';
    head.style.flexWrap = 'wrap';
    head.appendChild(dom('h2', 'section-title', 'Stage Log'));
    const title = dom('span', 'stage-log-title mono');
    head.appendChild(title);
    const container = dom('span', 'stage-log-container mono');
    container.style.fontSize = '11px';
    container.style.color = 'var(--ink-dim)';
    head.appendChild(container);

    const controls = dom('div', 'stage-log-controls');
    controls.style.display = 'flex';
    controls.style.gap = '6px';
    controls.style.flexWrap = 'wrap';
    const modeGroup = dom('div', 'seg-group');
    modeGroup.setAttribute('role', 'group');
    modeGroup.setAttribute('aria-label', 'Stage log format');
    const modeButtons = [];
    for (const [value, label] of [
      ['clean', 'Clean'],
      ['raw', 'Raw JSONL'],
    ]) {
      const button = dom('button', 'seg-btn', label);
      button.type = 'button';
      button.dataset.mode = value;
      button.addEventListener('click', () => {
        stageMode = value;
        updateModeButtons();
        renderStageLogBody();
      });
      modeButtons.push(button);
      modeGroup.appendChild(button);
    }
    controls.appendChild(modeGroup);
    const expand = buildExpandButton({
      onClick: () => {
        if (typeof openLogReader !== 'function' || !selectedStage || !selectedStage.stage_id) return;
        openLogReader({
          requestId,
          stageId: selectedStage.stage_id,
          stageName: selectedStage.stage_name || 'stage',
          ticketName: data?.ticket_name || requestId,
          summary,
          containerName: transcriptResponse?.container_name || '',
          proxyContainerName: transcriptResponse?.proxy_container_name || '',
          runtime: transcriptResponse?.runtime || '',
        });
      },
    });
    controls.appendChild(expand);
    head.appendChild(controls);
    panel.appendChild(head);

    const body = dom('div', 'stage-log-body console-modal-body');
    body.style.maxHeight = '320px';
    body.style.overflow = 'auto';
    body.style.overscrollBehavior = 'contain';
    body.style.background = 'var(--term-bg)';
    body.style.borderRadius = 'var(--radius-sm)';
    body.style.padding = '10px 12px';
    body.style.marginTop = '10px';
    body.style.whiteSpace = 'pre-wrap';
    panel.appendChild(body);

    refs.stageLogTitle = title;
    refs.stageLogContainer = container;
    refs.stageLogBody = body;
    refs.expandButton = expand;
    refs.modeButtons = modeButtons;
    return panel;
  }

  function renderProvenance(detail) {
    const panel = dom('section', 'run-provenance');
    panel.style.background = 'var(--surface)';
    panel.style.border = '1px solid var(--border)';
    panel.style.borderRadius = 'var(--radius-md)';
    panel.style.padding = '14px 16px';
    panel.appendChild(dom('h2', 'section-title', 'Run Provenance'));
    const rows = dom('div', 'provenance-rows');
    const spend = detail.total_spend_usd ?? detail.spend?.cost_usd;
    rows.appendChild(provenanceRow('Request ID', detail.request_id || '—'));
    rows.appendChild(provenanceRow('Runtime', detail.workflow_type || '—'));
    rows.appendChild(provenanceRow('Rolled-up spend', formatUsd(spend)));
    rows.appendChild(provenanceRow('Duration', formatDuration(detail.duration)));
    rows.appendChild(provenanceRow('Last updated', detail.age || '—'));
    rows.appendChild(
      provenanceRow('Queue', `${detail.queue || '—'} / ${detail.sub_status || '—'}`)
    );
    rows.appendChild(provenanceRow('Risk tier', detail.risk_tier || '—'));
    if (detail.slice_index && detail.slice_total) {
      rows.appendChild(
        provenanceRow(
          'Slice',
          `${detail.slice_index}/${detail.slice_total}${detail.slice_id ? ` · ${detail.slice_id}` : ''}`
        )
      );
    }
    panel.appendChild(rows);
    return panel;
  }

  function renderEscalation(escalation) {
    const box = dom('div', 'escalation-box');
    const iterations = Number(escalation.iterations) || 0;
    box.appendChild(
      dom(
        'h3',
        null,
        `Escalated at gate ${escalation.gate || '—'} (${iterations} iteration${iterations === 1 ? '' : 's'})`
      )
    );
    if (Array.isArray(escalation.defects) && escalation.defects.length > 0) {
      const list = dom('ul', 'defect-list');
      for (const defect of escalation.defects) list.appendChild(dom('li', null, defect));
      box.appendChild(list);
    }
    if (escalation.resolve_command) {
      const controls = dom('div', 'action-controls');
      const chip = dom('code', 'cmd-chip', escalation.resolve_command);
      controls.appendChild(chip);
      const copy = dom('button', 'ghost-btn', 'Copy resolve CLI');
      copy.type = 'button';
      copy.addEventListener('click', async () => {
        const copied = await copyToClipboard(escalation.resolve_command);
        if (typeof onToast === 'function') onToast(copied ? 'Resolve command copied' : 'Copy failed');
      });
      controls.appendChild(copy);
      box.appendChild(controls);
    }
    return box;
  }

  function renderDetail(detail) {
    clearRoot();
    data = detail;
    selectedStage = null;
    transcriptResponse = null;
    stageMode = 'clean';
    root = dom('div', 'detail-view');

    const header = dom('header', 'detail-header');
    header.style.display = 'flex';
    header.style.flexWrap = 'wrap';
    header.style.gap = '12px';
    header.style.alignItems = 'center';
    header.style.marginBottom = '18px';
    const back = dom('button', 'ghost-btn', '← Back');
    back.type = 'button';
    back.addEventListener('click', () => {
      if (typeof navigate === 'function') navigate('#/');
      else if (typeof history !== 'undefined' && typeof history.back === 'function') history.back();
    });
    header.appendChild(back);
    const titleWrap = dom('div', 'detail-title-wrap');
    titleWrap.appendChild(
      buildTicketIdentity(detail.ticket_name || detail.request_id || 'run', summary || '')
    );
    header.appendChild(titleWrap);
    const statusTone = toneForSlice({ status: detail.sub_status || detail.status || '' });
    const status = dom('span', `pill ${statusTone}`);
    const dot = dom('span', 'pill-dot');
    dot.setAttribute('aria-hidden', 'true');
    status.appendChild(dot);
    status.appendChild(document.createTextNode(detail.sub_status || detail.queue || 'run'));
    header.appendChild(status);
    const meta = dom('div', 'detail-header-meta mono');
    meta.style.display = 'flex';
    meta.style.gap = '12px';
    meta.style.flexWrap = 'wrap';
    meta.style.fontSize = '11.5px';
    meta.style.color = 'var(--ink-muted)';
    meta.appendChild(dom('span', null, `Request ${detail.request_id || '—'}`));
    meta.appendChild(dom('span', null, formatUsd(detail.total_spend_usd ?? detail.spend?.cost_usd)));
    meta.appendChild(
      dom(
        'span',
        null,
        `${Array.isArray(detail.slices) ? detail.slices.length : 0} slice${Array.isArray(detail.slices) && detail.slices.length === 1 ? '' : 's'}`
      )
    );
    meta.appendChild(dom('span', null, `Updated ${detail.age || '—'}`));
    header.appendChild(meta);
    root.appendChild(header);

    if (detail.escalation) root.appendChild(renderEscalation(detail.escalation));

    const columns = dom('div', 'ticket-detail');
    const left = dom('div', 'detail-main');
    left.style.minWidth = '0';
    left.appendChild(renderSlices(Array.isArray(detail.slices) ? detail.slices : []));
    left.appendChild(renderTimeline(Array.isArray(detail.stages) ? detail.stages : []));
    columns.appendChild(left);

    const rail = dom('div', 'detail-rail');
    rail.appendChild(renderStageLogPanel());
    rail.appendChild(renderProvenance(detail));
    columns.appendChild(rail);
    root.appendChild(columns);

    if (mount) {
      mount.textContent = '';
      mount.appendChild(root);
    }

    const stages = Array.isArray(detail.stages) ? detail.stages : [];
    const initial =
      stages.find((stage) => String(stage.status || '').toLowerCase() === 'active') ||
      stages[0] ||
      null;
    updateModeButtons();
    if (initial) selectStage(initial);
    else {
      updateTimelineHighlight();
      renderStageLogBody();
    }
    if (typeof onLoaded === 'function') onLoaded(detail);
  }

  async function load() {
    const requestToken = ++token;
    renderLoading();
    try {
      const detail = await getJson(`/api/runs/${encodeURIComponent(requestId)}`);
      if (destroyed || requestToken !== token) return;
      if (!detail || typeof detail !== 'object') {
        renderDetail({ request_id: requestId, stages: [], slices: [] });
        return;
      }
      renderDetail(detail);
    } catch (error) {
      if (destroyed || requestToken !== token) return;
      if (isAborted(error)) return;
      clearRoot();
      root = dom('div', 'detail-view');
      root.appendChild(
        buildErrorState(error, { message: 'Unable to load this ticket. Showing the last known state.' })
      );
      if (mount) {
        mount.textContent = '';
        mount.appendChild(root);
      }
    }
  }

  function destroy() {
    destroyed = true;
    token += 1;
    transcriptToken += 1;
    clearRoot();
  }

  return { load, destroy, selectStage };
}
