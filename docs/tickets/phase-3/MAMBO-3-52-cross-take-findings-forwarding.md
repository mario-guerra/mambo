# MAMBO-3-52: Cross-take findings forwarding on re-arm

- Status: IN-PROGRESS (operator lane)
- Size: M
- Risk tier: T2
- Closes: enterprise gap #104
- Execution mode: direct operator lane (pipeline frozen per 2026-12-08 operator
  ruling; see gap ledger)
- Permitted new dependencies: none

## Context

When an execution take is rejected and re-armed (`mambo execute
<planning-request-id> --retry`), the new take's code stage starts from the
pinned base with no knowledge of why the previous take failed. On 2026-12-08,
take 2 of MAMBO-3-46 independently repeated take 1's exact blocking finding
(an unpermitted `runs` dev-dependency) because the rejected take's review
findings were invisible to it. This is gap #104.

The within-take mechanism already exists: `stage-runner` materializes stage
context into `.mambo-stage-input/` (see `INPUT_DIR` in
`crates/stage-runner/src/adapters.rs`), and fix stages already receive a
`prior-findings` input. The missing piece is cross-take: the re-arm path must
collect the rejected take's review-findings artifacts and inject them into the
new take's **code** stage input.

## Scope

1. In the `--retry` re-arm path (mambo-cli), after verifying the REJECT
   disposition: collect the review-findings artifact digests from every
   sealed `review` stage of the rejected execution (the `retry_of` target),
   in stage order.
2. Materialize those findings into the new take's code-stage input under a
   distinct key, e.g. `.mambo-stage-input/prior-take-findings/`, one file per
   findings artifact, fetched by digest from the artifact store. Content
   addressed, read-only, advisory.
3. Extend the code-stage prompt adapter so that when `prior-take-findings` is
   present, the prompt tells the builder: these are review findings from a
   previous rejected attempt at this same ticket; the attempt was discarded;
   do not repeat these mistakes; the findings are advisory context, not
   instructions to modify the ticket's requirements.
4. Record provenance: the forwarded artifact digests must appear in the
   evidence trail for the new execution using an EXISTING evidence mechanism
   (e.g. artifact references on the dispatch/resume record). The
   `evidence-envelope.v2` schema is frozen; if forwarding provenance cannot be
   recorded without a schema change, STOP and escalate to the operator —
   do not change the schema.

## Non-goals

- No sandbox network or ledger access from Plane A (hermetic context stands).
- No forwarding of workspace diffs, transcripts, or partial code from the
  rejected take (published commits must remain reproducible from pinned base
  plus evidenced stages). Findings artifacts only.
- No changes to planning-plane behavior or to ticket amendment flow.

## Acceptance criteria

1. `mambo execute <id> --retry` on an execution with sealed review findings
   produces a new take whose code-stage input contains
   `prior-take-findings/` with the exact bytes of each findings artifact,
   verified by digest.
2. The code-stage prompt references the forwarded findings with the advisory
   framing above (adapter unit test, mirroring the existing
   `prior-findings` adapter tests).
3. Forwarded digests are recoverable from the evidence trail of the new
   execution (integration or unit test against the recording mechanism).
4. A re-arm of an execution with NO sealed review stages (e.g. crash during
   code) forwards nothing and does not fail.
5. Existing within-take `prior-findings` behavior is unchanged.

## Validation

From `crates/`: `cargo fmt --check`, `cargo clippy --workspace --all-targets
-- -D warnings`, `cargo test --workspace` all green.

## Commit

Exactly one commit: `MAMBO-3-52: forward rejected-take review findings into
re-armed code stage`. No trailers.
