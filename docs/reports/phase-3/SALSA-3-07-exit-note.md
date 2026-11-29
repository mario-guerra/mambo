# SALSA-3-07 exit note

## Acceptance criteria

- Added the structural injection-defense threat model, including all required
  untrusted input classes, defense limits, and the explicit no-scanner claim.
- Labeled untrusted planning-stage input spans at the shared prompt-assembly
  choke point; the hostile ticket-body unit test verifies labeled delimiters
  rather than bare concatenation.
- Appended the injection-awareness directive to the code, review, and fix
  skills and repinned their stage-contract hashes.
- Updated remediation-plan row 1.12 to `REMEDIATED (pending re-audit)` with
  verification evidence.

## Definition of done outputs

The Rust formatter, workspace clippy, workspace tests, and contracts AJV suite
were run from their required directories.

## Hash repin validation

`stage_runner::tests::edited_stage_skills_load_with_their_repinned_hashes`
loads all three edited skills through `load_skill`, exercising the same
SHA-256 byte hashing and fail-closed comparison used before every stage run.
The three repins were computed over the edited skill file bytes using
`shasum -a 256`; the contracts AJV suite also validated the edited contracts.
