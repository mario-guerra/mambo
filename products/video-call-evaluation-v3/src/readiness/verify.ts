import type { Clock } from "./clock";
import { systemClock } from "./clock";
import { decodeStrictBase64Url } from "./base64url";
import type { CapturePolicy } from "./capturePolicy";
import { validateCapturePolicy } from "./capturePolicy";
import { jcsUtf8Bytes } from "./jcs";
import type { LiveProviderFacts } from "./liveFacts";
import { ED25519_ALGORITHM, type SignatureVerificationAdapter } from "./signature";
import { parseStrictTimestamp } from "./timestamp";
import type { ProviderAttestation, ReadinessStatus, VerificationReason } from "./types";

/** Future-issuance skew allowance (operator-stated: MAMBO-69249-02 Requirements §NFR 5). */
const FUTURE_ISSUANCE_SKEW_MS = 300_000;
/** Maximum attestation age before it is stale (operator-stated: MAMBO-69249-02 Requirements §NFR 6). */
const MAX_ATTESTATION_AGE_MS = 24 * 60 * 60 * 1000;
/** Maximum attestation lifetime, issuedAt to expiresAt (operator-stated: MAMBO-69249-02 Requirements §FR 5). */
const MAX_CREDENTIAL_LIFETIME_MS = 300_000;

/** Privacy conditions this gate is able to verify, per `spec.md`'s `RehearsalProviderGate` model (`SupportedPrivacyConditions == {"zdr", "no_training"}`). */
const SUPPORTED_PRIVACY_CONDITIONS: ReadonlySet<string> = new Set(["zdr", "no_training"]);

/**
 * Support blockers: any one of these makes the attestation not a basis
 * for a supported decision at all (`supported=false`), per MAMBO-69249-02
 * Technical "Implement reason collection and boolean derivation".
 */
const SUPPORT_BLOCKER_REASONS: ReadonlySet<VerificationReason> = new Set([
  "missing_attestation",
  "live_provider_facts_absent",
  "invalid_timestamp",
  "invalid_signature",
  "binding_mismatch",
  "privacy_mismatch",
  "unsupported_contract",
  "verification_unavailable",
]);

/**
 * The full set of inputs the pure verification function reasons about.
 * Every field here is a direct, explicit argument: there is no implicit
 * global, request-derived, or environment-derived value anywhere in
 * `verifyReadiness`. Production assembly (`readiness.ts`) is the only
 * call site permitted to source `attestation`/`liveFacts`/`capturePolicy`
 * from the runtime (always-absent) sources in `liveFacts.ts` and
 * `capturePolicy.ts`; every other caller (tests) injects these directly.
 */
export type VerificationInput = {
  attestation: ProviderAttestation | null;
  liveFacts: LiveProviderFacts | null;
  signatureVerificationAdapter: SignatureVerificationAdapter;
  clock: Clock;
  capturePolicy: CapturePolicy | null;
};

function blocked(reasons: VerificationReason[], checkedAt: string): ReadinessStatus {
  return {
    state: "blocked",
    supported: false,
    fresh: false,
    capturePermitted: false,
    reasons,
    checkedAt,
  };
}

/**
 * The sole canonical provider-verification decision function
 * (MAMBO-69249-02 Technical: "A pure verification function is the sole
 * owner of `supported`, `fresh`, `capturePermitted`, and `state`"). Every
 * route, UI, and test consumes this function's output as-is; none may
 * independently infer a readiness boolean from reason-code presence.
 *
 * Reads exactly one server-clock value for the whole evaluation. Fails
 * closed with `live_provider_facts_absent` when no live deployment
 * configuration/manifest/key-directory/revocation-authority is supplied,
 * and with `missing_attestation` when no attestation is supplied against
 * an otherwise-present deployment — both short-circuits before any other
 * check, since neither leaves anything meaningful left to verify.
 *
 * Otherwise computes every applicable reason independently (signature,
 * bindings, privacy, contract support, revocation, capture-policy
 * validity) and additionally the temporal reasons (future issuance,
 * staleness, expiry, credential lifetime, remaining freshness) — but
 * only when strict timestamp parsing of the server clock, `issuedAt`,
 * and `expiresAt` all succeed; a failed strict-timestamp parse yields
 * `invalid_timestamp` and skips every subsequent temporal-arithmetic
 * check (no subtraction, comparison, or temporal signature processing
 * runs over an unparsed/invalid instant).
 */
export function verifyReadiness(input: VerificationInput): ReadinessStatus {
  const checkedAt = input.clock.nowIso();

  if (input.liveFacts === null) {
    return blocked(["live_provider_facts_absent"], checkedAt);
  }
  if (input.attestation === null) {
    return blocked(["missing_attestation"], checkedAt);
  }

  const { attestation, liveFacts } = input;
  const reasons: VerificationReason[] = [];

  // --- Strict timestamp parsing (before any temporal arithmetic) -----
  const serverNow = parseStrictTimestamp(checkedAt);
  const issuedAt = parseStrictTimestamp(attestation.issuedAt);
  const expiresAt = parseStrictTimestamp(attestation.expiresAt);
  const nowMs = serverNow.ok ? serverNow.epochMs : null;
  const issuedMs = issuedAt.ok ? issuedAt.epochMs : null;
  const expiresMs = expiresAt.ok ? expiresAt.epochMs : null;
  const timestampsValid = nowMs !== null && issuedMs !== null && expiresMs !== null;
  if (!timestampsValid) {
    reasons.push("invalid_timestamp");
  }

  // --- Capture policy --------------------------------------------------
  const policyValidation = validateCapturePolicy(input.capturePolicy);
  if (!policyValidation.ok) {
    reasons.push("verification_unavailable");
  }

  // --- Bindings ----------------------------------------------------------
  const bindingsMatch =
    attestation.organizationId === liveFacts.deployedConfig.organizationId &&
    attestation.projectId === liveFacts.deployedConfig.projectId &&
    attestation.modelId === liveFacts.deployedConfig.modelId &&
    attestation.providerContractVersion === liveFacts.deployedConfig.providerContractVersion;
  if (!bindingsMatch) {
    reasons.push("binding_mismatch");
  }

  // --- Privacy condition ---------------------------------------------
  const attestationPrivacySupported = SUPPORTED_PRIVACY_CONDITIONS.has(attestation.privacyCondition);
  const deployedPrivacySupported = SUPPORTED_PRIVACY_CONDITIONS.has(liveFacts.deployedConfig.privacyCondition);
  const privacyMatches =
    attestationPrivacySupported &&
    deployedPrivacySupported &&
    attestation.privacyCondition === liveFacts.deployedConfig.privacyCondition;
  if (!privacyMatches) {
    reasons.push("privacy_mismatch");
  }

  // --- Contract support ------------------------------------------------
  const contractSupported = liveFacts.contractManifest.supportedContractVersions.includes(
    attestation.providerContractVersion,
  );
  if (!contractSupported) {
    reasons.push("unsupported_contract");
  }

  // --- Revocation --------------------------------------------------------
  let revocationLookupFailed = false;
  let revoked = false;
  try {
    revoked = liveFacts.revocationLookup.isRevoked(attestation.revocationId);
  } catch {
    revocationLookupFailed = true;
  }
  if (revocationLookupFailed) {
    reasons.push("verification_unavailable");
  } else if (revoked) {
    reasons.push("revoked");
  }

  // --- Signature -----------------------------------------------------
  // Decoding the signature's base64url encoding touches no temporal data,
  // so it may run regardless of timestamp validity. JCS serialization of
  // the signed fields (which includes `issuedAt`/`expiresAt`) and adapter
  // invocation are "parsed-temporal signature processing" and must not
  // run once strict timestamp validation has failed (MAMBO-69249-02
  // Technical: "Do not perform timestamp subtraction, expiry/freshness
  // arithmetic, or parsed-temporal signature processing after strict
  // timestamp validation fails"); `invalid_timestamp` already blocks
  // support in that case, so no further signature processing is needed.
  const decodedSignature = decodeStrictBase64Url(attestation.signature);
  if (decodedSignature === null || decodedSignature.length !== 64) {
    // Malformed encoding, missing signature, or wrong decoded length.
    reasons.push("invalid_signature");
  } else if (timestampsValid) {
    const keyRecord = liveFacts.keyDirectory.lookup(liveFacts.deployedConfig.verificationPublicKeyId);
    if (!keyRecord || keyRecord.algorithm !== ED25519_ALGORITHM) {
      // Unknown key or an unsupported/wrong algorithm: never reaches the adapter.
      reasons.push("invalid_signature");
    } else {
      const { signature: _signature, ...signedFields } = attestation;
      // JCS canonicalization can itself fail — e.g. a field value
      // containing a lone (unmatched) UTF-16 surrogate is not valid
      // Unicode and RFC 8785 canonicalization must not proceed over it
      // (see `jcs.ts`). That is not an adapter/environment failure (it
      // never reaches `signatureVerificationAdapter`), so it maps to
      // `invalid_signature`, the same reason every other "this signed
      // payload cannot be verified" path in this block maps to — never
      // an unhandled exception escaping the pure verification function.
      let message: Uint8Array | null = null;
      try {
        message = jcsUtf8Bytes(signedFields);
      } catch {
        message = null;
      }
      if (message === null) {
        reasons.push("invalid_signature");
      } else {
        let signatureVerificationFailed = false;
        let signatureValid = false;
        try {
          signatureValid = input.signatureVerificationAdapter.verify({
            keyRecord,
            message,
            signature: decodedSignature,
          });
        } catch {
          signatureVerificationFailed = true;
        }
        if (signatureVerificationFailed) {
          reasons.push("verification_unavailable");
        } else if (!signatureValid) {
          reasons.push("invalid_signature");
        }
      }
    }
  }

  // --- Temporal arithmetic (only once every timestamp parsed) ---------
  if (nowMs !== null && issuedMs !== null && expiresMs !== null) {
    if (issuedMs > nowMs + FUTURE_ISSUANCE_SKEW_MS) {
      reasons.push("future_issued");
    }
    if (nowMs - issuedMs > MAX_ATTESTATION_AGE_MS) {
      reasons.push("stale");
    }
    if (expiresMs <= nowMs) {
      reasons.push("expired");
    }
    if (expiresMs - issuedMs > MAX_CREDENTIAL_LIFETIME_MS) {
      reasons.push("credential_lifetime_exceeded");
    }
    if (policyValidation.ok) {
      const requiredRemainingMs =
        (policyValidation.value.selectedMaxDurationSeconds + policyValidation.value.settlementGraceSeconds) * 1000;
      const remainingMs = expiresMs - nowMs;
      if (remainingMs < requiredRemainingMs) {
        reasons.push("insufficient_remaining_freshness");
      }
    }
  }

  const uniqueReasons = Array.from(new Set(reasons));
  const supported = !uniqueReasons.some((reason) => SUPPORT_BLOCKER_REASONS.has(reason));
  const isReady = uniqueReasons.length === 0;

  return {
    state: isReady ? "ready" : "blocked",
    supported,
    fresh: isReady,
    capturePermitted: isReady,
    reasons: uniqueReasons,
    checkedAt,
    ...(nowMs !== null && issuedMs !== null && expiresMs !== null ? { expiresAt: attestation.expiresAt } : {}),
  };
}

/** The default production verification input: every live-facts/attestation/policy seam is absent, so this always evaluates to the fail-closed baseline. */
export function createProductionVerificationInput(
  signatureVerificationAdapter: SignatureVerificationAdapter,
  loadLiveProviderFacts: () => LiveProviderFacts | null,
  loadRuntimeAttestation: () => ProviderAttestation | null,
  loadServerCapturePolicy: () => CapturePolicy | null,
  clock: Clock = systemClock,
): VerificationInput {
  return {
    attestation: loadRuntimeAttestation(),
    liveFacts: loadLiveProviderFacts(),
    signatureVerificationAdapter,
    clock,
    capturePolicy: loadServerCapturePolicy(),
  };
}
