# ADR-0004: Factory identity — GitHub App with per-repo installation tokens

**Status:** Accepted · **Date:** 2026-11-15 · **Owner:** Mario Guerra
**Corpus traceability:** SF-DEC-005 (permission intersection + short-lived brokerage), SF-LIFE-007, §3.8 identity requirements, anti-pattern "copying user permissions into workloads".

## Context

The corpus's identity bar is high: workload principals distinct from users,
authority as the least-privilege intersection of requester × workload ×
workflow × resource, short-lived brokered credentials. A full token broker is
enterprise-scale work. The v1 question is: what is the smallest design that
honors the *principles* (machine principal, no user-credential inheritance,
scoped, short-lived, auditable) at n=1?

## Decision

The factory authenticates to GitHub as a **GitHub App** ("SOLO Factory"):

- **Machine principal:** all commits, branches, PRs, and comments are authored
  by the App's bot identity — never by Mario's user credentials. Factory-authored
  changes are unambiguously attributable in the audit trail.
- **Scoped authority:** the App is installed per repository with the minimum
  permission set (contents: RW, pull requests: RW, checks: RW, metadata: R).
  Stage adapters request **installation access tokens** (≤1 h TTL) scoped to the
  single target repository named in the request envelope, minted per stage, never
  persisted to disk inside agent workspaces beyond process environment lifetime.
- **Separation of duties, enforced by GitHub:** the App cannot approve its own
  PRs; human approval (per risk-tier policy) happens with Mario's user identity
  through normal GitHub review. Branch protection on target repos requires
  review per tier policy.
- **Secrets at rest:** the App private key and provider API keys live in the
  macOS Keychain / local `.env` (gitignored); never in repo, container images,
  or evidence artifacts.

## Alternatives considered

| Option | Verdict | Reason |
|---|---|---|
| Personal access token | Rejected | Inherits user-level authority — the exact anti-pattern the corpus names; no per-repo scoping; poor attribution. |
| Full token-broker service (intersection engine) | Deferred | Correct enterprise design; disproportionate at n=1. The GitHub App *is* a degenerate broker (scoped, short-TTL minting). Documented in the gap ledger with the scaling path. |
| Vault/secrets manager | Deferred | Keychain + env suffices for one operator; gap ledger notes the substitution. |

## Consequences

- Positive: "agent never holds user power" is demonstrably true and makes a
  crisp demo moment (PRs authored by the bot, approved by the human).
- Negative: the permission-intersection calculation is implicit (App scope ∩
  installation repo ∩ branch protection) rather than an explicit policy engine
  evaluation; acceptable for v1, noted in the gap ledger.
- The request envelope's `authority` block records installation id, scopes, and
  TTL so evidence shows exactly what authority each run held.
