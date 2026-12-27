# Rehearsal v5 validation artifacts

This directory holds the C1 validation artifacts for MAMBO-57569-04:
deterministic merge-time evidence, the pending live-validation package, and
the contract for live outcomes that may be committed only after an operator
runs the live checks.

The three stages below are deliberately separate. A pending artifact never
counts as evidence that a live run succeeded, and a merge-time file never
claims a live outcome.

## 1. Deterministic merge evidence (committed at merge)

Merge-time evidence is produced offline, without provider credentials or
capture hardware, and is reproducible from the committed tree.

Registered product commands (`config/test-commands.v2.toml`, v5 block):

```text
pnpm install --frozen-lockfile --ignore-workspace
pnpm run build
pnpm run test
pnpm run lint
```

Deterministic checks committed with this work:

- `tests/validation.test.ts` exercises the dry-run probe, the fail-closed
  live probe, schema validation (positive and negative fixtures), and the C1
  hygiene scanner. It also asserts the process exit codes of every probe
  command.
- `scripts/probes/dry-run.mjs` runs the credential-free dry-run probe over
  the golden fixtures (`lib/contracts/fixtures.ts`) through the real C1
  pipeline: mocked provider/browser boundaries -> `EvidenceStore.validateAndAppend`
  for all four evidence kinds -> `Evaluator.evaluate` report generation ->
  `RetentionScheduler.sweep` expiry and idempotence.
- `scripts/probes/validate-live-outcome.mjs` validates the pending example,
  the pending template, and an inline synthetic object, and rejects every
  committed negative fixture with exit code 1. The positive and negative
  commands are:

```text
node scripts/probes/validate-live-outcome.mjs docs/validation/live-outcome.pending.example.json
node scripts/probes/validate-live-outcome.mjs scripts/probes/fixtures/live-outcome.invalid.pending-live-success.json
```

- Validator dependency decision: no JSON Schema validator was registered for
  this product (its manifest declared none; the only lockfile `ajv@6.15.1`
  entry is a transitive ESLint toolchain dependency and cannot compile draft
  2020-12). Exactly one dev-only dependency, `ajv@8.20.0`, was added to
  `package.json` and `pnpm-lock.yaml`.
- Existing C1 suites (`tests/evidence.test.ts`, `tests/evaluation.test.ts`,
  `tests/presentation.test.tsx`, `lib/retention/retention.test.ts`,
  `lib/observability/observability.test.ts`) and the evidence-lane report
  `docs/validation/c1-verified-facts.md` remain the deterministic evidence for
  their lanes.

Merge-time evidence is **not** live-validation success: no live run is
executed at merge and no live-success claim is committed here.

## 2. Pending live work (committed, not executed at merge)

The live-validation package is committed in a pending state only:

| Artifact | Purpose |
| --- | --- |
| `docs/validation/live-outcome.schema.json` | Strict JSON Schema draft 2020-12 with `additionalProperties: false` and explicit pending-versus-executed fields. |
| `docs/validation/live-outcome.template.json` | Pending-only template for a future operator outcome. |
| `docs/validation/live-outcome.pending.example.json` | Conforming pending example; `status: "pending"`, `executed: false`, `liveSuccess: false`, every check `pending`. |
| `scripts/probes/fixtures/live-outcome.invalid.*.json` | Negative fixtures that the schema validation command must reject. |
| `docs/validation/runbook.md` | Operator procedure for the later live run. |
| `docs/validation/checklist.md` | Operator checklist to complete before committing a live outcome. |
| `scripts/probes/live.mjs` | Fail-closed live probe; validates all required configuration before any network or capture call and never echoes credential values. |

The live probe requires these configuration keys (names only; values are
operator-supplied and never committed):

- `REHEARSAL_PROVIDER_API_KEY`
- `REHEARSAL_PROVIDER_ATTESTATION`
- `REHEARSAL_PROVIDER_DEPLOYMENT_CONFIG`
- `REHEARSAL_PROVIDER_VERIFY_KEY_BASE64`
- `REHEARSAL_LIVE_CAPTURE_CONSENT` (must be `true`)

With any key absent or malformed, `node scripts/probes/live.mjs` exits
non-zero with a fail-closed message naming only the offending keys, before
any network or capture boundary is called.

## 3. Later committed live outcomes (not present at merge)

A live outcome may be produced only after an operator executes the runbook in
a configured live environment. The resulting record:

- conforms to `docs/validation/live-outcome.schema.json`;
- carries `status: "executed"`, `executed: true`, a server `executedAtServer`
  timestamp, `pendingReason: null`, and one `passed`/`failed` status per
  check;
- is validated with `node scripts/probes/validate-live-outcome.mjs <file>`
  before it is committed (exit code 0 required);
- contains no credential value, raw media, or transcript content;
- is committed later under `docs/validation/live-outcomes/` in a separate
  change authored after the live run.

No file in this merge commit is a committed live outcome, and the pending
example/template cannot be read as one: their `executed` and `liveSuccess`
fields are `false` and their check statuses are `pending`.

## 4. C1 integration notes for I0

I0 owns vertical integration (`app/page.tsx`, `components/RehearsalApp.tsx`,
live API route wiring, and `tests/e2e/**`). It consumes C1 without
reinterpreting or weakening these seams:

- Presentational components: `components/setup/SetupView.tsx`,
  `components/interview/InterviewView.tsx`, `components/report/ReportView.tsx`,
  and `components/states/index.ts` (`StateView`, `AlertCard`, `SourceBadge`,
  label/format helpers). They accept typed props and callbacks only; I0 wires
  state and routes around them.
- `SetupView` is the sole renderer of `provider_blocked`. I0 must not render
  a second `provider_blocked` notice or duplicate state surfaces.
- Domain seams: `lib/evidence` (`createInMemoryEvidenceStore`,
  `InMemoryTransmissionProofRegistry`), `lib/evaluation`
  (`createEvaluator`, `createInMemoryReportStore`, `RuleBasedFairnessGuard`),
  `lib/retention` (`createRetentionScheduler` and the retention store
  factories), and `lib/observability` (`createAllowlistLogger`,
  `createInMemoryMetrics`). I0 constructs these through their injected
  dependencies; it does not bypass their validation.
- Contracts: import symbols verbatim from `lib/contracts/`; no local seam
  redeclaration and no edits to `lib/contracts/**`.
- Hygiene: C1-owned files (`lib/evidence/**`, `lib/evaluation/**`,
  `lib/retention/**`, `lib/observability/**`, `components/setup/**`,
  `components/interview/**`, `components/states/**`, `components/report/**`,
  `scripts/probes/**`) import none of the session, relay, capability, spend,
  readiness, provider-facts, or app-api paths, and contain no placeholder
  success labels. `tests/validation.test.ts` enforces this scan.
- Validation boundary: I0 must leave the pending schema/template/example and
  live-outcome artifacts pending; it must not commit a live-success claim or
  execute live probes at merge. Live outcomes are recorded later through the
  runbook and checklist.
- Registered commands remain those in `config/test-commands.v2.toml` for
  `products/video-call-evaluation-v5`; this work changes no registration.

## 5. Validation run record

The deterministic commands were executed from
`products/video-call-evaluation-v5` in the registered order:

```text
$ pnpm install --frozen-lockfile --ignore-workspace
exit 0

$ pnpm run build
exit 0

$ pnpm run test
exit 0 (12 test files, 445 tests passed)

$ pnpm run lint
exit 0

$ node scripts/probes/dry-run.mjs
exit 0

$ node scripts/probes/validate-live-outcome.mjs docs/validation/live-outcome.pending.example.json
valid: docs/validation/live-outcome.pending.example.json
exit 0

$ node scripts/probes/validate-live-outcome.mjs scripts/probes/fixtures/live-outcome.invalid.pending-live-success.json
invalid: scripts/probes/fixtures/live-outcome.invalid.pending-live-success.json
  /liveSuccess [const] must be equal to constant
  / [if] must match "then" schema
exit 1

$ node scripts/probes/live.mjs
live probe failed closed: missing required configuration: REHEARSAL_PROVIDER_API_KEY, REHEARSAL_PROVIDER_ATTESTATION, REHEARSAL_PROVIDER_DEPLOYMENT_CONFIG, REHEARSAL_PROVIDER_VERIFY_KEY_BASE64, REHEARSAL_LIVE_CAPTURE_CONSENT
exit 1
```

The live probe is expected to fail closed at merge; no live run was
executed and no live outcome is committed.
