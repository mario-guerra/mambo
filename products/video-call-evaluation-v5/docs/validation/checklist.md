# Live validation checklist (operator)

Use this checklist only when performing the later live validation run. Every
item starts unchecked; merge-time artifacts must leave exclusions intact.

## Configuration

- [ ] Operator secret store supplies `REHEARSAL_PROVIDER_API_KEY` without
      writing it to a repository file or transcript.
- [ ] `REHEARSAL_PROVIDER_ATTESTATION` is a JSON object supplied by the
      deployment.
- [ ] `REHEARSAL_PROVIDER_DEPLOYMENT_CONFIG` is a JSON object supplied by the
      deployment.
- [ ] `REHEARSAL_PROVIDER_VERIFY_KEY_BASE64` is supplied.
- [ ] `REHEARSAL_LIVE_CAPTURE_CONSENT` is exactly `true`.
- [ ] Credential values appear in no output, log, issue, or committed file.

## Deterministic gates

- [ ] `pnpm install --frozen-lockfile --ignore-workspace` exits 0.
- [ ] `pnpm run build` exits 0.
- [ ] `pnpm run test` exits 0.
- [ ] `pnpm run lint` exits 0.
- [ ] `node scripts/probes/dry-run.mjs` exits 0 offline with no credentials.
- [ ] `node scripts/probes/live.mjs` exits non-zero and fails closed when
      configuration is absent, before any network or capture call.

## Live execution

- [ ] Live probe configuration gate passes with the operator environment.
- [ ] Provider transport check is recorded from the live run.
- [ ] Capture activation check is recorded from the live run.
- [ ] Evidence/evaluation check is recorded from the live run.
- [ ] Retention check is recorded from the live run.
- [ ] Recovery check (when exercised) is recorded from the live run.
- [ ] Every check status is truthful: `passed` only when observed, otherwise
      `failed`.

## Outcome record

- [ ] Outcome uses `docs/validation/live-outcome.schema.json` with no extra
      fields.
- [ ] `status` is `executed`, `executed` is `true`, and `executedAtServer` is
      a server UTC timestamp.
- [ ] `pendingReason` is `null`.
- [ ] `liveSuccess` is `true` only if every check is `passed`; otherwise it is
      `false`.
- [ ] `node scripts/probes/validate-live-outcome.mjs <outcome-file>` exits 0.
- [ ] No raw media, transcript text, credential value, capability value,
      cookie, or attestation signature is present.
- [ ] The outcome is committed later under `docs/validation/live-outcomes/`,
      never as a merge-time artifact for this change.

## Merge-time boundary

- [ ] `docs/validation/live-outcome.template.json` and
      `docs/validation/live-outcome.pending.example.json` remain
      `status: "pending"`, `executed: false`, `liveSuccess: false`.
- [ ] No merge-time file claims live validation succeeded.
