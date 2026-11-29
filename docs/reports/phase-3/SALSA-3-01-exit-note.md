# SALSA-3-01 exit note

## Acceptance criteria

- **AC1 — met.** `.github/workflows/rust-ci.yml` runs on every pull request and pushes to `main`, declares `contents: read`, uses major-pinned checkout/cache/Node actions, invokes Cargo and rustup from `crates/` so the checked-in `rust-toolchain.toml` selects the toolchain, caches Cargo data, and gates formatting, Clippy, workspace tests, and the ajv invariant suite in separate jobs.
- **AC2 — pending operator CI trigger.** This environment cannot push a scratch branch or trigger remote GitHub Actions. No remote run URL exists yet.
- **AC3 — pending operator CI trigger.** This environment cannot push the ticket branch or trigger remote GitHub Actions. No remote green-run URL exists yet.
- **AC4 — implemented, pending operator URLs.** Remediation-plan rows 1.14 and 3.10 are `REMEDIATED (pending re-audit)` and identify the workflow plus local evidence; their red/green run URLs await the operator triggers below.
- **AC5 — met.** All local DoD commands and the ajv suite passed.

## Local validation

Run from `crates/`:

```shell
cargo fmt --check
# PASS (exit 0)

cargo clippy --workspace --all-targets -- -D warnings
# PASS: Finished `dev` profile [unoptimized + debuginfo] target(s) in 2m 08s

cargo test --workspace
# PASS (exit 0; unit, integration, and doc tests completed)
```

Run from `contracts/tests`:

```shell
npm ci && npm test
# PASS: 71 passed, 0 failed
# PASS: 71 passed, 0 failed
# PASS: 48 passed, 0 failed
# PASS: 5 passed, 0 failed
```

Workflow-local review:

```shell
ruby -e "require 'yaml'; YAML.load_file('.github/workflows/rust-ci.yml'); puts 'YAML parse: PASS'"
# YAML parse: PASS

# Required trigger, permission, action pin, cache, and four-leg assertions
# Workflow static assertions: PASS
```

`actionlint` was not installed; `npx --yes actionlint` has no executable package. The YAML parse and static assertions were performed locally, and each workflow command was independently run above.

## Operator CI evidence procedure

Use a scratch branch and draft pull request to obtain AC2's deliberately red Clippy run. Paste the failing Actions URL here and in the remediation-plan evidence cells, then close and delete the scratch PR and branch:

```shell
git switch -c salsa-3-01-ci-red
printf '\nfn salsa_ci_red_probe() { let unused = 1; }\n' >> crates/salsa-cli/src/main.rs
git add crates/salsa-cli/src/main.rs
git commit -m "ci: prove Rust CI fails on warnings"
git push -u origin salsa-3-01-ci-red
gh pr create --draft --base main --head salsa-3-01-ci-red --title "CI red-run evidence" --body "Deliberate Clippy warning for SALSA-3-01 evidence."
# Capture the failing Actions URL from the draft PR checks (the unused variable fails Clippy with -D warnings).
gh pr close salsa-3-01-ci-red --delete-branch
git switch build/salsa-3-01
git branch -D salsa-3-01-ci-red
```

Use a draft pull request from the ticket branch to obtain AC3's green run, then paste the passing Actions URL here and in the remediation-plan evidence cells. Keep this PR open for review and merge:

```shell
git push -u origin build/salsa-3-01
gh pr create --draft --base main --head build/salsa-3-01 --title "SALSA-3-01: Rust CI: DoD on every PR and push" --body "SALSA-3-01 implementation."
# Capture the passing Actions URL from the draft PR checks.
```
