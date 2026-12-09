# Glossary — internal terms, plain language

**Going-forward rule:** no acronym or internal term appears on a
user-facing surface (site page, README intro, CLI human-readable output)
without a first-use definition or a link to this glossary. Ticket authors
cite this rule (MAMBO-3-59) from new user-facing work.

Internal documents may stay precise — ADRs, tickets, and other
engineering artifacts keep their exact vocabulary (Gate D, DAG, PRD, CAS,
DoD, decomposition, and so on); engineers benefit from the precision. But
every surface an end user reads — the website, README intros, and CLI
human-readable output — must either use the plain-language column below
or define the term at first use. The plain-language column is
**normative** for those surfaces.

This file is published at [mambo.build/glossary/](https://mambo.build/glossary/)
and is the single source of truth both surfaces draw from. Keep the two in
sync by hand — the site is a separate repository, so there is no automated
cross-repo check.

| Internal | User-facing | One-line definition |
|---|---|---|
| PRD | Requirements document | what the system should do and why |
| Gate P | Requirements review | human approves the requirements document |
| Architecture spec | Design document | component boundaries and contracts |
| Decomposition | Ticket breakdown | splitting an epic into tickets |
| DAG | Ticket plan | the tickets plus their dependency order (directed acyclic graph) |
| Gate D | Plan review | machine checks the ticket plan, then a human approves it |
| CAS | Artifact store | content-addressed storage for build artifacts |
| DoD | Quality checks | the commands every change must pass (definition of done) |
| Evidence chain | Audit log | the tamper-evident record of everything the factory did |
| TLA+ / TLC | Formal model checking | exhaustively checking a design for impossible states |
| Verify stage | Automated verification | deterministic checks run before any review |
| Mutation testing | Test-strength checking | injecting bugs to prove the tests catch them |

Source: [MAMBO-3-59](tickets/phase-3/MAMBO-3-59-plain-language-pass.md) §2.1.
