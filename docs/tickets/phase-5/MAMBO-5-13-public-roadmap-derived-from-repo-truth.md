# MAMBO-5-13 — Public roadmap on mambo.build, derived from repo truth

**Sprint:** 5 · **Priority:** P1 · **Effort:** M · **Status:** MERGED (`e064a60`)

**Depends on:** nothing in flight (touches `site/**` only, which no
other lane touches). **Touches:** `site/**` exclusively — no crate, no
dashboard, no schema, no evidence surface.

**Spec basis:** operator directive (2026-12-07): surface the backlog on
the MAMBO website as a public record of what we intend to build, with
items checked off as they land and a link to the commit that landed
each one.

## 1. Why

A public roadmap is standard open-source hygiene; a public roadmap
that CANNOT lie is a MAMBO demo artifact. The repo's ticket files
carry hand-edited `Status:` fields, and as of this writing every one
of them says PROPOSED — including five tickets that landed days ago.
Hand-maintained status is already failing privately; publishing it
would fail publicly. The roadmap page therefore derives everything at
build time from two sources that cannot drift: the ticket files
(what we intend to build) and `git log` (what actually landed). A
checkmark on this page is computed from a landing commit, never typed
by a human — the same evidence-over-claims posture as the factory
itself, applied to its own marketing site.

## 2. Required change

### Part A — build-time derivation (no runtime fetching)

1. **Ticket inventory.** A build-time module (`site/lib/roadmap.js`,
   plain Node, no new dependencies) scans `../docs/tickets/*/
   MAMBO-*.md` and extracts per ticket: id, title (the `# ` heading),
   phase/sprint, priority, effort, and the one-sentence purpose (first
   sentence of §1 "Why"). The hand-edited `Status:` field is
   deliberately IGNORED.
2. **Landing detection.** The module runs `git log` (available at
   build time; the site builds from a checkout) and classifies a
   ticket LANDED when a commit subject contains its id AND the commit
   modifies at least one path outside `docs/tickets/**` — this
   excludes ticket-authoring commits like `docs: MAMBO-5-09 … ticket`
   and tolerates both historical subject styles (`feat(x): MAMBO-5-07
   …` and `MAMBO-5-04: …`). Multiple matches: the earliest qualifying
   commit is THE landing commit; later ones render as "follow-ups
   (N)". No qualifying commit → OPEN. A ticket id appearing in a
   currently-dispatched lane cannot be detected from git and renders
   as OPEN — in-flight annotation is out of scope (no hand-curated
   state on this page, period).
3. **Gap ledger section.** The same module parses
   `../docs/enterprise-gap-ledger.md` headings (`## Gap #N — title
   (date)`) into a "defects we found in our own factory" list: number,
   title, date. Gaps whose remedy ticket landed (the gap body names
   ticket ids; match against the landed set) get the same computed
   checkmark + commit link. This section is the credibility core:
   a factory that publishes its own defect ledger with evidence links
   is making a claim no slide deck can.

### Part B — the page

4. **Route `app/roadmap/page.jsx`**, statically exported like every
   existing page, added to `SiteNav` and the footer. Layout per the
   locked brand system (BRAND-LOCK.md / WEBSITE-BUILD-GUIDE.md tokens,
   existing component styles — no new visual language): three bands,
   in order: **Shipped** (landed tickets, newest first, each with its
   commit), **Open** (remaining tickets grouped by phase, priority
   badges), **Defect ledger** (Part A.3). A header line states the
   derivation contract in one sentence ("every checkmark on this page
   is computed from a landing commit in the public history — nothing
   here is hand-maintained") and shows the build's HEAD SHA and date.
5. **Commit references.** Each landed item links to
   `${REPO_URL}/commit/<sha>` (the existing `site/lib/repo-url.js`
   constant; the repo is public, so links resolve). The page renders
   the short SHA as visible text alongside the link so the record is
   legible in print/screenshots too. No feature flag.
6. **Scrub gate, allowlist-only.** The page renders ONLY the fields
   named in A.1-A.3 (ids, titles, dates, priorities, first-sentence
   purposes, gap headings, short SHAs). It must never render ticket or
   ledger BODY text wholesale: bodies contain internal hostnames,
   infrastructure details, and incident narratives not yet cleared for
   publication. A unit test asserts the rendered HTML contains no
   string matching `cognitiveservices`, `azure`, `127.0.0.1`,
   `localhost`, or `@` (the allowlist posture: structured fields only,
   proven by test).

### Part C — honesty constraints

7. No dates promised, no "coming soon", no percentage-complete bars.
   The page states what is open and what landed, nothing else. Open
   tickets render their priority and effort as written; if the
   operator reprioritizes, the ticket file is the edit surface and the
   page follows at next build.

**Blast radius:** LOW — static site only; the factory, dashboard, and
evidence chain are untouched. **Rollback:** delete the route and nav
entry.

## 3. Acceptance criteria

1. [ ] `npm run build` (static export) succeeds with the new route;
   the page renders Shipped / Open / Defect ledger from fixture and
   real repo data with zero hand-maintained state.
2. [ ] Landing detection, proven by unit tests on fixed git-log
   fixtures: a `docs:`-only ticket-authoring commit does NOT mark its
   ticket landed; both historical subject styles DO; earliest
   qualifying commit wins; unmatched ticket renders OPEN.
3. [ ] The five already-landed phase-5 tickets (5-04 through 5-08,
   5-10, 5-11) each render shipped with the correct commit SHA from
   the real history; 5-01/5-02/5-03 render per their real history;
   this list is asserted against `git log` at test time, not
   hard-coded.
4. [ ] Gap-ledger entries render number/title/date only; gaps with a
   landed remedy ticket show the computed link.
5. [ ] The scrub test (Part A.6) passes against the fully rendered
   page HTML.
6. [ ] The derivation-contract header renders the build HEAD SHA; the
   nav and footer link the new page; existing pages byte-stable
   except the nav addition.
7. [ ] No new npm dependencies; `npm run build` remains the only
   build step; the site README documents the roadmap derivation in
   one short section.

## 4. Out of scope

- In-flight/lane status (no source of truth in git; nothing
  hand-curated may substitute).
- Publishing ticket or gap-ledger body text (future, after a
  clearance pass).
- CI/deploy automation for the site (existing process unchanged).
- Backfilling or rewriting historical commit subjects.
- Editing ticket `Status:` fields (separate hygiene task; this page
  ignores them by design).

## 5. Permitted new dependencies

None. (`git` is already required to build from a checkout; the
derivation shells out to it at build time only.)

## 6. Validation

From `site/`: `npm ci && npm test` (add the minimal test runner
invocation the repo already uses elsewhere if none exists in `site/`
— `node --test` with zero new dependencies) `&& npm run build`.
Manual smoke: open the exported page, verify 5-07's checkmark links
commit `04d5d77`, verify no internal hostname appears in view-source.
