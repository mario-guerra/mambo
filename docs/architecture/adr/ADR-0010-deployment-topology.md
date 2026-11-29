# ADR-0010: Deployment topology — operator-owned, local-first, poller-first intake

**Status:** Accepted · **Date:** 2026-11-29 (operator-directed during
Phase 3 W2 scoping; file created under explicit operator T3
authorization — `docs/architecture/adr/*` is locked; amended same day
under renewed operator T3 authorization to make the zero-GitHub golden
path the default publication target) · **Owner:** Mario Guerra
**Corpus traceability:** Phase 3 scope W2 (`docs/tickets/phase-3/
SCOPE.md`), production-readiness audit rows 2.3/3.6/3.7
(`docs/audit/audit-report-2026-11-29.md`), ADR-0004 (GitHub App
identity), ADR-0006 (model gateway), enterprise gap ledger #1, #30.

## Context

Phase 3 W2 opens the first non-CLI front door (GitHub-issue intake),
which forces a question the corpus has never answered explicitly:
**where does a factory instance live and run?** The open-source goal
makes the question load-bearing — a third-party adopter must know
whether they are installing a tool, deploying a service, or signing up
for someone's platform. Separately, the audit's "builds without the AI
vendor" criterion (row 3.7) has been read ambiguously and needs a
precise claim.

Two personas must not be conflated:

- A **requester** submits work and reviews output. After W2, their
  entire interface is GitHub (issues in, draft PRs out).
- An **operator** (adopter) owns and runs a factory instance: the
  compose stack, the stores, the model endpoints, the budgets, and —
  only if they opt into GitHub publishing — a GitHub App identity.

A third force (operator ruling, 2026-11-29): **first-run friction
decides adoption.** A curious adopter will clone a repo and start a
container; they will not register a GitHub App, generate a private
key, and install it on a repository before they have seen the factory
do anything. Any install step beyond "configure a model endpoint and
point at a repo" loses them. GitHub touches exactly two seams — W2
issue intake (additive; CLI intake already exists) and publication
(draft PRs) — so the entire pipeline upstream of publish already runs
GitHub-free against a local clone.

## Decision

1. **Operator-owned, single-tenant.** One factory instance per
   adopter. Hosted multi-tenant SALSA is explicitly out of scope: the
   trust model — evidence chain, spend ceilings, locked files,
   fail-closed gates — is meaningful only when the operator owns the
   stores and credentials.

2. **The golden path requires no GitHub and exactly one secret.** The
   canonical first-run experience is: clone → set a model endpoint and
   API key in `.env` → `docker compose up` → `salsa submit <ticket>
   --repo /path/to/local/repo` → review and merge the result locally.
   Publication is a **two-target abstraction**:
   - **`local` (the default):** publish pushes the verified result
     tree to the target repository as a new branch
     (`salsa/<request-id>`) — never touching the working tree or any
     existing branch, fail-closed if the branch already exists. Review
     is `git diff main...salsa/<request-id>`; acceptance is an
     ordinary local merge. Zero credentials beyond the model key.
   - **`github` (opt-in upgrade):** the operator registers their
     **own** GitHub App (the `salsa-bot` App is this repository's
     instance identity, not the product's); publish mints scoped
     installation tokens (ADR-0004) and opens draft PRs. W2 issue
     intake and W4 requester identity sit on this target only.

   Both targets run the **same publish verb** behind the same
   admission gates: the fidelity guard (E2-22 / W0-5), the dry-run
   rehearsal (W0-6), and chain-recorded publication apply identically.
   Local mode is not a demo shim — it is the same factory minus the
   PR transport.

3. **Local-first is the canonical deployment.** A single machine
   running the compose stack (`infra/compose/`) is a fully supported
   factory, not a dev convenience. The entire Phase 1–2 record,
   including the exit dogfood that merged PR #1, ran this way. The
   adoption ladder: local eval (no GitHub) → local + GitHub publishing
   → cloud VM → team operation with issue intake and identity.

4. **Cloud is the same containers on a different substrate.** The
   promotion path is laptop compose → one cloud VM running the
   identical compose project → (only when scale demands) a container
   orchestrator, with managed Postgres and managed Restate as optional
   substitutions. No cloud-specific service enters the core. "Cloud of
   choice" is literal because the deployable unit is plain containers
   plus a Postgres.

5. **Requesters install nothing.** On the `github` target, all
   requester interaction happens through the git host; on the `local`
   target, the operator and requester are the same person. Any front
   door that would require a separate requester-side install is
   rejected at design time.

6. **Intake is poller-first; webhooks are an optional upgrade.** The
   factory keeps its **zero-inbound-surface** posture: it makes only
   outbound connections. W2's GitHub-issue intake is implemented as an
   authenticated poller (interval ~30–60 s, idempotent by issue id +
   event cursor), which behaves identically on a laptop and in any
   cloud. Webhook delivery (with signature verification) is a
   latency optimization an operator MAY enable only where a public
   endpoint already exists; the poller remains the correctness
   mechanism (audit criterion: webhook drops must be caught by a
   fallback poller — here the poller is primary, so the criterion is
   satisfied by construction). Polling latency is immaterial against
   multi-minute pipeline runs.

7. **Model independence is claimed in three precise tiers:**
   - **Tier A — guaranteed:** every artifact the factory produces, and
     the factory's own codebase, builds, tests, and deploys with zero
     model-vendor dependency. Models are a runtime consumable of the
     authoring process, never a dependency of the output. Losing the
     vendor halts new work; it cannot brick existing output or the
     operator's infrastructure (self-hosted Restate/Postgres/OTel).
   - **Tier B — supported seam:** the factory operates against **any
     endpoint speaking the pinned OpenAI-compatible chat wire profile**
     (E2-19 ruling), selected purely by versioned routing config
     (`config/routing.v2.toml`) — commercial cloud, Azure-hosted,
     aggregator, or self-hosted (vLLM/Ollama-class). Provider swap is a
     config bump, never a code deploy.
   - **Tier C — not claimed:** convergence quality on any particular
     model. The factory's convergence record was earned on
     frontier-class models; weaker models degrade **gracefully by
     construction** (more escalations, budget exhaustion — never bad
     merges, because every gate is fail-closed) but "runs against X"
     and "converges economically on X" are different claims. Certifying
     a model/endpoint is an eval-pipeline concern (gap ledger #27):
     run the golden set, read the convergence and escalation rates.

## Consequences

- The publish verb grows a target abstraction with `local` as the
  default; the GitHub App moves from install prerequisite to opt-in
  upgrade. Built as **W0-8** alongside W0-5/W0-6, which already rework
  the publish path — the fidelity and dry-run guards must cover both
  targets from day one.
- The golden path (clone → one secret → compose up → submit → local
  branch review) becomes the thing the README teaches first; GitHub
  App setup becomes a separate "team operation" guide.
- Combined with Tier B (a local model endpoint), the `local` target
  yields a fully offline factory — the model-independence claim
  becomes demonstrable rather than theoretical.
- W2 is specified as a poller; no TLS termination, tunnel, or inbound
  firewall rule appears in the local deployment story. The webhook
  path, when built, must verify signatures and remain optional.
- `infra/compose/` graduates from "dev stack" to the canonical
  deployment artifact; its README becomes operator-facing install
  documentation. Factory environment isolation (dev/staging/prod for
  the factory itself) remains deferred per gap ledger #30.
- The open-source README must carry the two-persona distinction and
  the three-tier model-independence claim verbatim, so adopters and
  auditors read row 3.7 the same way.
- Local-model validation (Tier C → Tier B certification for a named
  self-hosted model) is recorded as gap ledger #31 and sequenced
  behind the eval pipeline (#27).
