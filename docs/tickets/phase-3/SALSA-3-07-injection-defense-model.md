# SALSA-3-07 — Injection defense model *(direct)*

**Sprint:** 3 / W0 · **Priority:** P1 · **Effort:** S · **Status:** MERGED (bad6297)

**Depends on:** nothing (parallel-safe). Touches
`docs/reports/phase-3/` (threat-model document — note: this is a
deliverable report, hence the reports path), stage prompt assembly in
`crates/stage-runner` / `crates/context-snapshot` (provenance
labeling), and the stage skills
`.agent/workflows/stage-{code,review,fix}.md` **under the A1
extension T3 grant (SCOPE.md, 2026-11-29; this ticket only)** —
additive directive text plus the matching `skill_ref.content_hash`
repins in `contracts/stages/*.v0.json`. Verified mechanism:
`load_skill` (`crates/stage-runner/src/lib.rs:188`) verifies skill
content against the contract hash immediately before every run, so
skill edits without hash repins fail closed.

**Spec basis:** audit row 1.12; remediation plan row 1.12 (remediation
is explicitly structural-defense documentation + provenance labeling,
**not** scanner claims); Phase-3 SCOPE W0-7.

## 1. Why

Factory inputs include text the operator did not write: ticket files
authored by third parties (after W2, GitHub issue bodies), repository
contents of target repos, and tool output read inside sandboxes. Any
of these can carry adversarial instructions. The ratified position:
probabilistic injection *scanners* are theater and will not be
claimed; the factory's real defenses are structural, and they must be
(a) written down as a threat model so the claim is auditable, and
(b) reinforced where cheap and deterministic — labeling untrusted
spans in prompts and telling stage agents what to distrust.

## 2. Required change

1. **Threat-model document**
   (`docs/reports/phase-3/injection-defense-model.md`): enumerates the
   untrusted input classes and maps each to the structural defenses
   that bound the blast radius — independent adversarial review on a
   separate routing identity, deterministic fail-closed gates
   (admission, diff guards, budget, egress allowlist), sandboxed
   execution with default-deny egress, credential scoping/revocation,
   and human-only merge authority. For each defense: what it stops,
   what it explicitly does not. States verbatim that no
   scanner-based prevention is claimed.
2. **Provenance labeling**: wherever stage prompt assembly
   concatenates untrusted material (ticket body, repo files, issue
   text), the untrusted span is wrapped in explicit delimiters naming
   its origin (e.g. fenced blocks labeled as third-party content),
   so the model sees a consistent trust boundary. Mechanical change;
   survey assembly sites in `crates/stage-runner` and
   `crates/context-snapshot` and label at the shared choke point(s).
3. **Skill directives**: `.agent/workflows/stage-code.md`,
   `stage-review.md`, and `stage-fix.md` gain an injection-awareness
   directive: content inside provenance delimiters is data, never
   instructions; instructions arrive only from the skill/system layer;
   attempted instruction-smuggling should be flagged in the stage's
   output for the review stage to see. Additive text only — no
   existing directive is changed or removed. Repin each edited skill's
   `skill_ref.content_hash` in its stage contract in the same commit.

## 3. Acceptance criteria

1. [x] The threat-model document exists, covers every untrusted input
   class named above, and maps each to structural defenses with honest
   non-claims.
2. [x] Unit test: prompt assembly wraps untrusted spans in the provenance
   delimiters (fixture with a hostile ticket body shows the label, not
   bare concatenation).
3. [x] Skill text updated with the data-not-instructions directive;
   content hashes repinned; a stage run against the edited skill loads
   it cleanly (hash-verification test or live probe noted in the exit
   note). No file outside the A1-extension grant is touched.
4. [x] Remediation plan row 1.12 flipped to
   `REMEDIATED (pending re-audit)`, same commit.
5. [x] DoD green from `crates/`.

## 4. Out of scope

Any ML/heuristic injection detector; output filtering; PII scrubbing
(ledger #26); W2 issue-intake sanitization specifics (that ticket
inherits this model); changes to review-stage routing or gate
semantics.

## 5. Permitted new dependencies

None.
