# SF-1-09: `solo evidence <request_id>` retrieval CLI

**Sprint:** 2 · **Priority:** P1 · **Effort:** S · **Status:** DEFERRED UNTIL SF-1-05

## 1. Overview

The retrieval path the package promises: PR comments (Phase 2) end with
"request id + envelope content hash" as a reference, resolved via
`solo evidence <request_id>` — the store itself is never exposed. Build the
CLI now so the reference is honest the day the first comment renders.

## 2. Technical

Spec: ADR-0007 (reference-not-hyperlink, "resolved via the factory CLI");
ref-arch §5 (read surface).

- `solo evidence <request_id>`: fetch all evidence records for the
  request (SF-1-05 read API), print the envelope JSON pretty-printed to
  stdout; `--raw` prints the stored bytes verbatim; `--hash` prints
  `seq`, `record_hash`, `prev_record_hash` per record and nothing else.
- `--verify` flag: before printing, verify the chain links covering the
  returned records (reuse SF-1-06 logic) and print verification status to
  stderr — retrieval never silently serves from a broken chain; a failed
  verification prints the envelope anyway with a loud warning and exits
  nonzero (evidence access must not be deniable by breaking the chain).
- Unknown request id: clear error, exit 2. Connection settings shared
  with the other `solo` subcommands (one config path).

## 3. Validation

- Integration test: append fixture envelopes, retrieve by request id,
  assert `--raw` bytes equal inserted bytes exactly; `--verify` on a
  corrupted chain exits nonzero but still prints.

## 4. Acceptance criteria

- [ ] All four modes (default, `--raw`, `--hash`, `--verify`) tested.
- [ ] `--raw` output byte-identical to stored bytes.
- [ ] Exit codes: 0 ok, 1 verification failure, 2 not found.
- [ ] Read-only connection; the CLI cannot write.

## 5. Dependencies

- Blocked by: SF-1-05 (read API), reuses SF-1-06 verification logic
  (coordinate if landing first — verification can arrive with SF-1-06).

## 6. Cross-boundary impact

Phase 2's renderer cites this command verbatim; the command name and
argument shape are frozen once merged (ADR-0007 names them).

## 7. Permitted new dependencies

`clap` (if not already present from SF-1-06); nothing else.

## 8. Out of scope

Any HTTP exposure of evidence; rendering/markdown output (Phase 2
renderer); filtering/query flags beyond the four modes.
