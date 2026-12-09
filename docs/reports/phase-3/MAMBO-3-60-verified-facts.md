# MAMBO-3-60 — verified facts: differential evaluation of pure-Rust `tla-checker` against TLC

Base commit: `aaa5f1e9e80a27eab4c7741d0d3bd5c07fa0ac57` (`aaa5f1e`, "MAMBO-3-62:
named-invariant convention and lint for PRDs at Gate P" — the pinned base
of branch `lane/t360`). The Rust workspace is untouched by this ticket:
`Cargo.toml`/`Cargo.lock` have no diff (§7 confirms with `git diff
--name-only`), and §8's DoD transcripts are against the delivered tree.

## 1. The candidate

[`tla-checker`](https://crates.io/crates/tla-checker) (crates.io; repo
[fabracht/tla-rs](https://github.com/fabracht/tla-rs); `MIT OR Apache-2.0`)
— a TLA+ model checker written in pure Rust, ships a `tla` CLI via `cargo
install`. At evaluation time: **v0.24.11** (published 2026-10-28), 77
releases since first publish (2026-02-05), 7165 total / 5324 recent
downloads, actively maintained by a single owner (`fabracht`).

Pinned for this evaluation and for the script (parity held — see §6):
`cargo install --locked tla-checker@0.24.11`, installed into a private
`.tmp/tla-checker-0.24.11/` prefix (git-ignored), never a crate dependency
and never on the ambient `PATH` by default — mirrors the MAMBO-3-54 TLC
posture (pinned-jar-by-SHA256) as closely as a `cargo install` target
allows: `--locked` plus an exact version pin, verified by cargo's own
registry-index checksum on every fetch.

TLC baseline (unchanged from MAMBO-3-54, re-run fresh for this ticket):
tla2tools.jar v1.7.4, SHA-256
`936a262061c914694dfd669a543be24573c45d5aa0ff20a8b96b23d01e050e88`, Java
runtime OpenJDK 17.0.17 (Homebrew).

## 2. GateD.cfg — both runners, state counts

TLC (`java -XX:+UseParallelGC -cp tla2tools-1.7.4.jar tlc2.TLC -workers
auto -nowarning -config GateD.cfg GateD.tla`, run from `specs/tla/`):

```text
Progress(12) at 2026-12-08 20:19:23: 116 states generated, 80 distinct states found, 0 states left on queue.
Model checking completed. No error has been found.
116 states generated, 80 distinct states found, 0 states left on queue.
The depth of the complete state graph search is 12.
```

`tla-checker` (`tla GateD.tla --config GateD.cfg --check-liveness --json`,
run from `specs/tla/`):

```text
Checking spec: GateD.tla
  Extends: Naturals, Sequences, FiniteSets
  Variables: phase, stages, outcome, critiqueHolds, gateDRetryRequested, accepted
  Constants: MaxCritiqueLoops
  Invariants: 8
  ...
  Running liveness checking...
{"status": "ok", "stats": {"states_explored": 80, "transitions": 115, "max_depth": 12, "elapsed_secs": 0.005}, "properties_checked": ["Termination"]}
```

**Zero violations from both runners.** State-count reconciliation (AC1):

| Metric | TLC | tla-checker | Reconciled |
| --- | --- | --- | --- |
| Distinct reachable states | 80 | 80 (`states_explored`) | **exact match** |
| Search depth | 12 | 12 (`max_depth`) | **exact match** |
| "States generated" / transitions | 116 | 115 (`transitions`) | TLC's 116 = 1 initial state + 115 explored transitions; tla-checker reports the 115 transitions directly. Same arithmetic quantity under different labels — no unexplained gap. |
| Liveness property | `Termination` holds (temporal check, complete state space) | `Termination` holds (`properties_checked: ["Termination"]`) | **exact match** — `--check-liveness` is in fact redundant here: `tla-checker` auto-runs liveness whenever the loaded `.cfg` declares a `PROPERTY` line (confirmed by re-running with the flag omitted: identical output) |
| Invariants evaluated | 8 named (`TypeOK` … `MixedHistoryTerminalsDurable`) | 8 detected, same 8 names (`--list-invariants`: `TypeOK, PendingOnlyFromWellFormedPass, RejectedRunsYieldNoOutcome, SingleRetry, EscalationRequiresCompletedRetry, MachineTerminalTable, TopologyTableChecked, MixedHistoryTerminalsDurable`) | **exact match** |

## 3. GateD_round11.cfg — both runners, witness trace

TLC (same invocation, `-config GateD_round11.cfg`; trace elided to the
action sequence, full trace already on record in
`docs/reports/phase-3/MAMBO-3-54-verified-facts.md` §4):

```text
Error: Invariant RoundElevenPathUnreachable is violated.
State 1: <Initial predicate> ... phase="seed"
State 2: <ApplySeed>          ... phase="snapshot"
State 3: <ApplySnapshot>      ... phase="architecture"
State 4: <ApplyArchitect>     ... phase="critique"
State 5: <ApplyCritiqueGo>    ... phase="decomposition", stages=[...,{critique,go}]
State 6: <ApplyTicketsFail>   ... phase="decomposition", gateDRetryRequested=TRUE, stages=[...,{tickets,fail}]
State 7: <ApplyTicketsPass>   ... phase="terminal", outcome.status="pending", stages=[...,{tickets,pass}]
State 8: <Finish>             ... phase="done", accepted=TRUE, outcome.status="pending"
```

`tla-checker` (`tla GateD.tla --config GateD_round11.cfg --json`; full
JSON trace, reformatted for readability):

```json
{"status": "invariant_violation", "invariant_name": "RoundElevenPathUnreachable",
 "trace": [
   {"action": null,               "state": {"phase": "seed"}},
   {"action": "ApplySeed",        "state": {"phase": "snapshot",     "stages": [seed/ok]}},
   {"action": "ApplySnapshot",    "state": {"phase": "architecture", "stages": [seed/ok, snapshot/ok]}},
   {"action": "ApplyArchitect",   "state": {"phase": "critique",     "stages": [...,architect/ok]}},
   {"action": "ApplyCritiqueGo",  "state": {"phase": "decomposition","stages": [...,critique/go]}},
   {"action": "ApplyTicketsFail", "state": {"phase": "decomposition","gateDRetryRequested": true, "stages": [...,tickets/fail]}},
   {"action": "ApplyTicketsPass", "state": {"phase": "terminal", "outcome": {"status": "pending"}, "stages": [...,tickets/pass]}},
   {"action": "Finish",           "state": {"phase": "done", "accepted": true, "outcome": {"status": "pending"}}}
 ]}
```

**Witness traces are equivalent**: identical 7-action sequence
(`ApplySeed → ApplySnapshot → ApplyArchitect → ApplyCritiqueGo →
ApplyTicketsFail → ApplyTicketsPass → Finish`), identical Tickets-class
history `⟨fail, pass⟩`, identical terminal state (`phase=done`,
`accepted=TRUE`, `outcome.status=pending`). This is the exact round-11
near-miss path the ticket requires both runners to find reachable.

Exit codes: both nonzero on this expected-violation run (TLC: 12;
tla-checker: 1) — `scripts/tla-check.sh` inverts either into success, per
MAMBO-3-54's documented semantics.

State-count note (not an AC1 reconciliation target — AC1 only requires
reconciliation on the zero-violation `GateD.cfg` run): the two runners
report different intermediate "states explored before the violation was
found" (TLC: 63–113 states generated across repeated runs, depending on
the `-workers auto` parallel-search race; tla-checker: 35 states
explored, depth 8). Both stop the search as soon as the counterexample is
found; neither continues to the full 80-state space on a violating run.
The *witness itself*, not the exploration-order byproduct, is the thing
the ticket requires equivalence on, and it matches exactly.

## 4. Feature coverage

| Feature | TLC | tla-checker | Verdict |
| --- | --- | --- | --- |
| Safety invariants (named, `.cfg`-driven) | `INVARIANT Name` lines | `INVARIANT Name` lines, identical `.cfg` syntax; `--list-invariants` additionally shows every invariant-shaped definition detected in the spec, including unwired ones (useful completeness check) | parity, tla-checker slightly ahead |
| Liveness under weak fairness (`Termination`) | `PROPERTY Termination` in `.cfg`, full temporal-logic engine | `PROPERTY Termination` in `.cfg` is auto-checked (confirmed with and without `--check-liveness`, identical result); `--liveness-engine tableau\|legacy` selectable | **parity** on this spec |
| Constant overrides | `CONSTANT Name = Value` in `.cfg` | `CONSTANT Name = Value` in `.cfg` (same state count as TLC: 80 for `MaxCritiqueLoops=3`) **and** a CLI `--constant NAME=VALUE` override, verified to scale the state space correctly (`MaxCritiqueLoops=1` → 32 states, `=3` → 80 states, `=5` → 128 states) | tla-checker ahead (CLI override in addition to `.cfg`) |
| Invariant-violation reporting | invariant name + full state-by-state trace, human text | invariant name + full state-by-state trace; also `--json` (machine-parseable), `--trace-json FILE`, `--save-counterexample FILE` (replayable), `--export-dot FILE` | tla-checker strictly ahead |
| Exit codes | 0 clean / nonzero (12) on violation | 0 clean / 1 on violation | parity (both fail-closed; magnitudes differ, immaterial to the script's zero/nonzero check) |
| Spec parsing of `GateD.tla` | full parse (reference implementation) | full parse — all 6 variables, 1 constant, 8 invariants, every action (`ApplySeed` … `Finish`) detected with no errors and no unexpected-construct warnings; `EXTENDS Naturals, Sequences, FiniteSets` resolved correctly | **parity** on this spec |
| Mutation detection (regression guard) | detects the §5 mutation (`Invariant MachineTerminalTable is violated`, exit 12) | detects the same mutation, same invariant name (`MachineTerminalTable`), same witness path, exit 1 (§5) | **parity** |

No blocking gap was found on this spec. The one noteworthy asymmetry:
`tla-checker`'s liveness/fairness checking is observably younger than
TLC's 25-year-old temporal-logic engine (per the ticket's own framing),
but on `GateD.tla`'s single liveness property (`Termination`, plain weak
fairness, no nested temporal operators) it produces the identical
verdict. This spec does not exercise more elaborate liveness idioms
(fairness on compound actions, `<>[]`-style nesting beyond simple
termination), so the evaluation cannot speak to parity there — flagged,
not a finding against this spec's usage.

## 5. Mutation spot-check (AC2) — both runners, reverted byte-identically

Same one-row mutation as MAMBO-3-54 §5 (reintroducing the round-11
over-rejection the round-11 critique caught), applied directly to the
tracked `specs/tla/GateD.tla`:

```diff
364c364
<        \/ (th = <<"fail", "pass">>      /\ outcome = Pending) \* round-11 row
---
>        \/ (th = <<"fail", "pass">>      /\ outcome = Escalated("gate-d-machine")) \* MUTATED round-11 row
```

**tla-checker** (`make tla`, default runner):

```text
== tla-check 1/2 [tla-checker v0.24.11]: GateD.cfg (safety + liveness; expect zero violations) ==
tla-check: FAIL — tla-checker reported an error on GateD.cfg
{"status": "invariant_violation", "invariant_index": 5, "invariant_name": "MachineTerminalTable",
 "trace": [...ending in phase="terminal", outcome.status="pending" behind stages=[...,{tickets,fail},{tickets,pass}]...],
 "stats": {"states_explored": 25, "transitions": 40, "max_depth": 7}}
make: *** [tla] Error 1
```

Exit status 2 from `make` (wraps the script's exit 1).

**TLC** (`TLA_CHECK_RUNNER=tlc ../scripts/tla-check.sh`):

```text
== tla-check 1/2 [TLC v1.7.4]: GateD.cfg (safety + liveness; expect zero violations) ==
Error: Invariant MachineTerminalTable is violated.
... [same 6-state prefix, ending] ...
State 7: <ApplyTicketsPass> phase="terminal", outcome.status="pending", stages=[...,{tickets,fail},{tickets,pass}]
72 states generated, 57 distinct states found, 9 states left on queue.
tla-check: FAIL — TLC reported a violation on GateD.cfg
```

Exit status 1.

**Both runners fail nonzero on the same mutation, with the same invariant
name (`MachineTerminalTable`) and the same witness state (the round-11
history `⟨fail, pass⟩` reaching `outcome.status=pending`, which the
mutated table no longer permits).**

Revert, verified byte-identical:

```text
$ git checkout -- specs/tla/GateD.tla
$ shasum -a 256 specs/tla/GateD.tla
56bab7d1b5efea1d207bac8e3b0f3b54c2467859d3564fbda6f410629277f1f0  specs/tla/GateD.tla
```

(Matches the pre-mutation digest exactly — captured before the mutation
was applied.) `make tla` re-run immediately after: `tla-check: PASS`,
exit 0 (§6 transcript).

## 6. Decision: **parity holds** — `tla-checker` becomes the default runner

Per the ticket's §2.1 branch: `scripts/tla-check.sh` now runs
`tla-checker` by default (pinned
`cargo install --locked tla-checker@0.24.11`, installed to a private
`.tmp/` prefix), and demotes TLC to an explicit cross-check mode
(`TLA_CHECK_RUNNER=tlc`). The pinned-jar SHA-256 logic is kept intact,
byte-for-byte, inside the `tlc` branch — nothing about the MAMBO-3-54 TLC
path changed except that it is no longer the default.

**`make tla` runs green with no Java on PATH** — proven two ways:

1. **By construction**: the `tla-checker` branch of the `case` statement
   in `scripts/tla-check.sh` never calls `ensure_tlc`, `run_tlc`, or `java`
   — `grep -c java scripts/tla-check.sh` inside that branch returns 0.
2. **Empirically**: `java` was shadowed on `PATH` with a stub that prints
   `command not found` and exits 127 (simulating "no Java runtime
   available"); `make tla` (default runner) still completed with
   `tla-check: PASS`, exit 0. With the same shadowed `PATH`,
   `TLA_CHECK_RUNNER=tlc ./scripts/tla-check.sh` failed nonzero (exit 1) —
   confirming the cross-check path genuinely depends on a working `java`
   and isn't silently skipped.

```text
$ export PATH="/tmp/no-java-path:$PATH"   # java stubbed to fail
$ make tla
...
{"status": "ok", ...}
...
tla-check: PASS                            # exit 0, default runner, no real Java used
$ TLA_CHECK_RUNNER=tlc ./scripts/tla-check.sh
== tla-check 1/2 [TLC v1.7.4]: GateD.cfg ...
java: command not found (stubbed for MAMBO-3-60 no-Java proof)
tla-check: FAIL — TLC reported a violation on GateD.cfg
$ echo $?
1                                          # exit nonzero, cross-check path needs real Java
```

`TLA_CHECK_RUNNER=tlc` still runs the (unmodified) TLC path with real
Java present, confirmed green in §2–3 and §8.

## 7. Files changed

```text
$ git diff --stat aaa5f1e..HEAD
 scripts/tla-check.sh    | 239 +++++++++++++++++++++++++++++++++++-------------
 specs/tla/REFINEMENT.md |  10 ++
 docs/reports/phase-3/MAMBO-3-60-verified-facts.md | (new, this report)
```

- `scripts/tla-check.sh` — `TLA_CHECK_RUNNER` switch (default
  `tla-checker`, explicit `tlc`); new `ensure_tla_checker`/
  `run_tla_checker` functions (pinned `cargo install --locked
  tla-checker@0.24.11` into `.tmp/tla-checker-0.24.11/`, overridable via
  `TLA_CHECKER_BIN`); the prior TLC `ensure_tlc`/`run_tlc` logic is
  preserved verbatim (pinned jar, SHA-256 verification, `-workers auto`
  invocation) and only re-gated behind `TLA_CHECK_RUNNER=tlc`.
- `specs/tla/REFINEMENT.md` — run-instructions note (ticket requirement
  #4): points at the new default, the `TLA_CHECK_RUNNER=tlc` cross-check,
  and this report.
- `docs/reports/phase-3/MAMBO-3-60-verified-facts.md` — this report.
- `Cargo.toml` / `Cargo.lock`: **no diff** (confirmed above) —
  `tla-checker` is a host tool only, never a workspace dependency, per
  the ticket's §5.

`crates/Makefile`'s `tla` target is unchanged (still `../scripts/tla-check.sh`,
with no arguments — the runner selection lives entirely inside the script).

## 8. DoD — workspace untouched, proven

From `crates/` at the delivered commit (Postgres env exported per the
lane's standing instructions: `FACTORY_WRITER_DATABASE_URL` against the
shared `postgres-dev` container on `127.0.0.1:15432`):

```text
$ cargo fmt --check
(exit 0, no output)

$ cargo clippy --workspace --all-targets -- -D warnings
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 4m 10s
(exit 0, no warnings)

$ cargo test --workspace
(exit 0 — every test binary reports `test result: ok.`; aggregate
 1484 passed, 0 failed, 201 ignored across the workspace. The ignored
 tests are the pre-existing credentialed/disposable-database and
 live-Restate tiers (including `live_restate::crash_resume`, which
 requires downloading and launching Restate 1.8.1-hotfix.2), untouched by
 this ticket and not required by its DoD.)
```

`make tla` (end-to-end, both configurations):

```text
$ make tla                                  # default: tla-checker, no Java
../scripts/tla-check.sh
== tla-check 1/2 [tla-checker v0.24.11]: GateD.cfg ...
{"status": "ok", "stats": {"states_explored": 80, "transitions": 115, "max_depth": 12, ...}, "properties_checked": ["Termination"]}
== tla-check 2/2 [tla-checker v0.24.11]: GateD_round11.cfg ...
{"status": "invariant_violation", "invariant_name": "RoundElevenPathUnreachable", ...}
tla-check: round-11 witness trace confirmed (fail -> retry-pass -> Pending is reachable and accepted)
tla-check: PASS

$ TLA_CHECK_RUNNER=tlc ../scripts/tla-check.sh   # explicit cross-check
== tla-check 1/2 [TLC v1.7.4]: GateD.cfg ...
116 states generated, 80 distinct states found, 0 states left on queue.
The depth of the complete state graph search is 12.
== tla-check 2/2 [TLC v1.7.4]: GateD_round11.cfg ...
Error: Invariant RoundElevenPathUnreachable is violated.
tla-check: round-11 witness trace confirmed (fail -> retry-pass -> Pending is reachable and accepted)
tla-check: PASS
```

Both exit 0.

## 9. AC-by-AC

| AC | Status | Evidence |
| --- | --- | --- |
| 1. Verified-facts report: both runners' verdicts, state counts, traces for both configs, feature-coverage table | MET | §2 (GateD.cfg state-count reconciliation table), §3 (round-11 witness-trace comparison), §4 (feature-coverage table) |
| 2. On parity: `make tla` green with no Java on PATH using only pinned `tla-checker`; `TLA_CHECK_RUNNER=tlc` still runs TLC; both paths fail nonzero on an injected terminal-table mutation, reverted byte-identically | MET | §6 (no-Java proof, by construction + empirical stub test), §8 (`make tla` and `TLA_CHECK_RUNNER=tlc` both green on the real spec), §5 (both runners fail nonzero on the mutation; `shasum` before/after identical) |
| 3. On no-parity: script byte-identical, report names blocking gaps | N/A | parity held (§6) — this branch was not taken |
| 4. Pinned version recorded (script, parity case); `Cargo.toml`/`Cargo.lock` unchanged | MET | `scripts/tla-check.sh`: `TLA_CHECKER_VERSION="0.24.11"`; §7 confirms no Cargo-file diff |

## 10. Flagged decisions

1. **Differential verdict, summarized**: `tla-checker` v0.24.11 parses
   `GateD.tla` completely and agrees with TLC on every checked property —
   same 80 distinct reachable states at depth 12 on `GateD.cfg` (zero
   violations, `Termination` holds), the same round-11 witness trace on
   `GateD_round11.cfg`, and the same `MachineTerminalTable` violation (same
   invariant name, same witness state) on the injected mutation. It
   diverges only in presentation, not verdict: a `--json` structured-output
   mode, `--constant` CLI overrides in addition to `.cfg` constants,
   `--trace-json`/`--save-counterexample`/`--export-dot` trace tooling TLC
   lacks, and an exit code of 1 (vs. TLC's 12) on violation — all
   immaterial to the script's pass/fail contract.
2. **No blocking gap found on this spec.** The evaluation cannot speak to
   parity on liveness idioms more elaborate than plain weak-fairness
   termination (nested temporal operators, fairness on compound actions),
   since `GateD.tla` doesn't exercise them. If a future spec needs that,
   re-evaluate `tla-checker`'s liveness engine specifically against it.
3. **Per-run nondeterminism in TLC's intermediate state counts on the
   violating `GateD_round11.cfg` run** (63, 72, 75, 83, 93, 113 states
   generated observed across repeated invocations in this evaluation,
   depending on `-workers auto`'s parallel-search race) is pre-existing
   TLC behavior, not introduced by this ticket; it does not affect the
   final witness trace, which is identical every time.
4. **The committed spec was never mutated in place for the throwaway
   isolation checks in §2–§4** (those used disposable `/tmp` copies); only
   the §5 spot-check mutated the tracked `specs/tla/GateD.tla` directly,
   and its revert is `shasum`-verified byte-identical.
