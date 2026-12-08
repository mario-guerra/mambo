# Rebrand plan: SALSA → MAMBO in build artifacts

**Status:** EXECUTED 2026-12-07 (both operator rulings recorded below;
all three passes landed — see
`docs/reports/phase-7/MAMBO-7-03-exit-note.md` for the cutover record).
Executes in a quiet window (no lanes in flight) after phase-6 wave two
lands.

## Scope ruling

The operator's directive (2026-12-07): scrub all mentions of SALSA from
the **build artifacts** in favor of MAMBO; **history stays**. That
splits every mention into one of three buckets.

### Bucket 1 — live identifiers: RENAME

Everything a user, operator, or machine encounters when building or
running the factory today:

- `salsa` binary and `salsa-cli` crate (→ `mambo`, `mambo-cli`);
  every CLI invocation in docs and help text.
- `SALSA_*` environment variables (`SALSA_TEST_*`,
  `SALSA_ROUTING_TABLE_PATH`, `SALSA_BACKUP_ADMIN_DATABASE_URL`, …).
- Docker resource prefixes and labels: `salsa-plane-a-*` containers
  and networks, `salsa-plane-a-egress`, `salsa.plane` labels,
  `salsa-align-*` checkout refs.
- Registry repository `127.0.0.1:5010/salsa/plane-a-sandbox`
  (requires one Plane A image rebuild + repin).
- Runtime schema strings owned by code, e.g. `salsa-alert.v1`
  (→ `mambo-alert.v2` or version-equivalent bump; see ruling 1).
- Restate service names, dashboard UI strings, measure prefixes,
  crate-internal module naming, workspace metadata.
- Code comments and rustdoc that describe the *system* (not history)
  as SALSA.

### Bucket 2 — historical citations: KEEP

- Ticket IDs `SALSA-N-NN` wherever they cite recorded work (code
  comments, gap ledger, docs, test names). These are references to
  immutable history; renaming them falsifies the record, exactly like
  rewriting git history.
- `docs/tickets/phase-1/*` (locked) through phase-5 ticket files
  themselves: frozen history.
- Evidence rows already in the hash-chained store: untouchable by
  definition.

### Bucket 3 — locked/frozen files: PER-RULING

16 locked files mention SALSA, including
`contracts/schemas/evidence-envelope.v1/v2`, policies, ADRs, plane-b
infra, and `.github/workflows`. Each class needs an explicit operator
(T3) disposition recorded here before any edit.

## Operator rulings required

1. **Frozen schemas.** Proposal: never edit `*.v1`/`*.v2` schema
   files. Mint `mambo`-named successor versions only where code emits
   the identifier at runtime (e.g. alerter events); readers accept
   both during the transition. Existing evidence rows keep citing the
   old schema IDs; chain verification stays intact.
   **Ruling:** APPROVED by operator, 2026-12-07 ("yes, ok to mint new
   schema versions").
2. **Wire/DB-visible names** (Restate services, Docker labels, DB
   roles). Proposal: one cutover commit + one full redeploy
   (teardown + re-register) in the same quiet window; `factory_*` DB
   roles are brand-neutral and stay.
   **Ruling:** APPROVED by operator, 2026-12-07 ("I'm fine with a
   brief teardown of the running deployment").

## Execution shape (phase-7 tickets, authored after rulings)

1. **MAMBO-7-01** — mechanical rename, code + infra: crates, binary,
   env vars, Docker prefixes/labels, registry repo, config keys,
   Plane A rebuild + repin. One commit; full DoD; live suites rerun.
2. **MAMBO-7-02** — docs, dashboard strings, templates, site: every
   bucket-1 mention outside crates/infra; grep gate proves zero
   remaining bucket-1 `salsa` matches (a `rg` denylist with bucket-2
   exemptions, kept in the ticket).
3. **MAMBO-7-03** — redeploy + verification: stack teardown,
   re-register services, smoke the dashboard/ingress/MCP surface,
   update any pinned digests.

Phase-7 tickets carry `## Live seams` sections per TKT012; the
redeploy ticket's seams are the real Restate/Postgres/Docker
boundaries with scripted live checks.

## Quiet-window precondition

No lane worktrees in flight (the rename conflicts with everything).
Current blockers: lanes 6-07 and 6-09.
