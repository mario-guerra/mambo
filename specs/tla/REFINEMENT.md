# GateD.tla refinement map (MAMBO-3-54, refreshed by MAMBO-3-65)

This document ties every TLA+ action and operator in `specs/tla/GateD.tla`
to the Rust symbol it abstracts, so drift between the spec and the landed
Gate-D machine half (MAMBO-3-46) is auditable. References were originally
pinned to base commit `ab9c77c` ("MAMBO-3-49: add deterministic verify
stage between builder and review"); MAMBO-3-65 re-pins every line number
to the tree it lands on (base `905643a` plus this ticket's change to
`crates/orchestration/src/decomposition.rs`), which is the only file whose
referenced symbols moved. File paths are workspace-relative. Any change to
the referenced symbols must be re-checked against this map and the spec
re-run (`make tla` from `crates/`).

Run instructions (refreshed by MAMBO-3-60): `make tla` now runs the
pure-Rust `tla-checker` by default — pinned via
`cargo install --locked tla-checker@<version>` in `scripts/tla-check.sh`,
no Java required. TLC remains available as an explicit cross-check
(`TLA_CHECK_RUNNER=tlc ../scripts/tla-check.sh` from `crates/`, or
`TLA_CHECK_RUNNER=tlc scripts/tla-check.sh` from the repository root),
unchanged from MAMBO-3-54. The differential evaluation that established
parity between the two runners on this spec is
`docs/reports/phase-3/MAMBO-3-60-verified-facts.md`.

## State variables

| TLA+ variable | Rust state | Reference |
| --- | --- | --- |
| `phase` | `DecompositionMachine.phase` (`Phase` enum: `Seed`, `Snapshot`, `Architecture`, `Critique`, `Revise`, `Decomposition`, `Terminal`) | `crates/orchestration/src/decomposition.rs:1352` (enum), `:1366` (field). Model-only extensions: `"rejected"` = `apply`/`apply_response` returned `Err` (the workflow aborts, no envelope); `"done"` = `finish()` has run. |
| `stages` | `DecompositionMachine.stages: Vec<StageRecord>` — each applied response appends exactly one record | `crates/orchestration/src/decomposition.rs:1370`; pushes at `:1467` (failed) and `:1514` (completed). The model keeps only the fields the terminal validator reads: stage name and the record class (see "Record classes"). |
| `outcome` | `DecompositionMachine.outcome: Option<EvidenceOutcome>` | `crates/orchestration/src/decomposition.rs:1378`; `NoOutcome` = `None`, `Pending`/`Escalated(g)` = `workflow::pending()` / `workflow::escalated(g, ..)` (`crates/orchestration/src/workflow.rs:1369`, `:1382`), `Abandoned` = the `Failed`-branch outcome (`decomposition.rs:1468-1473`). |
| `critiqueHolds` | `DecompositionMachine.critique_holds` | `crates/orchestration/src/decomposition.rs:1372` |
| `gateDRetryRequested` | `DecompositionMachine.gate_d_retry_requested` — durable retry state reconstructed solely by replaying journaled responses (MAMBO-3-46 §0.11) | `crates/orchestration/src/decomposition.rs:1384` |
| `accepted` | model-only: the `Ok`/`Err` result of `validate_terminal_decomposition_envelope` inside `finish()` | `crates/orchestration/src/decomposition.rs:1670` (`finish`'s validation call) |

## Record classes (`cls`)

The terminal validator classifies a Tickets `StageRecord` purely from its
persisted `artifacts`/`defects` shape (`tickets_gate_d_state`,
`crates/orchestration/src/decomposition.rs:1736`). The model's `cls`
values map onto those shapes:

| `cls` | Rust record shape | Producer |
| --- | --- | --- |
| `"pass"` | empty defects, tree-index digest recorded first → `Some(true)` | `transform_tickets_response` pass arm, `decomposition.rs:578-581` |
| `"fail"` | canonical non-empty defects, exactly the `[tree, violations]` artifact pair → `Some(false)` | `transform_tickets_response` failure arm, `decomposition.rs:582-588` |
| `"exhausted"` | self-lint-exhausted Tickets record, empty artifacts → `None` (no Gate-D state) | `execute_tickets_stage` exhaustion branch (`decomposition.rs:1131-1158`) |
| `"failed"` | failed-stage record, empty artifacts → `None` | `decomposition_failed_stage` (`decomposition.rs:1183`), `decomposition_fallback_failed_stage` (`:1225`) |
| `"ok"`, `"go"`, `"hold"` | completed non-Tickets records (critique's GO/HOLD verdict kept because the validator's structural rules read it) | `apply`, `decomposition.rs:1514` |

## Actions

| TLA+ action | Rust symbol | Reference |
| --- | --- | --- |
| `ApplySeed`, `ApplySnapshot`, `ApplyArchitect`, `ApplyRevise` | `DecompositionMachine::apply`, linear phase arms `IntakeClassify → Snapshot`, `ContextSnapshot → Architecture`, `Architect → Critique`, `Revise → Critique` | `crates/orchestration/src/decomposition.rs:1516-1519` |
| `ApplyCritiqueGo` | `apply`, `StageName::Critique` arm, `verdict == StageVerdict::Go → Phase::Decomposition` | `crates/orchestration/src/decomposition.rs:1520-1524` |
| `ApplyCritiqueHold` | `apply`, critique HOLD arm: `critique_holds += 1`; escalate at `"critique"` once holds reach the contract's `max_loops`, else `Phase::Revise` | `crates/orchestration/src/decomposition.rs:1525-1545`; model constant `MaxCritiqueLoops` = the contract's `max_loops` |
| `ApplyTicketsExhausted` | `apply`, Tickets arm, `self_lint_exhaustion = Some(..)` → `escalated(DECOMPOSITION_LINT_GATE, ..)`, `Phase::Terminal` (not gated on the retry flag) | `crates/orchestration/src/decomposition.rs:1546-1555`; gate constant `:57` |
| `ApplyTicketsPass` | `apply`, Tickets arm, `decode_gate_d_outcome = Pass` → `pending()`, `Phase::Terminal` | `crates/orchestration/src/decomposition.rs:1557-1560` |
| `ApplyTicketsFail` | `apply`, Tickets arm, `decode_gate_d_outcome = Failure`: first failure sets `gate_d_retry_requested = true` and stays `Phase::Decomposition` (the next `stage_request` re-requests Tickets, `:1431`); a failure with the flag already set → `escalated(GATE_D_MACHINE_GATE, 2, ..)`, `Phase::Terminal` | `crates/orchestration/src/decomposition.rs:1561-1574`; gate constant `:286` |
| `ApplyTicketsMalformed` | `apply`, Tickets arm, `decode_gate_d_outcome = Err(..)` propagated by `.transpose()?` BEFORE `self.stages.push(..)` — no record is appended, the workflow aborts. Covers every `Err` branch of `decode_gate_d_outcome` (`:1287`): untransformed response (no tree ref), pass not recording the tree digest first, failure without the exact `[tree, violations]` pair, **noncanonical defects (the canonicality check, `:1321-1328`)**, violations-reference/defects digest contradiction, and the stale-key/empty-defects contradiction | `crates/orchestration/src/decomposition.rs:1511-1514`, `:1287-1349` |
| `ApplyStageFailed` | `apply_response`, `Failed` branch: stage-name check, push `failure.record`, outcome `Abandoned`, `Phase::Terminal` | `crates/orchestration/src/decomposition.rs:1454-1476` |
| `Finish` | `DecompositionMachine::finish`: assembles the terminal envelope and runs `validate_terminal_decomposition_envelope`; `accepted` models its `Ok`/`Err` (an `Err` is the fail-closed no-envelope abort) | `crates/orchestration/src/decomposition.rs:1596`, validation call `:1670` |
| `Done` | model-only self-loop on the sinks (gives every state a successor; Rust terminates) | — |

## Validator operators

| TLA+ operator | Rust symbol | Reference |
| --- | --- | --- |
| `FirstTicketsRuleOK` | `validate_terminal_decomposition_envelope`, "the *first* tickets stage must immediately follow critique GO" | `crates/orchestration/src/decomposition.rs:1697-1711` |
| `ReviseRuleOK` | same function, "revise must be followed by critique" | `crates/orchestration/src/decomposition.rs:1712-1721` |
| `GateDState` | `tickets_gate_d_state`: empty artifacts → `None`; empty defects → `Some(true)`; non-empty defects with the two-artifact pair → `Some(false)` | `crates/orchestration/src/decomposition.rs:1736` |
| `GateDTopologyOK` | `validate_gate_d_topology`, match-arm for match-arm: a no-Gate-D record is either the run's only tickets record or the authorized retry immediately following a Gate-D failure (MAMBO-3-65 §2.1); `[]` OK; `[pass]` requires `Pending`; `[fail]` refused; `[first, second]` must be adjacent, first failed, second pass → `Pending` / second fail → `Escalated` at `gate-d-machine`; 3+ refused | `crates/orchestration/src/decomposition.rs:1788`; mixed-retry arm `:1809-1832` |
| `NoGateDRetryTerminal` | `no_gate_d_retry_terminal`: the terminal a no-Gate-D retry record may be packaged with — `Abandoned` (failed retry) or `Escalated` at `decomposition-lint` (self-lint-exhausted retry). Both record shapes persist as empty artifacts, so validator and model alike discriminate them by the recorded outcome | `crates/orchestration/src/decomposition.rs:1759` |
| `ValidatorAccepts` | `validate_terminal_decomposition_envelope` (composition of the three rules above) | `crates/orchestration/src/decomposition.rs:1680` |
| `GateDTableRow` / `DeclarativeAccepts` | spec-only: the MAMBO-3-46 §0.10 topology table as superseded by MAMBO-3-65 §2.1 (the `⟨fail, exhausted⟩ → Escalated("decomposition-lint")` and `⟨fail, failed⟩ → Abandoned` rows), written declaratively and independent of `GateDTopologyOK`'s operational form; invariant `TopologyTableChecked` cross-checks the two on every reachable terminal envelope | tickets `docs/tickets/phase-3/MAMBO-3-46-gate-d-machine-half.md` §0.10 and `docs/tickets/phase-3/MAMBO-3-65-durable-mixed-history-terminals.md` §2.1 |

## Checked properties → Rust behavior

| Property | What it proves about the Rust machine |
| --- | --- |
| `PendingOnlyFromWellFormedPass`, `RejectedRunsYieldNoOutcome` | no corrupted/noncanonical Gate-D outcome ever reaches the parked `awaiting-ratification` state (`Pending` terminal): a refused decode aborts the run with no outcome, and `Pending` exists only behind `⟨pass⟩` or `⟨fail, pass⟩` |
| `SingleRetry` | at most one durable retry (MAMBO-3-46 §0.11): never more than two Tickets records, and the retry flag is exactly "a Gate-D failure was replayed" |
| `EscalationRequiresCompletedRetry` | the §0.10 round-9 ruling: a `gate-d-machine` escalation exists only behind two adjacent Gate-D failures |
| `MachineTerminalTable` | the machine-side §0.10 table (MAMBO-3-65 §2.1 rows included): every reachable terminal pairs its Tickets history with exactly its specified outcome (MAMBO-3-54 AC2's mutation target) |
| `TopologyTableChecked` | the independent validator (`validate_gate_d_topology` et al.) accepts exactly the declarative topology table on every reachable terminal — every allowed history reaches its specified terminal accepted, every disallowed history is unreachable or refused |
| `MixedHistoryTerminalsDurable` | MAMBO-3-65 §2.1: both mixed histories — `⟨fail, exhausted⟩` and `⟨fail, failed⟩` — finish *accepted*, so the terminal the machine computes is durably recorded instead of refused by `finish()` (MAMBO-3-65 AC4's mutation target; reverting the validator's mixed-retry arm violates it) |
| `Termination` (liveness, weak fairness) | every run reaches a terminal state: a finished envelope (accepted or fail-closed refused) or the fail-closed rejection of a malformed encoding |
| `RoundElevenPathUnreachable` (expected-violation, `GateD_round11.cfg`) | AC3: the round-11 near-miss path `fail → retry-pass → Pending` is reachable AND accepted — neither the machine nor the terminal topology over-rejects it |

## Deliberate abstractions (not modeled)

- **Data payloads.** Artifact digests, violation strings, spend accounting,
  risk tiers, skills/provenance, and the schema validation
  (`evidence::validate_declared`) are abstracted away; the model keeps only
  what the Gate-D state machine and its terminal validator branch on.
- **Member-level corruption folds into `"fail"`.** A corrupt/missing/
  unreadable member or a tampered tree detected by `validate_gate_d`
  (`decomposition.rs:322`) produces canonical findings and therefore a
  well-formed FAILURE encoding via `transform_tickets_response`
  (`:538`) — modeled as `ApplyTicketsFail`. The model's "malformed" class
  is strictly the *encoding-level* corruption `decode_gate_d_outcome`
  refuses.
- **Critique contract errors.** `apply`'s `Err` branches for a HOLD that
  does not route to Revise and for a missing/zero `max_loops` are input-
  contract rejections equivalent in effect to the modeled `"rejected"`
  sink; they are omitted to keep the Tickets decode rejections (the
  ticket's scope) the only modeled refusals.
- **Version pinning and `finish()` preconditions.** The
  workflow/policy-version equality check (`:1683-1689`) and the classified-risk/
  non-terminal guards in `finish()` are trivially satisfied along machine-
  produced runs and are not modeled.
- **Journal replay.** Restate replay re-applies recorded responses through
  the same `apply_response` in the same order (MAMBO-3-46 §0.11), so the
  replayed machine is the same transition system; the model's single
  response sequence covers both fresh execution and replay.

## The enforced link (MAMBO-3-61)

This map is a *reading guide*, not a check: it is maintained by hand, so a
behavioral change in `decomposition.rs` can silently rot the line
references above while TLC keeps passing over the old abstraction.

Since MAMBO-3-61 the mechanically **enforced** link is
`crates/orchestration/tests/gate_d_stateright.rs` — a
[Stateright](https://crates.io/crates/stateright) model (test-tier
dependency of `crates/orchestration` only) whose explored state is
produced exclusively by the production `DecompositionMachine`, driven
through its public API (`new` → `stage_request` → `apply_response` →
`finish`). It checks the implementation-level analog of every property in
`GateD.cfg` — `TypeOK`, `PendingOnlyFromWellFormedPass`,
`RejectedRunsYieldNoOutcome`, `SingleRetry`,
`EscalationRequiresCompletedRetry`, `MachineTerminalTable`,
`TopologyTableChecked`, `MixedHistoryTerminalsDurable`, `Termination` —
plus `GateD_round11.cfg`'s positive round-11 check, and asserts
distinct-state parity with TLC's `GateD.cfg` run (80 distinct states,
depth 12). Each Rust property carries the name of the TLA+ property and
the ADR-0012/MAMBO-3-46 §0.10 (as superseded by MAMBO-3-65 §2.1) row it
mirrors.

The link is live, not decorative: MAMBO-3-65's change of behavior — the
two mixed histories `⟨fail, exhausted⟩` and `⟨fail, failed⟩` moving from
refused to durably recorded — is visible to the model as a flip of
`accepted` on two already-reachable `done` states. Running the model with
its pre-3-65 declarative table against the post-3-65 machine fails
`topology_table_checked` with the `⟨fail, failed⟩` counterexample path
(transcript in `docs/reports/phase-3/MAMBO-3-61-verified-facts.md` §5b).
Both layers were updated in lockstep and the state space is unchanged.

Both layers are deliberately kept. The TLA+ spec remains the design-level
statement (and the only layer that checks liveness under fairness and
quantifies over the *abstraction*); the Stateright model is the one that
fails `cargo test --workspace` when the landed machine's behavior moves.
If the two state counts ever diverge, the layers have stopped modeling the
same machine: re-derive this map before changing either.
