# Submitting work to MAMBO — operator guide

This is the user-facing guide to getting work through the factory: what
kinds of work it accepts, how to draft a work request, how to submit it,
and what you get back. It documents the system as it exists today and
flags, explicitly, the parts that arrive later in Phase 2.

## 1. What kinds of work the factory accepts

The request contract (`contracts/schemas/request-envelope.v0.schema.json`)
defines six work types. Two are live or landing in Phase 2; four are
reserved vocabulary with no workflow behind them yet.

| Type | What it means | Status |
|---|---|---|
| `plan` | "Design this work": run the planning loop (architect → critique → revise → happy-gate → tickets) and produce a reviewed implementation plan. | **Live** |
| `implement` | "Build this ticket": run the execution loop (code → review → fix → test) and publish the verified result with evidence attached. | **Live** |
| `review` | Evaluate existing work without mutating it. | Reserved |
| `fix` | Targeted remediation of a known defect. | Reserved |
| `investigate` | Produce findings, not code. | Reserved |
| `maintenance` | Routine upkeep (dependency bumps, migrations). | Reserved |

## 2. The unit of work is a ticket, not a form

You do not write JSON and you do not fill in a request envelope by hand.
The document a human authors is a **ticket**: a structured markdown file
that states what to build, what done means, and what is out of bounds.
Everything else — risk tier, budget, git pin, target paths — is derived
from it at submission time.

A ticket must contain, in this order:

1. **Title + status line** — `MAMBO-N-NN: <title>`, priority, effort,
   status (`READY` / `BLOCKED (depends on …)`).
2. **Overview** — the problem in plain language and why it matters. A
   reviewer who reads nothing else should understand the intent.
3. **Technical section** — *verified* current state (cite file paths and
   line numbers you actually read) and numbered normative design points
   (N1, N2, …). Normative means: the builder may not deviate without
   escalating.
4. **Validation** — the exact commands and checks that prove the work,
   including negative cases.
5. **Acceptance criteria** — a numbered checklist; all items must hold.
6. **Dependencies** — which tickets must merge first.
7. **Cross-boundary impact** — who consumes what this ticket produces.
8. **Permitted new dependencies** — exhaustive; anything not listed is
   forbidden.
9. **Out of scope** — explicitly forbidden work, even if trivially easy.

Two rules keep tickets trustworthy:

- **Every normative claim is verified at source** before the ticket
  lands — run the cited tool, read the cited file. An unverified claim
  in a frozen input becomes a defect generator for every pass that
  consumes it.
- **At most one amendment layer.** If a second amendment would contradict
  the first, the ticket is rewritten clean instead, so planning always
  consumes one coherent document.

The tickets under `docs/tickets/` are the canonical examples of the form.
Tickets authored before the MAMBO rebrand carry the historical `SALSA-`
prefix — immutable recorded history, not a different format; the linter
accepts both (see `docs/naming-history.md`). New tickets use `MAMBO-N-NN`.
To draft one interactively, use the
[`draft-ticket` workflow](../../.agent/workflows/draft-ticket.md), which
interviews you, verifies claims at source, and produces a lint-clean file.

## 3. How to submit

```bash
mambo submit docs/tickets/<phase>/<TICKET>.md
```

One verb. The CLI reads the ticket, derives the envelope (pinned ref,
declared paths, budget defaults), submits it, and streams status. The
intake and planning endpoints run as persistent services, so nothing
needs to be started by hand. Once the converged plan is ratified,
`mambo execute <planning-request-id>` dispatches the next eligible
member through the execution loop.

### What submission actually does

Whatever the front end, every entry point normalizes into a
`request-envelope.v0` instance before any workflow starts (reference
architecture F1). Intake validates the envelope against the schema,
classifies the **risk tier** by matching the declared target paths
against `.lockedfiles` (undeclared or malformed paths fail closed to
T3), and either returns a schema error or admits the request with a
UUIDv7 id — the idempotency root for everything that follows.

## 4. What happens next, and where you come in

1. **Planning loop runs autonomously** within its budget (default $5 per
   planning request). Critique and happy-gate stages can send the plan
   back for revision a bounded number of times; exhaustion escalates to
   you rather than looping forever.
2. **You ratify or reject.** T2+ plans require explicit human approval
   before anything consumes them. You will receive a ratification brief:
   decision requested, gates verified, judgment calls the plan made,
   blast radius, spend, recommendation. Approval is recorded in the
   evidence chain (`mambo approve plan`); the approval is bound to the
   plan's content digest — you approve a fingerprint, not a filename.
3. **Execution produces a verified result tree**, published as a local
   review branch on the golden path, or as a draft PR opened by the
   factory's GitHub App identity with the evidence envelope rendered as
   a PR comment (`mambo publish --target github`). You review it exactly
   as you would a human teammate's work.
4. **Escalations come to you.** Every escalation routes to the operator
   with a plain-language disposition and recommendation prepared by the
   architect; unjudgeable residual risk defaults to reject.

## 5. Budgets, tiers, and refusals in plain language

- Every request carries a hard **cost ceiling** (`cost_usd`) and a
  **wall-clock ceiling**. A stage that cannot complete within the
  remaining budget refuses to start; a refusal can never be recorded as
  success.
- **Risk tiers** (T0–T3, `docs/policies/risk-tiers.md`) decide how much
  autonomy a request gets: what auto-proceeds, what gets sampled, and
  what requires your approval. Tiers may rise mid-flight; they never
  fall.
- **Rollout profiles** cap mutation: `plan-only` (no repo mutation),
  `draft-pr` (the factory may open a draft PR, never merge), and
  `auto-merge-eligible` (requires a tested rollback procedure —
  reversibility precedes autonomy).

## 6. Inspecting your request

Everything the factory did is reconstructable from the evidence chain:

```bash
mambo runs show <request-id>            # one run's full timeline
mambo verify-chain                      # hash-chain integrity
mambo check consistency <request-id>    # cross-store consistency
mambo artifact get <sha256:...> <dest>  # fetch any artifact by digest
```

Every stage record carries its verdicts, defects, model spend, and
artifact digests; every policy decision carries the rule id and version
that produced it.

## 7. Not yet designed (honest gaps)

These entry points are named in the architecture but have no tickets
behind them yet; they are Phase 3 candidates, not promises:

- **GitHub-issue intake** — label an issue and the factory picks it up.
- **Conversational intake** — drafting a ticket interactively.
- **Multi-user identity** — per-requester authority and attribution
  beyond the single-operator model.
