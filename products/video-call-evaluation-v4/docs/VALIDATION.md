# Validation status — video-call-evaluation-v4 (C15)

This document records validation status without conflation. It keeps three
distinct things separate:

1. **Deterministic merge evidence** — reproducible, credential-free,
   hardware-free checks that run in the merge tree.
2. **Pending live work** — operator-run live validation that has not been
   executed at merge.
3. **Later committed live outcomes** — the only records that can establish a
   live-validation result, and the only place a live-success claim may exist.

**Current live-validation status at merge: pending (`status: "pending"`,
`result: "not_run"`).** No live-validation run has been executed for this merge
tree, no `executed` live-outcome record exists, and no live-success claim is
made by this document, `docs/runbook.md`, `docs/checklist.md`, or any merge
artifact. Deterministic merge evidence is not a live outcome.

## 1. Deterministic merge evidence

Deterministic merge evidence is produced without provider credentials, live
provider network sessions, participant hardware, or operator authorization. It
is necessary preparation for the live-validation procedure, but it is not a
live-validation outcome and must never be recorded as one.

### 1.1 Registered repository checks

Run from `products/video-call-evaluation-v4/` after the deterministic install
`pnpm install --frozen-lockfile --ignore-workspace`:

| Command | What it establishes deterministically |
| --- | --- |
| `pnpm run build` | The production Next.js build compiles the product routes and components. |
| `pnpm run test` | The committed Vitest suite passes, including route, domain, component, probe, and live-outcome schema suites. |
| `pnpm run lint` | `eslint . --max-warnings=0 && tsc --noEmit` completes without lint or type errors. |

### 1.2 Probe and schema validation commands

These are the committed probe and schema-validation commands. None of them
performs a live validation except `pnpm run probe:non-dry-run`, and that command
fails closed before any provider or capture boundary until all required live
configuration is supplied under explicit operator authorization. At merge it is
exercised only as a fail-closed check with configuration absent.

| Command | What it establishes deterministically | Live at merge? |
| --- | --- | --- |
| `pnpm run probe:dry-run` | Credential-free dry run over mocked provider and browser boundaries: a `test`-mode provider transport with an injected in-memory socket factory and a `BrowserCaptureAdapter` with injected media devices, page-hide target, and deterministic clock. Exits `0` and prints a fixed-shape, non-secret summary using `test-placeholder` as the session id. | No — no credentials, hardware, network, filesystem write, or ambient clock. |
| `pnpm run probe:non-dry-run` | Fail-closed live-probe guard. With configuration absent it exits non-zero with a typed guard code (`OPERATOR_INTENT_REQUIRED`, `PROVIDER_CONFIGURATION_INVALID`, or `PROVIDER_CREDENTIAL_UNAVAILABLE`) before importing/constructing adapters, records zero network and capture calls, and prints no secret. It is the guarded live path only after `MAMBO_LIVE_PROBE_OPERATOR_INTENT=confirm-live-probe`, a configuration accepted by `validateProviderFactsRegistry`, and a non-blank `OPENAI_API_KEY` are supplied. | No at merge — fails closed without configuration. |
| `pnpm run probe:schema:positive` | Positive schema-validation command: applies the committed strict schema `docs/live-outcome.schema.json` to the conforming pending example `docs/live-outcome.pending.example.json`. Exits `0` only when the document conforms. | No — deterministic schema validation. |
| `pnpm run probe:schema:negative` | Negative schema-validation command: applies the same validator to a deliberately invalid pending record claiming `result: "passed"` and exits `0` only when it is rejected. | No — deterministic schema validation. |

### 1.3 Committed schema and pending artifacts

- `docs/live-outcome.schema.json` — strict JSON Schema draft 2020-12
  (`$id: https://software-fab.dev/schemas/live-outcome.v1.schema.json`) and
  the sole record format for a later live outcome. It requires
  `schema_version: "live-outcome.v1"`, `status`, and `result`, rejects unknown
  properties, forbids `executed_at` and `evidence` on pending records, and
  requires `executed_at` and a non-empty `evidence` array on executed records.
- `docs/live-outcome.pending.template.json` — the pending merge-state template;
  it validates with `status: "pending"` and `result: "not_run"` and carries no
  execution timestamp or evidence reference.
- `docs/live-outcome.pending.example.json` — the conforming pending example; it
  also validates with `status: "pending"` and `result: "not_run"` and carries no
  execution timestamp or evidence reference.

### 1.4 Verification record at merge

Observed on the merge tree being committed:

| Command | Observed result |
| --- | --- |
| `pnpm run probe:dry-run` | exit `0`; summary has `providerMode: "test"`, `sessionId: "test-placeholder"`, microphone/camera/screen capture states, and stopped confirmations |
| `pnpm run probe:non-dry-run` (configuration absent) | exit non-zero; `NON_DRY_RUN_GUARD_FAILED` with `code: "OPERATOR_INTENT_REQUIRED"` and empty violations |
| `pnpm run probe:schema:positive` | exit `0`; `{ "command": "validate-schema", "valid": true }` |
| `pnpm run probe:schema:negative` | exit `0`; `{ "command": "validate-schema-reject", "rejected": true, ... }` |
| `pnpm run test` | exit `0`; 23 test files and 1418 tests passed |
| `pnpm run lint` | exit `0`; no eslint warnings or TypeScript errors |
| `pnpm run build` | exit `0`; production build compiled and routes generated |

### 1.5 What deterministic merge evidence does not prove

Deterministic merge evidence does not prove that real provider transport,
attestation renewal/revocation, provider privacy configuration, real hardware
capture, warning/cutoff at real duration or spend, settlement, evaluation, or
retention behave correctly in a live run. Those are pending live work
(section 2) and can be established only by a later committed live outcome
(section 3). A passing dry run, schema command, unit test, lint, or build is
never a live-validation success.

## 2. Pending live work

**Current status: pending (`status: "pending"`, `result: "not_run"`).** At merge
no operator-authorized live run has been executed, no real provider credential
or live provider session has been used, no participant or operator hardware has
been used, and no executed live-outcome record exists.

The merge-state artifacts for this pending status are
`docs/live-outcome.pending.template.json` and
`docs/live-outcome.pending.example.json`: both carry `status: "pending"` and
`result: "not_run"` and cannot represent live success.

The sixteen required live-validation topics are all pending:

| Required live-validation topic | Merge status |
| --- | --- |
| Readiness | pending — not run |
| Attestation renewal and revocation | pending — not run |
| Provider privacy configuration | pending — not run |
| Realtime transport | pending — not run |
| Microphone | pending — not run |
| Camera | pending — not run |
| Screen | pending — not run |
| Visual sampling | pending — not run |
| Warning | pending — not run |
| Cutoff | pending — not run |
| Recovery | pending — not run |
| Failure surfaces | pending — not run |
| Settlement | pending — not run |
| Evaluation | pending — not run |
| Retention | pending — not run |
| Document truthfulness (product-document truthfulness) | pending — not run |

The operator procedure for this pending work is `docs/runbook.md`; the explicit
per-topic PASS/FAIL observation record is `docs/checklist.md`. Pending live work
requires the prerequisites in the runbook, including re-verified current
provider facts, explicit operator authorization, a credential supplied only to
the operator process, and a bounded duration and spend cap. At merge the
recorded provider facts remain `unverifiable` with their capabilities disabled,
and no live credential, attestation, configured provider project, or operator
hardware is present.

Pending live work is not a failure and is not validation: it is simply not
executed, and its status is pending.

## 3. Later committed live outcomes

The sole record format for a later live outcome is the committed strict schema
`docs/live-outcome.schema.json` (`live-outcome.v1`). A live-success claim may
exist only in a later committed record of that schema; no merge artifact,
deterministic check, pending template, or pending example can supply one.

A later live-outcome record that establishes an outcome has:

- `schema_version`: `"live-outcome.v1"`;
- `status`: `"executed"`;
- `result`: `"passed"` or `"failed"` (never `"not_run"`);
- `executed_at`: a strict ISO-8601 UTC instant ending in `Z` (no numeric
  offset, at most millisecond precision);
- `evidence`: a non-empty array of committed evidence references, each with
  exactly `recorded_at` (strict UTC instant), `path` (product-root-relative
  committed artifact path), and `sha256` (`sha256:` plus 64 lowercase
  hexadecimal characters).

A pending record is deliberately restricted by the schema: it must use
`schema_version: "live-outcome.v1"`, `status: "pending"`, and
`result: "not_run"`, must not carry `executed_at` or `evidence`, and cannot
claim a pass or a fail. The positive and negative schema-validation commands
(`pnpm run probe:schema:positive` and `pnpm run probe:schema:negative`) exercise
this same validator and demonstrate that a pending record claiming success is
rejected.

A later committed live outcome is produced only by the authorized operator run
described in `docs/runbook.md` and recorded with the per-topic observations in
`docs/checklist.md`. Until such a committed `executed` record exists, the
validation status remains pending and no live-success claim may be made. A
committed `executed` record with `result: "failed"` records a failed live
outcome; it is not a success.

**No later committed live outcome exists at merge.**
