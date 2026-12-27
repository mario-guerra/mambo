# Phase-0 verified facts — MAMBO-57569-02-F1

Verification performed on 2026-12-27 UTC against the stage workspace pinned at
base commit `2b8d399dadc1a4247fa9b1e215197cd493cc71fd`. Every citation below
was read from that pinned tree.

## 1. Pinned base commit

```text
$ git rev-parse HEAD
2b8d399dadc1a4247fa9b1e215197cd493cc71fd
```

## 2. `.lockedfiles` result

`.lockedfiles` exists at the repository root and protects:

```text
contracts/schemas/*
contracts/tests/*
docs/policies/*
docs/architecture/adr/*
docs/architecture/reference-architecture.md
docs/critiques/*
docs/tickets/phase-1/*
.agent/workflows/*
.github/workflows/*
infra/plane-b/*
infra/plane-b/sudoers.d/*
.lockedfiles
.gitignore
AGENTS.md
```

None of the deliverable paths for this ticket
(`products/video-call-evaluation-v5/lib/provider-facts/**`,
`products/video-call-evaluation-v5/lib/readiness/**`,
`products/video-call-evaluation-v5/docs/provider-facts/**`) matches any
protected glob. Result: **no locked-path conflict**.

## 3. Existing A1-path state at the pinned base

```text
$ find products/video-call-evaluation-v5/lib -maxdepth 2 -type f
lib/contracts/fixtures.ts
lib/contracts/index.ts
```

`lib/provider-facts/`, `lib/readiness/`, and `docs/provider-facts/` did not
exist at the pinned base. The only existing shared library is the frozen
contract kernel `lib/contracts/index.ts` (875 lines) and its golden fixtures
`lib/contracts/fixtures.ts`; this ticket reads them verbatim and does not
modify them.

## 4. Contract exports and shapes (read-only)

All readiness symbols are imported verbatim from
`products/video-call-evaluation-v5/lib/contracts/index.ts`:

| Symbol | Location | Shape / value used |
| --- | --- | --- |
| `READINESS_REASONS` / `ReadinessReason` | `index.ts:91`, `index.ts:110` | closed canonical reason enum, including `supported`, `missing_signature`, `invalid_signature`, `organization_mismatch`, `project_mismatch`, `model_unsupported`, `transport_unsupported`, `privacy_posture_unverified`, `issue_time_in_future`, `attestation_too_old`, `expires_during_operating_window`, `insufficient_remaining_freshness`, `binding_mismatch`, `revoked`, `malformed_input`, `unsupported_capability`, `unverifiable_configuration` |
| `ReadinessDecision` | `index.ts:257` | `{ capturePermitted: boolean; reason: ReadinessReason; checkedAtServer: IsoTimestamp; validUntilServer: IsoTimestamp; operatingWindowSeconds: number }` |
| `ReadinessVerifyInput` | `index.ts:705` | `{ durationMinutes: DurationMinutes; serverNow: Date; bindingContext?: ReadinessBindingContext }` |
| `ReadinessBindingContext` | `index.ts:698` | `{ organizationId: string; projectId: string; modelId: string; transport: string }` |
| `ReadinessVerifier` | `index.ts:712` | `{ verify(input: ReadinessVerifyInput): ReadinessDecision }` |
| `SUPPORTED_DURATION_MINUTES` | `index.ts:167` | `[5, 10, 15]` |
| `SETTLEMENT_GRACE_SECONDS` | `index.ts:182` | `300` |
| `READINESS_FUTURE_SKEW_LIMIT_SECONDS` | `index.ts:185` | `300` |
| `ATTESTATION_MAX_AGE_HOURS` | `index.ts:188` | `24` |
| `ProviderFactRecord` / `ProviderFactClaim` / `ProviderSourceReference` | `index.ts:633`, `index.ts:621`, `index.ts:613` | dated provider fact record shapes used by `PROVIDER_FACTS.factRecords` |
| `CapabilityDecision` (contract enum) | `index.ts:609-610` | `"enabled" | "disabled"` decision values |

## 5. Route response envelope (integration contract)

The `/api/readiness` route is not a deliverable of this F1 ticket; the parent
lane ticket owns `app/api/readiness/**`. The integration contract recorded
here from the architecture specification
(`docs/tickets/01a2b8f8-e483-73de-8b1b-ec28a3167381/spec.md:117`) is:

- `POST /api/readiness`, no auth, bounded input `{ durationMinutes: 5|10|15 }`,
  no media side effects.
- Response payload is the frozen `ReadinessDecision` object above; session
  responses are `Cache-Control: no-store`.
- `capturePermitted === true` iff every predicate passes and remaining
  freshness covers `durationMinutes * 60 + 300` seconds.

The verifier returned by `createReadinessVerifier` produces the frozen
`ReadinessDecision` envelope in §4; route wiring can return it unchanged.

## 6. Test globs and toolchain integration

At the pinned base `products/video-call-evaluation-v5/vitest.config.ts:14`
declared:

```text
include: ["tests/**/*.test.{ts,tsx}"]
```

The ticket requires committed tests at
`lib/provider-facts/provider-facts.test.ts` and
`lib/readiness/readiness.test.ts`. This ticket widens the include list to
`["tests/**/*.test.{ts,tsx}", "lib/**/*.test.ts"]` so the delivered tests are
executed by `pnpm run test`; no existing test is removed, renamed, skipped, or
weakened.

Registration in `config/test-commands.v2.toml` already contains the v5
install/build/test/lint commands (observed at
`config/test-commands.v2.toml` section `video-call-evaluation-v5`), so no
registration edit is needed.

## 7. Verdict

**READY.** The frozen contract exports the exact readiness types the lane
consumes, no deliverable path is locked, the A1 paths are greenfield, and the
test runner can be pointed at the delivered test files without weakening any
existing check.
