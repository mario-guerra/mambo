# MAMBO-3-54 — verified facts: TLA+ model-checked spec of the Gate-D decomposition machine

Base commit: `ab9c77c55f5e2cf6b4e36cafce664cdec2b7b696` (`ab9c77c`,
"MAMBO-3-49: add deterministic verify stage between builder and review" —
the pinned base of branch `lane/t354`). The Rust workspace is untouched by
this ticket; the DoD transcripts in §6 prove it against the delivered tree.

## 1. Deliverables

Exact delivered path list (`git diff --name-only ab9c77c..HEAD`):

- `specs/tla/GateD.tla` — TLA+ spec of the Gate-D decomposition machine
  (`DecompositionMachine` in `crates/orchestration/src/decomposition.rs`).
- `specs/tla/GateD.cfg` — main TLC configuration: seven safety invariants
  plus the liveness property, expected zero violations.
- `specs/tla/GateD_round11.cfg` — AC3 positive model-check of the round-11
  near-miss path (asserts it UNreachable; TLC must violate; the violation
  trace is the witness).
- `specs/tla/REFINEMENT.md` — action-by-action refinement map to the Rust
  symbols (file + line at base `ab9c77c`).
- `scripts/tla-check.sh` — headless runner: pinned tla2tools download +
  SHA-256 verification, both TLC runs, nonzero on any violation (and
  nonzero if the round-11 path stops being reachable).
- `crates/Makefile` — new `tla` target invoking the script.
- `docs/reports/phase-3/MAMBO-3-54-verified-facts.md` — this report.

## 2. Toolchain (host/CI tool only — never a crate dependency)

- TLC: `tla2tools.jar` from the upstream TLA+ **v1.7.4 stable release**
  (immutable GitHub release asset), pinned by SHA-256
  `936a262061c914694dfd669a543be24573c45d5aa0ff20a8b96b23d01e050e88`
  in `scripts/tla-check.sh`; cached under `.tmp/` (git-ignored), overridable
  via `TLA2TOOLS_JAR` (digest still enforced).
- Java runtime used for the transcripts below: OpenJDK 17.0.17 (Homebrew).
- Invocation: `make tla` from `crates/`, equivalently `scripts/tla-check.sh`
  from the repository root. Neither is run by `cargo test`; the DoD is green
  with no network access. The only network use is the one-time pinned jar
  download when no cached/pre-provisioned jar exists.

## 3. TLC run — main configuration (AC1, AC5)

`make tla` step 1/2; raw TLC transcript (`java -XX:+UseParallelGC -cp
.tmp/tla2tools-1.7.4.jar tlc2.TLC -workers auto -nowarning -metadir
.tmp/tlc-states -config GateD.cfg GateD.tla`, run from `specs/tla/`):

```text
Starting... (2026-12-08 17:38:34)
Implied-temporal checking--satisfiability problem has 1 branches.
Computing initial states...
Finished computing initial states: 1 distinct state generated at 2026-12-08 17:38:35.
Progress(12) at 2026-12-08 17:38:35: 116 states generated, 80 distinct states found, 0 states left on queue.
Checking temporal properties for the complete state space with 80 total distinct states at (2026-12-08 17:38:35)
Finished checking temporal properties in 00s at 2026-12-08 17:38:35
Model checking completed. No error has been found.
  Estimates of the probability that TLC did not check all reachable states
  because two distinct states had the same fingerprint:
  calculated (optimistic):  val = 1.6E-16
116 states generated, 80 distinct states found, 0 states left on queue.
The depth of the complete state graph search is 12.
The average outdegree of the complete state graph is 1 (minimum is 0, the maximum 5 and the 95th percentile is 5).
Finished in 03s at (2026-12-08 17:38:35)
```

Zero violations across all checked properties, full state space
(116 states generated, 80 distinct, diameter 12), with:

- Safety: `TypeOK`, `PendingOnlyFromWellFormedPass`,
  `RejectedRunsYieldNoOutcome` (no corrupted or noncanonical Gate-D outcome
  ever reaches the parked awaiting-ratification `Pending` terminal),
  `SingleRetry` (no more than one retry per failure),
  `EscalationRequiresCompletedRetry` (the §0.10 round-9 ruling),
  `MachineTerminalTable` (the machine-side §0.10 table), and
  `TopologyTableChecked` (the independent terminal validator accepts exactly
  the declaratively encoded §0.10 table on every reachable terminal — every
  allowed history reaches its specified terminal, every disallowed history
  is unreachable or refused).
- Liveness under weak fairness: `Termination` — every run reaches a
  terminal state.

## 4. Round-11 near-miss path is reachable (AC3)

The round-11 critique's genuine catch was a topology rule over-rejecting
the valid path **fail → retry-pass → Pending**. `GateD_round11.cfg` asserts
that path unreachable; TLC MUST refute it. Transcript (step 2/2 of
`make tla`; the violation trace is the positive witness, ending in the
accepted `Pending` terminal behind the Tickets history
`⟨fail, pass⟩`):

```text
Starting... (2026-12-08 17:38:37)
Computing initial states...
Finished computing initial states: 1 distinct state generated at 2026-12-08 17:38:38.
Error: Invariant RoundElevenPathUnreachable is violated.
Error: The behavior up to this point is:
State 1: <Initial predicate>
/\ critiqueHolds = 0
/\ phase = "seed"
/\ outcome = [status |-> "none", gate |-> "none"]
/\ accepted = FALSE
/\ gateDRetryRequested = FALSE
/\ stages = <<>>

State 2: <ApplySeed line 183, col 3 to line 186, col 72 of module GateD>
/\ critiqueHolds = 0
/\ phase = "snapshot"
/\ outcome = [status |-> "none", gate |-> "none"]
/\ accepted = FALSE
/\ gateDRetryRequested = FALSE
/\ stages = <<[name |-> "seed", cls |-> "ok"]>>

State 3: <ApplySnapshot line 190, col 3 to line 193, col 72 of module GateD>
/\ critiqueHolds = 0
/\ phase = "architecture"
/\ outcome = [status |-> "none", gate |-> "none"]
/\ accepted = FALSE
/\ gateDRetryRequested = FALSE
/\ stages = <<[name |-> "seed", cls |-> "ok"], [name |-> "snapshot", cls |-> "ok"]>>

State 4: <ApplyArchitect line 197, col 3 to line 200, col 72 of module GateD>
/\ critiqueHolds = 0
/\ phase = "critique"
/\ outcome = [status |-> "none", gate |-> "none"]
/\ accepted = FALSE
/\ gateDRetryRequested = FALSE
/\ stages = << [name |-> "seed", cls |-> "ok"],
   [name |-> "snapshot", cls |-> "ok"],
   [name |-> "architect", cls |-> "ok"] >>

State 5: <ApplyCritiqueGo line 204, col 3 to line 207, col 72 of module GateD>
/\ critiqueHolds = 0
/\ phase = "decomposition"
/\ outcome = [status |-> "none", gate |-> "none"]
/\ accepted = FALSE
/\ gateDRetryRequested = FALSE
/\ stages = << [name |-> "seed", cls |-> "ok"],
   [name |-> "snapshot", cls |-> "ok"],
   [name |-> "architect", cls |-> "ok"],
   [name |-> "critique", cls |-> "go"] >>

State 6: <ApplyTicketsFail line 250, col 3 to line 259, col 42 of module GateD>
/\ critiqueHolds = 0
/\ phase = "decomposition"
/\ outcome = [status |-> "none", gate |-> "none"]
/\ accepted = FALSE
/\ gateDRetryRequested = TRUE
/\ stages = << [name |-> "seed", cls |-> "ok"],
   [name |-> "snapshot", cls |-> "ok"],
   [name |-> "architect", cls |-> "ok"],
   [name |-> "critique", cls |-> "go"],
   [name |-> "tickets", cls |-> "fail"] >>

State 7: <ApplyTicketsPass line 240, col 3 to line 244, col 63 of module GateD>
/\ critiqueHolds = 0
/\ phase = "terminal"
/\ outcome = [status |-> "pending", gate |-> "none"]
/\ accepted = FALSE
/\ gateDRetryRequested = TRUE
/\ stages = << [name |-> "seed", cls |-> "ok"],
   [name |-> "snapshot", cls |-> "ok"],
   [name |-> "architect", cls |-> "ok"],
   [name |-> "critique", cls |-> "go"],
   [name |-> "tickets", cls |-> "fail"],
   [name |-> "tickets", cls |-> "pass"] >>

State 8: <Finish line 274, col 3 to line 277, col 70 of module GateD>
/\ critiqueHolds = 0
/\ phase = "done"
/\ outcome = [status |-> "pending", gate |-> "none"]
/\ accepted = TRUE
/\ gateDRetryRequested = TRUE
/\ stages = << [name |-> "seed", cls |-> "ok"],
   [name |-> "snapshot", cls |-> "ok"],
   [name |-> "architect", cls |-> "ok"],
   [name |-> "critique", cls |-> "go"],
   [name |-> "tickets", cls |-> "fail"],
   [name |-> "tickets", cls |-> "pass"] >>

113 states generated, 80 distinct states found, 0 states left on queue.
The depth of the complete state graph search is 12.
The average outdegree of the complete state graph is 1 (minimum is 0, the maximum 5 and the 95th percentile is 5).
Finished in 02s at (2026-12-08 17:38:39)
```

`scripts/tla-check.sh` inverts this expected violation into success and
fails the build if the path ever becomes unreachable (over-rejection
regression guard).

## 5. Topology-table mutation demonstration (AC2)

The §0.10 table is a checked property, not prose. Demonstration: mutate
exactly one row of `MachineTerminalTable` in `specs/tla/GateD.tla` — the
round-11 row, reintroducing precisely the over-rejection the round-11
critique caught — and re-run the main configuration.

Mutation applied (and reverted afterwards; the committed spec is the
unmutated original):

```diff
338c338
<        \/ (th = <<"fail", "pass">>      /\ outcome = Pending) \* round-11 row
---
>        \/ (th = <<"fail", "pass">>      /\ outcome = Escalated("gate-d-machine")) \* MUTATED round-11 row
```

TLC on the mutated spec (same `GateD.cfg` invocation as §3), trace elided
to its first and last states:

```text
Error: Invariant MachineTerminalTable is violated.
Error: The behavior up to this point is:
State 1: <Initial predicate>
/\ critiqueHolds = 0
/\ phase = "seed"
/\ outcome = [status |-> "none", gate |-> "none"]
/\ accepted = FALSE
/\ gateDRetryRequested = FALSE
/\ stages = <<>>

[... States 2-6: seed, snapshot, architect, critique GO, tickets Gate-D
     failure requesting the one durable retry ...]

State 7: <ApplyTicketsPass line 240, col 3 to line 244, col 63 of module GateD>
/\ critiqueHolds = 0
/\ phase = "terminal"
/\ outcome = [status |-> "pending", gate |-> "none"]
/\ accepted = FALSE
/\ gateDRetryRequested = TRUE
/\ stages = << [name |-> "seed", cls |-> "ok"],
   [name |-> "snapshot", cls |-> "ok"],
   [name |-> "architect", cls |-> "ok"],
   [name |-> "critique", cls |-> "go"],
   [name |-> "tickets", cls |-> "fail"],
   [name |-> "tickets", cls |-> "pass"] >>

81 states generated, 61 distinct states found, 4 states left on queue.
The depth of the complete state graph search is 12.
```

(TLC exit status 12, invariant violation.) After reverting the mutation,
the main configuration is green again (§3 transcript is from the reverted,
committed spec; `diff` against the pre-mutation copy confirmed byte
identity).

## 6. DoD — workspace untouched, proven

From `crates/` at the delivered commit:

```text
$ cargo fmt --check
(exit 0, no output)

$ cargo clippy --workspace --all-targets -- -D warnings
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 5m 39s
(exit 0, no warnings)

$ cargo test --workspace
(exit 0 — every test binary reports `test result: ok.`; aggregate
 1364 passed, 0 failed, 190 ignored across the workspace. The ignored
 tests are the pre-existing credentialed/disposable-database and
 live-Restate tiers, untouched by this ticket.)
```

Pre-existing `--ignored` tiers (disposable-database and live-Restate) are
unchanged by this ticket and were not required by it.

## 7. AC-by-AC

| AC | Status | Evidence |
| --- | --- | --- |
| 1. TLC zero violations, all safety + liveness | MET | §3 transcript: `Model checking completed. No error has been found.` over the complete state space |
| 2. §0.10 table checked, mutation produces a violation, reverted | MET | §5: one-row mutation of `MachineTerminalTable` → `Error: Invariant MachineTerminalTable is violated.` (exit 12); revert verified by byte-identical diff and the green §3 run |
| 3. Round-11 path (fail → retry-pass → Pending) reachable, positive check | MET | §4 witness trace: `ApplyTicketsFail` → `ApplyTicketsPass` → `Finish` with `accepted = TRUE`, `outcome = pending`; enforced on every `make tla` run |
| 4. REFINEMENT.md maps every action to decomposition.rs symbols | MET | `specs/tla/REFINEMENT.md`: variables, record classes, all 12 actions, validator operators, and properties, each with file:line at base `ab9c77c` |
| 5. `make tla` runs the whole check headlessly | MET | `crates/Makefile` `tla` target → `scripts/tla-check.sh`; §3-§4 transcripts are its two steps; nonzero on any violation or on round-11 unreachability |

## 8. Observations for the operator (no Rust change made — ticket non-goal)

Model checking surfaced two **fail-closed** corner behaviors of the landed
machine, visible as reachable `done ∧ ¬accepted` states (`finish()` returns
`Err`, so the run aborts with a `PlanningError` instead of recording its
terminal envelope). Neither violates any property this ticket states —
nothing invalid is accepted, no retry bound is exceeded, every run still
terminates — so per the ticket's non-goals these are flagged, not fixed:

1. **Gate-D failure, then a self-lint-exhausted retry** (Tickets history
   `⟨fail, exhausted⟩`): the machine terminates
   `Escalated("decomposition-lint")`
   (`decomposition.rs:1521-1528`), but `validate_gate_d_topology` refuses
   the mixed self-lint/Gate-D history
   (`decomposition.rs:1757-1766`), so the escalation envelope is never
   appended — the workflow errors instead of parking escalated.
2. **Gate-D failure, then a failed (transport-level) retry stage**
   (history `⟨fail, failed⟩`, outcome `Abandoned`): refused for the same
   reason — a failed-stage Tickets record carries empty artifacts and is
   indistinguishable from a self-lint exhaustion to
   `tickets_gate_d_state`. (Similarly, a run abandoned at the Revise stage
   trips the "revise must be followed by critique" rule.)

If durable evidence of these abort paths is wanted, that is a separate fix
ticket against the validator or `finish()`; the spec as committed models
the landed behavior exactly, and `TopologyTableChecked` proves the
validator and the declarative table agree on refusing these histories.
