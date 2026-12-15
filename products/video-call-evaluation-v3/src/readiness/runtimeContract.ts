import { ALL_VERIFICATION_REASONS, READINESS_SCHEMA_VERSION } from "./types";
import type { ReadinessStatus, VerificationReason } from "./types";
import { systemClock, type Clock } from "./clock";
import { parseStrictTimestamp } from "./timestamp";

/**
 * A readiness response envelope as it actually arrives at a UI
 * boundary: `schemaVersion` is loosened to `string` (not the server's
 * literal) and `data` is `unknown`, because the whole point of this
 * module is that *nothing* about the shape of either field can be
 * trusted by construction — it may come from a repository-controlled
 * test double, a future network boundary, or (today) the in-process
 * `readinessEnvelope()` factory re-exported through a mocked module in
 * a test. A real `ApiResponse<ReadinessStatus>` is always assignable
 * here (its `schemaVersion` literal is a subtype of `string` and any
 * value is assignable to `unknown`), so production call sites lose
 * nothing by passing their already-typed envelope through this seam.
 */
export type RuntimeReadinessEnvelope = { schemaVersion: string; data: unknown };

/**
 * The outcome of validating and coherence-checking a runtime readiness
 * envelope (MAMBO-69249-03-01 Technical: "Consume the existing readiness
 * contract and fail closed for unavailable, stale, unsupported,
 * malformed, or blocked readiness decisions").
 *
 * - `"permitted"` is returned only when every field of `data` is
 *   correctly typed *and* the fields are mutually coherent with the
 *   canonical decision function's own invariants (`verify.ts`): a
 *   `"ready"` state implies (and is implied by) `fresh`,
 *   `capturePermitted`, and an empty `reasons` list, and implies
 *   `supported` and a string `expiresAt`. Any envelope that merely
 *   claims `capturePermitted: true` without also satisfying every one
 *   of those implications is never treated as permitted: a shape-valid
 *   but internally contradictory payload (e.g. `capturePermitted: true`
 *   with `supported: false`, or with a non-empty `reasons` list) is
 *   exactly as untrustworthy as a malformed one.
 * - `"blocked"` is returned for a structurally well-formed, internally
 *   coherent decision that does not permit capture (the ordinary
 *   blocked/stale/unsupported/revoked/etc. case) — including a
 *   coherently `capturePermitted: true` decision whose `expiresAt` has
 *   already passed relative to this boundary's own clock (see below).
 * - `"invalid"` is returned for an unsupported schema version, a
 *   non-object envelope/data, a wrong-typed field, a non-canonical/
 *   unparseable `checkedAt`/`expiresAt` timestamp, an unrecognized
 *   reason code, or an internally contradictory payload. No field of
 *   `data` may be read by a caller when this is returned.
 *
 * Expiry is re-checked against the clock actually evaluating the
 * envelope, not only against the clock that originally computed it: a
 * `ReadinessStatus` that was genuinely `capturePermitted: true` the
 * instant the server produced it can still be stale by the time a UI
 * boundary consumes it (e.g. a cached render, a delayed re-render, or
 * any other non-trivial gap between computation and evaluation), and
 * this module is this product's sole runtime authority over whether
 * that gap has already invalidated the decision (MAMBO-69249-03-01
 * Technical: "fail closed for ... stale ... readiness decisions").
 */
export type EvaluatedReadiness =
  | { kind: "permitted"; status: ReadinessStatus }
  | { kind: "blocked"; status: ReadinessStatus }
  | { kind: "invalid" };

const VALID_REASONS: ReadonlySet<string> = new Set<VerificationReason>(ALL_VERIFICATION_REASONS);

function isPlainObject(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

function isValidReasonArray(value: unknown): value is VerificationReason[] {
  return Array.isArray(value) && value.every((entry) => typeof entry === "string" && VALID_REASONS.has(entry));
}

/**
 * The sole runtime boundary that turns an untyped envelope into a
 * trusted `ReadinessStatus` (or rejects it). No other module may
 * re-derive `capturePermitted`/eligibility from a raw envelope: every
 * consumer (components, future routes) must call this function and
 * treat its `kind` as the sole authority over whether a capture control
 * may ever render enabled.
 *
 * `clock` defaults to real wall-clock time (`systemClock`); tests may
 * inject a fixed clock to deterministically exercise the expiry
 * comparison below without depending on the actual time a test happens
 * to run.
 */
export function evaluateRuntimeReadiness(envelope: unknown, clock: Clock = systemClock): EvaluatedReadiness {
  if (!isPlainObject(envelope)) {
    return { kind: "invalid" };
  }
  if (envelope.schemaVersion !== READINESS_SCHEMA_VERSION) {
    return { kind: "invalid" };
  }

  const data = envelope.data;
  if (!isPlainObject(data)) {
    return { kind: "invalid" };
  }
  if (data.state !== "ready" && data.state !== "blocked") {
    return { kind: "invalid" };
  }
  if (typeof data.supported !== "boolean") {
    return { kind: "invalid" };
  }
  if (typeof data.fresh !== "boolean") {
    return { kind: "invalid" };
  }
  if (typeof data.capturePermitted !== "boolean") {
    return { kind: "invalid" };
  }
  if (!isValidReasonArray(data.reasons)) {
    return { kind: "invalid" };
  }
  if (typeof data.checkedAt !== "string" || data.checkedAt.length === 0) {
    return { kind: "invalid" };
  }
  // Strict RFC 3339 parsing, not merely "is a non-empty string": a
  // malformed `checkedAt` is exactly as untrustworthy as a missing one
  // (MAMBO-69249-03-01 Technical: "fail closed for ... malformed ...
  // readiness decisions"), and this module performs its own temporal
  // arithmetic below (expiry), which must never run over an unparsed
  // instant (mirroring `verify.ts`'s own discipline).
  const checkedAtResult = parseStrictTimestamp(data.checkedAt);
  if (!checkedAtResult.ok) {
    return { kind: "invalid" };
  }
  if (data.expiresAt !== undefined && typeof data.expiresAt !== "string") {
    return { kind: "invalid" };
  }
  let expiresAtEpochMs: number | null = null;
  if (typeof data.expiresAt === "string") {
    const expiresAtResult = parseStrictTimestamp(data.expiresAt);
    if (!expiresAtResult.ok) {
      return { kind: "invalid" };
    }
    expiresAtEpochMs = expiresAtResult.epochMs;
  }

  const status: ReadinessStatus = {
    state: data.state,
    supported: data.supported,
    fresh: data.fresh,
    capturePermitted: data.capturePermitted,
    reasons: data.reasons,
    checkedAt: data.checkedAt,
    ...(typeof data.expiresAt === "string" ? { expiresAt: data.expiresAt } : {}),
  };

  // --- Coherence invariants, mirroring `verify.ts`'s own derivation ---
  // exactly (`fresh`/`capturePermitted` are always set to the same
  // `isReady` boolean as `state === "ready"`; `reasons` is empty if and
  // only if `isReady`; a ready decision is always `supported` and
  // always carries a string `expiresAt`). Any envelope violating one of
  // these — however it got here — is not a decision `verifyReadiness`
  // could ever have produced, and is therefore never trusted.
  const isReady = status.state === "ready";
  if (status.fresh !== isReady) {
    return { kind: "invalid" };
  }
  if (status.capturePermitted !== isReady) {
    return { kind: "invalid" };
  }
  if ((status.reasons.length === 0) !== isReady) {
    return { kind: "invalid" };
  }
  if (isReady && status.supported !== true) {
    return { kind: "invalid" };
  }
  if (isReady && typeof status.expiresAt !== "string") {
    return { kind: "invalid" };
  }

  // --- Clock-based expiry, re-derived at the point of evaluation -----
  // (see the `EvaluatedReadiness`/function docstrings above). Only
  // reachable for a structurally/coherently ready decision, so
  // `expiresAtEpochMs` is always non-null here (the invariant above
  // already guarantees `status.expiresAt` is a parsed string). A
  // decision whose declared expiry has already passed, relative to
  // `clock`, is never permitted — it is demoted to `"blocked"`, not
  // `"invalid"`: it is a structurally real decision the server could
  // have produced, just one this boundary's own clock no longer trusts.
  if (isReady) {
    const nowResult = parseStrictTimestamp(clock.nowIso());
    if (!nowResult.ok || expiresAtEpochMs === null) {
      return { kind: "invalid" };
    }
    if (nowResult.epochMs >= expiresAtEpochMs) {
      return { kind: "blocked", status };
    }
  }

  return isReady ? { kind: "permitted", status } : { kind: "blocked", status };
}
