# Execution-loop defect resolutions

**Status: RATIFIED in full (operator, 2026-11-19).** Defects 2–8 as
drafted; defect 1 as amended (retroactive import mandatory where bytes
survive). These resolutions are frozen design inputs for the SALSA-2
ticket set; changes follow the amendment discipline.

The eight defects below are the verbatim critique output of escalated run
`01a1f09e-e043-78bd-9cb3-3a7c19fac032` (seq 14), upheld by T3 ruling as
valid architecture gaps. Per operator direction (2026-11-19), Phase 2
ticket design is paused until each has a ratified resolution. Per the
governance finding ("the system owes the approver a judgeable decision"),
each entry carries a plain-language disposition: what is being decided,
and what can go wrong if the resolution is wrong.

Several resolutions share one design move, stated once:

> **The artifact store is a content-addressed store (CAS) in the existing
> Postgres instance**: an insert-only table keyed by SHA-256 digest.
> Anything the factory produces or consumes across a stage boundary — a
> plan, a patch, a test log — is written to the CAS and referenced
> everywhere else *only by digest*. Evidence records digests; the chain
> already proves the evidence; the CAS makes the digests dereferenceable.

---

## Defect 1 — No migration path from request-local planning artifacts

**Resolution.** The CAS starts at Phase 2; the planning workflow is
amended to write its plan artifacts to the CAS at creation time (one new
durable step). Retroactive import of Phase 1 artifacts is **mandatory
where bytes survive**: once the CAS lands, a one-time sweep imports every
surviving file whose SHA-256 matches a digest referenced in Phase 1
evidence, with provenance `imported-post-hoc`. Content-addressing makes
this safe by construction — a file can only enter the CAS under a digest
its bytes actually hash to, so every import is self-authenticating against
the chain and forgery is impossible. Digests whose bytes no longer exist
(the Phase 1 run artifacts lived in `.tmp/` attempt trees inside since-
deleted worktrees) are recorded as `pre-cas` in a one-time ledger note.
No evidence record is rewritten; the chain is untouched either way.

**Plain language.** We are deciding that the artifact store back-fills
history wherever the original bytes can still be found — the fingerprints
in the Phase 1 evidence make every recovered file provably authentic — and
honestly records the gaps where files were already cleaned up. Risk if
wrong: none structural; the only loss is pre-existing (some Phase 1 raw
files are already gone, while the envelopes retain every decision and
verdict). From Phase 2 onward, artifacts are written to the CAS at
creation, so unavailability can never recur.

## Defect 2 — No cross-service commit and replay protocol

**Resolution.** Restate is the only coordinator; there is no two-phase
commit. The protocol is three rules: (1) every cross-service mutation
happens inside a durable workflow step; (2) every mutation handler is
idempotent, keyed by `(request_id, stage, attempt)` — replaying a step
re-sends the same key and the service returns the recorded result instead
of acting twice; (3) a step is "committed" exactly when its evidence
record is appended (insert-only, unique on `(request_id, seq)`), so the
evidence chain *is* the commit log. Crash anywhere → Restate replays →
idempotency keys make the replay a no-op up to the first incomplete step.
This generalizes the pattern the Phase 1 crash-resume test already proved.

**Plain language.** We are deciding that the workflow engine plus
write-once evidence is our transaction protocol, instead of building
distributed transactions. Risk if wrong: a handler that is *not* truly
idempotent could double-apply on replay (e.g., open two PRs). Mitigation:
idempotency is a stated invariant per handler, tested per handler; the
consistency checker gains a duplicate-effect check.

## Defect 3 — Revocation between approval reservation and commit undefined

**Resolution.** Approvals get an explicit tiny state machine in Postgres:
`reserved → consumed | revoked`, one row per approval, transitions by
atomic compare-and-swap. An approval is revocable at any moment before
consumption; `mambo approve revoke <id>` performs the CAS and appends a
revocation evidence record. The consuming workflow step performs
*consume-or-fail*: the same CAS, atomically flipping `reserved → consumed`;
if revocation won the race, consumption fails closed and the request
escalates. There is no window where both succeed, because both race on one
row with one atomic operation.

**Plain language.** We are deciding that a human can withdraw an approval
right up until the moment the factory actually uses it, and the two can
never both win. Risk if wrong: an operator revokes "in time" but work
proceeds anyway. The single-row CAS makes that outcome structurally
impossible rather than unlikely.

## Defect 4 — Result-tree digest computed before verification may be stale

**Resolution.** Ordering is mandated: build and tests run first, in the
writable workspace; **the result tree is digested only after verification
completes**, and the verification stage's inputs are recorded. Where the
runtime supports it the verify step gets a read-only view; either way the
rule is *digest-after-verify*, and the digest recorded in evidence is the
digest of the tree the reviewer and the PR will see. Any later stage that
touches the tree must re-digest and append the new digest with lineage to
the old one — silent mutation after digest is a consistency-check failure.

**Plain language.** We are deciding that the fingerprint we approve is
taken after the last thing that could change the files, so what gets
reviewed is byte-for-byte what was fingerprinted. Risk if wrong: tests
mutate output after fingerprinting and we approve something other than
what ships. The ordering rule plus the consistency check removes the gap.

## Defect 5 — Patch transport vs the gateway's single-string output

**Resolution.** Dissolved rather than solved: **patches never travel
through the model gateway.** The coding agent runs *inside* the sandboxed
workspace (ADR-0003 subprocess skills, ADR-0005 Plane A) and edits files
directly; the "patch" is the resulting git commit in the workspace. The
stage exports it as a `git bundle` artifact into the CAS, referenced by
digest in evidence. Model output strings remain what they already are —
bounded reasoning/instructions — and the gateway contract is unchanged.

**Plain language.** We are deciding that code changes live in git, not in
model chat output, so no change can be too big or too oddly shaped to
transport. Risk if wrong: essentially none structural; the trade-off is
that the agent must run in the workspace (which D2/Plane A already
requires for isolation reasons anyway).

## Defect 6 — No identity and authorization architecture

**Resolution.** A minimal, versioned, static identity model sized to n=1:
`config/identity.v1.toml` declares principals (`operator:mario-guerra`,
`service:orchestration`, `agent:architect`, `agent:builder`, …), their
roles, and role→action grants (approve, revoke, dispatch, append-evidence,
open-pr). Enforcement points: approval/revocation endpoints accept only
operator principals; agents structurally cannot approve (the schema
invariant "evaluators never grade their own work" gains a sibling:
"producers never approve their own output"). Every evidence record already
names its actor; the checker verifies actor∈grants. Real authn (OIDC,
short-lived service credentials, per-principal keys) is a deliberate n=1
cut → enterprise gap ledger with scaling path.

**Plain language.** We are deciding who is allowed to do what, in one
reviewable file, and wiring the two or three places that must refuse —
while admitting that at n=1 on one laptop we verify *role*, not
cryptographic identity. Risk if wrong: a compromised local process could
act as the operator. Accepted at n=1; the gap-ledger entry is the
contract that this is not the enterprise answer.

## Defect 7 — Execution-aware evidence schema migration unspecified

**Resolution.** Additive versioning, no rewrites: a new
`evidence-envelope.v1` schema adds the execution-loop shape (execution
stages, workspace/patch digests, verification results, PR reference).
The chain is version-agnostic — it hashes bytes — so v0 and v1 records
coexist in one chain. Records already carry `schema_version`; the store
validates each record against its declared version; the consistency
checker becomes version-aware. v0 stays frozen forever; nothing that
validated yesterday ever revalidates differently.

**Plain language.** We are deciding to extend the evidence format by
adding a new version alongside the old, never by editing the old one, so
history can never be invalidated by progress. Risk if wrong: two live
versions make tooling slightly more complex. That cost is visible and
bounded; rewriting history would be neither.

## Defect 8 — No proof that the approved plan digest is the consumed artifact

**Resolution.** One digest, three mandatory echoes, one checker. The
happy-gate GO evidence records the plan's CAS digest. The approval record
must reference that same digest (the CLI displays it to the approver — you
approve *a fingerprint*, not "the latest plan"). The consuming step fetches
the artifact from the CAS **by that digest** (content-addressing makes
substitution impossible: wrong bytes = wrong digest = no fetch) and records
the digest it consumed. `mambo check` verifies gate-digest = approval-digest
= consumption-digest per request. Any mismatch is fail-closed.

**Plain language.** We are deciding that what the gate passed, what the
human approved, and what the factory built from must be provably the same
object, enforced by fingerprint at all three points. Risk if wrong: an
approved plan is swapped before execution. Content-addressing plus the
three-way check makes the swap detectable at the moment of use, not in a
later audit.

---

## Coherence note

Resolutions 1, 5, and 8 are one mechanism (the CAS) seen from three
defects; 2 and 3 are one mechanism (durable steps + atomic single-row
state + evidence-as-commit); 4 and 8 share the digest-binding discipline;
6 and 7 are the two genuinely new surfaces (identity file, schema v1).
Net new components in Phase 2: **CAS table + artifact service, approval
state machine, identity config + enforcement, evidence-envelope.v1** —
four things, each independently testable, each a natural ticket family.
