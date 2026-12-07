#!/usr/bin/env bash
# brand-scrub.sh — MAMBO-7-02 denylist gate: no live SALSA identifiers.
#
# Runs `rg -i '\bsalsa\b'` across the working tree and exits nonzero on
# any match that is not covered by one of the exemption classes below.
# Every exemption is either a file-level glob (whole files that are
# recorded history or locked) or a line-level allowlist pattern
# (historical identifiers that may appear inside otherwise-live files).
# On failure the offending lines are printed verbatim.
#
# Exemption classes (rebrand-plan buckets 2 and 3 — history stays,
# locked files are never edited):
#
#   (a) Locked globs from `.lockedfiles` (bucket 3): contracts/schemas,
#       contracts/tests, docs/policies, docs/architecture/adr,
#       docs/architecture/reference-architecture.md, docs/critiques,
#       docs/tickets/phase-1, .agent/workflows, .github/workflows,
#       infra/plane-b, .gitignore, .lockedfiles, AGENTS.md. T3-locked;
#       agents must never modify them, even where they mention SALSA.
#   (b) Historical ticket files (bucket 2): docs/tickets/phase-2 through
#       phase-6 and docs/tickets/program-10. Frozen work orders; the
#       evidence chain cites them by exact content.
#   (c) Historical ticket-id citations (bucket 2), line-level:
#       `SALSA-…` / `E-SALSA-…` ids and the historical `SALSA-` ticket
#       prefix wherever cited (code comments, test names, docs), plus
#       the lowercase ticket-selector forms (`salsa-3`, `salsa-3-18`)
#       accepted by the CLI for pre-rebrand tickets. Renaming citations
#       of recorded work would falsify the audit trail.
#   (d) Quoted history (bucket 2): docs/enterprise-gap-ledger.md
#       (recorded incident narrative) and docs/critiques/ (locked and
#       also under (a)). Quotes stay verbatim.
#   (e) Frozen contract identifiers the rebrand plan keeps, line-level:
#       the `salsa-backup-manifest.v1` manifest schema (and its
#       foreign-schema test perturbations), migration identities under
#       the recorded `salsa-cli/000N` prefix (and historical `salsa-cli`
#       crate-name citations), the GitHub App name `salsa-bot`, and
#       recorded wire captures using `x-salsa-*` headers.
#   (f) Build artifacts and VCS internals: .git/, target/,
#       node_modules/, site/out/ — excluded via ripgrep's gitignore
#       handling plus the explicit globs below.
#   (g) Rebrand lineage records: documents whose subject *is* the
#       SALSA→MAMBO rename and therefore must name the old brand —
#       docs/operations/rebrand-plan.md (RATIFIED rulings),
#       docs/mambo-rebrand-plan.md (Phase B inventory),
#       docs/naming-history.md, docs/_branding/ (brand-selection
#       dossier), and the phase-7 rebrand tickets themselves. Also the
#       line-level lineage statements: "… pre-rebrand working name …"
#       in site copy, and "the CLI binary of the day" in the field
#       guide's incident narrative — each names the old brand exactly
#       once to explain a historical identifier honestly.
#   (h) Recorded run history (bucket 2): docs/reports/ (phase exit
#       notes, escalation records), docs/audit/ (dated audit records),
#       products/video-call-evaluation/docs/mambo-10-02-verified-facts.md
#       (program-10 delivery record), and site/public/evidence/
#       (recorded evidence envelopes). These document what actually
#       happened under the old name; rewriting them falsifies history.
#   (i) This script itself, which must spell the forbidden word to
#       search for it.
set -euo pipefail

cd "$(dirname "$0")/.."

# Line-level allowlist (classes c, e, and the class-g lineage
# statement). Case-sensitive on purpose: uppercase `SALSA-` is the
# ticket-id citation form; lowercase forms are enumerated exactly.
ALLOWLIST='(E-)?SALSA-|salsa-[0-9]|salsa-cli|salsa-backup-manifest\.v[0-9]|salsa-bot|x-salsa-|pre-rebrand working name|the CLI binary of the day'

MATCHES="$(
  rg -i -n --hidden '\bsalsa\b' \
    -g '!.git' -g '!.git/**' -g '!**/.git' \
    -g '!target/**' -g '!**/target/**' \
    -g '!**/node_modules/**' -g '!site/out/**' \
    -g '!contracts/schemas/**' -g '!contracts/tests/**' \
    -g '!docs/policies/**' -g '!docs/architecture/adr/**' \
    -g '!docs/architecture/reference-architecture.md' \
    -g '!docs/critiques/**' -g '!docs/tickets/phase-1/**' \
    -g '!.agent/workflows/**' -g '!.github/workflows/**' \
    -g '!infra/plane-b/**' -g '!.gitignore' -g '!.lockedfiles' \
    -g '!AGENTS.md' \
    -g '!docs/tickets/phase-2/**' -g '!docs/tickets/phase-3/**' \
    -g '!docs/tickets/phase-4/**' -g '!docs/tickets/phase-5/**' \
    -g '!docs/tickets/phase-6/**' -g '!docs/tickets/program-10/**' \
    -g '!docs/enterprise-gap-ledger.md' \
    -g '!docs/operations/rebrand-plan.md' \
    -g '!docs/mambo-rebrand-plan.md' \
    -g '!docs/naming-history.md' \
    -g '!docs/_branding/**' \
    -g '!docs/tickets/phase-7/MAMBO-7-01-rebrand-code-and-infra.md' \
    -g '!docs/tickets/phase-7/MAMBO-7-02-rebrand-docs-and-surfaces.md' \
    -g '!docs/tickets/phase-7/MAMBO-7-03-rebrand-redeploy-and-verify.md' \
    -g '!docs/reports/**' -g '!docs/audit/**' \
    -g '!products/video-call-evaluation/docs/mambo-10-02-verified-facts.md' \
    -g '!site/public/evidence/**' \
    -g '!scripts/brand-scrub.sh' \
    | { grep -Ev "$ALLOWLIST" || true; }
)"

if [ -n "$MATCHES" ]; then
  echo "brand-scrub: FAIL — live SALSA identifiers not covered by any exemption class:" >&2
  printf '%s\n' "$MATCHES" >&2
  echo "brand-scrub: $(printf '%s\n' "$MATCHES" | wc -l | tr -d ' ') offending line(s)." >&2
  exit 1
fi

echo "brand-scrub: PASS — every remaining 'salsa' match is covered by an exemption class (a)–(i)."
exit 0
