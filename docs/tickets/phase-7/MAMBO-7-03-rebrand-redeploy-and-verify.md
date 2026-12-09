# MAMBO-7-03 — Rebrand, pass 3: cutover redeploy and live verification

**Sprint:** 7 · **Priority:** P0 · **Effort:** M · **Status:** MERGED (`44cd9fd`)

**Depends on:** MAMBO-7-01 and MAMBO-7-02 (all renames landed on main
before the cutover). Touches `infra/compose/*` runtime state (teardown
and redeploy), Restate service registrations, running containers, and
`docs/operations/*` runbook updates recording the new deploy shape. No
locked globs are edited.

**Spec basis:** `docs/operations/rebrand-plan.md` ruling 2: operator
approved a brief teardown of the running deployment for a one-cutover
rename (recorded 2026-12-07).

## 1. Why

MAMBO-7-01/7-02 change what the code declares; nothing live changes
until the stack is torn down and brought back under the new names.
Restate remembers old service registrations, containers carry old
labels, and compose services read renamed env vars. A deliberate,
verified cutover closes the rebrand; anything less leaves a
half-renamed deployment that lies to the dashboard.

## 2. Required change

1. **Teardown.** Stop the compose stack cleanly (preserving the
   Postgres volume: the evidence chain and its history survive the
   rebrand untouched).
2. **Cutover.** Bring the stack up from the renamed compose files and
   env; re-register Restate deployments under the new service names;
   remove stale registrations for the old names.
3. **Verification, scripted.** Each check below is run live and its
   output pasted in the exit report:
   - Restate ingress answers the identity probe and lists only
     MAMBO-named services.
   - Dashboard serves on its production port with MAMBO branding and
     live KPI data from the preserved evidence store.
   - MCP operator surface answers a read verb against the live store.
   - One full ignored live suite pass:
     `stage-runner execution_live` (sandbox topology under new names)
     and the DB-backed intake suite (writes under new measure names).
   - Evidence-chain verification passes over the preserved store,
     proving the rebrand added rows without breaking the chain.
4. **Runbook.** Update the deploy/operations docs with the post-rename
   service names, container names, and verification commands.

## 3. Acceptance criteria

- [ ] Old-name Restate registrations are gone; new-name services
      answer; probe outputs pasted in the exit report.
- [ ] Dashboard and MCP surfaces verified live under MAMBO naming
      with pre-rebrand evidence rows still rendered (history
      preserved).
- [ ] Evidence-chain verification passes across the rename boundary.
- [ ] Both named ignored live suites pass against the redeployed
      stack.
- [ ] Runbook docs match the deployed reality (service names, ports,
      commands copy-paste clean).
- [ ] Full DoD green from `crates/` (no code changes expected; the
      gate guards against drift sneaking into this pass).

## 4. Out of scope

- Any code or docs rename work (belongs to MAMBO-7-01/7-02; if the
  cutover exposes a missed rename, record it and escalate rather than
  patching here).
- Dropping or migrating the Postgres volume; the evidence store
  persists byte-for-byte.
- Renaming `factory_*` database roles.

## 5. Permitted new dependencies

None.

## 6. Live seams

This ticket is entirely live seams; its offline tests stub nothing.

- Restate service registration/deregistration against the live
  runtime: covered by the scripted identity probe and service list in
  the verification step.
- Compose stack lifecycle with preserved Postgres volume: covered by
  the teardown/up sequence plus evidence-chain verification over the
  surviving store.
- Plane A sandbox topology under the renamed resources: covered by
  the live `execution_live` suite against the redeployed stack.
- Dashboard and MCP live serving: covered by the scripted HTTP checks
  in the verification step.
