# SALSA-3-02 — Secret and dependency scanning: CI + publish admission

**Sprint:** 3 / W0 · **Priority:** P0 · **Effort:** M · **Status:**
MERGED (2c5e7cc; AC1 red/green CI run URLs pending operator push — see
exit note)

**Depends on:** SALSA-3-01 (CI exists), SALSA-3-05 (admission guard
seam exists; this ticket plugs scanners into it). Touches
`.github/workflows/*` **under the Amendment A1 T3 exception** (this
ticket and SALSA-3-01 only), repository root (`deny.toml`,
`.gitleaks.toml` if needed), `crates/gh` (admission).

**Spec basis:** audit rows 1.9 and 1.13; remediation plan rows 1.9 /
1.13; Phase-3 SCOPE W0-2.

## 1. Why

Verified facts: no gitleaks, cargo-deny, or cargo-audit configuration
exists anywhere in the repository, and CI runs no scanner. Two
distinct exposures:

- **Factory repo hygiene (CI)**: a secret committed to this repo, or a
  dependency with a known advisory / disallowed license / unknown
  registry, lands silently.
- **Generated-output hygiene (admission)**: a factory-produced result
  tree could introduce a credential or a malicious dependency into a
  target repository; review is probabilistic, so the backstop must be
  deterministic and fail-closed — same posture as the SALSA-3-05
  guards, same seam.

## 2. Required change

### Part A — CI (factory's own repo)

1. gitleaks over the full tree on every PR/push (workflow job
   alongside SALSA-3-01's; pin the action/binary version).
2. cargo-deny from `crates/` with a committed `deny.toml` covering
   advisories, sources, and licenses. Start the policy honest: bans
   that currently pass, documented allowances where the existing tree
   requires them (recorded in the exit note, not silently ignored).

### Part B — publish admission guards (both targets)

3. **Secret guard**: at publish admission, scan the files
   added/modified between pinned base and result tree with the same
   gitleaks ruleset; any finding refuses publication naming path and
   rule id (never the matched secret content).
4. **Dependency guard**: when the delta touches a Cargo manifest or
   lockfile, run cargo-deny's advisory check against the result tree's
   manifest state; failures refuse. Non-Rust manifests are out of
   scope for W0 (note the limit in the exit note — honest-claims
   rule).
5. Both guards sit in the SALSA-3-05 admission framework, so they
   apply identically to `local` and `github` targets, and are
   rehearsable by SALSA-3-06 dry-run once it lands.

## 3. Acceptance criteria

1. [ ] CI: both scanner jobs green on the ticket branch; a seeded fake
   secret on a scratch branch turns gitleaks red (run URL in exit
   note; scratch branch deleted).
2. [x] Admission tests: a result tree introducing a seeded fake secret
   refuses, naming path + rule, redacting content; a manifest change
   matching a known advisory fixture refuses; clean trees pass.
3. [x] Scanner availability is fail-closed at admission: if the scanner
   binary/config is missing where the guard must run, publication
   refuses (a missing scanner must not become a silent skip).
4. [x] Remediation plan rows 1.9 and 1.13 flipped to
   `REMEDIATED (pending re-audit)`, same commit.
5. [x] DoD green from `crates/`.

## 4. Out of scope

Secret scanning of model/stage **prompts** (W0-7 territory); PII
scrubbing (gap ledger #26); non-Rust dependency ecosystems; GitHub
secret-scanning/Dependabot console settings (operator action);
history rewriting for any past leak (none known).

## 5. Permitted new dependencies

`gitleaks` and `cargo-deny` as **pinned external tools** (CI installs;
local DoD documents the install in the README of `crates/` or the
compose README). No new Rust workspace crates; invoking the tools as
subprocesses from the admission guard is the expected shape. Anything
else = escalate.
