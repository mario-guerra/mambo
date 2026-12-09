# MAMBO-7-02 — Rebrand, pass 2: SALSA → MAMBO in docs, dashboard, and surfaces

**Sprint:** 7 · **Priority:** P0 · **Effort:** M · **Status:** MERGED (`2f75ca3`)

**Depends on:** MAMBO-7-01 (code/infra rename lands first so docs can
cite the final names). Touches unlocked Markdown under `docs/`,
dashboard templates/strings in `crates/dashboard`, MCP tool
descriptions in `crates/mcp-operator`, `README`-class files, and the
`site/` submodule where it quotes factory identifiers. No locked globs
are edited.

**Spec basis:** `docs/operations/rebrand-plan.md` (RATIFIED
2026-12-07): bucket 1 renames, bucket 2 (historical citations) kept
verbatim, bucket 3 (locked files) untouched per the recorded rulings.

## 1. Why

After MAMBO-7-01 the machine speaks MAMBO but the prose still speaks
SALSA: operations docs, dashboards, MCP tool help, and the website
quote the old binary name, env vars, and resource prefixes. Docs that
contradict the running system are worse than no docs; every surface an
operator or reader touches must match the artifacts MAMBO-7-01
shipped.

## 2. Required change

1. **Operations and architecture docs (unlocked only).** Every
   bucket-1 mention in unlocked Markdown moves to the MAMBO
   equivalent: CLI invocations (`salsa …` → `mambo …`), env var names,
   Docker/resource prefixes, registry paths, service names.
   Historical ticket ids and quoted history stay verbatim. Locked
   docs (policies, ADRs, phase-1 tickets, reference architecture,
   critiques) are NOT edited.
2. **Dashboard.** Page titles, template strings, and KPI labels that
   say SALSA move to MAMBO. Container rebuild/redeploy is MAMBO-7-03.
3. **MCP operator surface.** Tool descriptions and help text that
   mention the `salsa` CLI or SALSA identifiers follow the rename.
4. **Site submodule.** Pages that derive from factory files (roadmap,
   foreman verb table) already re-derive at build time; this ticket
   fixes any hardcoded SALSA mentions in site copy and rebuilds to
   verify the derived tables pick up renamed sources.
5. **Denylist gate.** Add a repository script (location:
   `scripts/brand-scrub.sh`) that runs
   `rg -i '\bsalsa\b'` across the repo with an explicit, commented
   exemption list (locked globs, historical ticket-id citation
   patterns, git history) and exits nonzero on any unexempted match.
   The exit report runs it and pastes the output.

## 3. Acceptance criteria

- [ ] `scripts/brand-scrub.sh` exists, is documented at the top of the
      script itself, and exits zero on the final tree.
- [ ] Every residual `salsa` match in the repo is covered by a named
      exemption class (locked glob, historical ticket id, quoted
      history); the exit report lists the classes and sample counts.
- [ ] Dashboard renders with MAMBO branding in local test (template
      unit tests updated accordingly).
- [ ] MCP tool descriptions mention only `mambo` CLI forms.
- [ ] Site builds green and its derived tables (roadmap, foreman)
      reflect renamed factory sources; site tests pass.
- [ ] Full DoD green from `crates/`.

## 4. Out of scope

- Editing any locked glob, even where it mentions SALSA.
- Renaming historical ticket ids or editing phase-1 through phase-6
  ticket files.
- Live redeploy, service re-registration, container rebuilds
  (MAMBO-7-03).
- The mostlyautonomous.dev blog repo (separate property, separate
  pass if the operator wants one).

## 5. Permitted new dependencies

None.

## 6. Live seams

- Site static export against renamed factory sources: covered by
  running the site build live (`npm run build` in `site/`) and its
  test suite, which parse real factory files at build time.
- Dashboard template rendering: covered by the dashboard crate's
  template tests; the live container redeploy seam belongs to
  MAMBO-7-03 and is listed there.
