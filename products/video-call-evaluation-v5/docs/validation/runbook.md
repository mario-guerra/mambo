# Live validation runbook (operator)

This runbook describes the **later** live validation run. It is not executed
at merge. Follow it only in an operator environment that holds the required
provider and deployment configuration, and commit the resulting outcome
separately afterwards.

## 1. Preconditions

- The product tree is built from the commit being validated:
  `pnpm install --frozen-lockfile --ignore-workspace`, then `pnpm run build`,
  `pnpm run test`, and `pnpm run lint` must pass.
- The operator environment supplies these variables. Supply values through
  the operator secret store; never paste them into a shell transcript, issue,
  or committed file:

  - `REHEARSAL_PROVIDER_API_KEY` — provider credential, server-side only.
  - `REHEARSAL_PROVIDER_ATTESTATION` — JSON deployment attestation object.
  - `REHEARSAL_PROVIDER_DEPLOYMENT_CONFIG` — JSON expected deployment
    configuration object.
  - `REHEARSAL_PROVIDER_VERIFY_KEY_BASE64` — attestation verification public
    key.
  - `REHEARSAL_LIVE_CAPTURE_CONSENT` — must be the literal `true`; records
    explicit operator consent for live capture.

- The operator machine has the required microphone hardware and a browser
  capture environment. The probe never prints credential values.

## 2. Deterministic pre-checks

From `products/video-call-evaluation-v5`:

```text
node scripts/probes/dry-run.mjs
node scripts/probes/validate-live-outcome.mjs docs/validation/live-outcome.pending.example.json
```

Both commands must exit 0. The dry-run probe confirms the C1 evidence ->
evaluation -> retention pipeline offline, and the validator confirms the
schema accepts the pending example.

## 3. Fail-closed configuration check

```text
node scripts/probes/live.mjs
```

Expected behavior:

- If any required variable is absent or malformed, the probe exits non-zero
  with `live probe failed closed: ...` naming only the offending keys, before
  any network or capture boundary call.
- Only after all configuration passes does the probe call the provider
  network boundary and then the capture boundary. It never echoes credential
  values into stdout or stderr.

## 4. Run the live checks

Execute the operator live checks (provider transport, capture activation,
evidence/evaluation, retention, and recovery) in the configured live
environment. Record each check result truthfully; a failed or unrun check is
never recorded as passed.

## 5. Record and validate the outcome

1. Copy `docs/validation/live-outcome.template.json` to
   `docs/validation/live-outcomes/<utc-date>-<operator>.json`.
2. Fill in `recordedAtServer`, `executedAtServer`, `environment`, and every
   check. After a completed run set `status: "executed"`, `executed: true`,
   `pendingReason: null`, and one `passed` or `failed` status per check. Set
   `liveSuccess` to `true` only when every recorded check passed.
3. Do not add fields: the schema rejects additional properties. Never include
   a credential value, raw media, transcript text, capability value, cookie,
   or attestation signature.
4. Validate before committing:

```text
node scripts/probes/validate-live-outcome.mjs docs/validation/live-outcomes/<file>.json
```

The command must exit 0. Commit the outcome in a separate later change and
update `docs/validation/README.md` only in that later change.

## 6. Failure handling

- Validation exit code 1: the outcome is not schema-conformant; fix the
  record, never the schema.
- Validation exit code 2: usage error or unreadable file; check the path.
- Live probe non-zero: the run failed closed; fix configuration or hardware
  and re-run. Do not fabricate an `executed` outcome.
