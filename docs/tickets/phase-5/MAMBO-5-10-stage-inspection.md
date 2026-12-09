# MAMBO-5-10 — Per-stage inspection: every completed pipeline stage is one click away

**Sprint:** 5 · **Priority:** P1 · **Effort:** M · **Status:**
MERGED (`2a68c3e`) (operator release ruling 2026-12-06: "use all available
lanes to continue making progress on MAMBO" — delegated-lane work
authorized while program 10 is parked at escalation; the dashboard
container is redeployable independently of the planning-endpoint)

**Depends on:** MAMBO-5-04 (landed 2026-12-06, commit 735f427) —
reuses its progress model, action banners, and templates. Reuses,
never forks: the `runs` crate rollups, `execution_operations`,
`stage_transcripts`, and `artifacts` read paths.

**Spec basis:** operator directive (2026-12-06): "Why can't I select
one of the completed execution pipeline stages to inspect what
happened? … I'd like to see what the test and review stages
documented so I can actually know what is being fixed." Recorded as
gap #96 in docs/enterprise-gap-ledger.md. Dashboard source guards are
binding: READ-ONLY crate, no "update "/"insert "/"delete " substrings
anywhere in crate source including comments, SELECT-only, no routing
model names, no new dependencies.

## 1. Why

The transcript page renders only the newest live stage; the pipeline
chips (Builder → Tester → Reviewer → Fixer) are inert badges. Every
fact the operator wants is already durable — `stage_transcripts`
keyed by stage_id, per-stage verdict/attempt/state and output digest
sets in `execution_operations`, reviewer prose and findings in
`artifacts` — but none of it is reachable from the UI. During take
aff7ce81 the operator had to be told review verdicts by hand-run SQL.

## 2. Required change

1. **Chips become links.** Every stage chip on the transcript page
   and the run detail links to a per-stage view addressed by
   request_id + stage name + attempt. Completed, held, and live
   stages are all addressable; pending stages render unlinked.
2. **Per-stage detail view.** For the addressed stage attempt render:
   (a) role badge, harness, attempt number, state, verdict, and
   started/ended times from `execution_operations`; (b) the stage's
   transcript window from `stage_transcripts` (live tail if running,
   full window if done; render the existing classified-line view);
   (c) output artifacts inline — `review.v1` rendered as markdown
   prose, `review-findings.v1` rendered as a findings table, patch
   artifacts listed by name/digest with size only (never render
   bundle bytes). The findings renderer must tolerate schema drift:
   round-1 findings used severity/file/message, round-2 used
   title/location/blocking — render whichever keys exist, never
   crash on absence.
3. **Next-step guidance on execution banners.** The 5-04 working
   banner for an execution run names what follows the live stage,
   derived from the deterministic verdict→transition map: a running
   review renders "on go → test gate; on hold → fix (attempt N,
   $R remaining)" with R from the stage contract budget minus
   recorded spend. Presentation only; no classification change.
4. **Stage loop history.** The run detail lists every stage attempt
   in dispatch order (code 1, review 1, fix 1, review 2, …) with
   verdict and cost per attempt, each row linking to its per-stage
   view — the take's full arc on one screen.
5. **Design conformance.** Existing tokens and templates; drill-down
   must not lose the operator: the per-stage view carries the run
   banner and a one-click path back to the run detail. Where this
   section is silent, choose the quieter option.

**Blast radius:** MEDIUM-LOW — dashboard crate and templates,
possibly additive SELECT-only query surface. No orchestration, CLI,
or schema changes. **Rollback:** revert + rebuild the dashboard
container; no stored data or migration.

## 3. Acceptance criteria

1. [ ] From a run detail with a completed review stage, the reviewer
   chip links to a per-stage view showing verdict, attempt, times,
   and the review.v1 prose rendered as markdown — covered by
   template/unit tests over fixtures.
2. [ ] The findings table renders both observed findings schemas
   (severity/file/message and title/location/blocking) and renders
   an empty-state row, never an error, for absent keys — unit
   tested with both fixtures plus a malformed one.
3. [ ] A live stage's per-stage view tails its transcript via the
   existing poller; a deterministic stage (test) renders verdict and
   digests with an honest "no agent transcript for deterministic
   stages" note — fixture tested.
4. [ ] The run detail renders the full attempt history in dispatch
   order with verdict and per-attempt cost, each row linking to the
   per-stage view — fixture tested.
5. [ ] A running review's banner names both next transitions with
   the real remaining fix budget; a running fix names re-review —
   fixture tested.
6. [ ] Dashboard source guards still pass: no forbidden SQL-verb
   substrings, SELECT-only, no routing model names, Cargo.lock
   unchanged.
7. [ ] `cargo fmt --check`, `cargo clippy --workspace --all-targets
   -- -D warnings`, `cargo test --workspace` green from `crates/`,
   plus `cargo test -p dashboard --test dashboard_postgres --
   --ignored` against the dev Postgres.

## 4. Out of scope

- The Marey-chart master view, time scrubber, and needs-you queue
  (later Loom phases; this ticket is Phase A).
- Rendering patch/bundle artifact contents.
- Any write path, auth change, or new dependency.
- Planning-stage transcript capture (gap #92, separate ticket).

## 5. Permitted new dependencies

None.
