# MAMBO-E-01 — Dashboard as a first-class pipeline observability platform

**Status:** PROPOSED · **Author:** operator (mariog), 2026-12-07 ·
**Vehicle:** program layer (`mambo program`), per ADR-0012

This is an epic brief, not a ticket. The PM stage turns it into a PRD;
the architecture and decomposition stages turn that into a ratified,
lint-conformant ticket DAG. Everything in "Hard boundaries" and
"Binding design language" below is an operator constraint the PRD and
every derived ticket must honor verbatim.

## Problem statement

The dashboard works but it is not an observability platform. It
accreted panel-by-panel out of individual tickets, and it shows: it is
a pile of tables, not an instrument. The operator's gripes, ranked by
the operator (2026-12-07, this document is the ruling of record):

1. **No pipeline-shaped view.** A run is a journey — intake → planning
   → stage attempts → gates → publish — but no page renders it as one.
   You cannot see where a run *is*, what it already survived, or what
   stands between it and done.
2. **Stale, polling UX.** Live updates are a hand-written polling
   client against `/progress.json`
   (`crates/dashboard/src/lib.rs:328`, `:135`); there is no push, no
   `EventSource`/SSE anywhere in the crate (verified by grep,
   2026-12-07). Watching a live run means watching a page blink.
3. **Navigation depth.** Getting from "a run failed" to "the exact
   transcript line that explains it" takes too many hops through
   intermediate pages.
4. **Visual design.** It looks like a debug page, not a product. It
   shares no visual identity with mambo.build.
5. **No filtering/search/sorting.** The index lists every run (170+ in
   the live store, growing); there is no way to slice by ticket,
   state, date, verdict, or queue.
6. **No timing/cost shape.** Per-stage durations, attempt counts, and
   spend-per-stage exist in the evidence but are not surfaced where
   you look at a run.

## The headline user journey (the "done" that matters)

The operator opens the dashboard, pulls up a ticket's run, and
inspects each stage of the pipeline — then drills into the specific
steps of a stage to see what the agents actually did: prompts
dispatched, tool output, verdicts, refusals, artifacts produced.
Popping the hood of a car to inspect the engine. Inspecting how the
sausage was made — always optional, never required, there to satisfy
curiosity and to let the operator periodically spot-check the system
against its own evidence.

Concretely: from the index, reach any run in one interaction; see its
pipeline as a pipeline (every stage, every attempt, current position,
verdicts, timings); expand any stage in place to its step-level record
(the evidence envelopes, transcript, artifacts for that stage); and
when a run is live, watch all of this move without reloading.

## Goals

1. A pipeline-first run view: the primary run page renders the
   stage/gate progression as a first-class visual, not a table of
   rows.
2. Stage-level drill-down: every stage expands to its steps — agent
   transcript, evidence records, artifacts, verdict, attempt history —
   without leaving the run's context.
3. Live by default: open runs update via push (server-sent events),
   with the existing poll endpoint kept as the documented fallback.
4. Fleet navigation: filter/search/sort the run index by ticket,
   state, queue, verdict, and time window.
5. Timing and cost on the run view: per-stage duration, attempt count,
   and spend, derived from the evidence store.
6. The mambo.build visual identity throughout (binding section below).

## Hard boundaries (operator constraints, not suggestions)

1. **Server-rendered Rust stays.** The dashboard remains the existing
   axum crate (`crates/dashboard`) rendering HTML on the server. No
   SPA, no frontend framework, no npm build step. Targeted,
   hand-written JavaScript is permitted exactly where it buys real
   interaction value (drill-down expansion, SSE client), in the spirit
   of the existing embedded client (`crates/dashboard/src/lib.rs:328`).
2. **Read-only stays.** The dashboard reads the evidence store and
   never writes, never mutates, never acts. Actions belong to the MCP
   operator surface and the CLI.
3. **Machine-facing surface survives.** Port 8088, `/health`, and
   `/progress.json` keep working unchanged (the smoke script, runbooks,
   and alerter consume them). Page routes
   (`crates/dashboard/src/lib.rs:119-136`) may evolve.
4. **Evidence is the only truth.** Every rendered fact derives from
   the evidence store; nothing is cached into a second store the
   evidence cannot contradict.
5. **New dependencies must add real UI/UX value** (operator-stated:
   operator ruling 2026-12-07). Server-side Rust crates for SSE are
   acceptable candidates; any JS dependency needs the value case made
   in the ticket that introduces it. Zero new dependencies is the
   default assumption.

## Binding design language

The dashboard adopts the mambo.build visual identity. The sources of
truth are `docs/_branding/BRAND-LOCK.md` and
`docs/_branding/WEBSITE-BUILD-GUIDE.md` §3–§5, already realized in the
site stylesheet (`site/app/globals.css:10-36`): obsidian/slate dark
surfaces (`#0C0E11`, `#151920`), cream reading surfaces (`#F4F1EA`),
amber brand accents (`#F59E0B` family), and the locked semantic
split — **emerald `#10B981` for verified states only, vermilion
`#E11D48` for refusals only**. Typography: Space Grotesk for display,
Inter for body, JetBrains Mono for terminal/evidence text. The 90/10
tilt rule applies: never tilt tables, terminal blocks, or reading
surfaces. Derived tickets MUST cite these sources as their style
authority; functional ACs without this section converge on
model-default styling, which is a defect.

## Verified current state (all claims checked 2026-12-07)

- The dashboard is one Rust/axum crate, ~9,400 lines
  (`crates/dashboard/src/`), server-rendered, with routes for the runs
  index, run detail, per-stage transcript, attempt detail, artifacts,
  `/spend`, `/ticket`, `/progress.json`, and an embedded JS polling
  client (`crates/dashboard/src/lib.rs:119-136`, `:328`).
- Stage transcripts already stream into an append-only
  `stage_transcripts` table and are rendered per stage
  (`crates/dashboard/src/transcript.rs:1-34`) — the drill-down's raw
  material exists; the epic is about surfacing it in context.
- KPI derivations (your-move queue, first-pass yield) and the
  request-shape panel exist (`crates/dashboard/src/kpi.rs`,
  `shape.rs`) and must survive any index redesign.
- The live store holds 170+ runs and 428+ evidence records on an
  unbroken hash chain (verified live during the MAMBO-7-03 cutover,
  `docs/reports/phase-7/MAMBO-7-03-exit-note.md`).

## Decomposition guidance (advisory, not binding)

The architecture stage owns the split, but the operator expects
roughly: (a) pipeline-view run page, (b) stage drill-down, (c) SSE
live channel, (d) index filtering/search, (e) visual-identity
restyle. Each derived ticket must be independently mergeable, Effort
S/M, offline-verifiable (committed test suites; live validation
assigned to the operator), and must keep the full existing dashboard
test suite green throughout.

## Budget envelope

Planning budget: the routing table's planning default per stage,
program total capped at $100 USD.
**Ratified:** operator/mariog, 2026-12-07 — $100 USD program total
(derived: foreman proposed $40 from prior program-10 run costs; the
operator ratified a higher cap on dispatch).

## Success criteria for the epic itself

1. A ratified ticket DAG exists on the program's evidence chain, every
   ticket lint-clean under `mambo ticket lint`.
2. Every goal above maps to at least one ticket; every hard boundary
   and the design-language section appear verbatim or by citation in
   every ticket whose scope touches them.
3. The decomposition respects the machine-facing-surface boundary
   mechanically: no ticket proposes changing `/health`,
   `/progress.json`, or the port.

## Success-story claim and shepherding boundary

This program run is MAMBO's full-pipeline success story. The claim it
must earn, stated before dispatch so it is falsifiable:

> Epic in, ratified DAG out, production code written entirely by
> agents through the code/review/fix lanes, merged and serving on
> port 8088 — with zero human-authored production code and every
> human intervention visible on the evidence chain.

Permitted human (foreman/operator) actions during the run are exactly
the channels the system designs for: budget ratification, gate
approvals, escalation responses, and T3 rulings on locked files. All
of them leave evidence records. Disqualifying actions: hand-writing
or patching production code, editing agent output, or altering
tickets after ratification. If the pipeline fails, the remedy is to
record the failure, fix the factory itself (ticket plus gap-ledger
entry), and rerun the stage — not to reach around it. If the claim
cannot be made at the end, the run is reported as a failure, not a
success story.
