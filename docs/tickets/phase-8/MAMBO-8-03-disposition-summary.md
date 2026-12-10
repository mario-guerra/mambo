# MAMBO-8-03 — Disposition summary: the ruling carries its reason

**Sprint:** 8 · **Priority:** P1 · **Effort:** M · **Status:** READY

**Depends on:** MAMBO-8-01 (factory-floor dashboard — supplies the
index preview surface and the markdown-excerpt fallback this ticket
demotes to historical-records-only).

**Spec basis:** operator directive (2026-12-10), reviewing the
MAMBO-8-01 index previews: rejected-run previews must answer *why* at
a glance. Scraping the reason out of the rationale's Markdown is a
read-side approximation; the operator ordered the write-side fix —
"Yes draft the ticket, I need this done right."

**T3 authorization.** This ticket authorizes, with explicit operator
approval per `.lockedfiles`, exactly two locked surfaces:
`contracts/schemas/` gains the new file
`evidence-envelope.v3.schema.json`, and `contracts/tests/` gains its
conformance suite. **No existing schema or test file changes** — v0,
v1, and v2 stay frozen, following the v2 precedent (SALSA-2-14, T3
authorization E2-16). The builder cites this section in the commit
body. Any other locked-path edit = STOP and escalate.

## 1. Why

Every escalation resolution records an accountable disposition: a
ruling (accept/reject), an author, and a rationale document in the
CAS. The ruling and author are structured; **the reason is not** — it
lives only inside operator-authored Markdown. Every surface that wants
to answer "why was this rejected?" at a glance (dashboard index
previews, `mambo runs`, the MCP `get_escalation` tool) must either
fetch and scrape prose, or point the operator at the full document.
MAMBO-8-01's excerpt shaper proves the scraping ceiling: headings,
hard-wrapped bullets, and identifier noise leak through because prose
was never designed to be machine-quoted.

The fix is structural: the disposition record itself carries a
one-line, author-stated reason. Because the summary lives inside the
hash-chained evidence envelope, it is tamper-evident like every other
disposition fact — the stated reason becomes part of the accountable
record, not a display convenience.

## 2. Required change

### 2.1 Schema: `evidence-envelope.v3` (contracts/schemas — authorized)

1. New file `contracts/schemas/evidence-envelope.v3.schema.json`: v3
   is **v2 plus exactly one authorized addition** —
   `outcome.disposition.summary`, following the v2-over-v1 drafting
   pattern (duplicate document, additive change only, `$id` bumped).
2. `summary` shape: `type: string`, required on every v3
   `outcome.disposition`; single physical line (no `\n`), 1–200
   characters after trimming; plain text, not Markdown.
3. v0/v1/v2 files untouched and still accepted for **reading**
   historical records. Version is declared by the envelope's explicit
   schema-version string, never inferred from shape (existing rule,
   `crates/contracts/src/lib.rs`).

### 2.2 Contracts crate (crates/contracts)

4. `EVIDENCE_SCHEMA_VERSION_V3: &str = "evidence-envelope.v3"`
   alongside V2; the `Disposition` struct gains
   `summary: Option<String>` (`None` ⇔ pre-v3 record). Validation:
   a v3 envelope carrying `outcome.disposition` **must** have a
   summary passing the §2.1 shape; a v2 envelope **must not** carry
   one (additionalProperties stays false in v2).
5. Semantic floor beyond shape: the summary must contain more than
   the bare ruling word — `"reject"` / `"Decision: reject"` alone
   fails validation with a message telling the author to state the
   reason. (Same honesty class as the dashboard's D7 "badge never
   repeats itself" rule.)

### 2.3 Evidence append path (crates/evidence)

6. `append_disposition_resolution` requires **new** disposition
   resolutions to declare `evidence-envelope.v3` and carry a valid
   summary; it stops accepting v2 for this record kind. All read and
   chain-verification paths remain version-agnostic (the chain hashes
   bytes; old records are untouched — **no backfill, ever**: the
   chain is append-only and historical dispositions simply have no
   summary).

### 2.4 Writers — the author states the reason, nothing derives it

7. CLI: `mambo escalation resolve` gains a **required**
   `--summary "<one line>"` argument next to `--disposition-file`.
   No default, no derivation from the rationale document — an
   explicit reason is the point. Validation per §2.1/§2.2 with
   actionable errors.
8. MCP operator server: `resolve_escalation` gains a required
   `summary` parameter (tool schema description documents the shape
   rules); same validation, same error strings where practical.
9. Both writers place the summary in `outcome.disposition.summary`
   of the v3 envelope they append. The rationale document remains
   mandatory and unchanged — the summary complements the full
   accounting, it never replaces it.

### 2.5 Readers — prefer the stated reason, fall back honestly

10. `crates/runs`: the listing/read model (`DispositionFacts` or
    successor) surfaces `summary` when the disposition-bearing
    envelope carries one.
11. Dashboard (crates/dashboard): index preview panels and the run
    page's disposition card render the summary **verbatim** as the
    reason line when present; the MAMBO-8-01 Markdown excerpt shaper
    becomes the fallback for historical (pre-v3) records only. The
    existing fidelity lints keep applying to both paths.
12. MCP `get_escalation` / CLI escalation views include the summary
    in their disposition output when present.

## 3. Acceptance criteria

1. [ ] `evidence-envelope.v3.schema.json` lands as v2 + the single
   disposition-summary addition; v0/v1/v2 byte-identical to before;
   conformance suite covers: valid v3 disposition, v3 disposition
   missing summary (reject), multi-line/oversized/bare-ruling summary
   (reject), v2 envelope carrying summary (reject), historical v2
   disposition still readable.
2. [ ] contracts crate exposes V3 and validates per §2.2, including
   the bare-ruling-word floor.
3. [ ] `append_disposition_resolution` refuses a new v2 disposition
   resolution and accepts a valid v3 one (postgres-gated test);
   chain verification over a mixed v2/v3 history passes.
4. [ ] `mambo escalation resolve` requires `--summary`; missing or
   invalid values fail with the reason stated; the appended envelope
   carries it (postgres-gated test).
5. [ ] MCP `resolve_escalation` requires `summary` with identical
   validation; governance/audit behavior otherwise unchanged.
6. [ ] Dashboard: a v3-disposed run's index preview and run page show
   the summary verbatim as the reason line (fixture + lint); a pre-v3
   run still renders via the excerpt fallback (existing fixtures keep
   passing).
7. [ ] No backfill code exists; historical records unmodified
   (chain-head hash identical before/after the migration-free deploy).
8. [ ] DoD: `cargo fmt --check`, `cargo clippy --workspace
   --all-targets -- -D warnings`, `cargo test --workspace` green from
   `crates/`; DB-gated suites green against a scratch cluster.

## 4. Out of scope

- Backfilling or rewriting historical evidence records (append-only
  chain; forbidden).
- Structured summaries for **escalations** (their defects are already
  structured strings) or any other record kind.
- Changes to the Seed-3 `outcome.escalation.disposition` shape (the
  inline text/ruling protocol object) — untouched.
- Rationale-document format changes; the document stays free-form.
- Retiring the MAMBO-8-01 excerpt shaper (it is the permanent
  fallback for pre-v3 history).

## 5. Permitted new dependencies

None. No new crates, no new host tools, no new operator setup.

## Live seams

1. **New disposition round-trip** — live check: resolve one real
   escalation with `--summary` after deploy; the dashboard index
   preview shows the stated reason verbatim; evidence seq cited.
2. **Mixed-history honesty** — live check: a pre-v3 rejected run's
   preview still renders the excerpt fallback on the same index page
   as the v3 run above.

## 6. Validation

- `cargo test -p contracts` (conformance v3), `cargo test -p evidence
  -- --ignored` and `-p mambo-cli`/`-p mcp-operator` DB-gated suites
  against a scratch cluster, `cargo test -p dashboard` (fixtures +
  fidelity lints), then workspace DoD from `crates/`.
- Live seam checks above, operator-witnessed.
