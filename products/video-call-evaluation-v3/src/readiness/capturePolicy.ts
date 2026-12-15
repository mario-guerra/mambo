/**
 * The server-owned capture policy (MAMBO-69249-02 Technical: "Use only
 * the server-owned capture policy; no request-selectable duration, grace
 * value ... may influence runtime readiness"). The verification pipeline
 * never reads a duration or grace value from request input: it is always
 * supplied by the server-side caller (production: the absent live-policy
 * source below; tests: a direct injected fixture).
 */
export type CapturePolicy = {
  selectedMaxDurationSeconds: number;
  settlementGraceSeconds: number;
};

export type CapturePolicyValidation =
  | { ok: true; value: CapturePolicy }
  | { ok: false };

function isFiniteNonNegativeSafeInteger(value: unknown): value is number {
  return (
    typeof value === "number" &&
    Number.isFinite(value) &&
    Number.isSafeInteger(value) &&
    value >= 0
  );
}

/**
 * Validates a (possibly absent) capture policy. Both values must be
 * finite, non-negative safe integers, and their sum must be strictly
 * positive; an absent or invalid policy fails closed with
 * `verification_unavailable` (see `verify.ts`), never with a silently
 * permissive default.
 */
export function validateCapturePolicy(policy: CapturePolicy | null): CapturePolicyValidation {
  if (policy === null) {
    return { ok: false };
  }
  if (
    !isFiniteNonNegativeSafeInteger(policy.selectedMaxDurationSeconds) ||
    !isFiniteNonNegativeSafeInteger(policy.settlementGraceSeconds)
  ) {
    return { ok: false };
  }
  if (policy.selectedMaxDurationSeconds + policy.settlementGraceSeconds <= 0) {
    return { ok: false };
  }
  return { ok: true, value: policy };
}

/**
 * The server-owned production capture policy source. No committed
 * repository authority establishes a live session-duration/settlement-
 * grace policy yet (session creation and its duration selection are
 * explicitly deferred to a later Rehearsal v3 member — see
 * docs/tickets/01a272c9-1aaa-7d78-a58d-8a4c3962b161/MAMBO-69249-04.md),
 * so the production source returns `null` (absent) rather than
 * inventing an uncommitted numeric default. `validateCapturePolicy`
 * already fails closed on a `null` policy with `verification_unavailable`,
 * matching this product's fail-closed-by-default posture.
 */
export function loadServerCapturePolicy(): CapturePolicy | null {
  return null;
}
