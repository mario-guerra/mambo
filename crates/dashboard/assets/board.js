// Program-board polling client (dashboard rethink MVP). Same contract as
// live.js: poll the JSON fingerprint every 5 seconds, and when it
// materially changes re-fetch the page and swap <main> in place. Served
// by the dashboard binary itself — no external origin. Progressive
// enhancement only: without scripting the <noscript> 30s meta refresh
// keeps the board honest.
(function () {
  "use strict";

  var POLL_MS = 5000;
  var root = document.getElementById("board");
  if (!root) return;

  var fingerprint = root.getAttribute("data-board-fingerprint") || "";
  var program = root.getAttribute("data-board-program") || "";
  var pollUrl = program
    ? "/board.json?program=" + encodeURIComponent(program)
    : "/board.json";
  var inFlight = false;

  function repaint() {
    var pageUrl = window.location.pathname + window.location.search;
    fetch(pageUrl, { cache: "no-store" })
      .then(function (response) {
        if (!response.ok) throw new Error("page " + response.status);
        return response.text();
      })
      .then(function (html) {
        var parsed = new DOMParser().parseFromString(html, "text/html");
        var next = parsed.querySelector("main.page");
        var current = document.querySelector("main.page");
        if (next && current) {
          current.replaceWith(next);
          var fresh = document.getElementById("board");
          if (fresh) {
            fingerprint = fresh.getAttribute("data-board-fingerprint") || "";
          }
        }
      })
      .catch(function () {
        /* transient — next poll retries */
      });
  }

  function poll() {
    if (inFlight || document.hidden) return;
    inFlight = true;
    fetch(pollUrl, { cache: "no-store" })
      .then(function (response) {
        if (!response.ok) throw new Error("poll " + response.status);
        return response.json();
      })
      .then(function (body) {
        if (body && typeof body.fingerprint === "string" && body.fingerprint !== fingerprint) {
          repaint();
        }
      })
      .catch(function () {
        /* transient — next poll retries */
      })
      .finally(function () {
        inFlight = false;
      });
  }

  setInterval(poll, POLL_MS);
})();
