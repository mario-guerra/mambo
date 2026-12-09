# SALSA-3-26 exit note — merge-policy engine

**Ticket:** SALSA-3-26 — Merge-policy engine: evidence-gated autonomous
merge. Surfaces touched: new `crates/merge/**`, new
`config/merge-bars.v1.toml`, additive primitives in `crates/gh`,
`mambo merge` in `crates/mambo-cli`, an additive alerter check, the
operator runbook in `docs/operations/`, and this report.

ADR-0011 is the spec basis. No locked path was edited.

## What landed

### The bar file — `config/merge-bars.v1.toml`

The only place autonomy is granted. `version = "merge-bars.v1"`,
`target_branch = "main"`, one cell per (workflow type × risk tier), each
naming an `autonomy` grant and a list of predicates from a **closed**
vocabulary documented in the file header. The loader is fail-closed: a
wrong version, an unknown workflow, an unknown tier, an unknown
predicate, or malformed TOML refuses the whole file and grants nothing.
**A cell the file does not name merges nothing** — absence is never
permission.

Shipped posture (ADR-0011 §8): T0/T1/T2 `sampled`, T3 `mandatory`, and
**no cell grants `auto`**. Eight `[[services]]` prefix→name entries
drive redeploy obligations.

### The engine — `crates/merge`

Eight modules, split so the decision is pure and the durable world is
touched in exactly one place.

- **`evaluator.rs`** — the pure `evaluate()`. Takes `MergeInputs`,
  returns a `MergeVerdict` carrying the decision, the effective
  autonomy, every unmet predicate by name, and a `sha256:` digest over
  every decided field. No I/O, no clock, no randomness.
- **`bars.rs`** — `WorkflowType`, `Autonomy` (`Mandatory < Sampled <
  Auto`), `Bar`, `MergeBars`, the fail-closed loader.
- **`predicates.rs`** — the closed `Predicate` enum (10 variants) and
  `EvidenceFacts`. Every predicate is a measured fact; none is a
  judgement.
- **`tier.rs`** — recomputes the tier from the **actual** result-tree
  paths via `intake::classify_landed_request_with_root`. Effective tier
  is the *higher* of declared and actual, so an under-declaring
  envelope cannot buy autonomy. An empty path set fails closed to T3.
- **`ratchet.rs`** — the trailing-window track record, derived from the
  chain on every evaluation. No mutable autonomy table exists to drift
  or be forged.
- **`sampling.rs`** — the human-sampling floor.
- **`revert.rs`** — revert automation plus `self_check()`.
- **`record.rs`** — evidence record construction and chain scanning.
- **`engine.rs`** — the only place the pure evaluator meets Postgres,
  git, and the publication ledger.

### Autonomy is a ceiling, never a floor

The bar's grant is an operator-authored **ceiling**. Every gate in
`evaluate()` can only lower it, via `Autonomy::min`:

1. the n=1 honesty bound — T3 pinned to `Mandatory`, T2 capped at
   `Sampled`, in code, regardless of the bar;
2. revert readiness — if revert is not proven working *right now*,
   every grant is withdrawn;
3. automatic demotion from the trailing window;
4. earned `auto` — a bar granting `auto` still yields `auto` only when
   the track record independently justifies it.

Any unmet predicate parks the merge regardless of all four.

### The sampling floor is mechanical, not random

The engine samples iff `prior_sampled * 100 < (prior_total + 1) * 10`.
This holds the ≥10 % share at **every prefix** of history rather than
in expectation — a random sampler can legally skip the first forty
merges, and this one cannot. A test drives 500 merges through one cell
and asserts the invariant at every step, plus a per-cell test proving
the floor does not launder across cells.

### Revert honesty

`revert::self_check()` builds a throwaway git repository, performs a
real merge with the same primitive a real merge uses, reverts it with
the same primitive a real revert uses, and verifies the tree came back.
It runs as a predicate input, so "we have revert automation" is an
observation rather than an assertion. The real revert path additionally
refuses unless the merge is still the branch head, verifies the
reverted tree is byte-identical to the mainline parent's tree before
pushing anything, and preserves history rather than rewriting it.

### Digest-bound release of parked merges

`approve_and_merge` re-evaluates and **refuses if the recomputed digest
differs from the approved one**. A human approval binds to a verdict,
not to a request, so a stale read cannot be laundered into a merge. The
release also refuses on a broken chain, on an approver lacking the
`approve` action in `config/identity.v1.toml`, and on base drift. The
grant is reserved and consumed *before* the repository is touched, so a
crash mid-merge cannot leave a reusable grant behind.

### Composition, not duplication

The engine consumes published results and never republishes:
`gh::publish` keeps terminal-envelope selection and admission scanning;
`gh::program_publication` keeps the ledger; `evidence` keeps the chain;
`approvals` keeps the digest-bound state machine; `intake` keeps tier
classification; `identity` keeps the action vocabulary. The only
additions to `gh` are four small git primitives in `gitwork.rs`
(`merge_commit`, `revert_merge_commit`, `tree_of`, `changed_paths`) and
making `terminal_execute_envelope` public.

One real bug was found by this composition and fixed:
`merge::record::terminal_execute_envelope` must **exclude merge-bearing
records** before delegating to `gh`, because merge records are
themselves execute envelopes and would otherwise become the "terminal"
record the moment the first verdict was appended — the engine would
have re-evaluated against its own narration instead of the work. Caught
by the digest-bound-release integration test.

### Publication fetched by branch, not by SHA

`target_facts` fetches `refs/heads/mambo/<request-id>` and refuses if
its head is not the ledger's recorded `head_sha`. This removes a
dependency on `uploadpack.allowAnySHA1InWant` *and* adds a real safety
property: a publication branch that moved after the ledger recorded it
cannot be merged.

### Operator surface and tripwire

`mambo merge <id> [--dry-run] [--json]`, plus `approve`, `review`,
`revert`, `status`. The alerter gained an additive `merge` check raising
`MERGE_REVERTED` and `MERGE_VERDICT_INCONSISTENT`; it reads only
merge-bearing records via a bounded SQL predicate, so its cost tracks
merges rather than chain length. No existing check changed.

The `mambo publish` output line claiming "MAMBO never merges" is now
false and was updated to point at `mambo merge`.

## Acceptance criteria

| AC | Status | Evidence |
| --- | --- | --- |
| 1 — deterministic verdict, chain-recorded before git ops | met | `policy.rs::the_same_evidence_fixture_always_produces_the_same_verdict`, `::a_verdict_digest_changes_when_any_decided_field_changes`; `merge_postgres.rs::the_verdict_is_recorded_before_the_merge_commit_exists` asserts the verdict record's seq precedes the merge and that the branch head was unchanged at verdict time |
| 2 — versioned operator bar drives the evaluator | met | `config/merge-bars.v1.toml`; `policy.rs::changing_only_the_bar_file_changes_the_verdict` (same fixture, two bars, two decisions, no code change), `::an_unparseable_bar_file_grants_nothing`, `::a_cell_the_bar_file_does_not_name_merges_nothing` |
| 3 — tier recomputed from actual paths; locked glob ⇒ T3 | met | `policy.rs::a_result_touching_a_locked_glob_is_tier_three_whatever_the_envelope_said`, `::tier_three_parks_even_with_flawless_evidence_and_a_permissive_bar`, `::an_empty_change_set_fails_closed_to_tier_three` |
| 4 — revert automation, clean chain + tree after | met | `merge_postgres.rs::a_merged_result_reverts_cleanly_and_the_chain_stays_verified` — merges a published fixture branch, reverts through the shipped automation, asserts restored tree, branch head, file absence, merge still reachable, `ChainVerification::Clean`, and that the revert demoted the cell |
| 5 — parked verdict names unmet predicates, digest-bound release | met | `merge_postgres.rs::a_parked_merge_names_its_reason_and_releases_only_on_the_bound_digest` (wrong digest refuses, bound digest releases, grant consumed before git); `policy.rs::every_unmet_predicate_is_named_on_the_verdict` |
| 6 — ≥10 % sampling floor, queue entries chain-recorded | met | `policy.rs::at_least_a_tenth_of_merged_results_are_queued_for_review` (500-merge population, invariant at every prefix), `::the_floor_applies_per_cell_and_not_across_cells`; `merge_postgres.rs::sampled_merges_queue_for_review_and_a_rejection_demotes` |
| 7 — live acceptance (operator-owned) | **not executed — operator-owned** | Procedure documented in `docs/operations/merge-policy-runbook.md` §10. It requires an operator bar edit granting `auto`, which the engine must never perform for itself; the shipped bars deliberately grant `auto` nowhere |
| 8 — DoD green, exit note | met | See below; this document |

## DoD

Run from `crates/`:

- `cargo fmt --check` — clean.
- `cargo clippy --workspace --all-targets -- -D warnings` — clean.
- `cargo test --workspace` — green apart from the known pre-existing
  `live_restate::crash_resume`.
- `crates/merge`: 52 unit + 13 pure policy + 7 Postgres-gated tests,
  all passing.
- AJV suite from `contracts/tests` — unaffected; no schema changed.

## Flagged decisions

1. **Merge is authorized through the existing `identity` action
   vocabulary** (`approve`, `open-pr`) rather than widening the closed
   action set. `crates/identity` has tests pinning that vocabulary, and
   widening it is a policy act, not an engine feature.
2. **`merge::bars::WorkflowType` is a local closed enum** rather than an
   extension of `policy::WorkflowType`. The merge axis is not the
   planning axis and conflating them would couple two policies that
   should move independently.
3. **The bar file lives at `config/merge-bars.v1.toml`**
   (operator-ratified). The ticket anticipated `docs/policies/`, which
   is a locked path; `config/` is the house precedent
   (`config/verification-profiles.v1.toml`, `config/plane-a.toml`).
4. **AC7 is operator-owned and was not executed.** Performing it would
   require the engine's own lane to edit the bar to grant itself `auto`.
   The procedure is documented instead.
5. **The alerter gained a `merge` dependency** (transitively `gh` and
   `intake`). Compile weight only; the alternative was duplicating
   measure parsing, which would let the tripwire and the engine disagree
   about what a merge record says.
6. **`record::undigested_verdict_seqs` replaced a drafted "digest
   recompute" tamper check.** In-chain tampering is already covered by
   the evidence record hash, which covers every byte; a second
   recompute would have been security theatre. The check now flags the
   thing the chain hash *cannot* see — a verdict record that bound no
   well-formed digest at all.

## Honest limits

- No cell merges unattended today, by design. Autonomy exists as a
  mechanism, not as a current posture.
- The trailing window is 30 merges with a 14-day soak. At n=1 the
  factory has nowhere near that history, so every cell currently reads
  as "not yet justified" — which is the correct answer, not a gap.
- The `github` publication target's App-based merge path is explicitly
  out of scope; only the `local` target merges live.
- Sampled reviews are single-operator. Multi-operator review routing is
  out of scope.
