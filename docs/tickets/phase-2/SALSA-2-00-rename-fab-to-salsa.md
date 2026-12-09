# SALSA-2-00: rename FAB → SALSA across code, infra, and collateral

**Phase:** 2 (entry) · **Priority:** P1 · **Effort:** S · **Status:** MERGED (executed in phase 2; predates per-ticket landing SHAs)
UNTIL SF-1-19 merges (Phase 1 must close under its original name).

## 1. Overview

The project is renamed from **FAB — Factory for Agentic Builds** to
**SALSA — Software Assembly Line with Supervised Autonomy**. This ticket is
the single mechanical rename of everything *live*: code, binaries,
environment variables, telemetry identity, compose stack, and current
collateral. History is never rewritten: frozen specs, Phase 1 tickets and
reports, evidence already in the chain, and past commit subjects keep the
old name — they are dated historical records, and the evidence chain
surviving a rename untouched is itself a property worth demonstrating.

The rules of engagement in `docs/tickets/phase-1/README.md` are binding for
this ticket (read it; its phase-1 numbering specifics aside, every rule
applies), as are `.lockedfiles` and `AGENTS.md`.

## 2. Technical

### In scope — rename these

1. **CLI crate and binary.** `crates/fab-cli/` → `crates/salsa-cli/`;
   package name `fab-cli` → `salsa-cli`; binary `fab` → `salsa` (every
   subcommand is then `salsa verify-chain`, `salsa evidence`,
   `salsa check consistency`, `salsa approve plan`). Update the workspace
   `members` list; `Cargo.lock` regenerates.
2. **Environment variable prefix.** Every `FAB_*` variable → `SALSA_*`
   (14 distinct: `ARTIFACT_ROOT`, `ATTRIBUTION_DATABASE_URL`,
   `CHECKOUT_ROOT`, `EVIDENCE_COMMIT_FAILPOINT`, `JAEGER_QUERY_URL`,
   `MODEL_GATEWAY_API_KEY`, `MODEL_GATEWAY_BASE_URL`, `OPERATOR_TOKEN`,
   `OTLP_ENDPOINT`, `PLANNING_EFFECT_LOG`, `REPOSITORY_ROOT`,
   `ROUTING_TABLE_PATH`, `STAGE_CONTRACT_ROOT`, `TEST_BIN`). Rename them
   everywhere they appear in unlocked files: Rust sources, test files,
   `crates/orchestration/scripts/live-crash-resume.sh`, compose files,
   unlocked docs. `FACTORY_*` and `POSTGRES_*` variables are NOT part of
   this rename — they name roles, not the project.
3. **Telemetry identity — one constant, two consumers.** The OTel
   `service.name` and instrumentation scope `"software-fab"`
   (`crates/evidence/src/telemetry.rs`) and the Jaeger query
   `service=software-fab` (`crates/fab-cli/src/main.rs`) must change to
   `"software-salsa"` **together**. Hoist the string into one `pub const`
   in `evidence::telemetry` and make the CLI consume it — the consistency
   checker must never be able to drift from the emitter again.
4. **Compose stack.** Project name `fab-control-plane` →
   `salsa-control-plane` in `infra/compose/docker-compose.yml`.
   **CRITICAL — data preservation:** the existing volumes
   (`fab-control-plane_postgres-data`, `_restate-data`,
   `_verification-logs`) contain the live evidence chain including the
   Phase 1 dogfood/exit evidence. Pin each top-level volume to its
   existing name so the renamed project reuses them:

   ```yaml
   volumes:
     postgres-data:
       name: fab-control-plane_postgres-data  # pre-rename volume; holds the P1 evidence chain — never recreate
     restate-data:
       name: fab-control-plane_restate-data
     verification-logs:
       name: fab-control-plane_verification-logs
   ```

   Add a comment in the compose file and a short note in
   `infra/compose/README.md` explaining why the volume names keep the old
   prefix. Destroying or re-initializing `postgres-data` is forbidden.
   Also update `Dockerfile.verify-chain` and the `verify-chain` service
   command for the new binary name.
5. **Collateral.** Root `README.md` (title, acronym expansion, any `fab`
   command examples), `infra/compose/README.md`,
   `architecture-artifacts/README.md` and the generated
   `*.architecture.html/json`, `*.lifecycle.html/json` where the name is
   display text. `docs/enterprise-gap-ledger.md` if it uses the name as
   branding (not where it quotes history).

### Explicitly NOT renamed (binding)

- **Schema `$id`s** (`https://software-fab.dev/...`): frozen and
  documented as opaque identifiers (reference architecture — they already
  survived `solofactory.dev` → `software-fab.dev`). Do not touch.
- **All locked paths** per `.lockedfiles`: schemas, `contracts/tests/*`
  (including the `fab-contract-tests` package name — cosmetic, invisible),
  ADRs, reference architecture, policies, phase-1 tickets,
  `.agent/workflows/*`, `.github/workflows/*`, `AGENTS.md`. The architect
  handles the T3-approved naming amendment (ADR note + `AGENTS.md`) in a
  separate commit — not yours.
- **Phase 1 reports** (`docs/reports/phase-1/*`): historical record.
- **Git history, commit subjects, `SF-1-NN` ticket ids**: immutable.
- **Evidence chain contents and attribution rows**: never rewritten.
- **Jaeger spans** recorded under `software-fab`: lost to queries after
  the rename — acceptable; Jaeger all-in-one uses in-memory storage, so
  these spans do not survive a restart anyway. Record this in the commit
  body.

### Operator actions (document in your final summary, do not perform)

- GitHub repository rename `software-fab` → chosen SALSA slug (GitHub
  redirects old URLs automatically).
- Shell profiles / local notes: re-export `SALSA_*` variables.
- Restart the compose stack under the new project name and confirm the
  pinned volumes attached (evidence intact).

## 3. Validation

1. DoD: `cargo fmt --check`, `cargo clippy --workspace --all-targets --
   -D warnings`, `cargo test --workspace` (serial) — all green; ajv suite
   76 PASS.
2. **Rename gate:** from the repo root,
   `git grep -riE '\bfab\b|FAB_|software-fab' -- ':!docs/tickets/phase-1' ':!docs/reports/phase-1' ':!docs/architecture' ':!docs/policies' ':!docs/critiques' ':!contracts' ':!.agent' ':!.github' ':!AGENTS.md' ':!docs/tickets/phase-2/SALSA-2-00-rename-fab-to-salsa.md' ':!crates/Cargo.lock'`
   returns **nothing** except the pinned volume names in
   `infra/compose/docker-compose.yml` and their README note. `Cargo.lock`
   is excluded only for third-party matches; the workspace's own entries
   must be clean.
3. Live smoke against the untouched store: `salsa verify-chain` clean;
   `salsa evidence <P1 dogfood request id> --verify` returns the envelope
   with chain verified (proves the rename preserved the evidence volume).
4. One fresh in-memory-exporter consistency run (the existing unit tests
   cover this) proving emitter and checker share the telemetry constant.

## 4. Acceptance criteria

- [ ] Binary installs and runs as `salsa`; no `fab` binary is produced.
- [ ] Zero `FAB_*` references in unlocked, non-historical files (gate
      above passes, modulo the pinned volume names).
- [ ] Telemetry service name and Jaeger query share one constant, value
      `software-salsa`.
- [ ] Compose project renamed with all three volumes pinned to their
      pre-rename names; `salsa verify-chain` green against the existing
      store after the rename.
- [ ] Collateral (READMEs, architecture artifacts) reads SALSA — Software
      Assembly Line with Supervised Autonomy.
- [ ] DoD green; exactly one commit, subject
      `SALSA-2-00: rename FAB to SALSA across code, infra, and collateral`,
      no trailers.

## 5. Dependencies

Blocked by: SF-1-19 (Phase 1 exit). Blocks: all other Phase 2 tickets and
any publish/blog collateral (everything published is born SALSA).
Companion (architect, not this ticket): T3 naming amendment commit for
`AGENTS.md` + ADR naming note; GitHub repo rename.

## 6. Cross-boundary impact

Every runbook and operator habit changes (`fab …` → `salsa …`,
`FAB_*` → `SALSA_*`). The evidence store, schemas, and contracts are
intentionally unaffected — the chain written under FAB verifies under
SALSA, which the exit smoke (Validation 3) demonstrates.

## 7. Permitted new dependencies

None.

## 8. Out of scope

Rewriting any history, spec, ticket, report, or evidence; schema `$id`
changes; domain registration; renaming Unix usernames in ADR-0005
(`fab-factory`/`fab-worker` — unbuilt Phase 2 infra, renamed when built
under the architect's amendment); the GitHub repo rename itself (operator
action); any Phase 2 feature work.
