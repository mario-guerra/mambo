# ADR conventions

## Process honesty at n=1

These ADRs are authored, reviewed, and accepted by a single operator with an
AI architect. There is no committee to simulate. What stands in for
independent review:

- **Independent critique:** each ADR batch is roasted by a separate model
  session with a fresh context (the factory's own critique discipline applied
  to its own design docs). Material findings force a revision before
  acceptance. Phase 0 ADRs were revised against such a critique on 2026-11-15.
- **Batch dates:** ADR-0001 through ADR-0008 share one acceptance date because
  they were produced and revised as the Phase 0 package, not because eight
  decisions were made in one sitting.

## Lifecycle

- **Status values:** `Proposed` → `Accepted` → (`Superseded by ADR-NNNN` |
  `Amended <date>`).
- ADRs are never edited to say something different after acceptance; material
  changes produce a superseding ADR or a dated **Amendment** section appended
  to the original. Typo/clarity fixes are allowed and noted in git history.
- Every ADR cites corpus traceability IDs (SF-DEC/SF-ORCH/SF-Q/SF-CON) where
  the private evidence corpus informed the decision.
- ADR files are risk-tier T3 (see `docs/policies/risk-tiers.md` and
  `.lockedfiles`): agents may propose changes, only the human merges them.

## Index

| ADR | Decision |
|---|---|
| ADR-0001 | Durable orchestration via Restate |
| ADR-0002 | Control plane in Rust |
| ADR-0003 | Agent runtime: supervised headless CLI agents + versioned skills |
| ADR-0004 | Identity: GitHub App, scoped installation tokens |
| ADR-0005 | One control plane, two execution planes (Linux containers + macOS) |
| ADR-0006 | Thin model gateway (routing, budgets, attribution) |
| ADR-0007 | Observability: evidence / OTel / economics, separated |
| ADR-0008 | Token efficiency: minimum viable context |
