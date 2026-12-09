-------------------------------- MODULE GateD --------------------------------
(*****************************************************************************)
(* MAMBO-3-54: TLA+ specification of the Gate-D decomposition machine        *)
(* implemented in crates/orchestration/src/decomposition.rs (MAMBO-3-46).    *)
(*                                                                           *)
(* The model abstracts the machine half exactly as landed:                   *)
(*   - stage-response application (DecompositionMachine::apply /             *)
(*     apply_response), replayed in journal order;                           *)
(*   - Gate-D outcome decoding of a completed Tickets response               *)
(*     (decode_gate_d_outcome): a well-formed pass, a well-formed failure    *)
(*     with canonical (sorted, deduplicated) defects, or a malformed /       *)
(*     corrupt / noncanonical / contradictory encoding that the machine      *)
(*     REFUSES (apply returns Err before any record is appended);            *)
(*   - the single-retry rule (gate_d_retry_requested, MAMBO-3-46 S0.11):     *)
(*     retry state is a pure function of the replayed response history;      *)
(*   - terminal states per the MAMBO-3-46 S0.10 topology ruling as           *)
(*     superseded by MAMBO-3-65 S2.1 (a Gate-D failure followed by a         *)
(*     self-lint-exhausted or failed retry now records its terminal          *)
(*     durably), re-checked independently by                                 *)
(*     validate_terminal_decomposition_envelope /                            *)
(*     validate_gate_d_topology when finish() assembles the envelope.        *)
(*                                                                           *)
(* specs/tla/REFINEMENT.md maps every action and operator below to the Rust  *)
(* symbol it abstracts, with file and line references.                       *)
(*****************************************************************************)
EXTENDS Naturals, Sequences, FiniteSets

CONSTANT MaxCritiqueLoops \* critique stage contract max_loops (positive)

ASSUME MaxCritiqueLoopsIsPositive == MaxCritiqueLoops \in Nat \ {0}

(*****************************************************************************)
(* Stage record abstraction. Every applied response appends one record       *)
(* (DecompositionMachine::apply pushes result.record; the Failed branch of   *)
(* apply_response pushes failure.record). `cls` classifies the record the    *)
(* way the terminal validator's tickets_gate_d_state later reads it:         *)
(*   "ok"        completed non-tickets stage                                 *)
(*   "go"/"hold" completed critique verdict                                  *)
(*   "pass"      transformed Tickets record, Gate-D pass (empty defects,     *)
(*               validated tree-index digest recorded first)                 *)
(*   "fail"      transformed Tickets record, Gate-D failure (canonical       *)
(*               defects, exact [tree, violations] artifact pair)            *)
(*   "exhausted" self-lint-exhausted Tickets record (empty artifacts)        *)
(*   "failed"    failed-stage record (decomposition_failed_stage; empty      *)
(*               artifacts)                                                  *)
(*****************************************************************************)
Names   == {"seed", "snapshot", "architect", "critique", "revise", "tickets"}
Classes == {"ok", "go", "hold", "pass", "fail", "exhausted", "failed"}
Rec(n, c) == [name |-> n, cls |-> c]

(* Phases mirror the Rust `Phase` enum; "rejected" and "done" are model      *)
(* extensions: "rejected" = apply/apply_response returned Err (the run       *)
(* aborts, no envelope); "done" = finish() ran, `accepted` records whether   *)
(* validate_terminal_decomposition_envelope accepted the envelope.           *)
Phases == {"seed", "snapshot", "architecture", "critique", "revise",
           "decomposition", "terminal", "rejected", "done"}

(* EvidenceOutcome abstraction: workflow.rs pending()/escalated() plus the   *)
(* Abandoned outcome apply_response's Failed branch writes.                  *)
NoOutcome    == [status |-> "none",      gate |-> "none"]
Pending      == [status |-> "pending",   gate |-> "none"]
Abandoned    == [status |-> "abandoned", gate |-> "none"]
Escalated(g) == [status |-> "escalated", gate |-> g]
Outcomes == {NoOutcome, Pending, Abandoned,
             Escalated("critique"), Escalated("decomposition-lint"),
             Escalated("gate-d-machine")}

VARIABLES
  phase,               \* DecompositionMachine.phase (+ model sinks)
  stages,              \* DecompositionMachine.stages (evidence records)
  outcome,             \* DecompositionMachine.outcome
  critiqueHolds,       \* DecompositionMachine.critique_holds
  gateDRetryRequested, \* DecompositionMachine.gate_d_retry_requested
  accepted             \* finish(): terminal-envelope validation verdict

vars == <<phase, stages, outcome, critiqueHolds, gateDRetryRequested, accepted>>

(* next_stage(): the stage the current phase requests.                       *)
StageOf(p) == CASE p = "seed"          -> "seed"
                [] p = "snapshot"      -> "snapshot"
                [] p = "architecture"  -> "architect"
                [] p = "critique"      -> "critique"
                [] p = "revise"        -> "revise"
                [] p = "decomposition" -> "tickets"

Min(S) == CHOOSE i \in S : \A j \in S : i <= j
Max(S) == CHOOSE i \in S : \A j \in S : i >= j

(* The subsequence of Tickets record classes, in replay order.               *)
TicketsClasses(ss) ==
  LET ts == SelectSeq(ss, LAMBDA r : r.name = "tickets")
  IN [i \in 1..Len(ts) |-> ts[i].cls]

-------------------------------------------------------------------------------
(* Terminal-envelope validator model: validate_terminal_decomposition_       *)
(* envelope + validate_gate_d_topology + tickets_gate_d_state, decomposed    *)
(* exactly as the Rust code is.                                              *)

TicketsIdx(ss) == {i \in 1..Len(ss) : ss[i].name = "tickets"}

(* tickets_gate_d_state: empty-artifact records ("exhausted", "failed")      *)
(* carry no Gate-D state (None); "pass" decodes Some(true), "fail"           *)
(* Some(false).                                                              *)
GateDState(r) == CASE r.cls = "pass" -> "pass"
                   [] r.cls = "fail" -> "fail"
                   [] OTHER          -> "none"

(* "the *first* tickets stage must immediately follow critique GO".          *)
FirstTicketsRuleOK(ss) ==
  LET ti == TicketsIdx(ss)
  IN \/ ti = {}
     \/ LET f == Min(ti) IN f > 1 /\ ss[f - 1] = Rec("critique", "go")

(* "revise must be followed by critique".                                    *)
ReviseRuleOK(ss) ==
  \A i \in 1..Len(ss) :
    ss[i].name = "revise" => (i < Len(ss) /\ ss[i + 1].name = "critique")

(* The two terminals a no-Gate-D retry record may be packaged with          *)
(* (MAMBO-3-65 S2.1, no_gate_d_retry_terminal): an exhausted retry          *)
(* escalates at "decomposition-lint", a failed one abandons. The two record *)
(* shapes both persist as empty artifacts, so the validator — like this     *)
(* model — discriminates them by the recorded outcome, not the record.      *)
NoGateDRetryTerminal(oc) ==
  \/ oc = Abandoned
  \/ oc = Escalated("decomposition-lint")

(* validate_gate_d_topology, operationally (match arms in Rust order).       *)
GateDTopologyOK(ss, oc) ==
  LET ti   == TicketsIdx(ss)
      gd   == {i \in ti : GateDState(ss[i]) # "none"}
      noGd == ti \ gd
  IN IF noGd # {}
     \* a no-Gate-D record is the run's only tickets record, or the one
     \* authorized retry immediately following a Gate-D failure
     THEN \/ Cardinality(ti) = 1
          \/ /\ Cardinality(ti) = 2
             /\ Cardinality(gd) = 1
             /\ LET f == Min(gd)
                    s == Min(noGd)
                IN /\ s = f + 1
                   /\ GateDState(ss[f]) = "fail"
                   /\ NoGateDRetryTerminal(oc)
     ELSE CASE Cardinality(gd) = 0 -> TRUE
            [] Cardinality(gd) = 1 ->
                 GateDState(ss[Min(gd)]) = "pass" /\ oc.status = "pending"
            [] Cardinality(gd) = 2 ->
                 LET f == Min(gd)
                     s == Max(gd)
                 IN /\ s = f + 1 \* retry immediately follows its failure
                    /\ GateDState(ss[f]) = "fail"
                    /\ IF GateDState(ss[s]) = "pass"
                       THEN oc.status = "pending"
                       ELSE oc = Escalated("gate-d-machine")
            [] OTHER -> FALSE \* at most one durable retry

ValidatorAccepts(ss, oc) ==
  /\ FirstTicketsRuleOK(ss)
  /\ ReviseRuleOK(ss)
  /\ GateDTopologyOK(ss, oc)

-------------------------------------------------------------------------------
(* The MAMBO-3-46 S0.10 topology table as superseded by MAMBO-3-65 S2.1     *)
(* (the two mixed-history rows), encoded DECLARATIVELY over the             *)
(* Tickets class history — deliberately independent of the operational       *)
(* GateDTopologyOK above, so TopologyTableChecked cross-checks the two       *)
(* encodings against each other over every reachable terminal state.         *)
(* Mutating any row below (AC2) makes TLC report a violation.                *)
GateDTableRow(th, oc) ==
  \/ th = << >>                                                  \* no tickets record
  \/ (th = <<"pass">>         /\ oc.status = "pending")          \* pass -> Pending
  \/ (th = <<"fail", "pass">> /\ oc.status = "pending")          \* round-11 row: fail -> retry-pass -> Pending
  \/ (th = <<"fail", "fail">> /\ oc = Escalated("gate-d-machine")) \* fail -> retry-fail -> Escalated
  \/ th = <<"exhausted">>                                        \* lone self-lint exhaustion
  \/ th = <<"failed">>                                           \* lone failed tickets stage (abandoned run)
  \* MAMBO-3-65 S2.1: the two mixed histories, each with the terminal the
  \* machine already computes for it, now durably recorded.
  \/ (th = <<"fail", "exhausted">> /\ oc = Escalated("decomposition-lint"))
  \/ (th = <<"fail", "failed">>    /\ oc = Abandoned)

DeclarativeAccepts(ss, oc) ==
  /\ FirstTicketsRuleOK(ss)
  /\ ReviseRuleOK(ss)
  /\ GateDTableRow(TicketsClasses(ss), oc)

-------------------------------------------------------------------------------
(* Machine actions (DecompositionMachine::apply_response / apply).           *)

Init ==
  /\ phase = "seed"
  /\ stages = << >>
  /\ outcome = NoOutcome
  /\ critiqueHolds = 0
  /\ gateDRetryRequested = FALSE
  /\ accepted = FALSE

(* apply_response, Failed branch: record the failed stage, outcome           *)
(* Abandoned, phase Terminal.                                                *)
ApplyStageFailed ==
  /\ phase \in {"seed", "snapshot", "architecture", "critique", "revise",
                "decomposition"}
  /\ stages' = Append(stages, Rec(StageOf(phase), "failed"))
  /\ outcome' = Abandoned
  /\ phase' = "terminal"
  /\ UNCHANGED <<critiqueHolds, gateDRetryRequested, accepted>>

(* apply: IntakeClassify -> Snapshot.                                        *)
ApplySeed ==
  /\ phase = "seed"
  /\ stages' = Append(stages, Rec("seed", "ok"))
  /\ phase' = "snapshot"
  /\ UNCHANGED <<outcome, critiqueHolds, gateDRetryRequested, accepted>>

(* apply: ContextSnapshot -> Architecture.                                   *)
ApplySnapshot ==
  /\ phase = "snapshot"
  /\ stages' = Append(stages, Rec("snapshot", "ok"))
  /\ phase' = "architecture"
  /\ UNCHANGED <<outcome, critiqueHolds, gateDRetryRequested, accepted>>

(* apply: Architect -> Critique.                                             *)
ApplyArchitect ==
  /\ phase = "architecture"
  /\ stages' = Append(stages, Rec("architect", "ok"))
  /\ phase' = "critique"
  /\ UNCHANGED <<outcome, critiqueHolds, gateDRetryRequested, accepted>>

(* apply: Critique GO -> Decomposition.                                      *)
ApplyCritiqueGo ==
  /\ phase = "critique"
  /\ stages' = Append(stages, Rec("critique", "go"))
  /\ phase' = "decomposition"
  /\ UNCHANGED <<outcome, critiqueHolds, gateDRetryRequested, accepted>>

(* apply: Critique HOLD -> Revise, or Escalated("critique") once holds       *)
(* reach the contract's max_loops.                                           *)
ApplyCritiqueHold ==
  /\ phase = "critique"
  /\ stages' = Append(stages, Rec("critique", "hold"))
  /\ critiqueHolds' = critiqueHolds + 1
  /\ IF critiqueHolds + 1 >= MaxCritiqueLoops
     THEN phase' = "terminal" /\ outcome' = Escalated("critique")
     ELSE phase' = "revise" /\ outcome' = outcome
  /\ UNCHANGED <<gateDRetryRequested, accepted>>

(* apply: Revise -> Critique.                                                *)
ApplyRevise ==
  /\ phase = "revise"
  /\ stages' = Append(stages, Rec("revise", "ok"))
  /\ phase' = "critique"
  /\ UNCHANGED <<outcome, critiqueHolds, gateDRetryRequested, accepted>>

(* apply, Tickets with self_lint_exhaustion: Escalated at                    *)
(* "decomposition-lint", terminal. Not gated on the retry flag — a retry     *)
(* that self-lint-exhausts also takes this arm.                              *)
ApplyTicketsExhausted ==
  /\ phase = "decomposition"
  /\ stages' = Append(stages, Rec("tickets", "exhausted"))
  /\ outcome' = Escalated("decomposition-lint")
  /\ phase' = "terminal"
  /\ UNCHANGED <<critiqueHolds, gateDRetryRequested, accepted>>

(* apply, Tickets, decode_gate_d_outcome = Pass: outcome Pending, terminal   *)
(* (the run parks at awaiting-ratification).                                 *)
ApplyTicketsPass ==
  /\ phase = "decomposition"
  /\ stages' = Append(stages, Rec("tickets", "pass"))
  /\ outcome' = Pending
  /\ phase' = "terminal"
  /\ UNCHANGED <<critiqueHolds, gateDRetryRequested, accepted>>

(* apply, Tickets, decode_gate_d_outcome = Failure: first failure requests   *)
(* the one durable retry (phase stays Decomposition); a failure after the    *)
(* retry escalates at "gate-d-machine".                                      *)
ApplyTicketsFail ==
  /\ phase = "decomposition"
  /\ stages' = Append(stages, Rec("tickets", "fail"))
  /\ IF gateDRetryRequested
     THEN /\ outcome' = Escalated("gate-d-machine")
          /\ phase' = "terminal"
          /\ UNCHANGED gateDRetryRequested
     ELSE /\ gateDRetryRequested' = TRUE
          /\ phase' = "decomposition"
          /\ outcome' = outcome
  /\ UNCHANGED <<critiqueHolds, accepted>>

(* apply, Tickets, decode_gate_d_outcome = Err: a corrupt, noncanonical,     *)
(* untransformed, or contradictory Gate-D encoding is REFUSED — apply        *)
(* errors before result.record is pushed, so no record is appended, no       *)
(* outcome is produced, and the run aborts (no envelope).                    *)
ApplyTicketsMalformed ==
  /\ phase = "decomposition"
  /\ phase' = "rejected"
  /\ UNCHANGED <<stages, outcome, critiqueHolds, gateDRetryRequested,
                 accepted>>

(* finish(): assemble the terminal envelope and run the independent          *)
(* terminal validator; a refusal is Err in Rust (fail closed, no envelope).  *)
Finish ==
  /\ phase = "terminal"
  /\ accepted' = ValidatorAccepts(stages, outcome)
  /\ phase' = "done"
  /\ UNCHANGED <<stages, outcome, critiqueHolds, gateDRetryRequested>>

(* Sinks self-loop so every state has a successor (no TLC deadlock).         *)
Done ==
  /\ phase \in {"done", "rejected"}
  /\ UNCHANGED vars

Next ==
  \/ ApplySeed \/ ApplySnapshot \/ ApplyArchitect
  \/ ApplyCritiqueGo \/ ApplyCritiqueHold \/ ApplyRevise
  \/ ApplyTicketsExhausted \/ ApplyTicketsPass \/ ApplyTicketsFail
  \/ ApplyTicketsMalformed
  \/ ApplyStageFailed
  \/ Finish
  \/ Done

Spec == Init /\ [][Next]_vars /\ WF_vars(Next)

-------------------------------------------------------------------------------
(* Safety properties.                                                        *)

TypeOK ==
  /\ phase \in Phases
  /\ outcome \in Outcomes
  /\ critiqueHolds \in 0..MaxCritiqueLoops
  /\ gateDRetryRequested \in BOOLEAN
  /\ accepted \in BOOLEAN
  /\ \A i \in 1..Len(stages) : stages[i] \in [name : Names, cls : Classes]

(* No corrupted or noncanonical Gate-D outcome ever reaches                  *)
(* AwaitingRatification: a Pending outcome (the parked                       *)
(* awaiting-ratification state) exists only behind a well-formed Gate-D      *)
(* pass history, and a refused decode leaves the run with no outcome at      *)
(* all.                                                                      *)
PendingOnlyFromWellFormedPass ==
  outcome.status = "pending" =>
    TicketsClasses(stages) \in {<<"pass">>, <<"fail", "pass">>}

RejectedRunsYieldNoOutcome ==
  phase = "rejected" => (outcome = NoOutcome /\ ~accepted)

(* No more than one retry per failure: at most two Tickets records ever,     *)
(* and the durable retry flag is exactly "a Gate-D failure was applied".     *)
SingleRetry ==
  LET th == TicketsClasses(stages)
  IN /\ Len(th) <= 2
     /\ gateDRetryRequested = (\E i \in 1..Len(th) : th[i] = "fail")

(* S0.10 ruling: a gate-d-machine escalation is valid ONLY behind the        *)
(* completed retry — two adjacent Gate-D failures.                           *)
EscalationRequiresCompletedRetry ==
  outcome = Escalated("gate-d-machine") =>
    TicketsClasses(stages) = <<"fail", "fail">>

(* The machine-side S0.10 terminal table: every terminal the machine         *)
(* produces pairs its Tickets history with exactly the specified outcome.    *)
(* (AC2's mutation demonstration targets a row of this table.)               *)
MachineTerminalTable ==
  phase \in {"terminal", "done"} =>
    LET th == TicketsClasses(stages)
    IN \/ (th = <<"pass">>              /\ outcome = Pending)
       \/ (th = <<"fail", "pass">>      /\ outcome = Pending) \* round-11 row
       \/ (th = <<"fail", "fail">>      /\ outcome = Escalated("gate-d-machine"))
       \/ (th = <<"exhausted">>         /\ outcome = Escalated("decomposition-lint"))
       \/ (th = <<"fail", "exhausted">> /\ outcome = Escalated("decomposition-lint"))
       \/ (th = << >>                   /\ outcome \in {Abandoned, Escalated("critique")})
       \/ (th = <<"failed">>            /\ outcome = Abandoned)
       \/ (th = <<"fail", "failed">>    /\ outcome = Abandoned)

(* The independent terminal validator agrees with the declarative S0.10      *)
(* table on every reachable terminal envelope: whatever finish() accepted    *)
(* is exactly what the table allows, and whatever it refused is exactly      *)
(* what the table disallows (disallowed histories are unreachable or         *)
(* rejected).                                                                *)
TopologyTableChecked ==
  phase = "done" => (accepted = DeclarativeAccepts(stages, outcome))

(* MAMBO-3-65 S2.1: the two mixed histories the machine can reach — a       *)
(* Gate-D failure followed by a self-lint-exhausted retry, and a Gate-D     *)
(* failure followed by a failed (transport-level) retry — are DURABLY       *)
(* RECORDED rather than refused: whenever such a run finishes, the          *)
(* terminal validator accepted its envelope, so the evidence chain carries  *)
(* the terminal the machine computed instead of a no-envelope abort.        *)
MixedHistoryTerminalsDurable ==
  (/\ phase = "done"
   /\ TicketsClasses(stages) \in {<<"fail", "exhausted">>, <<"fail", "failed">>})
     => accepted

-------------------------------------------------------------------------------
(* Liveness: under weak fairness every run reaches a terminal state —        *)
(* either a finished (accepted or refused) envelope or the fail-closed       *)
(* rejection of a malformed Gate-D encoding.                                 *)
Termination == <>(phase \in {"done", "rejected"})

-------------------------------------------------------------------------------
(* AC3 positive model-check (checked by specs/tla/GateD_round11.cfg, which   *)
(* EXPECTS a violation): the round-11 near-miss path                         *)
(* fail -> retry-pass -> Pending is reachable AND accepted by the terminal   *)
(* validator — the topology rules must not over-reject it.                   *)
RoundElevenPathUnreachable ==
  ~(/\ phase = "done"
    /\ accepted
    /\ TicketsClasses(stages) = <<"fail", "pass">>
    /\ outcome = Pending)

===============================================================================
