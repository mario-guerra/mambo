# MAMBO-7-01 — Rebrand, pass 1: SALSA → MAMBO in code and infrastructure

**Sprint:** 7 · **Priority:** P0 · **Effort:** L · **Status:** MERGED (`ff597e9`)

**Depends on:** none (but MUST execute in a quiet window: no lane
worktrees in flight). Touches `crates/*` (workspace-wide mechanical
rename), `infra/plane-a/*`, `infra/compose/*`, `config/*`. No locked
globs are edited. No new schema files in this pass except the alerter
successor version named below.

**Spec basis:** `docs/operations/rebrand-plan.md` (RATIFIED
2026-12-07, both operator rulings recorded): bucket 1 (live
identifiers) renames; bucket 2 (historical citations) is untouchable.

## 1. Why

The factory was built under the working name SALSA and rebranded to
MAMBO at the product level, but the build artifacts still speak the
old name: the binary, crate names, env vars, Docker resource prefixes,
registry repository, and runtime schema strings. Every demo,
screenshot, and evidence row minted today carries a brand that no
longer exists. The operator has directed a full scrub of live
identifiers while preserving recorded history verbatim.

## 2. Required change

1. **Crates and binary.** `salsa-cli` crate → `mambo-cli`; the
   installed binary `salsa` → `mambo`; all workspace member references,
   `use` paths, and doc invocations follow. Rustdoc and comments that
   describe the system as SALSA are reworded to MAMBO; comments citing
   historical ticket ids (`SALSA-N-NN`) keep those ids verbatim.
2. **Environment variables.** Every `SALSA_*` env var is renamed to
   the `MAMBO_*` equivalent (e.g. `SALSA_TEST_ADMIN_DATABASE_URL` →
   `MAMBO_TEST_ADMIN_DATABASE_URL`, `SALSA_ROUTING_TABLE_PATH` →
   `MAMBO_ROUTING_TABLE_PATH`). No compatibility fallback: this is a
   cutover, and the operator approved the teardown (ruling 2).
3. **Docker and Plane A.** Resource prefixes `salsa-plane-a-*` →
   `mambo-plane-a-*` (containers, networks, egress network), label
   namespace `salsa.plane` → `mambo.plane`, checkout refs
   `salsa-align-*` → `mambo-align-*`, registry repository
   `127.0.0.1:5010/salsa/plane-a-sandbox` →
   `127.0.0.1:5010/mambo/plane-a-sandbox`. Rebuild the Plane A image
   via `infra/plane-a/build.sh` and repin `config/plane-a.toml` to the
   new digest in the same commit.
4. **Runtime schema strings owned by code.** `salsa-alert.v1` →
   `mambo-alert.v2` as a successor version per operator ruling 1;
   the emitter writes only the new identifier. Frozen schema files
   under `contracts/schemas/` are NOT edited.
5. **Restate service names and measures.** Service registration names
   and measure prefixes that embed `salsa` move to `mambo`. Deployment
   re-registration happens in MAMBO-7-03, not here; this ticket only
   changes what the code declares.

## 3. Acceptance criteria

- [ ] `rg -i '\bsalsa\b' crates/ infra/ config/ --type-not md` returns
      only bucket-2 matches: historical ticket-id citations
      (`SALSA-N-NN`) and quotations of recorded history. The exit
      report pastes the full residual match list and classifies every
      line.
- [ ] The workspace builds and the binary installs as `mambo`; no
      target, alias, or wrapper named `salsa` remains.
- [ ] `config/plane-a.toml` pins the freshly built
      `127.0.0.1:5010/mambo/plane-a-sandbox@sha256:…` digest and
      `infra/plane-a/build.sh` verification passes against it.
- [ ] The live execution suite
      (`cargo test -p stage-runner --test execution_live -- --ignored`)
      passes with the renamed resources end to end.
- [ ] All `MAMBO_TEST_*` env vars drive the ignored DB suites; no test
      reads a `SALSA_*` variable.
- [ ] Full DoD green from `crates/`: `cargo fmt --check`,
      `cargo clippy --workspace --all-targets -- -D warnings`,
      `cargo test --workspace`.

## 4. Out of scope

- Editing any locked glob (`contracts/schemas/*`, policies, ADRs,
  phase-1 tickets, `.agent/workflows/*`, `.github/workflows/*`,
  `infra/plane-b/*`, `AGENTS.md`), even where it mentions SALSA.
- Renaming historical ticket ids anywhere, including in code comments.
- Markdown/docs/dashboard-string mentions (MAMBO-7-02) and the live
  redeploy/re-registration (MAMBO-7-03).
- Renaming `factory_*` database roles (brand-neutral, stays).
- Rewriting git history in any form.

## 5. Permitted new dependencies

None.

## 6. Live seams

- Plane A image build and registry push
  (`infra/plane-a/build.sh` against the ephemeral :5010 registry):
  covered by running the script live and verifying the repinned digest
  pulls back by digest.
- Stage sandbox topology (renamed networks, proxy, labels) against the
  real Docker daemon: covered by the ignored
  `stage-runner execution_live` suite, which must pass live.
- Hash-chained evidence store writes under renamed measure prefixes:
  covered by the ignored DB-backed suites run against the live
  Postgres via the `MAMBO_TEST_*` URLs.
