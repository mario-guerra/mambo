# SALSA-3-06 — Publish dry-run

**Sprint:** 3 / W0 · **Priority:** P1 · **Effort:** S · **Status:**
MERGED (b3f2f8c — `salsa publish --dry-run` runs the identical
read-only admission + guard/branch-probe prefix for both targets and
renders intent instead of executing; zero-side-effect proofs + live
rehearsal in the exit note; remediation row 1.7 REMEDIATED. W0 chain
complete).

**Depends on:** SALSA-3-05, SALSA-3-08 (both merged). Touches
`crates/gh`, `crates/salsa-cli`.

**Spec basis:** audit row 1.7 (disputed ❌→⚠️; residue = publish
rehearsal — see remediation plan "context corrections"); remediation
plan row 1.7; Phase-3 SCOPE W0-6.

## 1. Why

The audit asked for pipeline dry-run; the remediation plan disputes
the ❌ because execution is already side-effect-free until the separate
`salsa publish` verb. The honest residue: the publish step itself is
not rehearsable. An operator should be able to see exactly what a
publication **would** do — branch name, target, commit message, file
delta, PR title/body or local review instructions, evidence-envelope
comment — with a guarantee of zero side effects, before running the
real thing.

## 2. Required change

1. `salsa publish --dry-run <request-id>`: runs every read-only step
   of the real path — evidence-chain verification, admission checks
   including the SALSA-3-05 guards, target resolution (works for both
   `local` and `github` targets from SALSA-3-08), tree validation and
   digest — then **renders** instead of executes: branch name, base,
   file-level delta (adds/modifies/deletes with declarations), commit
   message, and the PR title/body + evidence-envelope comment
   (`github`) or review instructions (`local`).
2. **Zero side effects, provable**: no credential mint (no
   `credential_mints` row — the verification evidence the remediation
   plan names), no git push, no `GitHubApi` write call, no publication
   record, no evidence append. Dry-run of a request that would
   **refuse** shows the refusal (that is the point: rehearse the
   failure before burning a publish attempt).
3. `--json` output alongside human-readable, consistent with existing
   CLI verbs.

## 3. Acceptance criteria

1. [x] Tests: dry-run of a publishable request renders all fields and
   leaves mint table, publication table, evidence chain, and the
   target repository untouched (assert row counts/refs before ==
   after); dry-run surfaces admission refusals (guard fixture from
   SALSA-3-05) without side effects; works against both targets.
2. [x] A live rehearsal pasted in the exit note: `salsa publish --dry-run`
   against a real past request id, plus
   `select count(*) from credential_mints` unchanged before/after.
3. [x] Remediation plan row 1.7 flipped to
   `REMEDIATED (pending re-audit)`, noting the dispute's residue
   framing, same commit.
4. [x] DoD green from `crates/`.

## 4. Out of scope

Whole-pipeline simulation; cost estimation of a would-be run;
interactive confirmation flows; changing real-publish behavior in any
way beyond extracting shared render code.

## 5. Permitted new dependencies

None.
