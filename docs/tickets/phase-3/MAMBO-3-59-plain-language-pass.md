# MAMBO-3-59 — Plain-language pass: user-facing surfaces define every term

**Sprint:** 3 · **Priority:** P1 · **Effort:** M ·
**Status:** MERGED (`e710423`) — operator lane; pipeline frozen per 2026-12-08
ruling.

**Depends on:** none.

**Spec basis:** operator direction (mario-guerra, 2026-12-08): internal
acronyms confuse end users; user-facing surfaces must use plain
language or define terms at first use.

---

## 1. Why — the operator himself had to ask what "Gate D" means

The factory's internal vocabulary (Gate D, DAG, PRD, CAS, DoD,
decomposition) is precise but opaque. Internal documents may stay
precise — ADRs are frozen and engineers benefit from exact terms — but
every surface an end user reads must either use plain language or
define the term at first use. Today the website, README, and CLI output
all assume the reader already knows the acronyms.

## 2. Required change

1. **Glossary.** A single source-of-truth glossary mapping internal
   terms to plain-language equivalents, published as a page on the site
   and as `docs/glossary.md` in the factory repo. Minimum entries (the
   plain-language column is normative for user-facing surfaces):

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

2. **Site pass.** Every user-facing page (landing, roadmap, docs pages)
   either uses the plain-language term or links the first occurrence of
   an internal term to the glossary page. The roadmap ticker and
   derivation-contract note are included.
3. **README pass.** Factory `README.md` and `crates/README.md` intros:
   first use of each internal term gets the plain-language gloss in
   parentheses or a glossary link. Deep technical sections are exempt
   once the term has been introduced.
4. **CLI pass.** `mambo --help` text and the human-readable output of
   `mambo program show` / `mambo approve dag` use the plain-language
   labels (e.g. "ticket plan (DAG)", "plan review (Gate D)"). JSON
   output fields are frozen interfaces and MUST NOT change.
5. **Going-forward rule**, recorded in the glossary header: no acronym
   or internal term appears on a user-facing surface (site page, README
   intro, CLI human output) without a first-use definition or glossary
   link. Ticket authors cite this rule from new user-facing work.

## 3. Acceptance criteria

1. [ ] `docs/glossary.md` exists with at least the table above; the
   site renders a glossary page consistent with it, and the site build
   and test suite stay green.
2. [ ] Every user-facing site page passes a term audit: no occurrence
   of `DAG`, `PRD`, `CAS`, `DoD`, `Gate D`, `Gate P` outside a
   definition context or glossary link — enforced by a test in the site
   repo's suite so it cannot regress.
3. [ ] `mambo program show` and `mambo approve dag --help` human output
   use the plain-language labels; a unit test asserts the labels. JSON
   output is byte-identical to before (tested).
4. [ ] README first-use glosses are present for every glossary term the
   README uses.
5. [ ] The going-forward rule is stated in the glossary header.

## 4. Out of scope

- Renaming Rust symbols, evidence-record fields, schema keys, config
  keys, or JSON output — machine interfaces are frozen.
- Edits to ADRs, policies, critiques, or any `.lockedfiles` glob. The
  ADR vocabulary stays as-is; the glossary is the bridge.
- Rewriting historical tickets or reports.
- New site information architecture — one glossary page plus edits to
  existing pages.

## 5. Permitted new dependencies

None.

## 6. Validation

From `crates/`: `cargo fmt --check`, `cargo clippy --workspace
--all-targets -- -D warnings`, `cargo test --workspace` all green.
From `site/`: the site test suite and static build green.

## 7. Commit

Two commits because the site is a separate repository: one in the site
repo (`MAMBO-3-59: plain-language pass — glossary page and term
audit`), then exactly one in the factory repo carrying the glossary,
README, CLI changes, and the submodule pin (`MAMBO-3-59: plain-language
pass — glossary, README and CLI labels`). No trailers. The operator
pushes site first, then factory.
