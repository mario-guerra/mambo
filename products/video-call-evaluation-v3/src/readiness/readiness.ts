import { READINESS_SCHEMA_VERSION, type ApiResponse, type ReadinessStatus } from "./types";
import { systemClock, type Clock } from "./clock";
import { createEd25519SignatureVerificationAdapter } from "./signature";
import { loadLiveProviderFacts, loadRuntimeAttestation } from "./liveFacts";
import { loadServerCapturePolicy } from "./capturePolicy";
import { createProductionVerificationInput, verifyReadiness, type VerificationInput } from "./verify";

/**
 * Computes the canonical readiness decision using this product's
 * production sources: every source (`liveFacts`, the presented
 * attestation, the server capture policy) is read exclusively from this
 * product's always-absent runtime sources (`liveFacts.ts`,
 * `capturePolicy.ts`), never from request input, so this always yields
 * the fail-closed `live_provider_facts_absent` baseline until a later
 * member commits live deployment authority. `clock` defaults to real
 * wall-clock time; tests may inject a fixed clock directly, but no
 * request-derived value may ever substitute for it in production.
 */
export function blockedReadiness(clock: Clock = systemClock): ReadinessStatus {
  return verifyReadiness(
    createProductionVerificationInput(
      createEd25519SignatureVerificationAdapter(),
      loadLiveProviderFacts,
      loadRuntimeAttestation,
      loadServerCapturePolicy,
      clock,
    ),
  );
}

/**
 * Wraps a readiness decision in this product's versioned response
 * envelope. Every API route in this product must consume this factory
 * rather than reconstructing the envelope or decision fields
 * independently. Accepts an optional pre-computed `VerificationInput` so
 * tests can exercise the same envelope wrapper the production route
 * uses with an injected verification scenario; defaults to the
 * production (always fail-closed) decision.
 */
export function readinessEnvelope(input?: VerificationInput): ApiResponse<ReadinessStatus> {
  return {
    schemaVersion: READINESS_SCHEMA_VERSION,
    data: input === undefined ? blockedReadiness() : verifyReadiness(input),
  };
}

/**
 * The canonical fallback envelope for when the verification pipeline
 * itself fails unexpectedly (a live-facts/attestation/policy source or
 * the signature/revocation adapters throwing a defect the pure
 * verification function did not already map to `verification_unavailable`).
 * Route callers must never let such a failure escape as an unversioned,
 * unparseable error: this returns the same schema-stable envelope shape
 * as every other decision, fail-closed, with `verification_unavailable`
 * as the sole reason.
 */
export function verificationUnavailableEnvelope(clock: Clock = systemClock): ApiResponse<ReadinessStatus> {
  return {
    schemaVersion: READINESS_SCHEMA_VERSION,
    data: {
      state: "blocked",
      supported: false,
      fresh: false,
      capturePermitted: false,
      reasons: ["verification_unavailable"],
      checkedAt: clock.nowIso(),
    },
  };
}
