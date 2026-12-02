# Epic: Self-serve evidence explorer

## Problem

Operators audit factory runs by hand-decoding evidence envelopes with
`salsa verify` and ad-hoc SQL. Every audit question ("which requests
overshot budget last week?", "who approved this plan?") costs minutes of
manual chain-walking, and non-operator stakeholders cannot answer any of
them without shell access to the factory host.

## Goals

- Stakeholders can browse evidence chains for any terminal request from a
  read-only surface without shell access.
- Common audit questions (outcome, spend vs. budget, approvals and their
  digests, escalation defects) are answerable in under a minute.
- The surface is strictly read-only: it consumes the existing evidence
  chain and CAS, and introduces no new write path.

## Non-goals

- No new approval or mutation surface; ratification stays in the CLI.
- No changes to the evidence schema or chain semantics.

## Constraints

- Must reuse the existing `crates/evidence` validation path; never
  reimplement envelope parsing.
- Read-only database credentials only; deployable on the existing
  factory host.

## Budget envelope

Total program budget: $40 USD across all planning and execution requests
derived from this epic.
