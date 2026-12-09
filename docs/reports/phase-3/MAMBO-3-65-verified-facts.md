# MAMBO-3-65 — verified facts: durable terminal evidence for mixed-history Gate-D retries

Base commit: `905643a` (factory `main` at lane creation — includes the
Gate-D machine half from MAMBO-3-46 and the TLA+ spec, pinned TLC runner
and `make tla` target from MAMBO-3-54). Line references below are to the
delivered tree of branch `lane/t365`.

This ticket closes the two fail-closed corners recorded in
`docs/reports/phase-3/MAMBO-3-54-verified-facts.md` §8: the machine
computed a terminal for two reachable mixed Tickets histories, but its own
independent terminal validator refused the envelope, so the run aborted
with a `PlanningError` and the evidence chain carried **no** terminal
record. Nothing invalid was ever accepted; the defect was the audit-log
blind spot. Both histories now land their terminal durably.

## 1. Deliverables

- `crates/orchestration/src/decomposition.rs` — terminal-topology
  extension (`no_gate_d_retry_terminal`, the mixed-retry arm of
  `validate_gate_d_topology`) plus three unit tests.
- `crates/orchestration/tests/decomposition_workflow.rs` — two
  credentialed workflow tests driving each history end-to-end through the
  real stage boundary, store and transformer, asserting the terminal on
  the evidence chain.
- `specs/tla/GateD.tla` — `NoGateDRetryTerminal`, the extended
  `GateDTopologyOK` no-Gate-D branch, the two new `GateDTableRow` rows,
  and the new invariant `MixedHistoryTerminalsDurable`.
- `specs/tla/GateD.cfg` — registers `MixedHistoryTerminalsDurable`.
- `specs/tla/REFINEMENT.md` — line references refreshed for every symbol
  this ticket moves; new rows for the added operator and property.
- `docs/reports/phase-3/MAMBO-3-65-verified-facts.md` — this report.

`specs/tla/GateD_round11.cfg` is untouched (ticket §4).

## 2. The superseding topology rows (§2.1)

| Tickets history | Terminal |
| --- | --- |
| `⟨fail, exhausted⟩` | `Escalated("decomposition-lint")` |
| `⟨fail, failed⟩` | `Abandoned` |

All other rows of the landed MAMBO-3-46 §0.10 topology are unchanged. No
new terminal kinds, gates, or retry semantics were introduced, and the
frozen terminal-envelope schema already expresses both terminal kinds
(`OutcomeStatus::Escalated` with an `EscalationRecord` at
`decomposition-lint`, and `OutcomeStatus::Abandoned`) — no escalation was
required.

### 2.1 Flagged decision — the outcome is the discriminator

A self-lint-exhausted Tickets record and a transport-failed Tickets record
both persist with **empty artifacts**, so `tickets_gate_d_state` returns
`None` for both; the validator genuinely cannot tell them apart from the
record alone. The accepted rule therefore binds on the recorded
`EvidenceOutcome`:

> a tickets record carrying no Gate-D state must be the run's only tickets
> record, **or** the authorized retry (index `failure + 1`) of a Gate-D
> failure, terminating `Abandoned` or `Escalated` at `decomposition-lint`.

This accept set (`{Abandoned, Escalated(decomposition-lint)}` for either
retry shape) is one cell wider than the per-row table above. It is
deliberate and matches the pre-existing lone-record arm, which was already
outcome-agnostic. `MachineTerminalTable` (model-checked, §3) proves the
machine cannot reach the crossed pairings, and `TopologyTableChecked`
proves the operational validator and the declarative per-row table agree
on every reachable terminal. Fail-closed is preserved for everything else:
`⟨exhausted, pass⟩`, two self-lint records, `⟨pass, failed⟩`, a mixed
retry parked `Pending`, and a mixed retry escalated at `gate-d-machine`
are all still refused (tests in §6).

## 3. TLC run — main configuration (AC4)

`make tla` from `crates/`, step 1/2, raw TLC transcript:

```text
TLC2 Version 2.19 of 08 August 2024 (rev: 5a47802)
Running breadth-first search Model-Checking with fp 43 and seed 6501349615291946806 with 14 workers on 14 cores with 5461MB heap and 64MB offheap memory [pid: 21846] (Mac OS X 26.1 aarch64, Homebrew 17.0.17 x86_64, MSBDiskFPSet, DiskStateQueue).
Parsing file /Users/mariog/Work/sf-wt/t365/specs/tla/GateD.tla
[... Naturals / Sequences / FiniteSets parsing and semantic processing ...]
Semantic processing of module GateD
Starting... (2026-12-08 19:28:28)
Implied-temporal checking--satisfiability problem has 1 branches.
Computing initial states...
Finished computing initial states: 1 distinct state generated at 2026-12-08 19:28:29.
Progress(12) at 2026-12-08 19:28:30: 116 states generated, 80 distinct states found, 0 states left on queue.
Checking temporal properties for the complete state space with 80 total distinct states at (2026-12-08 19:28:30)
Finished checking temporal properties in 00s at 2026-12-08 19:28:30
Model checking completed. No error has been found.
116 states generated, 80 distinct states found, 0 states left on queue.
The depth of the complete state graph search is 12.
The average outdegree of the complete state graph is 1 (minimum is 0, the maximum 5 and the 95th percentile is 5).
Finished in 04s at (2026-12-08 19:28:30)
```

Zero violations across `TypeOK`, `PendingOnlyFromWellFormedPass`,
`RejectedRunsYieldNoOutcome`, `SingleRetry`,
`EscalationRequiresCompletedRetry`, `MachineTerminalTable`,
`TopologyTableChecked`, the new `MixedHistoryTerminalsDurable`, and the
liveness property `Termination`.

Full `make tla` output (both steps; the round-11 positive check is
unchanged by this ticket and still passes):

```text
../scripts/tla-check.sh
== tla-check 1/2: GateD.cfg (safety + liveness; expect zero violations) ==
Progress(12) at 2026-12-08 19:27:53: 116 states generated, 80 distinct states found, 0 states left on queue.
Model checking completed. No error has been found.
116 states generated, 80 distinct states found, 0 states left on queue.
The depth of the complete state graph search is 12.
== tla-check 2/2: GateD_round11.cfg (AC3 positive reachability; expect the asserted-unreachable invariant to be violated) ==
Error: Invariant RoundElevenPathUnreachable is violated.
113 states generated, 80 distinct states found, 0 states left on queue.
tla-check: round-11 witness trace confirmed (fail -> retry-pass -> Pending is reachable and accepted)
tla-check: PASS
```

### 3.1 State-count delta — explained

| | MAMBO-3-54 (base) | MAMBO-3-65 (delivered) |
| --- | --- | --- |
| states generated | 116 | 116 |
| distinct states | 80 | 80 |
| diameter | 12 | 12 |

**The delta is zero, and that is the expected result.** Both mixed
histories were already *reachable* at base `905643a` — MAMBO-3-54 §8 found
them precisely because TLC reached them. The spec change does not add any
action, state variable or constant; it only changes the value `finish()`
computes for `accepted` on two already-reachable `done` states
(FALSE → TRUE). No state is created, none merges, and the reachable graph
is byte-for-byte the same shape. The round-11 step is a prefix search that
aborts at the first violation, so its 113 generated states is the
pre-existing (also unchanged) early-stop count.

## 4. Mutation spot-checks (AC4)

Both mutations were applied to a working copy, model-checked, then
reverted. The revert is byte-identical, verified by SHA-256 of
`specs/tla/GateD.tla` before and after each run:
`56bab7d1b5efea1d207bac8e3b0f3b54c2467859d3564fbda6f410629277f1f0`.

### 4.1 Mutating a new declarative row

The `⟨fail, exhausted⟩` row of `GateDTableRow` changed from
`oc = Escalated("decomposition-lint")` to `oc = Abandoned`:

```text
Error: Invariant TopologyTableChecked is violated.
Error: The behavior up to this point is:
[... seed -> snapshot -> architect -> critique-go -> tickets-fail
     -> tickets-exhausted ...]

State 8: <Finish line 300, col 3 to line 303, col 70 of module GateD>
/\ critiqueHolds = 0
/\ phase = "done"
/\ outcome = [status |-> "escalated", gate |-> "decomposition-lint"]
/\ accepted = TRUE
/\ gateDRetryRequested = TRUE
/\ stages = << [name |-> "seed", cls |-> "ok"],
   [name |-> "snapshot", cls |-> "ok"],
   [name |-> "architect", cls |-> "ok"],
   [name |-> "critique", cls |-> "go"],
   [name |-> "tickets", cls |-> "fail"],
   [name |-> "tickets", cls |-> "exhausted"] >>

87 states generated, 68 distinct states found, 11 states left on queue.
The depth of the complete state graph search is 11.
Finished in 05s at (2026-12-08 19:30:55)
```

(The counts are the early-stop prefix at the first violation; TLC aborts
the search there.)

### 4.2 Non-vacuity of `MixedHistoryTerminalsDurable`

TLC reports only the *first* violated invariant, and `TopologyTableChecked`
is listed before the new invariant, so it would mask it. To prove the new
invariant actually constrains something, the operational rule was reverted
(`Cardinality(ti) = 2` → `= 3`, disabling the mixed-retry disjunct) and TLC
was run against a throwaway config **outside the repository**
(`/tmp/mixed-only.cfg`, containing only `SPECIFICATION Spec`,
`CONSTANT MaxCritiqueLoops = 3`, `INVARIANT MixedHistoryTerminalsDurable`):

```text
Error: Invariant MixedHistoryTerminalsDurable is violated.
110 states generated, 80 distinct states found, 0 states left on queue.
Finished in 03s at (2026-12-08 19:31:25)
```

With the rule restored, the same isolated run is clean over the full state
space:

```text
Model checking completed. No error has been found.
  Estimates of the probability that TLC did not check all reachable states
  because two distinct states had the same fingerprint:
  calculated (optimistic):  val = 1.6E-16
116 states generated, 80 distinct states found, 0 states left on queue.
The depth of the complete state graph search is 12.
Finished in 03s at (2026-12-08 19:31:34)
```

## 5. Toolchain (host/CI tool only — never a crate dependency)

Unchanged from MAMBO-3-54: `tla2tools.jar` from the TLA+ **v1.7.4** stable
release, pinned by SHA-256
`936a262061c914694dfd669a543be24573c45d5aa0ff20a8b96b23d01e050e88` in
`scripts/tla-check.sh`, cached under `.tmp/` (git-ignored). Java runtime
for the transcripts above: OpenJDK 17.0.17 (Homebrew). No new crate
dependency was added by this ticket.

## 6. Tests

Evidence-level (credentialed tier, `tests/decomposition_workflow.rs`,
`#[ignore]` + disposable database). Each drives the seed → snapshot →
architect → critique-GO prefix through the real `execute_decomposition_stage`
boundary and the real evidence store, fault-injects a deleted persisted
ticket member to produce a **genuine** Gate-D failure (not a hand-built
record), then takes one of the two retry paths and appends the terminal
envelope through `EvidenceStore`, asserting against the record read back
off the chain:

- `gate_d_failure_then_exhausted_retry_records_its_escalation_on_the_chain`
  — `⟨fail, exhausted⟩`; three hostile-tree replies exhaust
  `SELF_LINT_MAX_ATTEMPTS`; the chain carries
  `Escalated("decomposition-lint")`.
- `gate_d_failure_then_failed_retry_records_its_abandonment_on_the_chain`
  — `⟨fail, failed⟩`; the retry invocation fails
  (`InvocationFailure::Tooling`) and goes through
  `decomposition_failed_stage` exactly as `run_decomposition_local` does;
  the chain carries `Abandoned`.

Unit (`src/decomposition.rs`):

- `gate_d_failure_then_exhausted_retry_records_its_escalation`
- `gate_d_failure_then_failed_retry_records_its_abandonment`
- `terminal_validator_refuses_a_mixed_retry_with_a_foreign_terminal`
  (a mixed retry parked `Pending`, and one escalated at `gate-d-machine`,
  are both still refused)

Still-refused fail-closed cases (AC3), unchanged assertions in the
pre-existing `terminal_validator_rejects_extra_and_mixed_tickets_histories`:
two self-lint-exhausted records, and `⟨exhausted, pass⟩`. Only that test's
doc comment was updated to name the superseding rule; its assertions are
untouched and still pass.

## 7. DoD

From `crates/` at the delivered tree:

```text
$ cargo fmt --check
(exit 0, no output)

$ cargo clippy --workspace --all-targets -- -D warnings
    Checking orchestration v0.1.0 (/Users/mariog/Work/sf-wt/t365/crates/orchestration)
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 3.03s
(exit 0, no warnings)

$ cargo test --workspace
(exit 0 — every test binary reports `test result: ok.`)

$ make tla
tla-check: PASS            (§3 above)

$ cargo test -p orchestration -- --ignored     # credentialed tier
     Running tests/decomposition_workflow.rs
test result: ok. 11 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 253.30s
     Running tests/consumption.rs            test result: ok. 5 passed
     Running tests/dispatch_postgres.rs      test result: ok. 4 passed
     Running tests/execution_state.rs        test result: ok. 6 passed
     Running tests/live_restate.rs           test result: FAILED (pre-existing)

# re-run of the binaries after the fail-fast stop, same env:
$ cargo test --no-fail-fast -p orchestration --test planning_transcripts_postgres \
      --test planning_workflow --test transcript_postgres -- --ignored
     Running tests/planning_transcripts_postgres.rs   test result: ok. 3 passed
     Running tests/planning_workflow.rs               test result: ok. 11 passed
     Running tests/transcript_postgres.rs             test result: ok. 3 passed
```

`live_restate::crash_resume_has_no_duplicate_stages_or_terminal_append` is
a known pre-existing failure outside this ticket's scope (harness gap); it
fails identically on the untouched base. Every other orchestration
`--ignored` binary is green, including the two new workflow tests.

## 8. AC-by-AC

| AC | Status | Evidence |
| --- | --- | --- |
| 1. Workflow tests drive both histories end-to-end, terminal durably recorded, asserted at the evidence level | MET | §6: `..._records_its_escalation_on_the_chain` and `..._records_its_abandonment_on_the_chain`; both read the terminal back off the evidence chain; 11/11 green in §7 |
| 2. Every pre-existing topology row terminates exactly as before; tests that asserted the old refusal updated and called out in the commit body | MET | `cargo test --workspace` green with the pre-existing workflow tests unmodified; `terminal_validator_rejects_extra_and_mixed_tickets_histories` kept all assertions (only its doc comment names the superseding rule) — called out in the commit body |
| 3. A genuinely invalid mixed history (`⟨exhausted, pass⟩`) still refused fail-closed | MET | §6: unchanged assertion in `terminal_validator_rejects_extra_and_mixed_tickets_histories`, plus the new foreign-terminal refusals |
| 4. `make tla` green with the extended table; mutating one of the two new rows fails TLC, reverted byte-identically; transcript in the report | MET | §3 (`tla-check: PASS`, 116/80/12), §4.1 (`Invariant TopologyTableChecked is violated`), §4.2 (non-vacuity), revert proven by SHA-256 `56bab7d1…77f1f0` |
| 5. Full DoD green | MET | §7 (only the pre-existing `live_restate` failure, explicitly out of scope) |
