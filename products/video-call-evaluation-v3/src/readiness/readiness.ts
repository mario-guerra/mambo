import type { ApiResponse, ReadinessStatus } from "./types";
import { systemClock, type Clock } from "./clock";

/**
 * The stateless, fail-closed baseline readiness decision. This member
 * integrates no provider attestation source, so the only decision it can
 * ever truthfully report is fully blocked: no supported provider contract
 * has been verified, the decision is not fresh, and capture is not
 * permitted. `checkedAt` is generated through the injected `Clock` seam
 * (defaulting to real wall-clock time) and never reads or exposes any
 * provider state, credential, or persisted value.
 *
 * Downstream members (provider attestation, media capture) replace this
 * factory's call sites with a real verification decision; they must not
 * synthesize a `ready`/`capturePermitted: true` result without that
 * verified evidence.
 */
export function blockedReadiness(clock: Clock = systemClock): ReadinessStatus {
  return {
    state: "blocked",
    supported: false,
    fresh: false,
    capturePermitted: false,
    reasons: ["missing_attestation"],
    checkedAt: clock.nowIso(),
  };
}

/**
 * Wraps a readiness decision in this product's versioned response
 * envelope. Every API route in this product must consume this factory
 * (or `blockedReadiness` directly, re-wrapped here) rather than
 * reconstructing the envelope or decision fields independently.
 */
export function readinessEnvelope(clock: Clock = systemClock): ApiResponse<ReadinessStatus> {
  return {
    schemaVersion: "rehearsal-v3.v1",
    data: blockedReadiness(clock),
  };
}
