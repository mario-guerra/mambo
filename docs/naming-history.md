# Naming history: why some tickets say SALSA

**MAMBO** (*Mostly Autonomous, Managed Build Orchestration*) was developed
under the working name **SALSA** (*Software Assembly Line with Supervised
Autonomy*). The project industrializes the
[SOLO Protocol](https://marioguerra.xyz/solo-protocol/); the lineage is
SOLO → SALSA → MAMBO.

## What this means when you read the repo

- **Ticket IDs** `SALSA-N-NN` (and phase-1's `SF-1-NN`) are pre-rebrand
  work orders. They are **immutable recorded history**: the evidence chain,
  commit subjects, exit reports, and critique records cite them by exact
  ID, so renaming them would break the very audit trail the factory exists
  to produce. New tickets use the `MAMBO-N-NN` prefix; the ticket linter
  accepts both (`docs/operations/ticket-template.md`, rule TKT001).
- **Evidence records and commit subjects** that say SALSA are likewise
  permanent. Tamper-evident history is the product; it is never rewritten
  for branding.
- **Runtime names** (`salsa` CLI binary, `SALSA_*` environment variables,
  `salsa/<request-id>` publication branches, compose service names) are the
  historical names still in service. A `mambo` CLI alias ships today; each
  remaining surface is renamed by its own phase-4 ticket with a
  compat-before-cutover rule, so operators are never lied to by the docs.

## Decision record

The rebrand is executed as governed change, not find-and-replace:

- **Plan of record:** [mambo-rebrand-plan.md](./mambo-rebrand-plan.md) —
  every affected surface, its blast radius, and its cutover ticket
  (SALSA-4-01…4-08), plus the ground rules (immutable history, one surface
  per ticket, compat before cutover).
- **Architecture decisions:** [docs/architecture/adr/](./architecture/adr/)
  — the ADR index is the general record of decisions made on this project.
- **Why names are load-bearing here:** the evidence store hash-chains every
  record (ADR-0007); identifiers inside those records are content, and
  content is immutable by construction.

If you are reading an example ticket with a `SALSA-` prefix: nothing is
wrong, and nothing is missing — you are looking at the factory's own
preserved history.
