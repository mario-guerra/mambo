# SALSA-2-14 Exit Report — Escalation disposition as a first-class artifact

Builder exit report for ticket
`docs/tickets/phase-2/SALSA-2-14-escalation-disposition.md`, implemented
against the converged T2-approved plan (digest
`sha256:4e840141561372a0de8a70b87a468dbf4f7430100e2d0e95fa65f129aa3fe67c`,
approval id `01a2056d-ab37-705d-91d2-b1a12f3b5b80`, evidence seq 44) and
binding rulings E2-16 (T3 locked-path authorization for the v2 schema and
v2 conformance tests) and E2-17 (plan-digest historical boundary).

## 1. What was built

### Contracts (E2-16 locked-path authorization)
- `contracts/schemas/evidence-envelope.v2.schema.json` (new): v2 envelope
  schema, additive over v1. `outcome.disposition` is an object
  `{artifact_digest, author, resolves_evidence_seq, resolves_record_hash}`
  valid only on accepted/rejected records; prose/ruling fields are
  forbidden in the envelope (the document lives in the CAS). v0/v1
  schemas are untouched.
- `contracts/tests/schema-invariants-v2.test.mjs` (new): 32 v2
  conformance assertions, including v1-untouched cross-checks (an
  `outcome.disposition` object is invalid under v1; the v1 base fixture
  remains v1-valid).
- `contracts/tests/package.json`: the `test` script now chains the v2
  suite (see judgment calls).

### Rust: contracts crate
- `EVIDENCE_SCHEMA_VERSION_V2` constant and typed v2 model
  (`EvidenceEnvelopeV2`, `EvidenceOutcomeV2`, `DispositionResolutionV2`)
  reusing v1 sub-types; `crates/contracts/tests/conformance_v2.rs` (7
  tests) plus fixture keep the Rust model and JSON schema in lockstep.

### Rust: artifact-store crate
- New `Provenance::OperatorAuthored` (`operator-authored`) wired through
  put/get, with identical-bytes-different-provenance put failing closed
  (existing CAS invariant now covering the new provenance; DB-gated test
  added to `crates/artifact-store/tests/postgres.rs`).

### Rust: evidence crate
- Declared-version-only dispatch: a record validates as v2 only when it
  declares the v2 schema version; no v1 record is ever reinterpreted as
  v2; v0/v1 validation paths byte-for-byte untouched.
- `validate_v2_contract` enforces the fail-closed 7-step linkage shape
  rules at the single-record level; `validate_declared` is now `pub` so
  the CLI validates scanned records exactly as the store does.
- `append_disposition_resolution(request_id, expected_seq, expected_hash,
  envelope_bytes)`: CAS-first is the caller's job; the append takes the
  existing global `chain_head` lock plus a per-request advisory lock,
  re-reads the request's latest record, and only inserts if it is still
  the same escalated record (seq + record-hash match). Losing the race
  returns `EvidenceError::StaleResolution` — this closes the TOCTOU
  window named in the plan.
- `crates/evidence/tests/disposition.rs`: DB-gated (ignored) test
  exercising the conditional append, including the stale path.

### Rust: salsa-cli crate
- `salsa escalation list [--json]`: read-only scan `head()` →
  `get_by_seq(1..=last)`; every record must validate against its declared
  schema version or the command fails closed. Pending = latest record for
  a request is escalated with no subsequent disposition. Output is stable
  and ordered (evidence seq, then request id); `--json` preserves the
  plan's key order (`request_id, gate, iterations, defects,
  evidence_seq`).
- `salsa escalation resolve <request-id> --decision <accept|reject>
  --approver <p> --disposition-file <path>`: validates principal and
  document (non-empty UTF-8 substance) before touching the DB; stores the
  document in CAS with `operator-authored` provenance and read-back
  verification (identical bytes under different provenance fail closed
  before any evidence append); appends a schema-valid v2
  disposition-resolution record via the conditional append. Fails closed
  on non-escalated latest record, empty document, missing arguments, and
  concurrent resolution (stale message tells the operator to rerun
  `salsa escalation list` — no retry promise after a commit).
- `approve plan --resolve-escalation`: approval eligibility now walks the
  request's full record history. Pending stays approvable exactly as
  before. An escalated latest record is never approvable (with or
  without the flag; the flag case names the resolve command to run). An
  accepted disposition is approvable only with the flag and only after
  the 7-step linkage validation passes; a rejected disposition is never
  approvable. The plan digest is selected per E2-17: the last valid
  `architect`/`revise` plan-producing stage in the request's own history
  at or before the escalation seq, carrying exactly one artifact digest;
  no qualifying stage fails closed. That digest binds both the approval
  row and the grant evidence.
- `salsa check consistency` is disposition-aware: it re-validates
  disposition linkage across history, verifies each disposition
  artifact's CAS presence/media-type/provenance, and flags
  escalation-resolving approvals that lack a preceding accepted
  disposition, follow a rejected one, follow an invalid linkage, or bind
  a digest other than the E2-17 boundary digest. Telemetry-degraded mode
  still reports approval and disposition issues and exits non-zero.

## 2. Acceptance criteria status

| # | Criterion | Status |
|---|-----------|--------|
| 1 | `salsa escalation list` reports exactly the pending escalations with stable `--json` | **Done.** Unit tests `pending_escalation_json_is_stable_and_ordered` (byte-exact JSON) and the pending-set logic in `pending_escalations`; end-to-end in the ignored DB test. |
| 2 | `resolve` stores in CAS with `operator-authored` provenance, appends schema-valid linking record, fails closed on non-escalated / empty document / missing args | **Done.** `parses_escalation_commands_with_no_defaults`, `disposition_document_requires_utf8_substance_and_preserves_bytes`, `derived_v2_resolution_envelope_passes_declared_validation`; CAS/append paths in the ignored DB tests (accept, reject, pre-existing-artifact fail-closed, stale). |
| 3 | `approve plan --resolve-escalation` fails closed without a prior accept and succeeds with one (both ways) | **Done.** `approval_eligibility_preserves_pending_and_gates_escalations_on_dispositions`, `disposition_linkage_follows_the_seven_fail_closed_steps`, `plan_digest_boundary_honors_e2_17`; both directions exercised end-to-end in the ignored DB tests (accept path approvable with the E2-17 digest; reject path unapprovable). |
| 4 | Consistency check catches a missing CAS artifact and a disposition-less resolving approval | **Done.** `disposition_history_issues_cover_linkage_and_resolving_approvals` (unit); CAS-artifact checks and clean-state assertions in the ignored accept-path DB test. |
| 5 | DoD green; npm unchanged-suite green; no locked file touched beyond the E2-16 grant; no model-name literal outside `config/`; zero new external dependencies | **Done.** See §3 and §4. |

## 3. Definition of Done results

All run from `crates/` on the final tree:

1. `cargo fmt --check` — clean (exit 0).
2. `cargo clippy --workspace --all-targets -- -D warnings` — clean
   (`Finished dev profile`, no warnings).
3. `cargo test --workspace` — **0 failures** across all test binaries;
   salsa-cli: 30 passed / 6 ignored (DB-gated); evidence: 22 passed +
   ignored DB tests; contracts: 26 + 7 v2 conformance; all other crates
   green.
4. `cd ../contracts/tests && npm test` — all suites pass, including the
   new v2 suite: `32 passed, 0 failed`; existing v1/policy suites
   unchanged and green.

Compliance checks:
- `git diff 213a384 -- crates/Cargo.lock` — exactly one line added:
  `"serde"` in salsa-cli's dependency list. The package set is identical
  (serde 1.0.229 was already in the lock); this is a dependency-edge
  update only, as permitted.
- Model-name literal grep over every touched file — no matches.
- Locked paths touched: only `contracts/schemas/evidence-envelope.v2.schema.json`
  and `contracts/tests/` additions, exactly the E2-16 grant (plus the
  package.json test-chain edit, recorded below).
- `.tmp/` and `research/` not staged; working tree clean after commit;
  exactly one commit ahead of 213a384.

## 4. Live walkthrough (operator-side)

Per the dispatch, live-database walkthroughs are operator-side. Their
executable form is the ignored DB-gated tests, which run the exact
walkthrough the ticket asks for — escalate (fixture) → list → blocked
approve → resolve → list (empty) → replay fails → approve with
`--resolve-escalation` binding the E2-17 boundary digest → consistency
clean:

```bash
export SALSA_TEST_ADMIN_DATABASE_URL=...
export SALSA_TEST_MIGRATE_DATABASE_URL=...
export SALSA_TEST_WRITER_DATABASE_URL=...
cd crates
cargo test -p salsa-cli -- --ignored escalation_disposition
cargo test -p evidence  -- --ignored
cargo test -p artifact-store -- --ignored
```

Key ignored tests:
- `escalation_disposition_accept_path_end_to_end`
- `escalation_disposition_reject_and_preexisting_artifact_fail_closed`
- `crates/evidence/tests/disposition.rs` (conditional-append TOCTOU)

These never target the factory database (explicit disposable-credentials
guard in the ignore attribute).

## 5. Judgment calls

1. **`contracts/tests/package.json` test-chain edit.** The E2-16 grant
   covers "`contracts/tests/` v2 conformance additions". Chaining the new
   v2 suite into the existing `test` script is the minimal change that
   makes the additions actually run under `npm test`; no existing test
   content was altered. Recorded here for T3 visibility.
2. **v2 validation delegates to a synthetic v1 view.** `validate_v2_contract`
   checks the v2-specific rules, then validates the shared fields by
   constructing the equivalent v1 view, guaranteeing v2 can never be
   *weaker* than v1 on common fields. v0/v1 code paths untouched.
3. **Per-request advisory-lock key** derives from the first 8 bytes of
   the request UUID (big-endian i64) — deterministic, collision-safe for
   UUIDv7 requests at factory scale, and held only inside the existing
   chain-head critical section.
4. **serde dependency edge added to salsa-cli** (crate already in the
   workspace lock) so `--json` output preserves the plan's documented key
   order via a derived struct rather than an alphabetizing
   `serde_json::Value`.
5. **Replay after a successful resolve** fails the pre-check with
   "expected escalated; nothing to resolve" rather than the stale-race
   message. Same fail-closed semantics the plan requires ("a retry after
   a successful append fails closed because the request's latest record
   is no longer escalated"); the stale message is reserved for a genuine
   concurrent loss of the conditional append.

## 6. Premise drift

None. The code found in the worktree matched the verified facts the plan
relies on; no design-changing contradiction was encountered, and no
escalation was required beyond the pre-granted E2-16 authorization.
