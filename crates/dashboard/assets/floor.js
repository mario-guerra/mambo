// MAMBO-8-01 factory floor — interaction layer.
//
// Ported from the signed-off mockup `docs/design/mambo-8-01-mockup.html`.
// Strictly progressive enhancement (§2.4): every surface this file
// touches is already complete and operable from the server-rendered
// HTML. Filters are links, attempt and stage panels are <details>,
// timeline drill-downs are <details>, deep links are anchors. This file
// only makes those interactions in-place and adds focus management.
//
// No build step, no dependencies, no network calls.
(function () {
  'use strict';

  var root = document.documentElement;

  // ---------- theme (bootstrap already ran in <head>) ----------
  function currentTheme() {
    var explicit = root.getAttribute('data-theme');
    if (explicit) return explicit;
    return window.matchMedia && window.matchMedia('(prefers-color-scheme: light)').matches
      ? 'light'
      : 'dark';
  }

  function setTheme(theme) {
    root.setAttribute('data-theme', theme);
    try {
      localStorage.setItem('mambo-theme', theme);
    } catch (err) {
      /* private mode: the toggle still works for this page view */
    }
    syncTheme();
  }

  function syncTheme() {
    var active = currentTheme();
    var buttons = document.querySelectorAll('[data-theme-set]');
    for (var i = 0; i < buttons.length; i++) {
      buttons[i].setAttribute(
        'aria-pressed',
        buttons[i].getAttribute('data-theme-set') === active ? 'true' : 'false'
      );
    }
  }

  document.addEventListener('click', function (ev) {
    var btn = ev.target.closest ? ev.target.closest('[data-theme-set]') : null;
    if (!btn) return;
    ev.preventDefault();
    setTheme(btn.getAttribute('data-theme-set'));
  });

  // ---------- row filters ----------
  // MAMBO-8-01 D10: a row is now a wrapper carrying the row anchor and
  // its preview disclosure, so filtering hides the wrapper — never the
  // anchor alone, which would leave an orphaned panel on screen.
  function rowBox(row) {
    var parent = row.parentNode;
    return parent && parent.classList && parent.classList.contains('prow')
      ? parent
      : row;
  }

  function applyFilter(value, push) {
    var rows = document.querySelectorAll('.row[data-state]');
    var shown = 0;
    for (var i = 0; i < rows.length; i++) {
      var state = rows[i].getAttribute('data-state');
      var visible = value === 'all' || state === value;
      rowBox(rows[i]).style.display = visible ? '' : 'none';
      if (visible) {
        shown++;
      }
    }
    var segs = document.querySelectorAll('[data-filter]');
    for (var j = 0; j < segs.length; j++) {
      segs[j].setAttribute(
        'aria-pressed',
        segs[j].getAttribute('data-filter') === value ? 'true' : 'false'
      );
    }
    var live = document.getElementById('filter-status');
    if (live) {
      live.textContent = shown + ' of ' + rows.length + ' pipelines shown';
    }
    if (push && window.history && window.history.replaceState) {
      var url = new URL(window.location.href);
      if (value === 'all') {
        url.searchParams.delete('view');
      } else {
        url.searchParams.set('view', value);
      }
      window.history.replaceState({}, '', url.toString());
    }
  }

  document.addEventListener('click', function (ev) {
    var seg = ev.target.closest ? ev.target.closest('[data-filter]') : null;
    if (!seg) return;
    ev.preventDefault();
    applyFilter(seg.getAttribute('data-filter'), true);
  });

  // ---------- whole-card navigation on the focal your-move card ----------
  // The rows are real links already; the card is not, so it gets the
  // mockup's click target (its button remains the keyboard path).
  document.addEventListener('click', function (ev) {
    if (!ev.target.closest) return;
    var card = ev.target.closest('.yourmove[data-href]');
    if (!card) return;
    if (ev.target.closest('a') || ev.target.closest('button') || ev.target.closest('.cmd')) {
      return;
    }
    window.location.href = card.getAttribute('data-href');
  });

  // ---------- timeline drill-down ----------
  // Every entry's record is server-rendered and visible without
  // scripting; here the entries collapse and open one at a time.
  document.addEventListener('click', function (ev) {
    var what = ev.target.closest ? ev.target.closest('.ev .what') : null;
    if (!what) return;
    ev.preventDefault();
    var entry = what.closest('.ev');
    if (!entry) return;
    var open = entry.classList.contains('open');
    var entries = document.querySelectorAll('.ev.open');
    for (var i = 0; i < entries.length; i++) {
      entries[i].classList.remove('open');
      var other = entries[i].querySelector('.what');
      if (other) other.setAttribute('aria-expanded', 'false');
    }
    if (!open) {
      entry.classList.add('open');
      what.setAttribute('aria-expanded', 'true');
    }
  });

  // ---------- stage inspector ----------
  // The panel is server-rendered (so the surface is complete without
  // scripting, and a background page swap keeps working); this only
  // swaps which stage's panel is showing and manages focus.
  var lastTrigger = null;

  function inspector() {
    return document.getElementById('inspector');
  }

  function stageNodes() {
    return document.querySelectorAll('.stage.linked[data-stage-key]');
  }

  function markSelected(key) {
    var nodes = stageNodes();
    for (var i = 0; i < nodes.length; i++) {
      var on = !!key && nodes[i].getAttribute('data-stage-key') === key;
      if (on) {
        nodes[i].classList.add('sel');
      } else {
        nodes[i].classList.remove('sel');
      }
      nodes[i].setAttribute('aria-expanded', on ? 'true' : 'false');
    }
  }

  function openStage(key, trigger, focusPanel) {
    var panel = document.getElementById('stage-detail-' + key);
    var target = inspector();
    if (!panel || !target) return false;
    var body = panel.querySelector('.insp-body');
    if (!body) return false;
    target.innerHTML = body.innerHTML;
    target.hidden = false;
    target.classList.add('open');
    target.setAttribute('data-open-stage', key);
    markSelected(key);
    lastTrigger = trigger || null;
    if (focusPanel) target.focus();
    return true;
  }

  function closeStage() {
    var target = inspector();
    if (!target) return;
    target.hidden = true;
    target.classList.remove('open');
    target.removeAttribute('data-open-stage');
    markSelected('');
    if (lastTrigger) {
      lastTrigger.focus();
      lastTrigger = null;
    }
  }

  document.addEventListener('click', function (ev) {
    if (!ev.target.closest) return;
    if (ev.target.closest('.insp-close')) {
      ev.preventDefault();
      closeStage();
      return;
    }
    var node = ev.target.closest('.stage.linked[data-stage-key]');
    if (!node) return;
    var key = node.getAttribute('data-stage-key');
    if (node.getAttribute('aria-expanded') === 'true') {
      ev.preventDefault();
      closeStage();
      return;
    }
    // Only swallow the navigation when the panel really is available.
    if (openStage(key, node, true)) ev.preventDefault();
  });

  document.addEventListener('keydown', function (ev) {
    var target = inspector();
    if (ev.key !== 'Escape' || !target || !target.classList.contains('open')) return;
    closeStage();
  });

  // ---------- deep links (timeline -> attempt, stage -> attempt) ----------
  function reveal(hash) {
    if (!hash || hash.charAt(0) !== '#') return false;
    var target = document.getElementById(hash.slice(1));
    if (!target) return false;
    var node = target;
    while (node) {
      if (node.tagName === 'DETAILS') node.open = true;
      if (node.classList && node.classList.contains('ev')) node.classList.add('open');
      node = node.parentElement;
    }
    target.scrollIntoView({ behavior: 'smooth', block: 'center' });
    target.classList.remove('flash');
    void target.offsetWidth;
    target.classList.add('flash');
    return true;
  }

  document.addEventListener('click', function (ev) {
    var link = ev.target.closest ? ev.target.closest('a.goto') : null;
    if (!link) return;
    var hash = link.getAttribute('href') || '';
    if (hash.charAt(0) !== '#') return;
    if (reveal(hash)) ev.preventDefault();
  });

  // ---------- copy a disposition command ----------
  document.addEventListener('click', function (ev) {
    var btn = ev.target.closest ? ev.target.closest('.copy[data-copy]') : null;
    if (!btn) return;
    ev.preventDefault();
    var text = btn.getAttribute('data-copy');
    var done = function () {
      var original = btn.textContent;
      btn.textContent = 'copied';
      setTimeout(function () {
        btn.textContent = original;
      }, 1400);
    };
    if (navigator.clipboard && navigator.clipboard.writeText) {
      navigator.clipboard.writeText(text).then(done, function () {});
    }
  });

  // ---------- init ----------
  function init() {
    syncTheme();
    if (window.matchMedia) {
      var mq = window.matchMedia('(prefers-color-scheme: light)');
      if (mq.addEventListener) mq.addEventListener('change', syncTheme);
    }
    var active = document.querySelector('[data-filter][aria-pressed="true"]');
    if (active) applyFilter(active.getAttribute('data-filter'), false);
    var target = inspector();
    if (target) {
      target.hidden = true;
      target.classList.remove('open');
      markSelected('');
    }
    if (window.location.hash) reveal(window.location.hash);
  }

  // The polling client swaps <main> in place; re-sync the parts of the
  // interaction state that live in markup when it does.
  if (window.MutationObserver) {
    new MutationObserver(function () {
      var target = inspector();
      if (target && !target.classList.contains('open')) {
        target.hidden = true;
        markSelected('');
      }
      var seg = document.querySelector('[data-filter][aria-pressed="true"]');
      if (seg) applyFilter(seg.getAttribute('data-filter'), false);
    }).observe(document.body, { childList: true });
  }

  if (document.readyState === 'loading') {
    document.addEventListener('DOMContentLoaded', init);
  } else {
    init();
  }
})();
