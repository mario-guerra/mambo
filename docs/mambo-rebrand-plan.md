# MAMBO rebrand — Phase B migration plan

**Status:** RELEASE GATE (operator ruling 2026-12-03): no public release ships
with two names. Every functional runtime surface below (env vars, binaries,
crate names, service names, markers, branch prefixes) must read MAMBO before
go-live; SALSA survives only in immutable history (ticket IDs, commit
subjects, evidence-chain records, frozen reports). Sequencing: Phase B
executes after the MAMBO-10-01 end-to-end victory run and after all in-flight
lanes merge, so the rename never destabilizes the pipeline mid-demonstration.
Phase A (documentation-level rebrand) landed with this document. Brand
identity is locked by the operator (2026-12-01): name
**MAMBO**, expansion *Mostly Autonomous, Managed Build Orchestration*, future
CLI binary `mambo`, canonical domain `https://mambo.build`, lineage
"Industrializes the SOLO Protocol". The project's working name was **SALSA**
(*Software Assembly Line with Supervised Autonomy*).

This plan enumerates every remaining functional SALSA surface so each can be
ticketed through the factory pipeline. Nothing below was changed in Phase A:
the pipeline is live, and every item here is load-bearing for the running
binary, the evidence chain, or a frozen/locked artifact. Inventory built with
`rg -il salsa` across the full tree (2026-12-01); every hit is classified at
the bottom.

## Ground rules for Phase B

1. **One surface per ticket**, each with its own blast radius and rollback
   note — these are T2/T3 changes, not a bulk rename.
2. **Immutable history stays SALSA**: existing ticket IDs (`SALSA-N-NN`,
   `SF-1-NN`), commit subjects, evidence-chain records, and historical
   reports/escalations are never rewritten. The evidence chain's integrity
   depends on this.
3. **Compatibility before cutover**: where a name is consumed by a running
   service (env vars, markers, branch prefixes), ship a release that accepts
   both names before removing the old one. Precedent: the FAB→SALSA rename
   kept the `fab-control-plane_*` Docker volume names ("pre-rename volume;
   holds the P1 evidence chain — never recreate",
   `infra/compose/docker-compose.yml`).

## Phase B surfaces

### B1. CLI binary and `salsa-cli` crate

- **Locations:** `crates/salsa-cli/` (crate `name = "salsa-cli"`, `[[bin]]
  name = "salsa"` in `crates/salsa-cli/Cargo.toml`); workspace member list in
  `crates/Cargo.toml`; `crates/Cargo.lock`; literal `"salsa"` binary-name
  assertions inside `crates/salsa-cli/src/main.rs` tests; every doc and
  script that invokes `salsa <verb>` (e.g. `docs/operations/submitting-work.md`,
  `infra/compose/README.md`, `crates/orchestration/scripts/*.sh`).
- **Plan:** rename crate dir + package to `mambo-cli`, `[[bin]]` to `mambo`;
  optionally ship a `salsa` alias bin (or symlink) for one release; update
  docs/scripts in the same ticket.
- **Interim (landed 2026-12-02):** a `mambo` compat alias `[[bin]]` now
  ships from `crates/salsa-cli` (same `src/main.rs`; compat-before-cutover
  ground rule). `mambo <verb>` is real today; `salsa` remains canonical and
  everything internal still invokes it. B1 remains the full cutover.
- **Blast radius:** HIGH. Compose services, entrypoints
  (`infra/compose/planning-endpoint-entrypoint.sh`), CI, operator muscle
  memory, and every runbook invoke `salsa`. Requires image rebuilds and
  redeploy (gap-ledger #34: merge ≠ deploy — plan the restart explicitly).

### B2. `SALSA_*` environment variables (~70 names)

- **Locations:** read in `crates/*` (orchestration, intake, gh, backup,
  alerter, dashboard, model-gateway, stage-runner, sandbox, artifact-store,
  evidence, runs, salsa-cli); set in `infra/compose/docker-compose.yml`,
  `infra/plane-a/*`, `.github/workflows/rust-ci.yml`
  (`SALSA_GITLEAKS_BIN`, `SALSA_CARGO_DENY_BIN`), operator `.env` files, and
  documented in `docs/operations/backup-restore.md` and
  `infra/compose/README.md`. Full list obtainable via
  `rg -o 'SALSA_[A-Z_0-9]+' crates config infra .github | sort -u`.
- **Plan:** introduce `MAMBO_*` readers with `SALSA_*` fallback (warn on
  fallback), migrate compose/CI/`.env`, then remove fallback one release
  later.
- **Blast radius:** HIGH. A missed variable fails closed at boot (intake,
  backup, alerter) or silently changes behavior (defaults). Touches secrets
  handling (`SALSA_MODEL_GATEWAY_API_KEY`, `SALSA_OPERATOR_TOKEN`,
  `SALSA_ALERTER_WEBHOOK_URL`) — coordinate with the operator's untracked
  `.env`.

### B3. Compose project, Restate node name, container paths, volumes

- **Locations:** `infra/compose/docker-compose.yml`: project
  `name: salsa-control-plane`; Restate `--node-name
  ${RESTATE_NODE_NAME:-salsa-control-plane}`; in-container paths
  `/var/lib/salsa/{checkouts,alerts,backups}`, `/var/log/salsa`; alerter
  readiness file `/var/lib/salsa/alerts/alerter-ready`; volume external names
  still `fab-control-plane_*` (deliberately pre-pre-rename). Restate
  *service* names are unbranded Rust handler names (`PlanWorkflow`,
  `ExecutionWorkflow`, …) — **no Restate service rename needed**.
- **Plan (operator ruling 2026-12-03: migrate, do not keep historical
  names):** stateful identifiers are renamed via copy-and-verify migration
  at a quiet point (no runs in flight). `postgres-data` (the evidence chain)
  moves into fresh `mambo-control-plane_*` volumes via the factory's own
  backup/restore machinery (restore a verified backup into the new volume;
  `docs/operations/backup-restore.md`), with a raw `docker run --rm -v
  old:/from -v new:/to alpine cp -a /from/. /to/` copy as fallback.
  `restate-data` is not migrated: it holds only durable in-flight invocation
  state, so a quiet-point cutover starts it fresh under the new compose
  project and node name, then re-registers deployments. Compose project,
  node name, and container paths rename in the same cutover; paths move with
  env-var defaults in B2. Old volumes are deleted only after `mambo
  verify-chain` passes green on the new stack.
- **Blast radius:** CRITICAL for data (`postgres-data` holds the evidence
  chain). Mitigation: migration is copy-based (old volumes untouched until
  the verify gate), uses the shipped backup/restore path, and doubles as the
  factory's proof-of-restore exercise.

### B4. Postgres artifacts

- **Locations:** scratch verification databases `salsa_backup_verify_<uuid7>`
  (`crates/backup/src/scratch.rs`, documented in
  `docs/operations/backup-restore.md`); test databases `salsa_landed_test_*`
  (`crates/orchestration/src/lib.rs` test harness and sibling crates). The
  production database is named `factory` (unbranded); roles are unbranded.
- **Plan:** rename scratch/test prefixes to `mambo_*` in the same ticket as
  B2 (they are code constants, not stored data).
- **Blast radius:** LOW. Scratch DBs are created/dropped per run; the only
  risk is the backup janitor's prefix-scoped cleanup missing orphans from
  the old prefix — drop any stragglers once.

### B5. GitHub surfaces (operator actions + config)

- **Locations:** repo **`mario-guerra/salsa`** — **renamed to
  `mario-guerra/mambo` by the operator 2026-12-02** (old URL redirects;
  local remotes updated; config slugs below still read
  `mario-guerra/salsa` and ride the redirect until this surface's ticket
  lands); GitHub App **`salsa-bot`** and committer
  identity `salsa-bot[bot]` / `360737964+salsa-bot[bot]@users.noreply.github.com`
  (`config/github-app.v1.toml`); repo slug pinned in
  `config/test-commands.v1.toml` (`[repositories."mario-guerra/salsa"]`),
  `config/github-app.v1.toml`, compose default
  `SALSA_REPOSITORY_SLUG: mario-guerra/salsa`, and a hardcoded PR URL in
  `crates/gh/src/check.rs` tests.
- **Plan:** operator renames the repo and App; then one ticket updates the
  versioned config files (next config version, per the config discipline)
  and test fixtures. Bot identity rename changes the committer email —
  future commits will have a different author identity; historical commits
  are untouched.
- **Blast radius:** MEDIUM. Installation tokens, webhooks, and branch
  protection follow the App; slug mismatches fail publish admission closed.
  Sequence: GitHub rename first (redirects keep the old slug working), then
  config.

### B6. Publish branch prefix `salsa/<request-id>` and `.salsa/` repo path

- **Locations:** `crates/gh/src/publish.rs` (`format!("salsa/{request_id}")`),
  tests in `crates/gh/src/gitwork.rs` / `crates/gh/src/check.rs`; deletion
  declarations path `.salsa/deletion-declarations.toml`
  (`crates/gh/src/admission.rs`); documented in `infra/compose/README.md`
  and `crates/gh` docs.
- **Plan:** switch new publications to `mambo/<request-id>`; replay logic
  must still recognize existing `salsa/*` branches (publish replays durable
  facts — do not break idempotent re-publish of pre-rename requests).
  `.salsa/` → `.mambo/` with a both-paths admission window.
- **Blast radius:** MEDIUM. Open draft PRs and any branch-pattern
  automation/protection on the target repo reference `salsa/*`.

### B7. Stage I/O markers and plane-A names

- **Locations:** `.salsa-stage-input` / `.salsa-stage-output` workspace dirs
  (`crates/stage-runner/src/adapters.rs`) mirrored verbatim in the
  **T3-locked** `.agent/workflows/stage-{code,review,fix}.md`; plane-A
  network/container/ACL names `salsa-plane-a-*`, `salsa_safe_ports`,
  `salsa-access.log`, registry image path `127.0.0.1:5010/salsa/plane-a-sandbox@sha256:…`
  (`config/plane-a.toml`, `infra/plane-a/*`).
- **Plan:** marker rename requires a synchronized change to locked workflow
  files → **T3 operator approval** per `.lockedfiles`. Plane-A names are
  ephemeral per stage run; rename plus image rebuild/repin (new digest in
  `config/plane-a.toml`).
- **Blast radius:** HIGH for markers (code-stage agents navigate by these
  exact dir names; a mismatch breaks every execution stage). MEDIUM for
  plane-A (digest repin is a config change with conformance smoke).

### B8. `.lockedfiles`-protected docs and AGENTS.md

- **Locations:** `AGENTS.md` (title "Agent instructions — SALSA"; already
  flagged stale by gap-ledger #39), `docs/policies/*`,
  `docs/architecture/adr/*` (incl. `adr/README.md`'s "SALSA — Software
  Assembly Line with Supervised Autonomy"),
  `docs/architecture/reference-architecture.md`, `docs/critiques/*`,
  `.agent/workflows/*`, `.github/workflows/rust-ci.yml` comments,
  `.gitleaks.toml` header comment.
- **Plan:** each requires explicit **T3 human approval**. ADRs/critiques are
  frozen records — prefer an amendment note over edits. AGENTS.md should be
  rewritten anyway (#39); fold the rename in.
- **Blast radius:** LOW technically, HIGH procedurally (amendment
  discipline, lock process).

### B9. Ticket ID convention for future tickets (`MAMBO-N-NN`)

- **Locations:** `crates/contracts/src/ticket_lint.rs` enforces literal
  `# SALSA-<N>-<NN> — <title>` (rule + remedy strings + fixtures);
  `docs/operations/ticket-template.md` documents it; intake enforcement
  (SALSA-3-11) consumes it.
- **Plan:** extend the lint to accept `# MAMBO-<N>-<NN>` (new tickets) while
  continuing to accept `# SALSA-` for in-flight/historical tickets
  (SALSA-3-27 is mid-execution; SALSA-3-28/29/30 are queued). Update
  the template doc in the same ticket. Never renumber or retitle existing
  ticket files — IDs are referenced by the evidence chain.
- **Blast radius:** MEDIUM. Lint is consumed at intake (fail-closed): a
  grammar bug refuses all new work at $0.00 — which is at least cheap.

### B10. Architecture artifacts (generated display labels)

- **Status: DONE** — operator commit `e856858` (2026-12-02) regenerated the artifacts with MAMBO labels per the maintenance contract.
- **Locations:** `architecture-artifacts/*.json` (source of truth) and
  generated `*.html` / `png/` with SALSA display labels
  (`factory-system.architecture.*`, `request-lifecycle.lifecycle.*`).
- **Plan:** edit JSON labels, regenerate HTML/PNG per the maintenance
  contract in `architecture-artifacts/README.md` (do not hand-patch HTML
  again).
- **Blast radius:** LOW. Display-only.

### B11. Website guide claim vs current reality

- The website build guide advertises `mambo publish --target local
  --dry-run`. **Current reality:** the verb exists and works — as
  `salsa publish <request-id> [--target local|github] [--dry-run]`
  (SALSA-2-13, SALSA-3-06, SALSA-3-08; `crates/salsa-cli/src/main.rs`,
  `crates/gh/src/publish.rs`). The gap is the binary name only, closed by
  B1. ~~Until B1 lands, any public copy showing `mambo …` commands describes
  the future interface, not the shipping one — the website must not imply a
  `mambo` binary exists today.~~ **Resolved 2026-12-02:** the `mambo` compat
  alias bin (see B1 interim note) makes `mambo …` commands real; public copy
  may use them.

## Suggested ticket sequencing

1. B9 (lint accepts both prefixes) — unblocks authoring `MAMBO-N-NN` tickets.
2. B2 (env fallback) → B1 (binary/crate rename + alias) → B3 (stateless
   compose names) as a dependent chain.
3. B5 (operator GitHub renames) → B6 (branch prefix) after B1.
4. B4, B7, B10 independently; B8 last, batched under one T3 approval.

## Full `rg -il salsa` inventory classification (2026-12-01)

| Path | Class | Reason |
|---|---|---|
| `README.md` | **Phase A — changed** | Title/expansion, prose, alt text; lineage note added; `salsa` CLI literals kept |
| `docs/software-factory-field-guide.md` | **Phase A — changed** | Current-tense product prose (3 mentions); ticket IDs, `salsa-cli` path, incident narratives kept |
| `docs/positioning-notes.md` | **Phase A — changed** | Product prose + comparison table; ticket IDs and `salsa migrate` kept |
| `docs/operations/submitting-work.md` | **Phase A — changed** | Title only; all CLI commands and ticket IDs kept |
| `architecture-artifacts/README.md` | **Phase A — changed** | Title only; historical 2026-11-18 rename note kept |
| `docs/mambo-rebrand-plan.md` | **Phase A — new** | This document |
| `docs/enterprise-gap-ledger.md` | Excluded | Remaining hits are ticket IDs, `SALSA_*` env vars, `salsa-cli` path, and the recorded operator ruling in row 33 (historical ruling text) |
| `docs/operations/backup-restore.md` | Excluded | All hits are `SALSA_*` env vars, `salsa_backup_verify_*` DB names, container paths, ticket IDs (→ B2/B4) |
| `docs/operations/ticket-template.md` | Excluded | Documents the mechanically enforced `# SALSA-` lint contract (→ B9) |
| `docs/architecture/execution-loop-defect-resolutions.md` | Excluded | Ratified/frozen design record; hits are the SALSA-2 ticket-set reference and CLI verbs |
| `docs/architecture/adr/*` | Excluded | `.lockedfiles` (T3) + frozen records (→ B8) |
| `docs/audit/*` (2026-11-29 report + remediation plan) | Excluded | Dated historical records |
| `docs/reports/**` | Excluded | Historical reports — per rebrand scope, untouched |
| `docs/tickets/**` | Excluded | Historical/active ticket records; SALSA-3-27 mid-execution; filenames and contents immutable |
| `AGENTS.md` | Excluded | `.lockedfiles` (→ B8) |
| `.agent/workflows/stage-*.md` | Excluded | `.lockedfiles` + functional stage markers (→ B7) |
| `.github/workflows/rust-ci.yml` | Excluded | `.lockedfiles` + functional env vars (→ B2/B8) |
| `.gitleaks.toml` | Excluded | Functional scanner policy (→ B8 comment-only) |
| `contracts/**` | Excluded | Frozen schemas/stage contracts + `.lockedfiles` |
| `crates/**` | Excluded | All source/Cargo/migrations functional (→ B1/B2/B4/B6/B7/B9) |
| `config/**` | Excluded | Versioned runtime config (→ B5/B7) |
| `infra/compose/**`, `infra/plane-a/**` | Excluded | Running deployment + plane config (→ B2/B3/B7); `infra/plane-b/*` also `.lockedfiles` |
| `architecture-artifacts/*.{json,html}` | Excluded | Generated artifacts with display labels (→ B10) |
