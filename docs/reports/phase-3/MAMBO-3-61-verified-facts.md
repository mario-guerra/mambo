# MAMBO-3-61 — verified facts: Stateright implementation-level model check of the Gate-D machine

Base commit: `e5eb8a0` (factory main after MAMBO-3-65 landed — includes
`specs/tla/GateD.tla` with `MixedHistoryTerminalsDurable`, the extended
`GateD.cfg`, and the post-3-65 Gate-D machine in
`crates/orchestration/src/decomposition.rs`). Branch `lane/t361`.

**Rebase note.** This lane was originally built on `905643a`. While it was
in flight the sibling lane landed MAMBO-3-65 (`57aa24c`), which flips two
previously-refused mixed-history terminals to durably recorded:
`⟨fail, exhausted⟩ → Escalated("decomposition-lint")` and
`⟨fail, failed⟩ → Abandoned`. The lane was rebased onto `e5eb8a0` and the
model's terminal tables updated to the post-3-65 behavior; §5b records the
transcript proving the model *detects* that production change rather than
silently tracking it. All transcripts in this report are post-rebase.

No file under `crates/orchestration/src/` is modified by this ticket. The
model found no defect in the landed machine: every `GateD.cfg` invariant
analog — all eight, including MAMBO-3-65's
`MixedHistoryTerminalsDurable` — holds at implementation level, and the
distinct-state count agrees with TLC exactly.

## 1. Deliverables

Delivered path list:

- `crates/orchestration/tests/gate_d_stateright.rs` — the Stateright
  model. Explores the production `DecompositionMachine` through its
  public API against ten properties (the eight `GateD.cfg` invariants,
  `Termination`, and `GateD_round11.cfg`'s positive reachability check),
  plus the cross-layer state-count parity assertion.
- `crates/orchestration/Cargo.toml` — `stateright = "=0.31.0"` under
  `[dev-dependencies]` only.
- `crates/Cargo.lock` — the resolved test-tier closure (9 added
  packages).
- `specs/tla/REFINEMENT.md` — new section "The enforced link
  (MAMBO-3-61)" recording that the Stateright model supersedes the prose
  map as the mechanically enforced TLA+-to-Rust link, while the map
  remains the reading guide (ticket §2.6).
- `docs/reports/phase-3/MAMBO-3-61-verified-facts.md` — this report.

## 2. Dependency — test tier only (ticket §5)

```toml
[dev-dependencies]
# MAMBO-3-61: embedded (implementation-level) model checker for the Gate-D
# machine. Test-tier only — never a `[dependencies]` entry, so the shipped
# binary closure is unchanged (`cargo tree -e normal -p orchestration`).
stateright = "=0.31.0"
```

Pinned exact (`=0.31.0`). Shipped-closure proof:

```console
$ cargo tree -e normal -p orchestration | grep -ci stateright
0
$ cargo tree -e dev -p orchestration --depth 1 | grep -i stateright
├── stateright v0.31.0
```

The normal dependency graph of `orchestration` — and therefore of every
binary that depends on it — contains no `stateright` and none of its
transitive packages. `stateright` is MIT-licensed; `cargo deny` runs
clean as part of the normal workspace checks.

## 3. The model (AC1)

The explored state is produced *only* by the production machine. The
transition function is:

```rust
Action::Respond(class) => {
    let request = machine.stage_request()?;
    let stage = request.name.as_str();
    if machine.apply_response(response(&request, class)).is_err() { /* rejected sink */ }
    journal.push(Record { stage, class });
    Some(GateDState { journal, phase: observe(&machine), terminal: None })
}
```

`observe()` reads `machine.next_stage()`; `Action::Finish` calls
`machine.finish(...)` and records whether the machine's own terminal
validator accepted. There is no shadow machine and no transition `match`
over stage names: the only stage-name conditionals in the file are in the
fenced "stage response alphabet" fixture section, which builds the
*inputs* the production stage runner would hand the machine (and is
written as `if request.name == StageName::X` chains so the audit grep is
unambiguous).

Because Stateright requires `State: Hash + Eq + Clone + Debug + Send +
Sync` — which `DecompositionMachine` does not implement, and production
code is out of scope — the state carries the response *journal* and
`replay()` reconstructs a fresh machine by re-applying it through
`apply_response`. That is exactly how Restate replay drives the machine
(MAMBO-3-46 §0.11), so the replayed machine is the same transition
system, not an approximation. Cost: 80 states × ≤12 applies, 12 ms.

Public API used, and nothing else: `DecompositionMachine::new`,
`next_stage`, `stage_request`, `apply_response`, `finish`.

## 4. Green run (AC2, AC5)

```console
$ cargo test -p orchestration --test gate_d_stateright -- --nocapture
   Compiling orchestration v0.1.0 (/Users/mariog/Work/sf-wt/t361/crates/orchestration)
    Finished `test` profile [unoptimized + debuginfo] target(s) in 2.18s
     Running tests/gate_d_stateright.rs (target/debug/deps/gate_d_stateright-dbf848c92fcdcd32)

running 1 test
MAMBO-3-61: explored 80 distinct states (80 generated, depth 12) in 11.689625ms
test gate_d_machine_model_check ... ok

test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.02s
```

Measured exploration time: **10.9-12.7 ms** warm (11.7 ms above), **72.3 ms** on a cold
first run — three orders of magnitude inside the ticket's
single-digit-second budget. The test is **not** `#[ignore]`d and runs in
the default `cargo test --workspace` tier (§7 tails).

Properties checked, each carrying its TLA+/ADR provenance comment in the
source (AC6):

| Stateright property | TLA+ / ADR source |
| --- | --- |
| `type_ok` | `GateD.tla` `TypeOK` |
| `pending_only_from_well_formed_pass` | `PendingOnlyFromWellFormedPass`, ADR-0012 §Decision 5 |
| `rejected_runs_yield_no_outcome` | `RejectedRunsYieldNoOutcome` |
| `single_retry` | `SingleRetry`, MAMBO-3-46 §0.11 |
| `escalation_requires_completed_retry` | `EscalationRequiresCompletedRetry`, §0.10 round-9 ruling |
| `machine_terminal_table` | `MachineTerminalTable`, §0.10 table as superseded by MAMBO-3-65 §2.1 |
| `topology_table_checked` | `TopologyTableChecked` |
| `mixed_history_terminals_durable` | `MixedHistoryTerminalsDurable`, MAMBO-3-65 §2.1 |
| `termination` (`eventually`) | `GateD.cfg` `PROPERTY Termination` |
| `round_eleven_retry_pass_reaches_pending` (`sometimes`) | `GateD_round11.cfg` positive check |

## 5. Mutation spot-check (AC2)

The mutation targets the post-3-65 table: the `⟨fail, exhausted⟩` row in
the test-side expected-terminal table (`machine_terminal_row`) was
temporarily changed to expect `Abandoned` instead of the
`Escalated("decomposition-lint")` MAMBO-3-65 §2.1 specifies — i.e. the two
new rows crossed over:

```diff
--- a/crates/orchestration/tests/gate_d_stateright.rs
+++ b/crates/orchestration/tests/gate_d_stateright.rs
@@ fn machine_terminal_row(history: &[Class]) -> Option<Expected> {
-        [Class::Exhausted] | [Class::Fail, Class::Exhausted] => {
-            Expected::Escalated(DECOMPOSITION_LINT_GATE)
-        }
+        [Class::Exhausted] => Expected::Escalated(DECOMPOSITION_LINT_GATE),
+        [Class::Fail, Class::Exhausted] => Expected::Abandoned,
```

The checker refuses the mutated table with a counterexample trace:

```console
$ cargo test -p orchestration --test gate_d_stateright
running 1 test
test gate_d_machine_model_check ... FAILED

---- gate_d_machine_model_check stdout ----

thread 'gate_d_machine_model_check' (48479066) panicked at
  .../stateright-0.31.0/src/checker.rs:518:13:
Unexpected "machine_terminal_table" counterexample Path[11]:
- Respond(Ok)
- Respond(Ok)
- Respond(Ok)
- Respond(Hold)
- Respond(Ok)
- Respond(Hold)
- Respond(Ok)
- Respond(Go)
- Respond(Fail)
- Respond(Exhausted)
- Finish
Last state: GateDState { journal: [Record { stage: "intake-classify", class: Ok },
  Record { stage: "context-snapshot", class: Ok }, Record { stage: "architect", class: Ok },
  Record { stage: "critique", class: Hold }, Record { stage: "revise", class: Ok },
  Record { stage: "critique", class: Hold }, Record { stage: "revise", class: Ok },
  Record { stage: "critique", class: Go }, Record { stage: "tickets", class: Fail },
  Record { stage: "tickets", class: Exhausted }], phase: Done,
  terminal: Some(Accepted { status: "escalated", gate: Some("decomposition-lint") }) }

test result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.02s
```

The trace is the correct diagnosis, and it is itself evidence that the
post-3-65 row is live: the machine reaches `Done` with Tickets history
`[Fail, Exhausted]` and `finish()` returns an **accepted** envelope
carrying `Escalated` at `decomposition-lint` — the terminal MAMBO-3-65
made durable. The mutated expectation is the wrong one.

**Revert.** The file was restored from a pre-mutation byte copy and
verified identical by content hash:

```console
$ cp /tmp/gate_d_pristine_v2.rs crates/orchestration/tests/gate_d_stateright.rs
$ diff /tmp/gate_d_pristine_v2.rs crates/orchestration/tests/gate_d_stateright.rs; echo $?
0
$ shasum -a 256 crates/orchestration/tests/gate_d_stateright.rs
2ae42f476e53b64ef6a6623003687a7f78f51f546c5dcadd3680462715cafe9d  crates/orchestration/tests/gate_d_stateright.rs
   (identical to the pre-mutation backup's hash)
```

followed by the green run in §4. The only edits made to the file after
that revert were documentation-only: the module header's invariant count
("eight safety invariants after MAMBO-3-65 added
`MixedHistoryTerminalsDurable`"). The green transcript in §4 is from the
file as committed.

## 5b. The model detects MAMBO-3-65's behavior change (rework evidence)

A refinement check is only worth its runtime if it *fails* when production
behavior moves. MAMBO-3-65 is a natural experiment: it flips `accepted`
from false to true on two already-reachable `done` states. Restoring the
model's pre-3-65 declarative table (deleting the two new
`GateDTableRow` rows, leaving everything else post-rebase) against the
post-3-65 machine fails immediately:

```diff
--- a/crates/orchestration/tests/gate_d_stateright.rs
+++ b/crates/orchestration/tests/gate_d_stateright.rs
@@ fn gate_d_table_row(history: &[Class]) -> bool {
-            | [Class::Fail, Class::Exhausted]  // fail -> retry-exhausted -> Escalated at lint
-            | [Class::Fail, Class::Failed] // fail -> retry-failed -> Abandoned
```

```console
Unexpected "topology_table_checked" counterexample Path[11]:
- Respond(Ok)
- Respond(Ok)
- Respond(Ok)
- Respond(Hold)
- Respond(Ok)
- Respond(Hold)
- Respond(Ok)
- Respond(Go)
- Respond(Fail)
- Respond(Failed)
- Finish
Last state: GateDState { journal: [ ... Record { stage: "tickets", class: Fail },
  Record { stage: "tickets", class: Failed }], phase: Done,
  terminal: Some(Accepted { status: "abandoned", gate: None }) }

test result: FAILED. 0 passed; 1 failed
```

So a lane that changed `validate_gate_d_topology` without updating the
spec layer would have been caught by `cargo test --workspace` — which is
exactly the gap this ticket exists to close. Reverted the same way (hash
above) before the §4 green run.

## 6. Round-11 reachability witness (AC3)

`round_eleven_retry_pass_reaches_pending` is a `sometimes` property —
Stateright fails the run if no path satisfies it — and the test pins the
witness path explicitly with `assert_discovery`:

```rust
checker.assert_discovery(
    "round_eleven_retry_pass_reaches_pending",
    vec![
        Action::Respond(Class::Ok),   // intake-classify
        Action::Respond(Class::Ok),   // context-snapshot
        Action::Respond(Class::Ok),   // architect
        Action::Respond(Class::Go),   // critique GO
        Action::Respond(Class::Fail), // tickets: Gate-D failure
        Action::Respond(Class::Pass), // the one durable retry, passing
        Action::Finish,
    ],
);
```

This is the implementation-level replay of `GateD_round11.cfg`'s
violation trace: the path exists, the machine's own terminal validator
accepts it, and the envelope carries `status = "pending"` with no
escalation gate.

## 7. Cross-layer state parity (AC4)

| Layer | Distinct states | Depth |
| --- | --- | --- |
| TLC, `specs/tla/GateD.cfg` (MAMBO-3-54 §3; unchanged by MAMBO-3-65) | 80 | 12 |
| Stateright, this model (post-3-65) | 80 | 12 |

Asserted hard in the test (`unique_state_count() == 80`,
`max_depth() == 12`); a divergence fails `cargo test --workspace`.
MAMBO-3-65 left the state space unchanged (116 generated / 80 distinct /
depth 12) because it only flips `accepted` on two already-reachable `done`
states; the implementation-level exploration agrees — the same 80 states,
the same depth 12, with two of them now terminating in an accepted
envelope instead of a refusal. `make tla` was re-run on the rebased tree
(§8).

**Why the counts are identical and not merely proportional.** The TLA+
state is `<<phase, stages, outcome, critiqueHolds, gateDRetryRequested>>`;
the Rust model's state is `(journal, phase, terminal)`. In the landed
machine `outcome`, `critiqueHolds` and `gateDRetryRequested` are pure
functions of `(phase, stages)` — the outcome is derived at `finish()`
from the recorded history, the hold count is a projection of the journal,
and the retry flag is recomputed from the Tickets history on replay — so
folding them splits no state and merges no distinct pair. This was
confirmed independently before the Rust was written, by re-enumerating
`GateD.tla` at `MaxCritiqueLoops = 3` in a throwaway script: 80 distinct
states, longest path 12 states, 30 `done` and 6 `rejected` terminals,
matching both layers.

Two reporting differences from the TLC transcript, neither affecting the
parity assertion:

- TLC reports "116 states generated, 80 distinct"; Stateright reports 80
  generated / 80 distinct because it deduplicates before enqueueing
  rather than counting re-generated successors. The *distinct* count is
  the comparable quantity and is the one asserted.
- The TLA+ `Done` self-loop (present only to silence TLC deadlock
  detection) has no Stateright counterpart; it generates no state, so the
  graphs are the same shape.

One structural abstraction difference, documented in the source at
`machine_terminal_table`: on a *refused* terminal `finish()` returns `Err`
and consumes the machine, so the machine's `outcome` is not observable
through the public API; for such rows `machine_terminal_table` can only
check that the history is a table row at all, and `topology_table_checked`
carries the weight — the independent validator
(`validate_terminal_decomposition_envelope` → `validate_gate_d_topology`
→ `tickets_gate_d_state`) must accept exactly the declaratively encoded
table and refuse everything else.

After MAMBO-3-65 this clause is vacuous in practice: **no
machine-reachable terminal is refused any more**, so every reachable row's
outcome is checked directly. The clause is kept because the validator
still refuses histories the machine cannot reach (`⟨exhausted, pass⟩`,
two self-lint records, a no-Gate-D record ahead of a Gate-D one), and a
future machine change could make one of them reachable — in which case
`topology_table_checked` fires.

## 8. DoD

Run from `crates/` on the rebased tree (`lane/t361` on top of `e5eb8a0`),
with the Postgres env exported
(`set -a && . ../infra/compose/.env && set +a`,
`FACTORY_WRITER_DATABASE_URL=postgres://factory_writer:***@127.0.0.1:15432/factory`).

```console
$ cargo fmt --check
(no output, exit 0)

$ cargo clippy --workspace --all-targets -- -D warnings
    Checking gh v0.1.0 (/Users/mariog/Work/sf-wt/t361/crates/gh)
    Checking consistency v0.1.0 (/Users/mariog/Work/sf-wt/t361/crates/consistency)
    Checking mambo-cli v0.1.0 (/Users/mariog/Work/sf-wt/t361/crates/mambo-cli)
    Checking mcp-operator v0.1.0 (/Users/mariog/Work/sf-wt/t361/crates/mcp-operator)
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 10.21s
(exit 0, no warnings; the cold full run on this tree took 11m 42s)
```

```console
$ cargo test --workspace
     Running unittests src/lib.rs (.../orchestration-...)
test result: ok. 268 passed; 0 failed; 1 ignored; 0 measured; 0 filtered out; finished in 0.41s
     Running tests/gate_d_stateright.rs (.../gate_d_stateright-...)
test gate_d_machine_model_check ... ok
test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.02s
     ...
(exit 0 — 40 reporting test binaries, zero failures across the workspace,
 including the environment-bound `live_restate` suite on this host)
```

```console
$ make tla
../scripts/tla-check.sh
tla-check: fetching pinned tla2tools v1.7.4
== tla-check 1/2: GateD.cfg (safety + liveness; expect zero violations) ==
Progress(12) at 2026-12-08 19:50:39: 116 states generated, 80 distinct states found, 0 states left on queue.
Model checking completed. No error has been found.
116 states generated, 80 distinct states found, 0 states left on queue.
The depth of the complete state graph search is 12.
== tla-check 2/2: GateD_round11.cfg (AC3 positive reachability; expect the asserted-unreachable invariant to be violated) ==
Error: Invariant RoundElevenPathUnreachable is violated.
113 states generated, 80 distinct states found, 0 states left on queue.
tla-check: round-11 witness trace confirmed (fail -> retry-pass -> Pending is reachable and accepted)
tla-check: PASS
```

Both layers on the same tree: TLC 80 distinct / depth 12, Stateright 80
distinct / depth 12. The new exploration runs in the default `cargo test
--workspace` tier with no `#[ignore]` and no filter, confirming AC5.

## 9. AC-by-AC

| AC | Status | Evidence |
| --- | --- | --- |
| 1 — public API only, grep-auditable, no transition `match` | PASS | §3; `next_state` calls `stage_request`/`apply_response`/`next_stage`/`finish` only; stage-name conditionals confined to the fixture section |
| 2 — all `GateD.cfg` analogs pass (all **eight** invariants post-3-65, incl. `MixedHistoryTerminalsDurable`); mutation yields a counterexample; both transcripts recorded; byte-identical revert | PASS | §4 (green, 10 properties), §5 (mutation diff on the new §2.1 row, counterexample trace, `diff` exit 0 + matching SHA-256), §5b (second, independent failure demonstration) |
| 3 — round-11 path reachable with recorded witness | PASS | §6, `assert_discovery` with the 7-action path; `make tla` confirms the same at design level (§8) |
| 4 — distinct-state parity with TLC, differences explained | PASS | §7: 80/80, depth 12/12 on the same post-3-65 tree, asserted in-test; `make tla` transcript in §8 |
| 5 — un-ignored in the default tier, full DoD green | PASS | §4 (no `#[ignore]`), §8 (fmt / clippy / test / `make tla` all exit 0) |
| 6 — every property carries TLA+/ADR provenance | PASS | §4 table; comments in source above each `Property::`, including the MAMBO-3-65 §2.1 citations |

## 10. Decisions flagged for the operator

1. **The model lives in `tests/`, not a `#[cfg(test)] mod` in `src/`.**
   The ticket forbids touching `crates/orchestration/src/`, and an
   integration test additionally *cannot* reach private items — so the
   placement mechanically enforces AC1's public-API-only requirement
   rather than relying on review. Consequence: the model exercises only
   the machine's public surface, which is the correct boundary for a
   refinement check but does mean private helpers are covered only
   through their observable effects.
2. **No wall-clock assertion in the test.** The ticket's §2.5 budget is
   documented (module header) and printed (§4) but not asserted: a
   hard-coded timing bound would be the only flaky assertion in the
   workspace suite on loaded CI. The state-count and depth assertions
   already bound the work the checker does, which is the stable proxy for
   the budget.
3. **Refused-terminal outcome is not observable** through the public API
   (§7). Post-3-65 no machine-reachable terminal is refused, so the
   weaker clause in `machine_terminal_table` is currently vacuous; it is
   retained as a guard for the histories the validator still refuses but
   the machine cannot reach. If the operator wants a refused envelope's
   computed outcome checked directly, that needs a production accessor
   and is therefore a separate ticket.
4. **The parity assertion is a hard-coded `80` / `12`.** This is
   deliberate — it is the cross-layer contract — but it means any future
   ticket that legitimately changes the Gate-D state space must update
   `GateD.cfg`'s TLC numbers, the MAMBO-3-54 report and this assertion
   together. MAMBO-3-65 is the worked example of a change that does *not*
   move them (it flips `accepted` on existing states), and §5b shows the
   model still caught it.
5. **Obsolete (recorded for the audit trail).** The pre-rebase version of
   this report flagged MAMBO-3-54 §8's two fail-closed refused terminals
   as "confirmed, not fixed". MAMBO-3-65 (`57aa24c`) fixed them: both are
   now durably recorded terminals, the model encodes them as accepted
   rows, and `mixed_history_terminals_durable` asserts it. That flag is
   withdrawn.
