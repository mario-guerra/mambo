# Planning-loop stage contracts

These are the v0 data contracts for the seven Phase 1 planning stages. The
schema remains authoritative for their shape; deterministic contracts omit
agent-only fields, including `skill_ref`, while probabilistic contracts refer
to the existing workflow files by their SHA-256 content hashes.

## Provisional budgets

The budgets are operator-provided starting points, not measured production
limits. Measure elapsed time, cost, and turn use during workflow validation.
Revise values from that evidence before rollout; update a contract in place
only for budget tuning that does not change semantics. Any semantic change
requires a new version-suffixed contract artifact and a corresponding schema
conformance update. Keep prior versions for traceability.

## Routing and loop topology

The workflow owns sequencing. Intake classification and context snapshot
precede the architect. Then the loop is
`architect -> critique -> (revise -> critique)* -> happy-gate -> tickets`.
A revised plan always returns to critique; there is no `revise -> happy-gate`
edge. Happy-gate is entered only after critique returns GO. A critique HOLD
routes to revise, and a happy-gate HOLD routes to revise; each gate bounds its
own re-entries with its contract's `max_loops` (critique 5, happy-gate 3),
after which the workflow escalates.

Critique and happy-gate pin the `strong` model tier, distinct from the
`standard` tier pinned by architect and revise, and both declare
`independence: "different-model"`. The SF-1-10 routing table must keep the
actual model sets disjoint; distinct tiers and declarations alone do not
prove that property. This is required by reference architecture §12 Amendment
A1 and the evaluator independence policy in `docs/policies/risk-tiers.md`.

Contracts use an empty `tool_allowlist` for probabilistic direct gateway calls.
The scheduler owns `execution_plane`, so it is intentionally omitted.

## Amendment A2: source-context.v1 (SF-1-19 escalation resolution)

The pinned critique and architect skills mandate source-level verification
("read the relevant source file", "verify with a grep"), but the v0 contracts
supplied only `plan.v1` and the v1 repo map (symbols and signatures, no source
bodies) with an empty `tool_allowlist`. A strong model honoring the skill must
HOLD, so live planning runs exhausted the critique gate by construction. The
first live dogfood runs surfaced this; the resolution was architect-designed
and operator-approved (T3) as an additive in-place amendment, following the
evidence-envelope.v0 amendment precedent. Traceability is preserved by git
history, this note, and the Phase 1 escalation log.

Changes:

- `context-snapshot.v0` additionally emits `source-context.v1`.
- `architect.v0`, `critique.v0`, `revise.v0`, and `happy-gate.v0` gain a
  `source-context` input referencing `source-context.v1`.
- Skill files and their pinned hashes are unchanged.

`source-context.v1` is a deterministic artifact: the verbatim bodies of the
files named by the request's `targets[].paths` (directories expanded
recursively), so the context a stage sees is exactly the scope the request
declared — the same paths that set the risk-tier floor. Determinism rules:

- Files ordered lexicographically by path; each section headed by its
  repo-relative path.
- Binary files (NUL byte in the first 8 KiB) are skipped with an explicit
  marker line.
- Per-file cap 64 KiB and total cap 256 KiB, head-truncated at the cap with
  an explicit truncation marker; the total is further bounded by the
  request's `context_budget_bytes` when smaller.
- Identical tree + identical request targets must yield byte-identical
  artifacts.

## Amendment A3: repomap.v2 (SALSA-2-16)

The v1 repo map extracted every symbol of every supported file, so it grew
O(repo symbols) and fail-closed against the operator context budget as the
factory built itself (evidence seqs 34–35). `repomap.v2` is a two-tier map:
a repo-wide skeleton tier (every walked file with `path`, `size_bytes`, and
`language` when an extractor supports it — no symbol items) plus a detail
tier with full symbol extraction only for files under the request's declared
target paths (the same path semantics as `source-context.v1`). Empty declared
paths yield an empty detail tier, never repo-wide detail. Determinism,
`skipped_files`, `total_size_bytes`, and the fail-closed budget check are
unchanged from v1.

Changes:

- `context-snapshot.v0` emits `repomap.v2` in place of the v1 map.
- `architect.v0`, `critique.v0`, `revise.v0`, and `happy-gate.v0` take their
  `repository-map` input as `repomap.v2`.
- No dual-version support: v0 planning evidence already on the chain refers
  to v1 maps by digest and remains resolvable from the CAS; new runs emit
  v2 only.

## Amendment A4: product front door and the commit-only member gate

Two operator-approved product fixes to the single-ticket planning run
(T3-approved, including the locked skill edits):

1. **Product stage.** `product.v0` is a new probabilistic go-hold stage that
   runs between context snapshot and architect:
   `intake -> snapshot -> product -> architect -> ...`. It reviews the
   submitted ticket for product completeness (users, success criteria, scope
   boundaries, non-goals, constraints) and either emits `product-brief.v1`
   (GO), which the orchestrator joins to the architect's inputs dynamically
   (the architect contract is shared with the program decomposition run,
   which has no product stage, so the brief is not a static contract input),
   or holds with numbered clarification questions as `DEFECT:` lines (HOLD).
   A product HOLD is terminal by design: the run ends as a schema-valid
   `escalated` outcome with gate `product-clarification` (presented by the
   CLI as `needs_clarification`), and the submitter amends the ticket and
   resubmits. There is deliberately no `route_on_hold`/`max_loops` pair.

2. **Commit-only member gate (gap #56).** The tickets skill persona is now
   the Principal Program Manager and carries a binding commit-only rule:
   every emitted member must be completable solely by committing files to
   the workspace repository. A deterministic lint
   (`crates/orchestration/src/member_lint.rs`) runs over the rendered
   members after the tickets stage and terminates the run as `escalated`
   with gate `commit-only-lint` (presented as `unbuildable_members`) when a
   member demands operator-held artifacts, out-of-band approvals, read-only
   discovery work, or forbids commits. The architect and critique skills
   lose the license to demand read-only discovery members; product-level
   ambiguity is flagged as a `DEFECT: needs-clarification:` concern instead.

Vocabulary deviation, recorded deliberately: the frozen
`stage-contract.v0`/`evidence-envelope.v0` stage vocabularies predate the
`product` name, and the frozen go-hold conditional requires a remediation
route. The typed Rust loader (the runtime validation authority) carries the
name and the terminal-HOLD shape; the crates-side schema tests document and
scope the exemption. A future schema vocabulary amendment folds `product`
into the frozen enums.
