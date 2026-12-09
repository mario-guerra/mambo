// MAMBO-5-04 live polling client. Hand-written vanilla JS served by the
// dashboard itself — no package registry, no CDN, no build step. Polls the
// read-only /progress.json fingerprint feed every 5 seconds; on material
// change it refetches the current page once and swaps the rendered content
// in place, flashing the changed rows briefly. On poll failure the header
// indicator turns amber ("reconnecting") and polling simply continues.
// Without JS the <noscript> meta refresh remains the fallback.
(function () {
  "use strict";
  if (!window.fetch || !window.DOMParser || !document.querySelector) {
    return;
  }
  var indicator = document.getElementById("live-indicator");
  if (!indicator) {
    return;
  }
  var kind = indicator.getAttribute("data-kind") || "index";
  var lastOk = Date.now();
  var failing = false;
  var refreshing = false;

  function fmtDur(ms) {
    var s = Math.max(0, Math.floor(ms / 1000));
    if (s < 60) {
      return s + "s";
    }
    var m = Math.floor(s / 60);
    if (m < 60) {
      return m + "m";
    }
    var h = Math.floor(m / 60);
    var rm = m % 60;
    return rm === 0 ? h + "h" : h + "h " + rm + "m";
  }

  // 1-second heartbeat: keeps the indicator text and every "in <stage>
  // for <duration>" note honest between polls.
  function tick() {
    indicator.classList.add("on");
    var text = indicator.querySelector(".live-text");
    if (failing) {
      indicator.classList.add("reconnecting");
      if (text) {
        text.textContent = "reconnecting\u2026";
      }
    } else {
      indicator.classList.remove("reconnecting");
      if (text) {
        text.textContent =
          kind === "detail"
            ? fmtDur(Date.now() - lastOk) + " ago"
            : "live \u00b7 updated " + fmtDur(Date.now() - lastOk) + " ago";
      }
    }
    var notes = document.querySelectorAll("[data-since][data-note-prefix]");
    for (var i = 0; i < notes.length; i++) {
      var since = Date.parse(notes[i].getAttribute("data-since"));
      if (!isNaN(since)) {
        notes[i].textContent =
          notes[i].getAttribute("data-note-prefix") +
          " " +
          fmtDur(Date.now() - since);
      }
    }
  }

  function fingerprints(root) {
    var map = {};
    var order = [];
    var nodes = root.querySelectorAll("[data-request-id][data-fingerprint]");
    for (var i = 0; i < nodes.length; i++) {
      var id = nodes[i].getAttribute("data-request-id");
      map[id] = nodes[i].getAttribute("data-fingerprint");
      order.push(id);
    }
    return { map: map, order: order };
  }

  // Swaps in the freshly rendered page: replaces <main> and the header
  // queue depths, restores open <details> by position, and flashes the
  // changed rows once (~1.5s, CSS-driven).
  function applyPage(html, changedIds) {
    var doc = new DOMParser().parseFromString(html, "text/html");
    var newMain = doc.querySelector("main");
    var curMain = document.querySelector("main");
    if (!newMain || !curMain) {
      return;
    }
    var openIdx = [];
    var curDetails = curMain.querySelectorAll("details");
    for (var i = 0; i < curDetails.length; i++) {
      if (curDetails[i].open) {
        openIdx.push(i);
      }
    }
    var newNav = doc.querySelector("nav.nav .chain-pill");
    var curNav = document.querySelector("nav.nav .chain-pill");
    if (newNav && curNav) {
      curNav.replaceWith(document.adoptNode(newNav));
    }
    var adopted = document.adoptNode(newMain);
    curMain.replaceWith(adopted);
    var newDetails = adopted.querySelectorAll("details");
    for (var j = 0; j < openIdx.length; j++) {
      if (newDetails[openIdx[j]]) {
        newDetails[openIdx[j]].open = true;
      }
    }
    for (var k = 0; k < changedIds.length; k++) {
      // Request ids are canonical UUID text — selector-safe.
      var marked = adopted.querySelectorAll(
        '[data-request-id="' + changedIds[k] + '"]'
      );
      for (var n = 0; n < marked.length; n++) {
        flash(marked[n]);
      }
    }
    tick();
  }

  function flash(node) {
    node.classList.add("changed");
    setTimeout(function () {
      node.classList.remove("changed");
    }, 1600);
  }

  function poll() {
    if (refreshing) {
      return;
    }
    var url =
      "/progress.json" + (kind === "index" ? window.location.search : "");
    fetch(url, { cache: "no-store" })
      .then(function (res) {
        if (!res.ok) {
          throw new Error("poll " + res.status);
        }
        return res.json();
      })
      .then(function (data) {
        failing = false;
        lastOk = Date.now();
        var current = fingerprints(document);
        var changed = [];
        var fresh = {};
        var freshOrder = [];
        for (var i = 0; i < data.runs.length; i++) {
          fresh[data.runs[i].request_id] = data.runs[i].fingerprint;
          freshOrder.push(data.runs[i].request_id);
        }
        for (var j = 0; j < current.order.length; j++) {
          var id = current.order[j];
          if (
            Object.prototype.hasOwnProperty.call(fresh, id) &&
            fresh[id] !== current.map[id]
          ) {
            changed.push(id);
          }
        }
        // On the index the visible set and its newest-first order must
        // also match; any difference means rows appeared, left, or moved.
        var structural =
          kind === "index" &&
          freshOrder.join("\n") !== current.order.join("\n");
        if (changed.length === 0 && !structural) {
          tick();
          return;
        }
        refreshing = true;
        return fetch(window.location.href, { cache: "no-store" })
          .then(function (res) {
            if (!res.ok) {
              throw new Error("page " + res.status);
            }
            return res.text();
          })
          .then(function (htmlText) {
            refreshing = false;
            applyPage(htmlText, changed);
          });
      })
      .catch(function () {
        failing = true;
        refreshing = false;
        tick();
      });
  }

  tick();
  window.setInterval(tick, 1000);
  window.setInterval(poll, 5000);
})();
