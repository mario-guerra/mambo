/* MAMBO Pipeline Workbench — program DAG surface.
 *
 * Lays out program members in dependency columns, draws SVG bezier edges
 * between measured node ports (upstream right-center to downstream
 * left-center), keeps member IDs and footers single-line, and routes node
 * clicks to the full-width Ticket Detail view.
 */

import { dom, buildTicketRow, buildErrorState, buildEmptyState } from './components.js';
import { formatUsd } from './format.js';
import { getJson, isAborted } from './api.js';

const SVG_NS = 'http://www.w3.org/2000/svg';

/**
 * Computes column/row positions for the program DAG. An edge `from -> to`
 * means `from` depends on `to`, so `from` is placed in a strictly later
 * column than `to`.
 *
 * @param {Array} members
 * @param {Array} edges
 * @returns {{pos: Map, totalW: number, totalH: number}}
 */
export function computeDagLayout(members, edges) {
  const memberList = Array.isArray(members) ? members : [];
  const edgeList = Array.isArray(edges) ? edges : [];
  const byId = new Map(memberList.map((member) => [member.member_id, member]));
  const depth = new Map(memberList.map((member) => [member.member_id, 0]));

  for (let pass = 0; pass < memberList.length; pass += 1) {
    let changed = false;
    for (const edge of edgeList) {
      if (!edge || !depth.has(edge.from) || !depth.has(edge.to)) continue;
      const next = depth.get(edge.to) + 1;
      if (next > depth.get(edge.from)) {
        depth.set(edge.from, next);
        changed = true;
      }
    }
    if (!changed) break;
  }

  const columns = new Map();
  for (const member of memberList) {
    const column = depth.get(member.member_id) || 0;
    if (!columns.has(column)) columns.set(column, []);
    columns.get(column).push(member);
  }

  const colKeys = Array.from(columns.keys()).sort((left, right) => left - right);
  const NODE_W = 244;
  const NODE_H = 104;
  const COL_GAP = 72;
  const ROW_GAP = 18;
  const PAD = 12;

  const maxRows = Math.max(1, ...Array.from(columns.values()).map((column) => column.length));
  const totalH = maxRows * NODE_H + (maxRows - 1) * ROW_GAP + PAD * 2;
  const totalW =
    colKeys.length * NODE_W + Math.max(0, colKeys.length - 1) * COL_GAP + PAD * 2;

  const pos = new Map();
  colKeys.forEach((colKey, colIdx) => {
    const colMembers = columns.get(colKey);
    const colH = colMembers.length * NODE_H + (colMembers.length - 1) * ROW_GAP;
    const startY = (totalH - colH) / 2;
    colMembers.forEach((member, rowIdx) => {
      pos.set(member.member_id, {
        x: PAD + colIdx * (NODE_W + COL_GAP),
        y: startY + rowIdx * (NODE_H + ROW_GAP),
        w: NODE_W,
        h: NODE_H,
        member: byId.get(member.member_id),
      });
    });
  });

  return { pos, totalW, totalH };
}

/**
 * SVG path for a bezier edge snapped to two measured ports.
 *
 * @param {number} x1
 * @param {number} y1
 * @param {number} x2
 * @param {number} y2
 * @returns {string}
 */
export function edgeBezier(x1, y1, x2, y2) {
  const bend = Math.max(24, Math.abs(x2 - x1) / 2);
  return `M ${x1} ${y1} C ${x1 + bend} ${y1}, ${x2 - bend} ${y2}, ${x2} ${y2}`;
}

function toneClass(tone) {
  const value = String(tone || 'muted');
  return `dag-node tone-${value}`;
}

function edgeClass(upstream, downstream) {
  if (upstream && upstream.position === 'merged') {
    return downstream && downstream.status_tone === 'active' ? 'dag-edge active' : 'dag-edge done';
  }
  return 'dag-edge';
}

/**
 * Creates the program DAG surface bound to `mount`.
 *
 * @param {object} options
 * @returns {{load: Function, destroy: Function, measureEdges: Function}}
 */
export function createDagSurface(options = {}) {
  const { mount, programId, navigate, onLoaded } = options;
  let destroyed = false;
  let token = 0;
  let root = null;
  let canvas = null;
  let nodeEls = new Map();
  let edgeEls = [];
  let resizeHandler = null;

  function clearRoot() {
    if (root && root.parentNode) root.parentNode.removeChild(root);
    root = null;
    canvas = null;
    nodeEls = new Map();
    edgeEls = [];
  }

  function renderLoading() {
    clearRoot();
    root = dom('div', 'dag-view');
    const loading = dom('div', 'loading-state');
    const spinner = dom('div', 'spinner');
    spinner.setAttribute('aria-hidden', 'true');
    loading.appendChild(spinner);
    loading.appendChild(dom('p', null, 'Loading program DAG…'));
    root.appendChild(loading);
    if (mount) {
      mount.textContent = '';
      mount.appendChild(root);
    }
  }

  /**
   * Reads the live node boxes and snaps every edge path to the measured
   * upstream right-center and downstream left-center ports. Called after
   * every layout, including unconditionally on every window resize.
   */
  function measureEdges() {
    if (!canvas) return;
    const canvasRect = canvas.getBoundingClientRect();
    const ports = new Map();
    for (const [memberId, node] of nodeEls) {
      const rect = node.getBoundingClientRect();
      ports.set(memberId, {
        left: rect.left - canvasRect.left,
        right: rect.right - canvasRect.left,
        centerY: rect.top - canvasRect.top + rect.height / 2,
      });
    }
    for (const edge of edgeEls) {
      const upstream = ports.get(edge.to);
      const downstream = ports.get(edge.from);
      if (!upstream || !downstream) {
        edge.path.setAttribute('d', '');
        continue;
      }
      edge.path.setAttribute(
        'd',
        edgeBezier(upstream.right, upstream.centerY, downstream.left, downstream.centerY)
      );
    }
  }

  function unbindResize() {
    if (resizeHandler && typeof window !== 'undefined' && typeof window.removeEventListener === 'function') {
      window.removeEventListener('resize', resizeHandler);
    }
    resizeHandler = null;
  }

  function bindResize() {
    unbindResize();
    if (typeof window === 'undefined' || typeof window.addEventListener !== 'function') return;
    // Unconditional: every resize re-measures node ports after layout.
    resizeHandler = () => {
      if (destroyed) return;
      measureEdges();
    };
    window.addEventListener('resize', resizeHandler);
  }

  function targetFor(member, program) {
    return (
      (member && (member.execution_request_id || member.planning_request_id)) ||
      (program && program.program_id) ||
      ''
    );
  }

  function routeFor(target) {
    return `#/tickets/${encodeURIComponent(target)}`;
  }

  function renderDagPanel(program) {
    const panel = dom('section', 'dag-panel');
    panel.setAttribute('aria-label', 'Execution DAG');
    const head = dom('div', 'dag-panel-head');
    head.appendChild(dom('h2', 'section-title', 'Execution DAG'));
    head.appendChild(dom('span', 'mono', 'Click any ticket node to open Ticket Detail'));
    panel.appendChild(head);
    if (!Array.isArray(program.members) || program.members.length === 0) {
      panel.appendChild(
        buildEmptyState(
          program.board_error ||
            'This epic has not ratified its member DAG yet (still in planning).'
        )
      );
      return panel;
    }

    const { pos, totalW, totalH } = computeDagLayout(program.members, program.edges);
    canvas = dom('div', 'dag-canvas');
    canvas.style.width = `${totalW}px`;
    canvas.style.height = `${totalH}px`;
    canvas.style.position = 'relative';

    const svg = document.createElementNS(SVG_NS, 'svg');
    svg.setAttribute('class', 'dag-svg');
    svg.setAttribute('width', String(totalW));
    svg.setAttribute('height', String(totalH));
    canvas.appendChild(svg);

    const membersById = new Map(program.members.map((member) => [member.member_id, member]));
    const edgeList = Array.isArray(program.edges) ? program.edges : [];
    for (const edge of edgeList) {
      if (!edge || !edge.from || !edge.to) continue;
      const path = document.createElementNS(SVG_NS, 'path');
      path.setAttribute('class', edgeClass(membersById.get(edge.to), membersById.get(edge.from)));
      path.setAttribute('d', '');
      svg.appendChild(path);
      edgeEls.push({ from: edge.from, to: edge.to, path });
    }

    for (const member of program.members) {
      const point = pos.get(member.member_id);
      if (!point) continue;
      const node = dom('div', toneClass(member.status_tone));
      node.style.left = `${point.x}px`;
      node.style.top = `${point.y}px`;
      node.dataset.memberId = member.member_id;
      node.setAttribute('role', 'link');
      node.tabIndex = 0;
      node.setAttribute('aria-label', `Open ${member.member_id}`);
      node.title = `Open ${member.member_id} in Ticket Detail`;

      const top = dom('div', 'dag-node-top');
      const id = dom('span', 'dag-node-id', member.member_id);
      id.style.whiteSpace = 'nowrap';
      top.appendChild(id);
      const stageLabel = member.live_stage
        ? `${member.live_stage.stage_name}${member.live_stage.calls > 0 ? ` · ${member.live_stage.calls} calls` : ''}`
        : member.position_label || member.position || 'queued';
      const pill = dom('span', `pill ${member.status_tone || 'muted'}`);
      const dot = dom('span', 'pill-dot');
      dot.setAttribute('aria-hidden', 'true');
      pill.appendChild(dot);
      pill.appendChild(document.createTextNode(stageLabel));
      top.appendChild(pill);
      node.appendChild(top);

      const title = dom('div', 'dag-node-title', member.title || '');
      title.style.whiteSpace = 'nowrap';
      node.appendChild(title);

      const foot = dom('div', 'dag-node-foot');
      foot.style.whiteSpace = 'nowrap';
      const sliceCount = Array.isArray(member.slices) ? member.slices.length : 0;
      foot.appendChild(dom('span', null, `${sliceCount} slice${sliceCount === 1 ? '' : 's'}`));
      foot.appendChild(
        dom('span', null, `${formatUsd(member.spent_usd)} / ${formatUsd(member.budget_usd)}`)
      );
      node.appendChild(foot);

      const target = targetFor(member, program);
      const open = () => {
        if (typeof navigate === 'function' && target) navigate(routeFor(target));
      };
      node.addEventListener('click', open);
      node.addEventListener('keydown', (event) => {
        if (event.key === 'Enter' || event.key === ' ') {
          event.preventDefault();
          open();
        }
      });

      canvas.appendChild(node);
      nodeEls.set(member.member_id, node);
    }

    panel.appendChild(canvas);
    return panel;
  }

  function renderProgram(program) {
    clearRoot();
    unbindResize();
    root = dom('div', 'dag-view');

    const hero = dom('section', 'epic-hero');
    const top = dom('div', 'epic-hero-top');
    const titleWrap = dom('div', '');
    const back = dom('a', 'ghost-btn', '← Overview');
    back.href = '#/';
    if (typeof navigate === 'function') {
      back.addEventListener('click', (event) => {
        event.preventDefault();
        navigate('#/');
      });
    }
    titleWrap.appendChild(back);
    titleWrap.appendChild(dom('h1', 'epic-hero-title', program.ticket_name || program.program_id));
    if (program.purpose) titleWrap.appendChild(dom('p', 'epic-hero-purpose', program.purpose));
    top.appendChild(titleWrap);
    const actions = dom('div', '');
    const status = dom('span', `pill ${program.status === 'completed' ? 'done' : program.status === 'failed' ? 'danger' : 'active'}`);
    const dot = dom('span', 'pill-dot');
    dot.setAttribute('aria-hidden', 'true');
    status.appendChild(dot);
    status.appendChild(document.createTextNode(program.status_label || program.status || 'active'));
    actions.appendChild(status);
    top.appendChild(actions);
    hero.appendChild(top);

    const meta = dom('div', 'epic-hero-meta');
    const members = Array.isArray(program.members) ? program.members : [];
    const merged = members.filter((member) => member.position === 'merged').length;
    const active = members.filter((member) => member.status_tone === 'active').length;
    meta.appendChild(dom('span', null, `Progress: ${merged} / ${members.length} merged`));
    meta.appendChild(dom('span', null, `Active lanes: ${active}`));
    meta.appendChild(
      dom('span', null, `Spend: ${formatUsd(program.spent_usd)}${program.envelope_budget_usd > 0 ? ` / ${formatUsd(program.envelope_budget_usd)}` : ''}`)
    );
    meta.appendChild(dom('span', 'mono', `ID: ${program.program_id || ''}`));
    hero.appendChild(meta);
    root.appendChild(hero);

    root.appendChild(renderDagPanel(program));

    const memberSection = dom('section', '');
    memberSection.appendChild(
      dom('h2', 'section-title', `Sub-Tickets & Spawned Slices (${members.length})`)
    );
    const list = dom('div', 'members-list');
    for (const member of members) {
      const target = targetFor(member, program);
      const row = buildTicketRow({
        ticketId: member.member_id,
        ticketSummary: member.title,
        statusLabel: member.position_label || member.position,
        statusTone: member.status_tone || 'muted',
        progressLabel: member.live_stage
          ? `${member.live_stage.stage_name}${member.live_stage.calls > 0 ? ` · ${member.live_stage.calls} calls` : ''}`
          : '',
        metaLabel: `${formatUsd(member.spent_usd)} / ${formatUsd(member.budget_usd)}`,
        ageLabel: member.last_activity_age,
        onSelect: target
          ? () => {
              if (typeof navigate === 'function') navigate(routeFor(target));
            }
          : undefined,
      });
      list.appendChild(row);
    }
    memberSection.appendChild(list);
    root.appendChild(memberSection);

    if (mount) {
      mount.textContent = '';
      mount.appendChild(root);
    }
    measureEdges();
    bindResize();
    if (typeof onLoaded === 'function') onLoaded(program);
  }

  async function load() {
    const requestToken = ++token;
    renderLoading();
    try {
      const program = await getJson(`/api/programs/${encodeURIComponent(programId)}`);
      if (destroyed || requestToken !== token) return;
      if (!program || typeof program !== 'object') {
        renderProgram({ program_id: programId, ticket_name: programId, members: [], edges: [] });
        return;
      }
      renderProgram(program);
    } catch (error) {
      if (destroyed || requestToken !== token) return;
      if (isAborted(error)) return;
      clearRoot();
      root = dom('div', 'dag-view');
      root.appendChild(
        buildErrorState(error, { message: 'Unable to load this program DAG. Showing the last known state.' })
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
    unbindResize();
    clearRoot();
  }

  return { load, destroy, measureEdges };
}
