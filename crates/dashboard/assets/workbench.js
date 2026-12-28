/* MAMBO Pipeline Workbench — 3-level drill-down client
 * Level 1: Overview (Epics + Standalone entry points)
 * Level 2: Epic Drill-Down (Interactive SVG DAG + Sub-Tickets + Spawned Slices)
 * Level 3: Slide-Over Inspector Drawer (Native <dialog> + inline live transcript)
 */
(() => {
  'use strict';

  const POLL_MS = 4000;
  const appEl = document.getElementById('app');
  const breadcrumbsEl = document.getElementById('breadcrumbs');
  const livePillEl = document.getElementById('live-pill');
  const liveLabelEl = document.getElementById('live-label');
  const toastEl = document.getElementById('toast');

  const dialogEl = document.getElementById('inspector-dialog');
  const inspectorTitleEl = document.getElementById('inspector-title');
  const inspectorSubtitleEl = document.getElementById('inspector-subtitle');
  const inspectorBodyEl = document.getElementById('inspector-body');
  const inspectorBackEl = document.getElementById('inspector-back');
  const inspectorCloseEl = document.getElementById('inspector-close');
  const inspectorLegacyLinkEl = document.getElementById('inspector-legacy-link');

  const state = {
    route: parseRoute(),
    filter: 'all',
    search: '',
    overview: null,
    program: null,
    inspectorStack: [],
    inspectorData: null,
    openTranscripts: {}, // stage_id -> TranscriptTailResponse
    toastTimer: null,
    pollTimer: null,
  };

  // -------------------------------------------------------------------------
  // Theme toggle (dark default, light optional, persisted in localStorage)
  // -------------------------------------------------------------------------
  const themeBtn = document.getElementById('theme-toggle');
  const savedTheme = localStorage.getItem('mambo-theme');
  if (savedTheme === 'light' || savedTheme === 'dark') {
    document.documentElement.setAttribute('data-theme', savedTheme);
  }
  themeBtn.addEventListener('click', () => {
    const current = document.documentElement.getAttribute('data-theme') || 'dark';
    const next = current === 'dark' ? 'light' : 'dark';
    document.documentElement.setAttribute('data-theme', next);
    localStorage.setItem('mambo-theme', next);
  });

  // -------------------------------------------------------------------------
  // Fallback for dialog[closedby="any"] in browsers without closedBy support
  // (Modern Web Guidance dialog fallback)
  // -------------------------------------------------------------------------
  if (!('closedBy' in HTMLDialogElement.prototype)) {
    const isOutside = (e, dlg) => {
      const r = dlg.getBoundingClientRect();
      return e.clientX < r.left || e.clientX > r.right || e.clientY < r.top || e.clientY > r.bottom;
    };
    let pressedOutside = false;
    dialogEl.addEventListener('pointerdown', (e) => {
      pressedOutside = isOutside(e, dialogEl);
    });
    dialogEl.addEventListener('pointerup', (e) => {
      if (pressedOutside && isOutside(e, dialogEl)) {
        dialogEl.close();
      }
    });
  }

  inspectorCloseEl.addEventListener('click', () => dialogEl.close());
  dialogEl.addEventListener('close', () => {
    state.inspectorStack = [];
    state.inspectorData = null;
    state.openTranscripts = {};
  });
  inspectorBackEl.addEventListener('click', () => {
    if (state.inspectorStack.length > 1) {
      state.inspectorStack.pop();
      const prevId = state.inspectorStack[state.inspectorStack.length - 1];
      loadInspector(prevId, false);
    }
  });

  // -------------------------------------------------------------------------
  // Routing (#/ or #/programs/<id>)
  // -------------------------------------------------------------------------
  function parseRoute() {
    const hash = window.location.hash || '#/';
    const progMatch = hash.match(/^#\/programs\/([0-9a-fA-F-]+)$/);
    if (progMatch) {
      return { view: 'program', programId: progMatch[1] };
    }
    return { view: 'overview' };
  }

  window.addEventListener('hashchange', () => {
    state.route = parseRoute();
    state.program = null;
    renderLoading();
    fetchActiveView(true);
  });

  // -------------------------------------------------------------------------
  // Helpers
  // -------------------------------------------------------------------------
  function esc(val) {
    return String(val ?? '')
      .replace(/&/g, '&amp;')
      .replace(/</g, '&lt;')
      .replace(/>/g, '&gt;')
      .replace(/"/g, '&quot;')
      .replace(/'/g, '&#39;');
  }

  function fmtUsd(v) {
    const n = Number(v || 0);
    return '$' + n.toFixed(2);
  }

  function showToast(msg) {
    toastEl.textContent = msg;
    toastEl.classList.add('visible');
    clearTimeout(state.toastTimer);
    state.toastTimer = setTimeout(() => toastEl.classList.remove('visible'), 2200);
  }

  async function copyText(text) {
    try {
      await navigator.clipboard.writeText(text);
      showToast('Copied CLI command');
    } catch {
      showToast('Copy failed — select manually');
    }
  }

  function setLiveStatus(ok, label) {
    livePillEl.classList.toggle('stale', !ok);
    liveLabelEl.textContent = label;
  }

  function renderLoading() {
    appEl.innerHTML =
      '<div class="loading-state"><div class="spinner" aria-hidden="true"></div><p>Loading…</p></div>';
  }

  // -------------------------------------------------------------------------
  // Data fetching & polling
  // -------------------------------------------------------------------------
  async function fetchActiveView(initial = false) {
    try {
      if (state.route.view === 'program') {
        const res = await fetch(`/api/programs/${encodeURIComponent(state.route.programId)}`);
        if (!res.ok) throw new Error(`HTTP ${res.status}`);
        state.program = await res.json();
        renderProgramView(state.program);
      } else {
        const res = await fetch('/api/overview');
        if (!res.ok) throw new Error(`HTTP ${res.status}`);
        state.overview = await res.json();
        renderOverview(state.overview);
      }

      // Also refresh open inspector drawer if open
      if (dialogEl.open && state.inspectorStack.length > 0) {
        const currentId = state.inspectorStack[state.inspectorStack.length - 1];
        await loadInspector(currentId, false, true);
      }

      setLiveStatus(true, 'Live');
    } catch (err) {
      setLiveStatus(false, 'Reconnecting');
      if (initial) {
        appEl.innerHTML = `<div class="empty-state"><p>Failed to load pipeline data: ${esc(err.message)}</p></div>`;
      }
    }
  }

  function schedulePoll() {
    clearTimeout(state.pollTimer);
    state.pollTimer = setTimeout(async () => {
      if (document.visibilityState === 'visible') {
        await fetchActiveView(false);
      }
      schedulePoll();
    }, POLL_MS);
  }

  document.addEventListener('visibilitychange', () => {
    if (document.visibilityState === 'visible') {
      fetchActiveView(false);
    }
  });

  // -------------------------------------------------------------------------
  // Level 1: Overview
  // -------------------------------------------------------------------------
  function matchesFilter(status, name, extra) {
    if (state.filter !== 'all') {
      if (state.filter === 'active' && status !== 'active' && status !== 'planning') return false;
      if (state.filter === 'needs-move' && status !== 'needs-move' && status !== 'paused') return false;
      if (state.filter === 'completed' && status !== 'completed') return false;
      if (state.filter === 'failed' && status !== 'failed') return false;
    }
    if (state.search.trim()) {
      const q = state.search.trim().toLowerCase();
      const hay = `${name} ${extra || ''}`.toLowerCase();
      if (!hay.includes(q)) return false;
    }
    return true;
  }

  function renderOverview(data) {
    breadcrumbsEl.innerHTML = '<span class="crumb-sep">/</span><span class="crumb-current">Overview</span>';

    const c = data.counts;
    const filteredPrograms = data.programs.filter((p) =>
      matchesFilter(p.status, p.ticket_name, p.purpose)
    );
    const filteredStandalone = data.standalone.filter((s) =>
      matchesFilter(s.status, s.ticket_name, s.ticket_path)
    );

    const needsMoveHtml = data.needs_move.length
      ? `
      <section class="action-strip" aria-label="Items needing your move">
        <div class="action-strip-head">
          <div class="action-strip-title">
            <span class="pill-dot"></span>
            Needs your move (${data.needs_move.length})
          </div>
        </div>
        <div class="action-list">
          ${data.needs_move
            .map(
              (item, idx) => `
            <div class="action-row">
              <div class="action-info">
                <span class="action-title">${esc(item.title)}</span>
                <span class="action-sub">${esc(item.subtitle)} · ${esc(item.age)}</span>
              </div>
              <div class="action-controls">
                <code class="cmd-chip" title="${esc(item.command)}">${esc(item.command)}</code>
                <button type="button" class="btn btn-copy" data-copy-idx="${idx}">Copy CLI</button>
                ${
                  item.program_id
                    ? `<a class="ghost-btn" href="#/programs/${esc(item.program_id)}">Open Epic →</a>`
                    : `<button type="button" class="ghost-btn btn-inspect" data-inspect="${esc(item.request_id)}">Inspect</button>`
                }
              </div>
            </div>
          `
            )
            .join('')}
        </div>
      </section>`
      : '';

    const epicsHtml = filteredPrograms.length
      ? `<div class="epics-grid">
          ${filteredPrograms
            .map((p) => {
              const total = Math.max(p.member_total, 1);
              const pctDone = (p.member_merged / total) * 100;
              const pctActive = (p.member_active / total) * 100;
              const pctEsc = (p.member_escalated / total) * 100;
              const pillTone =
                p.status === 'completed'
                  ? 'done'
                  : p.status === 'failed'
                  ? 'danger'
                  : p.status === 'needs-move' || p.status === 'paused'
                  ? 'attention'
                  : 'active';

              const lanesHtml = p.active_members.length
                ? `<div class="active-lanes-row">
                    ${p.active_members
                      .map(
                        (m) => `
                      <span class="lane-chip">
                        <span>${esc(m.member_id)}</span>
                        <span class="stage-tag">${esc(m.live_stage || m.position)}${
                          m.calls > 0 ? ` · ${m.calls} calls` : ''
                        }</span>
                      </span>`
                      )
                      .join('')}
                  </div>`
                : '';

              return `
                <article class="epic-card status-${esc(p.status)}" data-program-id="${esc(p.program_id)}" tabindex="0" role="link">
                  <div class="epic-card-head">
                    <div class="epic-name">${esc(p.ticket_name)}</div>
                    <span class="pill ${pillTone}"><span class="pill-dot"></span>${esc(p.status_label)}</span>
                  </div>
                  ${p.purpose ? `<p class="epic-purpose">${esc(p.purpose)}</p>` : ''}
                  ${
                    p.member_total > 0
                      ? `<div class="progress-bar" title="${p.member_merged} of ${p.member_total} tickets merged">
                          <div class="progress-seg done" style="width:${pctDone}%"></div>
                          <div class="progress-seg active" style="width:${pctActive}%"></div>
                          <div class="progress-seg danger" style="width:${pctEsc}%"></div>
                        </div>`
                      : ''
                  }
                  ${lanesHtml}
                  ${
                    p.board_error
                      ? `<p class="action-sub" style="color:var(--vermilion)">${esc(p.board_error)}</p>`
                      : ''
                  }
                  <div class="epic-card-foot">
                    <span class="mono">${
                      p.member_total > 0
                        ? `${p.member_merged}/${p.member_total} merged`
                        : 'Planning phase'
                    }</span>
                    <span class="mono">${fmtUsd(p.spent_usd)}${
                      p.envelope_budget_usd > 0 ? ` / ${fmtUsd(p.envelope_budget_usd)}` : ''
                    }</span>
                    <span>${esc(p.age)}</span>
                  </div>
                </article>
              `;
            })
            .join('')}
        </div>`
      : `<div class="empty-state">No epics match the current filter.</div>`;

    const standaloneHtml = filteredStandalone.length
      ? `
      <div class="table-wrap">
        <table class="data-table">
          <thead>
            <tr>
              <th>Ticket</th>
              <th>Status</th>
              <th>Live Stage</th>
              <th>Slices</th>
              <th>Spend</th>
              <th>Updated</th>
            </tr>
          </thead>
          <tbody>
            ${filteredStandalone
              .map((s) => {
                const tone =
                  s.status === 'completed'
                    ? 'done'
                    : s.status === 'failed'
                    ? 'danger'
                    : s.status === 'needs-move'
                    ? 'attention'
                    : 'active';
                return `
                  <tr data-inspect="${esc(s.request_id)}">
                    <td>
                      <div style="font-weight:600">${esc(s.ticket_name)}</div>
                      <div class="mono" style="font-size:11px;color:var(--ink-dim)">${esc(s.short_id)} · ${esc(s.risk_tier)}</div>
                    </td>
                    <td><span class="pill ${tone}"><span class="pill-dot"></span>${esc(s.status_label)}</span></td>
                    <td class="mono" style="font-size:12px;color:var(--ink-muted)">${
                      s.live_stage
                        ? `${esc(s.live_stage)}${s.live_calls > 0 ? ` · ${s.live_calls} calls` : ''}`
                        : '—'
                    }</td>
                    <td class="mono">${s.child_count}</td>
                    <td class="mono">${fmtUsd(s.spent_usd)}</td>
                    <td style="color:var(--ink-muted)">${esc(s.age)}</td>
                  </tr>`;
              })
              .join('')}
          </tbody>
        </table>
      </div>`
      : `<div class="empty-state">No standalone tickets match the current filter.</div>`;

    appEl.innerHTML = `
      <section class="kpi-grid" aria-label="Factory summary">
        <div class="kpi-card">
          <div class="kpi-label">Active Worker Lanes</div>
          <div class="kpi-value ${c.active_lanes > 0 ? 'amber' : ''}">${c.active_lanes}</div>
          <div class="kpi-sub">${c.active} active entry point${c.active === 1 ? '' : 's'}</div>
        </div>
        <div class="kpi-card ${c.needs_move > 0 ? 'attention' : ''}">
          <div class="kpi-label">Needs Your Move</div>
          <div class="kpi-value ${c.needs_move > 0 ? 'amber' : 'emerald'}">${c.needs_move}</div>
          <div class="kpi-sub">${
            c.needs_move > 0 ? 'Human gate or escalation parked' : 'Pipeline running autonomously'
          }</div>
        </div>
        <div class="kpi-card">
          <div class="kpi-label">Entry Points</div>
          <div class="kpi-value">${c.total_entry_points}</div>
          <div class="kpi-sub">${data.programs.length} epics · ${data.standalone.length} standalone</div>
        </div>
        <div class="kpi-card">
          <div class="kpi-label">Factory Spend</div>
          <div class="kpi-value">${fmtUsd(data.total_spend_usd)}</div>
          <div class="kpi-sub">${c.completed} completed · ${c.failed} failed/abandoned</div>
        </div>
      </section>

      ${needsMoveHtml}

      <div class="toolbar">
        <div class="seg-group" role="tablist" aria-label="Filter by status">
          ${[
            ['all', 'All', c.total_entry_points],
            ['active', 'Active', c.active],
            ['needs-move', 'Needs move', c.needs_move],
            ['completed', 'Completed', c.completed],
            ['failed', 'Failed', c.failed],
          ]
            .map(
              ([key, label, count]) => `
            <button type="button" class="seg-btn ${state.filter === key ? 'is-active' : ''}" data-filter="${key}">
              ${label} <span class="seg-count">${count}</span>
            </button>`
            )
            .join('')}
        </div>
        <input type="search" class="search-input" id="overview-search" placeholder="Filter epics or tickets…" value="${esc(state.search)}" aria-label="Filter epics or tickets">
      </div>

      <div class="section-head">
        <h2 class="section-title">Epics & Programs (${filteredPrograms.length})</h2>
      </div>
      ${epicsHtml}

      <div class="section-head">
        <h2 class="section-title">Standalone Tickets (${filteredStandalone.length})</h2>
      </div>
      ${standaloneHtml}
    `;

    // Wire events
    appEl.querySelectorAll('[data-filter]').forEach((btn) => {
      btn.addEventListener('click', () => {
        state.filter = btn.getAttribute('data-filter');
        renderOverview(state.overview);
      });
    });

    const searchInput = document.getElementById('overview-search');
    if (searchInput) {
      searchInput.addEventListener('input', (e) => {
        state.search = e.target.value;
        renderOverview(state.overview);
        const refocus = document.getElementById('overview-search');
        if (refocus) {
          refocus.focus();
          refocus.setSelectionRange(refocus.value.length, refocus.value.length);
        }
      });
    }

    appEl.querySelectorAll('.epic-card').forEach((card) => {
      const go = () => {
        window.location.hash = `#/programs/${card.getAttribute('data-program-id')}`;
      };
      card.addEventListener('click', go);
      card.addEventListener('keydown', (e) => {
        if (e.key === 'Enter' || e.key === ' ') {
          e.preventDefault();
          go();
        }
      });
    });

    appEl.querySelectorAll('[data-inspect]').forEach((el) => {
      el.addEventListener('click', () => openInspector(el.getAttribute('data-inspect')));
    });

    appEl.querySelectorAll('.btn-copy').forEach((btn) => {
      btn.addEventListener('click', (e) => {
        e.stopPropagation();
        const idx = Number(btn.getAttribute('data-copy-idx'));
        if (data.needs_move[idx]) copyText(data.needs_move[idx].command);
      });
    });
  }

  // -------------------------------------------------------------------------
  // Level 2: Epic Drill-Down (Visual DAG + Sub-Tickets + Spawned Slices)
  // -------------------------------------------------------------------------
  function computeDagLayout(members, edges) {
    // edge.from depends on edge.to => layer(from) >= layer(to) + 1
    const byId = new Map(members.map((m) => [m.member_id, m]));
    const depth = new Map(members.map((m) => [m.member_id, 0]));

    for (let i = 0; i < members.length; i++) {
      let changed = false;
      for (const e of edges) {
        if (depth.has(e.from) && depth.has(e.to)) {
          const next = depth.get(e.to) + 1;
          if (next > depth.get(e.from)) {
            depth.set(e.from, next);
            changed = true;
          }
        }
      }
      if (!changed) break;
    }

    const columns = new Map();
    for (const m of members) {
      const col = depth.get(m.member_id) || 0;
      if (!columns.has(col)) columns.set(col, []);
      columns.get(col).push(m);
    }

    const colKeys = Array.from(columns.keys()).sort((a, b) => a - b);
    const NODE_W = 244;
    const NODE_H = 104;
    const COL_GAP = 72;
    const ROW_GAP = 18;
    const PAD = 12;

    const maxRows = Math.max(1, ...Array.from(columns.values()).map((c) => c.length));
    const totalH = maxRows * NODE_H + (maxRows - 1) * ROW_GAP + PAD * 2;
    const totalW = colKeys.length * NODE_W + Math.max(0, colKeys.length - 1) * COL_GAP + PAD * 2;

    const pos = new Map();
    colKeys.forEach((colKey, colIdx) => {
      const colMembers = columns.get(colKey);
      const colH = colMembers.length * NODE_H + (colMembers.length - 1) * ROW_GAP;
      const startY = (totalH - colH) / 2;
      colMembers.forEach((m, rowIdx) => {
        pos.set(m.member_id, {
          x: PAD + colIdx * (NODE_W + COL_GAP),
          y: startY + rowIdx * (NODE_H + ROW_GAP),
          w: NODE_W,
          h: NODE_H,
          member: byId.get(m.member_id),
        });
      });
    });

    return { pos, totalW, totalH };
  }

  function renderProgramView(prog) {
    breadcrumbsEl.innerHTML = `
      <span class="crumb-sep">/</span>
      <a href="#/">Overview</a>
      <span class="crumb-sep">/</span>
      <span class="crumb-current">${esc(prog.ticket_name)}</span>
    `;

    const mergedCount = prog.members.filter((m) => m.position === 'merged').length;
    const activeCount = prog.members.filter((m) => m.status_tone === 'active').length;
    const heroTone =
      prog.status === 'completed'
        ? 'done'
        : prog.status === 'failed'
        ? 'danger'
        : prog.status === 'needs-move' || prog.status === 'paused'
        ? 'attention'
        : 'active';

    // Build visual DAG
    let dagSectionHtml = '';
    if (prog.members.length > 0) {
      const { pos, totalW, totalH } = computeDagLayout(prog.members, prog.edges);
      const edgePaths = prog.edges
        .map((e) => {
          const src = pos.get(e.to); // upstream dependency
          const dst = pos.get(e.from); // downstream dependent
          if (!src || !dst) return '';
          const x1 = src.x + src.w;
          const y1 = src.y + src.h / 2;
          const x2 = dst.x;
          const y2 = dst.y + dst.h / 2;
          const cx = (x1 + x2) / 2;
          const cls =
            src.member.position === 'merged'
              ? dst.member.status_tone === 'active'
                ? 'dag-edge active'
                : 'dag-edge done'
              : 'dag-edge';
          return `<path class="${cls}" d="M ${x1} ${y1} C ${cx} ${y1}, ${cx} ${y2}, ${x2} ${y2}" />`;
        })
        .join('');

      const nodesHtml = prog.members
        .map((m) => {
          const p = pos.get(m.member_id);
          const stageLabel = m.live_stage
            ? `${m.live_stage.stage_name}${m.live_stage.calls > 0 ? ` · ${m.live_stage.calls}c` : ''}`
            : m.position_label;
          return `
            <div class="dag-node tone-${esc(m.status_tone)}" style="left:${p.x}px;top:${p.y}px" data-member-jump="${esc(m.member_id)}" title="Click to inspect ${esc(m.member_id)}">
              <div class="dag-node-top">
                <span class="dag-node-id">${esc(m.member_id)}</span>
                <span class="pill ${esc(m.status_tone)}"><span class="pill-dot"></span>${esc(stageLabel)}</span>
              </div>
              <div class="dag-node-title">${esc(m.title)}</div>
              <div class="dag-node-foot">
                <span>${m.slices.length} slice${m.slices.length === 1 ? '' : 's'}</span>
                <span>${fmtUsd(m.spent_usd)} / ${fmtUsd(m.budget_usd)}</span>
              </div>
            </div>`;
        })
        .join('');

      dagSectionHtml = `
        <section class="dag-panel" aria-label="Execution DAG">
          <div class="dag-panel-head">
            <h2 class="section-title">Execution DAG & Parallel Lanes</h2>
            <span class="mono" style="font-size:11.5px;color:var(--ink-dim)">Click any ticket node to inspect</span>
          </div>
          <div class="dag-canvas" style="width:${totalW}px;height:${totalH}px">
            <svg class="dag-svg" width="${totalW}" height="${totalH}">${edgePaths}</svg>
            ${nodesHtml}
          </div>
        </section>`;
    }

    // Build member ticket cards + spawned slices
    const membersHtml = prog.members.length
      ? `<div class="members-list">
          ${prog.members
            .map((m) => {
              const liveHtml = m.live_stage
                ? `<div class="live-stage-pill ${esc(m.live_stage.state)}">
                    <span class="pill-dot"></span>
                    <span>${esc(m.live_stage.stage_name)}</span>
                    ${m.live_stage.calls > 0 ? `<span>· ${m.live_stage.calls} calls</span>` : ''}
                    <span>· ${esc(m.live_stage.elapsed)}</span>
                    ${m.live_stage.model ? `<span style="opacity:0.75">· ${esc(m.live_stage.model)}</span>` : ''}
                  </div>`
                : '';

              const waitingHtml =
                m.waiting_kind === 'human'
                  ? `<div class="member-waiting human">
                      <span><strong>Your move:</strong> ${esc(m.waiting_text)}</span>
                      ${
                        m.waiting_action
                          ? `<div class="action-controls">
                              <code class="cmd-chip">${esc(m.waiting_action)}</code>
                              <button type="button" class="btn btn-copy-raw" data-copy-text="${esc(m.waiting_action)}">Copy CLI</button>
                            </div>`
                          : ''
                      }
                    </div>`
                  : m.waiting_kind === 'machine'
                  ? `<div class="member-waiting">
                      <span>${esc(m.waiting_text)}</span>
                      <span class="mono">Last activity: ${esc(m.last_activity_age)}</span>
                    </div>`
                  : '';

              const slicesHtml = m.slices.length
                ? `<div class="slices-wrap">
                    <div class="slices-label">Spawned Execution Slices (${m.slices.length})</div>
                    ${m.slices
                      .map(
                        (sl) => `
                      <div class="slice-row" data-inspect="${esc(sl.request_id)}">
                        <div class="slice-left">
                          <span class="slice-idx">Slice ${sl.index}</span>
                          <span class="slice-id">${esc(sl.short_id)}</span>
                          <span class="pill ${
                            sl.outcome_status === 'accepted'
                              ? 'done'
                              : sl.outcome_status === 'escalated' || sl.outcome_status === 'rejected'
                              ? 'danger'
                              : 'active'
                          }">${esc(sl.outcome_status)}</span>
                        </div>
                        <div class="stage-track">
                          ${
                            sl.stages.length
                              ? sl.stages
                                  .map(
                                    (st) => `
                                <span class="stage-chip ${esc(st.status)}">
                                  ${esc(st.name)}${
                                      st.status === 'active' && sl.live_stage && sl.live_stage.calls > 0
                                        ? ` · ${sl.live_stage.calls}c`
                                        : ''
                                    }
                                </span>`
                                  )
                                  .join('')
                              : `<span class="stage-chip">queued</span>`
                          }
                        </div>
                        <div class="slice-right">
                          <span>${fmtUsd(sl.spent_usd)}</span>
                          <span>${esc(sl.age || 'now')}</span>
                          <span>Inspect →</span>
                        </div>
                      </div>`
                      )
                      .join('')}
                  </div>`
                : '';

              const priorHtml = m.prior_takes.length
                ? `<details class="details-block">
                    <summary>${m.prior_takes.length} prior attempt${m.prior_takes.length === 1 ? '' : 's'}</summary>
                    <div class="timeline-list">
                      ${m.prior_takes
                        .map(
                          (pt) => `
                        <div class="timeline-item">
                          <span class="mono">Attempt #${pt.attempt + 1} · ${esc(pt.short_id)} (${esc(pt.state)})</span>
                          <button type="button" class="ghost-btn" data-inspect="${esc(pt.planning_request_id)}">Inspect</button>
                        </div>`
                        )
                        .join('')}
                    </div>
                  </details>`
                : '';

              const inspectTarget = m.execution_request_id || m.planning_request_id;
              return `
                <article class="member-card tone-${esc(m.status_tone)}" id="member-${esc(m.member_id)}">
                  <div class="member-head">
                    <div>
                      <div class="member-id-row">
                        <span class="member-id">${esc(m.member_id)}</span>
                        <span class="pill ${esc(m.status_tone)}"><span class="pill-dot"></span>${esc(m.position_label)}</span>
                        ${
                          m.depends_on.length
                            ? `<span class="mono" style="font-size:11px;color:var(--ink-dim)">depends on ${esc(m.depends_on.join(', '))}</span>`
                            : `<span class="mono" style="font-size:11px;color:var(--ink-dim)">root</span>`
                        }
                      </div>
                      <p class="member-title">${esc(m.title)}</p>
                    </div>
                    <div class="member-right">
                      ${liveHtml}
                      <span class="mono" style="font-size:12px;color:var(--ink-muted)">${fmtUsd(m.spent_usd)} / ${fmtUsd(m.budget_usd)}</span>
                      ${
                        m.planning_request_id
                          ? `<button type="button" class="ghost-btn" data-inspect="${esc(m.planning_request_id)}">Inspect Plan</button>`
                          : ''
                      }
                      ${
                        inspectTarget && inspectTarget !== m.planning_request_id
                          ? `<button type="button" class="btn" data-inspect="${esc(inspectTarget)}">Inspect Live →</button>`
                          : ''
                      }
                    </div>
                  </div>
                  ${waitingHtml}
                  ${slicesHtml}
                  ${priorHtml}
                </article>`;
            })
            .join('')}
        </div>`
      : `<div class="empty-state">
          <p>${
            prog.board_error
              ? esc(prog.board_error)
              : 'This epic has not ratified its member DAG yet (still in Gate P / Gate D planning).'
          }</p>
          <button type="button" class="btn" data-inspect="${esc(prog.program_id)}">Inspect Program Chain</button>
        </div>`;

    const planningGensHtml = prog.planning_generations.length
      ? `<details class="details-block" style="margin-top:18px;background:var(--surface);border:1px solid var(--border);border-radius:var(--radius-md)">
          <summary>Program Planning Generations (${prog.planning_generations.length})</summary>
          <div class="timeline-list">
            ${prog.planning_generations
              .map(
                (g) => `
              <div class="timeline-item">
                <span><strong>${esc(g.label)}</strong> · <span class="mono">${esc(g.workflow)}</span> · ${esc(g.status)} (${esc(g.step)})</span>
                <span class="mono" style="color:var(--ink-dim)">${esc(g.age)}</span>
              </div>`
              )
              .join('')}
          </div>
        </details>`
      : '';

    appEl.innerHTML = `
      <section class="epic-hero">
        <div class="epic-hero-top">
          <div>
            <div style="margin-bottom:8px">
              <a href="#/" class="ghost-btn">← All Epics</a>
            </div>
            <h1 class="epic-hero-title">${esc(prog.ticket_name)}</h1>
            ${prog.purpose ? `<p class="epic-hero-purpose">${esc(prog.purpose)}</p>` : ''}
          </div>
          <div style="display:flex;align-items:center;gap:8px;flex-wrap:wrap">
            <span class="pill ${heroTone}"><span class="pill-dot"></span>${esc(prog.status_label)}</span>
            <button type="button" class="ghost-btn" data-inspect="${esc(prog.program_id)}">Inspect Program Chain</button>
          </div>
        </div>
        <div class="epic-hero-meta">
          <span>Progress: <strong>${mergedCount} / ${prog.members.length} merged</strong></span>
          <span>Active lanes: <strong>${activeCount}</strong></span>
          <span>Spend: <strong class="mono">${fmtUsd(prog.spent_usd)}</strong>${
            prog.envelope_budget_usd > 0
              ? ` / <span class="mono">${fmtUsd(prog.envelope_budget_usd)}</span>`
              : ''
          }</span>
          <span class="mono" style="font-size:11.5px;color:var(--ink-dim)">ID: ${esc(prog.program_id)}</span>
        </div>
      </section>

      ${dagSectionHtml}

      <div class="section-head">
        <h2 class="section-title">Sub-Tickets & Spawned Slices (${prog.members.length})</h2>
      </div>
      ${membersHtml}
      ${planningGensHtml}
    `;

    // Wire DAG node clicks -> inspect live execution or plan (or scroll to card if queued)
    appEl.querySelectorAll('[data-member-jump]').forEach((node) => {
      node.addEventListener('click', () => {
        const mid = node.getAttribute('data-member-jump');
        const member = prog.members.find((m) => m.member_id === mid);
        const target = member && (member.execution_request_id || member.planning_request_id);
        if (target) {
          openInspector(target);
        } else {
          const el = document.getElementById(`member-${mid}`);
          if (el) el.scrollIntoView({ behavior: 'smooth', block: 'center' });
        }
      });
    });

    appEl.querySelectorAll('[data-inspect]').forEach((el) => {
      el.addEventListener('click', (e) => {
        e.stopPropagation();
        openInspector(el.getAttribute('data-inspect'));
      });
    });

    appEl.querySelectorAll('.btn-copy-raw').forEach((btn) => {
      btn.addEventListener('click', (e) => {
        e.stopPropagation();
        copyText(btn.getAttribute('data-copy-text'));
      });
    });
  }

  // -------------------------------------------------------------------------
  // Level 3: Slide-Over Inspector Drawer (Native <dialog>)
  // -------------------------------------------------------------------------
  async function openInspector(requestId) {
    state.inspectorStack.push(requestId);
    state.openTranscripts = {};
    if (!dialogEl.open) {
      dialogEl.showModal();
    }
    inspectorBodyEl.innerHTML =
      '<div class="loading-state"><div class="spinner" aria-hidden="true"></div><p>Loading run details…</p></div>';
    await loadInspector(requestId, true);
  }

  async function loadInspector(requestId, showErrors = true, silentRefresh = false) {
    inspectorBackEl.classList.toggle('hidden', state.inspectorStack.length <= 1);
    inspectorLegacyLinkEl.href = `/runs/${encodeURIComponent(requestId)}`;
    try {
      const res = await fetch(`/api/runs/${encodeURIComponent(requestId)}`);
      if (!res.ok) throw new Error(`HTTP ${res.status}`);
      const data = await res.json();
      state.inspectorData = data;

      // Refresh any currently open inline transcripts
      for (const stageId of Object.keys(state.openTranscripts)) {
        try {
          const txRes = await fetch(
            `/api/runs/${encodeURIComponent(requestId)}/transcript/${encodeURIComponent(stageId)}`
          );
          if (txRes.ok) {
            state.openTranscripts[stageId] = await txRes.json();
          }
        } catch {
          // keep previous transcript snapshot
        }
      }

      renderInspector(data, silentRefresh);
    } catch (err) {
      if (showErrors) {
        inspectorBodyEl.innerHTML = `<div class="empty-state">Failed to load run: ${esc(err.message)}</div>`;
      }
    }
  }

  function renderInspector(data, preserveScroll = false) {
    const prevScroll = preserveScroll ? inspectorBodyEl.scrollTop : 0;

    inspectorTitleEl.textContent = `${data.ticket_name} · ${data.workflow_type}`;
    inspectorSubtitleEl.textContent = `${data.request_id} · ${data.queue} / ${data.sub_status}`;

    const escalationHtml = data.escalation
      ? `
      <div class="escalation-box">
        <h3>Escalated at gate: ${esc(data.escalation.gate)} (${data.escalation.iterations} iteration${
          data.escalation.iterations === 1 ? '' : 's'
        })</h3>
        ${
          data.escalation.defects.length
            ? `<ul class="defect-list">${data.escalation.defects
                .map((d) => `<li>${esc(d)}</li>`)
                .join('')}</ul>`
            : ''
        }
        <div class="action-controls">
          <code class="cmd-chip">${esc(data.escalation.resolve_command)}</code>
          <button type="button" class="btn btn-copy-raw" data-copy-text="${esc(data.escalation.resolve_command)}">Copy Resolve CLI</button>
        </div>
      </div>`
      : '';

    const stagesHtml = data.stages.length
      ? data.stages
          .map((st) => {
            const txData = st.stage_id ? state.openTranscripts[st.stage_id] : null;
            const tone =
              st.status === 'pass'
                ? 'done'
                : st.status === 'active'
                ? 'active'
                : st.status === 'fail' || st.status === 'escalated'
                ? 'danger'
                : 'muted';

            const txHtml = txData
              ? `<div class="transcript-box">${esc(
                  txData.chunks.map((c) => c.content).join('') || '(empty transcript)'
                )}</div>`
              : '';

            return `
              <div class="stage-card ${esc(st.status)}">
                <div class="stage-card-head">
                  <div style="display:flex;align-items:center;gap:8px;flex-wrap:wrap">
                    <strong class="mono">${esc(st.stage_name)}</strong>
                    <span class="pill ${tone}"><span class="pill-dot"></span>${esc(st.verdict || st.status)}</span>
                    ${st.attempt > 1 ? `<span class="mono" style="font-size:11px;color:var(--ink-dim)">attempt #${st.attempt}</span>` : ''}
                  </div>
                  <div style="display:flex;align-items:center;gap:6px">
                    ${
                      st.stage_id && st.transcript_chunks > 0
                        ? `<button type="button" class="ghost-btn btn-tx" data-tx-stage="${esc(st.stage_id)}">${
                            txData ? 'Hide Transcript' : `Transcript (${st.transcript_chunks})`
                          }</button>`
                        : ''
                    }
                    ${
                      st.transcript_url
                        ? `<a class="ghost-btn" href="${esc(st.transcript_url)}" target="_blank" rel="noopener">Full ↗</a>`
                        : ''
                    }
                  </div>
                </div>
                <div class="stage-card-meta">
                  <span>⏱ ${esc(st.duration)}</span>
                  ${st.calls > 0 ? `<span>🤖 ${st.calls} calls</span>` : ''}
                  ${st.cost_usd > 0 ? `<span>${fmtUsd(st.cost_usd)}</span>` : ''}
                  ${st.model ? `<span>${esc(st.model)}</span>` : ''}
                  ${st.last_beat_age ? `<span>last beat ${esc(st.last_beat_age)}</span>` : ''}
                </div>
                ${
                  st.defects.length
                    ? `<ul class="defect-list" style="margin-top:8px;color:var(--vermilion)">${st.defects
                        .map((d) => `<li>${esc(d)}</li>`)
                        .join('')}</ul>`
                    : ''
                }
                ${txHtml}
              </div>`;
          })
          .join('')
      : `<div class="empty-state" style="padding:20px">No stage records yet.</div>`;

    const childrenHtml = data.children.length
      ? `
      <section>
        <h2 class="inspector-section-title">Spawned Execution Slices (${data.children.length})</h2>
        ${data.children
          .map(
            (sl) => `
          <div class="slice-row" data-inspect-child="${esc(sl.request_id)}">
            <div class="slice-left">
              <span class="slice-idx">Slice ${sl.index}</span>
              <span class="slice-id">${esc(sl.short_id)}</span>
              <span class="pill ${
                sl.outcome_status === 'accepted'
                  ? 'done'
                  : sl.outcome_status === 'escalated' || sl.outcome_status === 'rejected'
                  ? 'danger'
                  : 'active'
              }">${esc(sl.outcome_status)}</span>
            </div>
            <div class="slice-right">
              <span>${fmtUsd(sl.spent_usd)}</span>
              <span>Inspect →</span>
            </div>
          </div>`
          )
          .join('')}
      </section>`
      : '';

    const artifactsHtml = data.artifacts.length
      ? `
      <section>
        <h2 class="inspector-section-title">Artifacts (${data.artifacts.length})</h2>
        <div class="artifact-grid">
          ${data.artifacts
            .map(
              (a) => `
            <a class="artifact-pill" href="${esc(a.url)}" target="_blank" rel="noopener">
              <span>${esc(a.label)}</span>
              <span class="mono" style="color:var(--ink-dim)">${esc(a.short_digest)}</span>
            </a>`
            )
            .join('')}
        </div>
      </section>`
      : '';

    const eventsHtml = data.events.length
      ? `
      <details class="details-block" style="padding:10px 12px;border:1px solid var(--border);border-radius:var(--radius-md)">
        <summary>Evidence Timeline (${data.events.length} events)</summary>
        <div class="timeline-list">
          ${data.events
            .map(
              (ev) => `
            <div class="timeline-item">
              <span>${esc(ev.summary)}</span>
              <span class="mono" style="color:var(--ink-dim)">${esc(ev.age)}</span>
            </div>`
            )
            .join('')}
        </div>
      </details>`
      : '';

    inspectorBodyEl.innerHTML = `
      <div class="inspector-meta-grid">
        <div class="meta-box">
          <div class="meta-box-label">Spend</div>
          <div class="meta-box-val">${fmtUsd(data.spend.cost_usd)}</div>
        </div>
        <div class="meta-box">
          <div class="meta-box-label">LLM Calls</div>
          <div class="meta-box-val">${data.spend.invocations}</div>
        </div>
        <div class="meta-box">
          <div class="meta-box-label">Duration</div>
          <div class="meta-box-val">${esc(data.duration)}</div>
        </div>
        <div class="meta-box">
          <div class="meta-box-label">Updated</div>
          <div class="meta-box-val">${esc(data.age)}</div>
        </div>
      </div>

      ${escalationHtml}

      <section>
        <h2 class="inspector-section-title">Stages (${data.stages.length})</h2>
        ${stagesHtml}
      </section>

      ${childrenHtml}
      ${artifactsHtml}
      ${eventsHtml}
    `;

    if (preserveScroll) {
      inspectorBodyEl.scrollTop = prevScroll;
    }

    // Wire drawer actions
    inspectorBodyEl.querySelectorAll('[data-inspect-child]').forEach((el) => {
      el.addEventListener('click', () => openInspector(el.getAttribute('data-inspect-child')));
    });

    inspectorBodyEl.querySelectorAll('.btn-copy-raw').forEach((btn) => {
      btn.addEventListener('click', () => copyText(btn.getAttribute('data-copy-text')));
    });

    inspectorBodyEl.querySelectorAll('.btn-tx').forEach((btn) => {
      btn.addEventListener('click', async () => {
        const stageId = btn.getAttribute('data-tx-stage');
        if (state.openTranscripts[stageId]) {
          delete state.openTranscripts[stageId];
          renderInspector(state.inspectorData, true);
          return;
        }
        btn.textContent = 'Loading…';
        try {
          const res = await fetch(
            `/api/runs/${encodeURIComponent(data.request_id)}/transcript/${encodeURIComponent(stageId)}`
          );
          if (!res.ok) throw new Error(`HTTP ${res.status}`);
          state.openTranscripts[stageId] = await res.json();
          renderInspector(state.inspectorData, true);
        } catch (err) {
          showToast(`Transcript unavailable: ${err.message}`);
          renderInspector(state.inspectorData, true);
        }
      });
    });
  }

  // Boot
  fetchActiveView(true).then(schedulePoll);
})();
