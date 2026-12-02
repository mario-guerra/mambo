# Phase 4 tickets — MAMBO Phase B functional rebrand

**Status: PROPOSED (authored 2026-12-02).** Binding input:
`docs/mambo-rebrand-plan.md` — the authoritative Phase B inventory
(surfaces B1–B11) and its ground rules. Brand identity is locked by
the operator (2026-12-01): name **MAMBO**, expansion *Mostly
Autonomous, Managed Build Orchestration*, CLI binary `mambo`,
canonical domain `https://mambo.build`, lineage "Industrializes the
SOLO Protocol".

## Dispatch gate (binding for every ticket in this phase)

**NONE of these tickets dispatch before the phase-3 closure train
completes** — SALSA-3-27, SALSA-3-28, and SALSA-3-25 merged — **and
the launch-blocking harness pair SALSA-3-31 and SALSA-3-32 complete**
(operator ruling 2026-12-02: the factory does not ship publicly
without two consumed harnesses; that work precedes all non-blocking
backlog). Phase 4 is non-blocking backlog by definition: it renames
surfaces, it adds no capability.

## Why these tickets carry SALSA IDs

The ticket lint (`crates/contracts/src/ticket_lint.rs`, rule TKT001)
accepts only the literal title grammar `# SALSA-<N>-<NN> — <title>`
until B9 lands, and the plan's ground rules make ticket IDs immutable
once authored — they are referenced by the evidence chain and are
never renumbered or retitled. The rebrand tickets themselves therefore
carry SALSA IDs. **The first MAMBO-prefixed ticket will be new work
authored after SALSA-4-01 (B9) merges**, not a rename of anything in
this set.

## Rules (binding for every ticket)

Phase 1/2/3 discipline carries over unchanged:

- Implement only the assigned ticket's acceptance criteria;
  out-of-scope items are forbidden even if trivially easy.
- `.lockedfiles` globs are never created, modified, or deleted without
  explicit human (T3) approval. Two tickets in this phase
  (SALSA-4-07, SALSA-4-08) are explicitly **gated on** such approval;
  the approval is an operator act the ticket waits for, never a right
  the ticket assumes. Apparent conflicts: STOP, write the exact
  conflict to `docs/reports/phase-4/escalations.md`, end the run.
- New dependencies only if named in the ticket's "Permitted new
  dependencies" section (every ticket in this set permits none).
- Done = `cargo fmt --check`, `cargo clippy --workspace --all-targets
  -- -D warnings`, `cargo test --workspace` green from `crates/`, ajv
  suite green from `contracts/tests`, plus the ticket's acceptance
  criteria, plus a green CI run on the ticket branch.
- Exactly one commit, subject `SALSA-4-NN: <ticket title>`. No
  trailers. Never commit `research/` or `.tmp/`.
- Deliverable reports go in `docs/reports/phase-4/` — the only docs
  path a builder may write to.

Plan ground rules bind verbatim (`docs/mambo-rebrand-plan.md` §"Ground
rules for Phase B"):

1. **One surface per ticket**, each with its own blast radius and
   rollback note.
2. **Immutable history stays SALSA**: existing ticket IDs
   (`SALSA-N-NN`, `SF-1-NN`), commit subjects, evidence-chain records,
   and historical reports/escalations are never rewritten.
3. **Compatibility before cutover**: where a name is consumed by a
   running service, ship a release that accepts both names before
   removing the old one (dual-accept window; removal one release
   later, as a separate future ticket).

## Ticket set

| # | Title | Surface | Depends on |
|---|---|---|---|
| SALSA-4-01 | Ticket lint accepts MAMBO prefix | B9 | — |
| SALSA-4-02 | `MAMBO_*` env vars with `SALSA_*` fallback; DB prefixes | B2 + B4 | 4-01 (sequence) |
| SALSA-4-03 | `mambo-cli` crate, `mambo` binary, `salsa` alias | B1 (closes B11) | 4-02 |
| SALSA-4-04 | Compose stateless-name rebrand | B3 | 4-03 |
| SALSA-4-05 | GitHub repo + App rename: config updates | B5 | 4-03 + operator renames |
| SALSA-4-06 | Publish branch prefix `mambo/<id>`; `.salsa/` → `.mambo/` | B6 | 4-05 |
| SALSA-4-07 | Stage I/O marker rename; plane-A names + image repin | B7 | 4-03 + T3 approval |
| SALSA-4-08 | Locked docs batch under one T3 approval; AGENTS.md rewrite | B8 | 4-01…4-07 (last) |

## Dependency / sequencing graph

```text
phase-3 closure train (3-27, 3-28, 3-25) + launch-blocking pair (3-31, 3-32)
        │  (nothing below dispatches before this gate)
        ▼
  SALSA-4-01 (B9: lint dual-prefix)
        │
        ▼
  SALSA-4-02 (B2+B4: env fallback, DB prefixes)
        │
        ▼
  SALSA-4-03 (B1: mambo binary + salsa alias; closes B11)
        ├──────────────┬──────────────────────┐
        ▼              ▼                      ▼
  SALSA-4-04      SALSA-4-05 ──► SALSA-4-06   SALSA-4-07
  (B3: compose)   (B5: GitHub    (B6: branch  (B7: markers,
                   config)        prefix)      plane-A; T3)
        └──────────────┴──────────┴──────────┘
                       ▼
                 SALSA-4-08 (B8: locked docs batch; last)
```

Parallelizable fronts after SALSA-4-03: {4-04, 4-05, 4-07} are
mutually independent; 4-06 strictly follows 4-05 (config slug must
land before the branch-prefix cutover publishes against the renamed
repo). SALSA-4-08 is last, batched under one T3 approval.

## Surfaces not ticketed here

- **B10 (architecture artifacts): DONE.** Operator commit `e856858`
  (2026-12-02) regenerated the artifacts with MAMBO display labels per
  the maintenance contract in `architecture-artifacts/README.md`. No
  ticket.
- **B11 (website guide claim): closed by B1.** The `mambo publish`
  verb already exists as `salsa publish`; only the binary name gaps.
  SALSA-4-03 closes it — noted in that ticket, no separate ticket.
