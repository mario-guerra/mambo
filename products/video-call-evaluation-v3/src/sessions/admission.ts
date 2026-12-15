import { systemClock, type Clock } from "../readiness/clock";
import { createEd25519SignatureVerificationAdapter, type SignatureVerificationAdapter } from "../readiness/signature";
import { loadLiveProviderFacts, loadRuntimeAttestation, type LiveProviderFacts } from "../readiness/liveFacts";
import { verifyReadiness, type VerificationInput } from "../readiness/verify";
import type { ProviderAttestation, ReadinessStatus } from "../readiness/types";
import { loadConfiguredSettlementGraceSeconds } from "./settlementGrace";

/**
 * Server-side session admission
 * (MAMBO-69249-04-01 Technical step 5). Derives the provider-verification
 * decision only through `verifyReadiness`, the sole canonical decision
 * function MAMBO-69249-02 established (`src/readiness/verify.ts:90`):
 * this module never re-implements signature/binding/privacy/freshness
 * logic and never accepts a client-provided readiness or
 * provider-verification decision as input. The requested session duration
 * is evaluated against the attestation's remaining validity *together
 * with* the configured settlement grace, using exactly the same
 * `capturePolicy`/`insufficient_remaining_freshness` mechanism
 * `verify.ts` already implements for the readiness route — the only
 * difference from `GET /api/readiness` is which `selectedMaxDurationSeconds`
 * value is supplied (the request's, not the absent production default).
 */
export type AdmissionSources = {
  signatureVerificationAdapter: SignatureVerificationAdapter;
  loadLiveProviderFacts: () => LiveProviderFacts | null;
  loadRuntimeAttestation: () => ProviderAttestation | null;
  clock: Clock;
  settlementGraceSeconds: number;
};

/**
 * Production admission sources. `loadLiveProviderFacts`/
 * `loadRuntimeAttestation` are the exact same always-absent production
 * sources `GET /api/readiness` uses (`src/readiness/liveFacts.ts:36,48`):
 * no live provider deployment authority exists yet (deferred to
 * MAMBO-69249-09), so every production admission attempt evaluates to
 * `live_provider_facts_absent`/`capturePermitted: false` until that member
 * lands — the same fail-closed baseline the readiness route reports.
 */
export function createProductionAdmissionSources(clock: Clock = systemClock): AdmissionSources {
  return {
    signatureVerificationAdapter: createEd25519SignatureVerificationAdapter(),
    loadLiveProviderFacts,
    loadRuntimeAttestation,
    clock,
    settlementGraceSeconds: loadConfiguredSettlementGraceSeconds(),
  };
}

/**
 * Evaluates session admission for one requested duration. Returns the
 * full `ReadinessStatus` unmodified: callers read `capturePermitted` for
 * the accept/reject decision and `expiresAt` for the supporting
 * verification expiry to persist (MAMBO-69249-04-01 Technical step 5:
 * "persist the authoritative supporting verification-decision expiry on
 * the session for later relay authorization bounding"). Reads exactly one
 * server-clock value for the whole evaluation (`verifyReadiness` itself
 * reads `clock.nowIso()` once), so "verification cannot remain valid
 * through that window" and "a decision that was valid earlier but is
 * expired at creation time" are both covered by the same single
 * `expired`/`insufficient_remaining_freshness` computation `verify.ts`
 * already performs against that one reading.
 */
export function evaluateSessionAdmission(requestedMaxDurationSeconds: number, sources: AdmissionSources): ReadinessStatus {
  const input: VerificationInput = {
    attestation: sources.loadRuntimeAttestation(),
    liveFacts: sources.loadLiveProviderFacts(),
    signatureVerificationAdapter: sources.signatureVerificationAdapter,
    clock: sources.clock,
    capturePolicy: {
      selectedMaxDurationSeconds: requestedMaxDurationSeconds,
      settlementGraceSeconds: sources.settlementGraceSeconds,
    },
  };
  return verifyReadiness(input);
}
