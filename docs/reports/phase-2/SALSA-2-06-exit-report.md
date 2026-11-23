# SALSA-2-06 Exit Report — Identity config + enforcement + checker grants

Builder exit report for ticket
`docs/tickets/phase-2/SALSA-2-06-identity-config-enforcement.md`,
implemented against the on-chain-approved plan (digest
`sha256:cc1983ea0c87e73e07e1f11c0226d32acc1ca1d1a4cc96805929c2b3cbc53f90`)
on a base that includes the merged SALSA-2-08. The ticket adds the static
n=1 identity model: a reviewed config declaring every principal and its
grants, fail-closed enforcement at every approval verb, and an identity
section in `salsa check consistency` that reconstructs each historical
grant's action from evidence chronology (N4a) instead of trusting any
recorded claim.

## 1. What was built

### `config/identity.v1.toml` (N1)
- `version = 1`; principals in the frozen v1 slash form only:
  `operator/mario-guerra` (role `operator`), `service/orchestration`
  (role `service`), `agent/architect`, `agent/critique`, `agent/builder`
  (role `agent`). Roles map to action grants: `operator` →
  `approve`/`revoke`/`resolve-escalation`; `service` →
  `dispatch`/`append-evidence`; `agent` → `append-evidence`. `open-pr` is
  in the action vocabulary and granted to nobody. No model names — the
  file contains principals and roles only. The historical approver string
  `mario-guerra/architect-delegate` is deliberately absent (its prefix is
  not a valid principal kind); v0 records carrying it surface as
  informational observations, never config entries.

### Rust: new `crates/identity` library (N1/N2)
- `IdentityPolicy::from_toml_str`/`load`: fail-closed validation — unknown
  version, non-canonical principal id, kind/id-prefix mismatch, duplicate
  principal or role, role granted but never defined, unknown action name,
  empty declarations are all load errors (each unit-tested). Only the
  workspace-locked `toml` crate is used; zero new external dependencies.
- `Action` enum (`approve`, `revoke`, `resolve-escalation`, `dispatch`,
  `append-evidence`, `open-pr`) — the closed verb vocabulary.
- `require(principal, action)` → `AuthorizationError::Denied{principal,
  action, rule}` with exactly two refusal rules:
  `principal_not_declared` and `action_not_granted`. `is_declared` /
  `is_granted` back the checker's read-only queries.
- `is_principal` owns the frozen v1 principal grammar; a parity corpus
  test pins it to the `evidence` crate's private mirror.

### Rust: `crates/approvals` (N3 — enforcement in the store verbs)
- `reserve(policy, action, request_id, gate, approved_digest, approver)`:
  refuses any action outside {`approve`, `resolve-escalation`} (rule
  `action_not_reservable`), then `policy.require(approver, action)` —
  both before the INSERT. `revoke(policy, approval_id, by)` requires the
  `revoke` grant before the UPDATE. Refusals are structured
  `Error::Denied{principal, action, rule}` and write nothing (row-count
  asserted in the new DB test
  `identity_denied_reserve_and_revoke_write_nothing`).

### Rust: `crates/salsa-cli` (N2/N4/N4a/N5)
- `src/identity_check.rs`: the repository policy loads from exactly
  `<git rev-parse --show-toplevel>/config/identity.v1.toml` — no
  environment fallback, no parent-directory scan; outside a git worktree
  every identity-enforced command fails before touching any store.
- `salsa approve plan`: eligibility → chronology-determined action
  (`approve` from a pending plan, `resolve-escalation` through a valid
  accepted disposition) → `policy.require` → digest located and asserted
  → producer-self-approval refusal (`rule=producer_self_approval`: the
  approver equals the `actor.accountable` of the plan-producing stage
  carrying the gated digest, refused regardless of grants) → only then
  `reserve` (which re-checks the policy; defense in depth) → grant
  evidence append. Refusals print the structured denial and write
  nothing.
- `salsa approve revoke`: policy loaded and `revoke` required before any
  row read or write. `salsa escalation resolve`: `resolve-escalation`
  required as the first statement — a refused resolution stores no CAS
  document and appends no evidence.
- `salsa check consistency` identity section (JSON key `identity`,
  reported on both the clean and degraded paths): every v1/v2 stage
  `actor.accountable` must be declared (performers are never
  identity-validated); every grant entry's approver must be declared and
  must hold the N4a chronology-reconstructed action — a grant immediately
  following a VALID accepted disposition resolution linked to the
  immediately preceding escalated record exercised `resolve-escalation`
  (reusing `validate_disposition_linkage`); a grant from a pending plan
  exercised `approve`; a grant after a bare escalation, a rejected or
  invalid disposition, or as the first record is a chronology failure,
  never softened into an approval. Producer self-approval is detected by
  scanning every stage in the whole history whose artifacts carry the
  approved digest. Approval rows: `approver` validated on all rows;
  `state_changed_by` is a principal ONLY on revoked rows (declared +
  `revoke` grant); on consumed rows it must equal the durable consumer
  key verbatim and is never identity-validated. v0
  `decisions.approvals[]` actors are informational observations only.
  An unloadable policy fails the whole check closed
  (`identity_config_invalid`); undecodable evidence remains a generic
  `invalid_evidence` pre-report error, never an identity finding.
- Disposable-DB test harness now applies the registered
  `artifact-store/migrations/0002_operator_provenance.sql` (SALSA-2-19)
  after 0001, matching production migration order; this also heals the
  two pre-existing escalation-disposition ignored tests that SALSA-2-08's
  exit report §5 documented as failing on disposable databases.

## 2. Acceptance criteria

| AC | Status | Evidence |
| --- | --- | --- |
| 1. `config/identity.v1.toml` exists, validates fail-closed, principals match the frozen v1 pattern | DONE | `crates/identity/src/lib.rs` (11 unit tests: every reject case, the live repo config loads clean, principal-grammar parity corpus) |
| 2. Approve/revoke/resolve-escalation refuse ungranted principals and producer self-approval before any write; refusals write nothing | DONE | `crates/approvals/tests/postgres.rs::identity_denied_reserve_and_revoke_write_nothing` + `crates/salsa-cli` `tests::identity_enforcement_refuses_unlawful_principals_and_writes_nothing` (row/record/CAS counts asserted after every refusal: undeclared approve, ungranted approve, producer self-approval, ungranted + undeclared revoke, ungranted resolution) |
| 3. Checker catches undeclared principal, out-of-grant approval, producer-approved-own-output on manufactured fixtures; v0 informational; N4a reconstruction; undecodable evidence stays generic | DONE | salsa-cli unit tests `identity_report_*` (7 tests: lawful approve + resolve clean, out-of-grant resolve-escalation and approve, first-record / bare-escalation / rejected-disposition chronology failures, undeclared approver and stage actor, producer self-approval, v0 informational-only, row validation incl. consumer-key semantics) + `undecodable_evidence_fails_before_any_identity_report`; manufactured out-of-grant fixture also caught live in the DB walkthrough |
| 4. Gap-ledger row added; exit report committed; no locked file touched; no model-name literal outside `config/` | DONE | `docs/enterprise-gap-ledger.md` row 25; this report; locked-path audit clean (§3); `config/identity.v1.toml` contains no model names at all |
| 5. DoD green from `crates/`; `contracts/tests` npm green and unchanged; zero new external dependencies | DONE | §3; `contracts/` untouched by this diff; `Cargo.lock` gains only the workspace-internal `identity` package (its single dependency `toml` was already locked) |

## 3. Definition-of-done outputs (from `crates/`)

| Check | Result |
| --- | --- |
| `cargo fmt --check` | clean |
| `cargo clippy --workspace --all-targets -- -D warnings` | clean |
| `cargo test --workspace` | 0 failures (303 tests passed across all suites) |
| `cd ../contracts/tests && npm test` | all suites green (v0/v1 invariants, v2 suite 48 passed, lockedfiles mirror, fixture-port); no file under `contracts/` changed |
| Locked-path audit | no path listed in `.lockedfiles` appears in the diff |
| Model-name literals | none in any touched file; `config/identity.v1.toml` declares principals/roles only |
| New external dependencies | none (`crates/identity` depends only on the already-locked `toml`) |

### Executed DB-gated tests (disposable `SALSA_TEST_*` databases)

`cargo test -p approvals --test postgres -- --ignored`:

```text
running 7 tests
test consume_is_an_idempotent_handler_keyed_by_durable_step_identity ... ok
test table_checks_reject_invalid_digests_states_and_inconsistent_rows ... ok
test consume_is_digest_asserting_and_a_mismatch_fails_closed ... ok
test concurrent_revoke_and_consume_race_has_exactly_one_winner ... ok
test writer_role_update_is_scoped_to_the_approvals_table_only ... ok
test identity_denied_reserve_and_revoke_write_nothing ... ok
test revoked_approval_can_never_be_consumed ... ok

test result: ok. 7 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.36s
```

`cargo test -p consistency --test three_way_binding -- --ignored`:

```text
running 1 test
test walkthrough_approve_reject_wrong_digest_consume_replay_stays_green ... ok

test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.26s
```

`cargo test -p orchestration --test consumption -- --ignored`:

```text
running 5 tests
test revoked_approval_never_releases_artifact_bytes ... ok
test corrupted_artifact_fails_closed_before_any_transition ... ok
test wrong_or_absent_digest_fails_closed_before_any_transition ... ok
test consume_replay_and_divergent_replay_follow_the_blessed_semantics ... ok
test narration_failure_after_cas_is_healed_by_replaying_the_durable_step ... ok

test result: ok. 5 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.36s
```

`cargo test -p salsa-cli -- --ignored`:

```text
running 9 tests
test tests::escalation_disposition_reject_and_preexisting_artifact_fail_closed ... ok
test migrate::tests::migration_path_widens_artifact_provenance_after_applied_0001 ... ok
test tests::coverage_walks_the_chain_and_names_unresolvable_references ... ok
test tests::grants_and_revokes_a_digest_bound_plan_approval_end_to_end ... ok
test tests::escalation_disposition_accept_path_end_to_end ... ok
test tests::identity_enforcement_refuses_unlawful_principals_and_writes_nothing ... ok
test tests::consumed_digest_cas_map_distinguishes_verified_missing_and_corrupt ... ok
test migrate::tests::migration_runner_applies_baselines_and_rejects_drift_atomically ... ok
test tests::import_filters_names_is_idempotent_and_detects_corruption ... ok

test result: ok. 9 passed; 0 failed; 0 ignored; 0 measured; 39 filtered out; finished in 1.27s
```

### Live walkthrough (ticket §Validation, in executable form)

`salsa-cli
tests::identity_enforcement_refuses_unlawful_principals_and_writes_nothing`
(ignored, disposable DB; run green above) walks the full enforcement
story against a manufactured policy — tests never depend on the live
repository config or on pre-2-06 historical evidence:

1. A v1 plan whose architect stage names `operator/approve-only` as its
   accountable producer is seeded.
2. Undeclared principal approve → refused
   (`rule=principal_not_declared`); 0 rows, 1 evidence record — nothing
   written.
3. Declared-but-ungranted approve (`agent/architect`) → refused
   (`rule=action_not_granted`); nothing written.
4. The producer itself (holding the `approve` grant) → refused
   (`rule=producer_self_approval`); nothing written.
5. Granted non-producer (`operator/mario`) approves → 1 reserved row +
   grant evidence.
6. Ungranted and undeclared revokes → refused; row still `reserved`,
   evidence unchanged. Granted revoke (`operator/sam`) → row `revoked`,
   revocation evidence appended.
7. Checker identity section over the lawful history and rows: clean,
   zero observations.
8. A second, escalated request: ungranted resolution → refused
   (`rule=action_not_granted`), zero CAS artifacts, no evidence append;
   granted resolution → CAS document + v2 record.
9. A manufactured out-of-grant grant appended after the accepted
   resolution (approver without `resolve-escalation`) → the checker's
   N4a reconstruction flags exactly one `action_not_granted` finding
   against the `resolve-escalation` action.

## 4. Judgment calls

1. **`reserve` accepts an `Action` and refuses non-reservable ones.**
   The store verb cannot reconstruct chronology, so the caller passes the
   action the grant exercises; `reserve` fail-closes on anything outside
   {`approve`, `resolve-escalation`} (`rule=action_not_reservable`) and
   re-runs `policy.require` even though the CLI already did — defense in
   depth at the only INSERT site.
2. **Producer reconstruction is digest-anchored.** The producer of the
   gated plan is the `actor.accountable` of the stage carrying the
   located digest (eligibility-path-aware: at-or-before the escalation
   for resolved escalations). v0 stages record no actor, so pre-2-06
   seeds yield no producer — enforcement is strict wherever the data
   exists and never invents an actor where it does not.
3. **The checker validates rows and evidence independently of the verbs.**
   No "disposition author" check was added to the checker beyond the
   ticket's list: authorship enforcement happens at the resolve verb;
   the checker verifies what N4 names — declared actors, reconstructed
   grant actions, producer self-approval, and row transition actors.
4. **Policy loading is strictly repository-rooted.** `git rev-parse
   --show-toplevel` + `config/identity.v1.toml`, no fallbacks: a
   misplaced or missing config refuses every identity-enforced command
   rather than silently enforcing nothing.
5. **Identity findings on the degraded path.** The identity section is
   computed before any telemetry query, so a Jaeger-less run still
   reports identity findings (same pattern as the 2-08 binding section).
6. **Harness migration 0002.** The new walkthrough's resolve step writes
   `operator-authored` CAS provenance, which the disposable-DB schema
   (0001 only) rejected — the documented pre-existing 2-08 §5 issue. The
   registered SALSA-2-19 migration 0002 is now applied by the salsa-cli
   test harness in production order; the two previously-failing
   escalation-disposition ignored tests pass again as a side effect.
7. **The `evidence` crate keeps its private principal-grammar mirror.**
   Rewiring it onto `crates/identity` would invert the dependency
   direction for no behavioral change; a parity corpus test in
   `crates/identity` pins the two implementations to the same grammar.

## 5. Pre-existing issues observed (not caused by, and not fixed under, this ticket)

- **Factory-stack-only ignored tests** (`evidence/tests/{postgres,
  postgres_v1,grants}.rs`, `consistency/tests/consistency.rs`) require
  `FACTORY_*_DATABASE_URL` and by design reset tables on the live
  factory database; deliberately not run (this ticket's rules forbid
  targeting the factory database). Everything this ticket added runs on
  disposable databases.
- **`orchestration/tests/live_restate.rs`** (SF-1-17 live harness)
  remains environment-blocked as documented in the 2-08 exit report;
  unrelated to this diff.
- **Historical live evidence** contains the approver string
  `mario-guerra/architect-delegate` (pre-2-06). Against the live chain,
  the checker will legitimately report it as `principal_not_declared` on
  any v1 grant entry (v0 occurrences stay informational). This is the
  intended finding, not a defect: the string's prefix is not a valid
  principal kind and it must not be declared in the config.

## 6. Premise drift

None. Step-0 pre-flight re-verified every `reserve`/`revoke` call site
against the post-2-08 base before signature changes; the plan's verified
facts (call-site inventory, `LatestEnvelope` accessors,
`validate_disposition_linkage` reuse, approvals row shape including
`state_changed_by`/`consumer_key`) all matched the code. No locked-file
change was needed and no contradiction between ticket and code surfaced.
