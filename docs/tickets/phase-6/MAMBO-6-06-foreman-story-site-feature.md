# MAMBO-6-06 — The chain of command: owner, foreman, factory (site feature)

**Sprint:** 6 · **Priority:** P1 · **Effort:** M · **Status:** MERGED (`022ab5f`)

**Depends on:** MAMBO-5-09 (the write surface being described) and
MAMBO-5-13 (the derive-from-repo-truth site machinery this reuses).
Touches the `site/` submodule (mario-guerra/mambo-website) only, plus
this ticket file.

**Spec basis:** operator directive (2026-12-07): the MCP operator
server enables a working model worth telling — "I am the factory
owner, my agent is the foreman, and it uses MCP to conduct the work
for me" — as a feature on the website (this ticket) and a blog
writeup (separate, operator-owned).

## 1. Why

The MCP operator surface (MAMBO-5-08/5-09) is the factory's most
legible differentiator for an outside reader: a human owner sets
intent and holds the irreversible keys; a foreman agent conducts the
work through fifteen typed verbs; every write lands in an append-only
audit table under tiered, fail-closed governance. Today none of that
is visible on mambo.build. The story also demonstrates the site's own
standing principle: don't describe the system, derive the description
from the system.

## 2. Required change

1. **A `/foreman` page** (nav label and exact title per the brand
   voice; "chain of command" framing) telling the three-role story:
   - **The owner** (human): sets intent, budgets, and policy; holds
     the human-only verbs and the confirm token for irreversible
     actions.
   - **The foreman** (agent over MCP): observes everything through
     the nine read tools, conducts work through the governed write
     verbs, cannot exceed the policy file, and cannot self-approve an
     irreversible action (the single-use confirm token prints to the
     server's stderr — a channel only the owner sees).
   - **The factory** (pipelines): plans, builds, tests, reviews,
     fixes, publishes, with evidence for every step.
2. **The verb table is derived, not typed.** At build time, parse
   `config/operator-verbs.v1.toml` from the factory checkout (the
   `MAMBO_REPO_ROOT` machinery from MAMBO-5-13) and render the verb
   catalog: verb, minimum tier (agent/human), confirm-token
   requirement. The read-tool list may be a hand-written narrative
   (it is stable prose, not policy), but every governance claim in
   the table must come from the parsed policy file so the page cannot
   drift from the deployed rules. The derivation module follows
   `lib/roadmap.js` conventions: CJS, zero new dependencies, clear
   failure when the factory checkout is absent.
3. **Fail-closed is the headline property.** The page must state,
   because the policy file says so, what happens when the policy file
   is absent or malformed: every write refuses, reads keep working.
4. **Honest edges.** No claims of full autonomy: the owner ratifies
   plans, resolves escalations above the agent's tier, and supplies
   the confirm token for irreversible verbs. The word "mostly" in
   MAMBO's name is the brand; keep it honest.
5. **Home page gets one pointer.** A single short section or card on
   the home page linking to `/foreman` — no restructuring of the
   existing page.
6. **Scrub gate extends.** The existing rendered-HTML scrub test
   covers the new page (no hostnames, no keys, no `@`, no local
   paths).

## 3. Acceptance criteria

1. [ ] `/foreman` renders the three-role story and the derived verb
   table; every tier/confirm value in the table comes from parsing
   `config/operator-verbs.v1.toml` at build time — a test fixture
   with a modified policy file proves the rendering follows the file.
2. [ ] The derivation fails with a clear message when the factory
   checkout is missing, honoring `MAMBO_REPO_ROOT` exactly as
   `lib/roadmap.js` does (same resolution code path or shared
   helper).
3. [ ] The fail-closed behavior (absent/malformed policy refuses all
   writes, reads keep working) is stated on the page and sourced from
   the policy header comment or the ticket — not invented.
4. [ ] Home page links to the new page; nav includes it per the
   existing nav conventions.
5. [ ] Scrub test covers the new page; all existing site tests stay
   green; `npm run build` (static export) succeeds from the site repo
   standalone layout (the CI shape — set `MAMBO_REPO_ROOT`).
6. [ ] No new npm dependencies; brand system untouched beyond new
   content in existing patterns.

## 4. Out of scope

- The blog writeup (operator-owned, separate channel).
- Any factory-repo code change (the policy file is read, not moved).
- Screenshots/recordings of MCP sessions (future collateral).
- Auto-generating the read-tool list from Rust source.

## 5. Permitted new dependencies

None.

## 6. Validation

From `site/`: `npm test` and `npm run build`, plus a standalone-layout
build with `MAMBO_REPO_ROOT` pointing at the factory checkout
(the `/tmp` copy technique from the 5-13 CI fix reproduces CI).

## 7. Escalation path

Any apparent need for a new dependency, a factory-repo change, or a
claim the policy file cannot substantiate: STOP and record the
conflict in the lane report instead of working around it.
