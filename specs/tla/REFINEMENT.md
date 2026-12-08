# GateD.tla refinement map (MAMBO-3-54)

This document ties every TLA+ action and operator in `specs/tla/GateD.tla`
to the Rust symbol it abstracts, so drift between the spec and the landed
Gate-D machine half (MAMBO-3-46) is auditable. All references are against
the pinned base commit `ab9c77c` ("MAMBO-3-49: add deterministic verify
stage between builder and review"); file paths are workspace-relative and
line numbers refer to that commit. Any change to the referenced symbols
must be re-checked against this map and the spec re-run (`make tla` from
`crates/`).

## State variables

| TLA+ variable | Rust state | Reference |
| --- | --- | --- |
| `phase` | `DecompositionMachine.phase` (`Phase` enum: `Seed`, `Snapshot`, `Architecture`, `Critique`, `Revise`, `Decomposition`, `Terminal`) | `crates/orchestration/src/decomposition.rs:1330` (enum), `:1344` (field). Model-only extensions: `"rejected"` = `apply`/`apply_response` returned `Err` (the workflow aborts, no envelope); `"done"` = `finish()` has run. |
| `stages` | `DecompositionMachine.stages: Vec<StageRecord>` — each applied response appends exactly one record | `crates/orchestration/src/decomposition.rs:1348`; pushes at `:1440` (failed) and `:1487` (completed). The model keeps only the fields the terminal validator reads: stage name and the record class (see "Record classes"). |
| `outcome` | `DecompositionMachine.outcome: Option<EvidenceOutcome>` | `crates/orchestration/src/decomposition.rs:1356`; `NoOutcome` = `None`, `Pending`/`Escalated(g)` = `workflow::pending()` / `workflow::escalated(g, ..)` (`crates/orchestration/src/workflow.rs:1369`, `:1382`), `Abandoned` = the `Failed`-branch outcome (`decomposition.rs:1441-1446`). |
| `critiqueHolds` | `DecompositionMachine.critique_holds` | `crates/orchestration/src/decomposition.rs:1350` |
| `gateDRetryRequested` | `DecompositionMachine.gate_d_retry_requested` — durable retry state reconstructed solely by replaying journaled responses (MAMBO-3-46 §0.11) | `crates/orchestration/src/decomposition.rs:1362` |
| `accepted` | model-only: the `Ok`/`Err` result of `validate_terminal_decomposition_envelope` inside `finish()` | `crates/orchestration/src/decomposition.rs:1643` (`finish`'s validation call) |

## Record classes (`cls`)

The terminal validator classifies a Tickets `StageRecord` purely from its
persisted `artifacts`/`defects` shape (`tickets_gate_d_state`,
`crates/orchestration/src/decomposition.rs:1709`). The model's `cls`
values map onto those shapes:

| `cls` | Rust record shape | Producer |
| --- | --- | --- |
| `"pass"` | empty defects, tree-index digest recorded first → `Some(true)` | `transform_tickets_response` pass arm, `decomposition.rs:557-560` |
| `"fail"` | canonical non-empty defects, exactly the `[tree, violations]` artifact pair → `Some(false)` | `transform_tickets_response` failure arm, `decomposition.rs:561-568` |
| `"exhausted"` | self-lint-exhausted Tickets record, empty artifacts → `None` (no Gate-D state) | `execute_tickets_stage` exhaustion branch (`decomposition.rs:969`) |
| `"failed"` | failed-stage record, empty artifacts → `None` | `decomposition_failed_stage` (`decomposition.rs:1161`), `decomposition_fallback_failed_stage` (`:1203`) |
| `"ok"`, `"go"`, `"hold"` | completed non-Tickets records (critique's GO/HOLD verdict kept because the validator's structural rules read it) | `apply`, `decomposition.rs:1452` |

## Actions

| TLA+ action | Rust symbol | Reference |
| --- | --- | --- |
| `ApplySeed`, `ApplySnapshot`, `ApplyArchitect`, `ApplyRevise` | `DecompositionMachine::apply`, linear phase arms `IntakeClassify → Snapshot`, `ContextSnapshot → Architecture`, `Architect → Critique`, `Revise → Critique` | `crates/orchestration/src/decomposition.rs:1489-1492` |
| `ApplyCritiqueGo` | `apply`, `StageName::Critique` arm, `verdict == StageVerdict::Go → Phase::Decomposition` | `crates/orchestration/src/decomposition.rs:1493-1497` |
| `ApplyCritiqueHold` | `apply`, critique HOLD arm: `critique_holds += 1`; escalate at `"critique"` once holds reach the contract's `max_loops`, else `Phase::Revise` | `crates/orchestration/src/decomposition.rs:1497-1518`; model constant `MaxCritiqueLoops` = the contract's `max_loops` |
| `ApplyTicketsExhausted` | `apply`, Tickets arm, `self_lint_exhaustion = Some(..)` → `escalated(DECOMPOSITION_LINT_GATE, ..)`, `Phase::Terminal` (not gated on the retry flag) | `crates/orchestration/src/decomposition.rs:1520-1528`; gate constant `:57` |
| `ApplyTicketsPass` | `apply`, Tickets arm, `decode_gate_d_outcome = Pass` → `pending()`, `Phase::Terminal` | `crates/orchestration/src/decomposition.rs:1530-1533` |
| `ApplyTicketsFail` | `apply`, Tickets arm, `decode_gate_d_outcome = Failure`: first failure sets `gate_d_retry_requested = true` and stays `Phase::Decomposition` (the next `stage_request` re-requests Tickets, `:1405`); a failure with the flag already set → `escalated(GATE_D_MACHINE_GATE, 2, ..)`, `Phase::Terminal` | `crates/orchestration/src/decomposition.rs:1534-1546`; gate constant `:265` |
| `ApplyTicketsMalformed` | `apply`, Tickets arm, `decode_gate_d_outcome = Err(..)` propagated by `.transpose()?` BEFORE `self.stages.push(..)` — no record is appended, the workflow aborts. Covers every `Err` branch of `decode_gate_d_outcome` (`:1265`): untransformed response (no tree ref), pass not recording the tree digest first, failure without the exact `[tree, violations]` pair, **noncanonical defects (the canonicality check, `:1299-1306`)**, violations-reference/defects digest contradiction, and the stale-key/empty-defects contradiction | `crates/orchestration/src/decomposition.rs:1484-1489`, `:1265-1327` |
| `ApplyStageFailed` | `apply_response`, `Failed` branch: stage-name check, push `failure.record`, outcome `Abandoned`, `Phase::Terminal` | `crates/orchestration/src/decomposition.rs:1427-1450` |
| `Finish` | `DecompositionMachine::finish`: assembles the terminal envelope and runs `validate_terminal_decomposition_envelope`; `accepted` models its `Ok`/`Err` (an `Err` is the fail-closed no-envelope abort) | `crates/orchestration/src/decomposition.rs:1569`, validation call `:1643` |
| `Done` | model-only self-loop on the sinks (gives every state a successor; Rust terminates) | — |

## Validator operators

| TLA+ operator | Rust symbol | Reference |
| --- | --- | --- |
| `FirstTicketsRuleOK` | `validate_terminal_decomposition_envelope`, "the *first* tickets stage must immediately follow critique GO" | `crates/orchestration/src/decomposition.rs:1671-1684` |
| `ReviseRuleOK` | same function, "revise must be followed by critique" | `crates/orchestration/src/decomposition.rs:1685-1694` |
| `GateDState` | `tickets_gate_d_state`: empty artifacts → `None`; empty defects → `Some(true)`; non-empty defects with the two-artifact pair → `Some(false)` | `crates/orchestration/src/decomposition.rs:1709` |
| `GateDTopologyOK` | `validate_gate_d_topology`, match-arm for match-arm: a no-Gate-D record must be the only tickets record; `[]` OK; `[pass]` requires `Pending`; `[fail]` refused; `[first, second]` must be adjacent, first failed, second pass → `Pending` / second fail → `Escalated` at `gate-d-machine`; 3+ refused | `crates/orchestration/src/decomposition.rs:1739` |
| `ValidatorAccepts` | `validate_terminal_decomposition_envelope` (composition of the three rules above) | `crates/orchestration/src/decomposition.rs:1653` |
| `GateDTableRow` / `DeclarativeAccepts` | spec-only: the MAMBO-3-46 §0.10 topology table written declaratively, independent of `GateDTopologyOK`'s operational form; invariant `TopologyTableChecked` cross-checks the two on every reachable terminal envelope | ticket `docs/tickets/phase-3/MAMBO-3-46-gate-d-machine-half.md` §0.10 |

## Checked properties → Rust behavior

| Property | What it proves about the Rust machine |
| --- | --- |
| `PendingOnlyFromWellFormedPass`, `RejectedRunsYieldNoOutcome` | no corrupted/noncanonical Gate-D outcome ever reaches the parked `awaiting-ratification` state (`Pending` terminal): a refused decode aborts the run with no outcome, and `Pending` exists only behind `⟨pass⟩` or `⟨fail, pass⟩` |
| `SingleRetry` | at most one durable retry (MAMBO-3-46 §0.11): never more than two Tickets records, and the retry flag is exactly "a Gate-D failure was replayed" |
| `EscalationRequiresCompletedRetry` | the §0.10 round-9 ruling: a `gate-d-machine` escalation exists only behind two adjacent Gate-D failures |
| `MachineTerminalTable` | the machine-side §0.10 table: every reachable terminal pairs its Tickets history with exactly its specified outcome (AC2's mutation target) |
| `TopologyTableChecked` | the independent validator (`validate_gate_d_topology` et al.) accepts exactly the declarative §0.10 table on every reachable terminal — every allowed history reaches its specified terminal accepted, every disallowed history is unreachable or refused |
| `Termination` (liveness, weak fairness) | every run reaches a terminal state: a finished envelope (accepted or fail-closed refused) or the fail-closed rejection of a malformed encoding |
| `RoundElevenPathUnreachable` (expected-violation, `GateD_round11.cfg`) | AC3: the round-11 near-miss path `fail → retry-pass → Pending` is reachable AND accepted — neither the machine nor the terminal topology over-rejects it |

## Deliberate abstractions (not modeled)

- **Data payloads.** Artifact digests, violation strings, spend accounting,
  risk tiers, skills/provenance, and the schema validation
  (`evidence::validate_declared`) are abstracted away; the model keeps only
  what the Gate-D state machine and its terminal validator branch on.
- **Member-level corruption folds into `"fail"`.** A corrupt/missing/
  unreadable member or a tampered tree detected by `validate_gate_d`
  (`decomposition.rs:301`) produces canonical findings and therefore a
  well-formed FAILURE encoding via `transform_tickets_response`
  (`:517`) — modeled as `ApplyTicketsFail`. The model's "malformed" class
  is strictly the *encoding-level* corruption `decode_gate_d_outcome`
  refuses.
- **Critique contract errors.** `apply`'s `Err` branches for a HOLD that
  does not route to Revise and for a missing/zero `max_loops` are input-
  contract rejections equivalent in effect to the modeled `"rejected"`
  sink; they are omitted to keep the Tickets decode rejections (the
  ticket's scope) the only modeled refusals.
- **Version pinning and `finish()` preconditions.** The
  workflow/policy-version equality check (`:1657-1663`) and the classified-risk/
  non-terminal guards in `finish()` are trivially satisfied along machine-
  produced runs and are not modeled.
- **Journal replay.** Restate replay re-applies recorded responses through
  the same `apply_response` in the same order (MAMBO-3-46 §0.11), so the
  replayed machine is the same transition system; the model's single
  response sequence covers both fresh execution and replay.
