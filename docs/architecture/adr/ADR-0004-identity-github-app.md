# ADR-0004: Factory identity — GitHub App with per-repo installation tokens

**Status:** Accepted · **Date:** 2026-11-16 (drafted 2026-11-15; the first 2026-11-16 freeze was rescinded as premature; accepted at critique round 10 — zero material findings, see [README.md](README.md) and docs/critiques/critique_10.md) · **Owner:** Mario Guerra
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
  Stage adapters request **installation access tokens** scoped to the
  single target repository named in the request envelope, minted per stage, never
  persisted to disk inside agent workspaces beyond process environment lifetime.
  **Platform fact, stated plainly: GitHub mints installation tokens with a
  fixed ~1-hour TTL and accepts no shorter-TTL parameter.** The request
  envelope's `max_credential_ttl_seconds` is therefore a *factory-enforced
  authority bound*, not a mint parameter: the credential service **actively
  revokes** the token (`DELETE /installation/token`) at stage completion or at
  the bound's expiry, whichever comes first. Worst-case exposure on enforcement
  failure is the platform's fixed TTL — and that failure is never silent: a
  failed revocation call is a security event (page the operator) and a typed
  policy exception in the request's evidence envelope, so the evidence cannot
  claim a bound that was not enforced. Mint and revocation actuals are recorded
  as audit rows in the attribution store (ADR-0007). Two Phase-1 conformance
  checks make this real (named in ADR-0007's verification-tooling list): mint a
  token, revoke it, assert the platform rejects it afterward; and assert
  **every mint audit row** has a matching revocation row or a recorded
  exception — quantified over the mint rows themselves, so the check's
  domain comes from the same store it audits instead of an honor-system
  "mutating stage" classification no recorded data defines.
- **Separation of duties — enforced by GitHub in v1, with the end-state
  shift stated now.** The App cannot approve its own PRs; human approval
  happens with Mario's user identity through normal GitHub review.
  **Platform fact: branch protection and rulesets are configured per branch,
  not per PR content.** GitHub cannot express "require review for T2/T3 but
  not T0" — tier is a property of the factory's request, invisible to the
  platform — and merge bypass is granted per *actor*, all-or-nothing. So:
  in v1, required review is on **unconditionally** for every protected
  target branch and the App holds no bypass; GitHub enforces human review
  for every tier, including T0. The day T0 auto-merge activates
  (risk-tiers), the merge actor must be granted ruleset bypass, and from
  that moment GitHub no longer enforces review for *any* PR that actor
  merges — the enforcer becomes the factory's own policy engine. That trust
  shift is accepted only with its tripwire: **any bypass merge whose
  evidence envelope records tier ≠ T0 or lacks a policy-decision record is
  a security event** — bypass revoked, merge reverted, ratchet frozen.
  Recorded in the gap ledger (#21); autonomy's first activation is exactly
  when an enterprise reviewer looks hardest, so this is stated in
  collateral, not discovered in an audit.
- **Secrets at rest, separated from agent reach:** the App private key and
  provider API keys live in the **operator's** macOS Keychain / local `.env`
  (gitignored); never in repo, container images, or evidence artifacts.
  Critically, the macOS execution plane's worker runs as a **dedicated OS user
  account with its own login Keychain** (ADR-0005): agents on plane B execute
  in a user context that has *no access* to the Keychain holding the App
  private key, code-signing identities, or provider keys. An agent one
  `security find-generic-password` away from the factory's root identity is
  not isolation; user-account separation is the v1 mechanism that makes the
  claim true.
- **Code-signing identities stay with the human:** default iOS stages build
  **unsigned, simulator-only** targets and never touch signing identities.
  Any stage requiring signing is risk-tier T3 and human-attended; signing
  identities are never provisioned into the worker user's context.

## Alternatives considered

| Option | Verdict | Reason |
|---|---|---|
| Personal access token | Rejected | Inherits user-level authority — the exact anti-pattern the corpus names; no per-repo scoping; poor attribution. |
| Full token-broker service (intersection engine) | Deferred | Correct enterprise design; disproportionate at n=1. The GitHub App *is* a degenerate broker (scoped minting with revocation-enforced authority bounds — the platform's fixed ~1 h TTL cannot be shortened at mint). Documented in the gap ledger with the scaling path. |
| Vault/secrets manager | Deferred | Keychain + env suffices for one operator; gap ledger notes the substitution. |

## Consequences

- Positive: "agent never holds user power" is demonstrably true and makes a
  crisp demo moment (PRs authored by the bot, approved by the human).
- Negative: the permission-intersection calculation is implicit (App scope ∩
  installation repo ∩ branch protection) rather than an explicit policy engine
  evaluation; acceptable for v1, noted in the gap ledger.
- The request envelope's `authority` block records installation id, scopes, and
  the revocation-enforced authority bound; what each run *actually* held is
  shown by the mint/revocation audit rows plus any recorded
  revocation-failure exception — never by the declared bound alone.
