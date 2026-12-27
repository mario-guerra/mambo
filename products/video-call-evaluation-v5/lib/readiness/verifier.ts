/**
 * Rehearsal v5 — canonical readiness verifier (MAMBO-57569-02-F1).
 *
 * Predicate matrix, evaluated top-down, returning the first failing canonical
 * `ReadinessReason`:
 *
 *  1. malformed_input
 *  2. unverifiable_configuration
 *  3. signature (missing_signature | invalid_signature)
 *  4. organization_mismatch
 *  5. project_mismatch
 *  6. model_unsupported
 *  7. transport_unsupported
 *  8. privacy_posture_unverified
 *  9. unsupported_capability
 * 10. issue_time_in_future       (> 300 s in the future)
 * 11. attestation_too_old        (> 24 h old)
 * 12. expires_during_operating_window
 * 13. insufficient_remaining_freshness
 * 14. binding_mismatch
 * 15. revoked
 *
 * `capturePermitted === true` iff every predicate passes. Freshness requires
 * `expiresAt >= serverNow + durationMinutes * 60 + SETTLEMENT_GRACE_SECONDS`
 * with equality allowed. No decision is cached and every invocation reads the
 * injected fact source anew against the supplied server time.
 */

import {
  ATTESTATION_MAX_AGE_HOURS,
  READINESS_FUTURE_SKEW_LIMIT_SECONDS,
  SETTLEMENT_GRACE_SECONDS,
  SUPPORTED_DURATION_MINUTES,
} from "../contracts";
import type {
  DurationMinutes,
  ReadinessDecision,
  ReadinessReason,
  ReadinessVerifier,
  ReadinessVerifyInput,
} from "../contracts";
import type {
  ReadinessAttestation,
  ReadinessDependencies,
  ReadinessExpectedConfiguration,
  ReadinessFactsSnapshot,
} from "./seam";

const EPOCH_ISO = "1970-01-01T00:00:00.000Z";

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

function isSupportedDuration(value: unknown): value is DurationMinutes {
  return (
    typeof value === "number" &&
    (SUPPORTED_DURATION_MINUTES as readonly number[]).includes(value)
  );
}

function parseTimestamp(value: unknown): number | null {
  if (typeof value !== "string" || value.trim().length === 0) {
    return null;
  }
  const parsed = Date.parse(value);
  return Number.isFinite(parsed) ? parsed : null;
}

function isNonEmptyString(value: unknown): value is string {
  return typeof value === "string" && value.trim().length > 0;
}

function parseAttestation(value: unknown): ReadinessAttestation | null {
  if (!isRecord(value)) {
    return null;
  }
  const requiredStrings = [
    "payload",
    "organizationId",
    "projectId",
    "modelId",
    "transport",
    "privacyPosture",
    "issuedAt",
    "expiresAt",
  ] as const;
  for (const field of requiredStrings) {
    if (!isNonEmptyString(value[field])) {
      return null;
    }
  }
  if (
    value.signature !== undefined &&
    value.signature !== null &&
    typeof value.signature !== "string"
  ) {
    return null;
  }
  const signature =
    typeof value.signature === "string" ? value.signature : undefined;
  return {
    payload: value.payload as string,
    signature,
    organizationId: value.organizationId as string,
    projectId: value.projectId as string,
    modelId: value.modelId as string,
    transport: value.transport as string,
    privacyPosture: value.privacyPosture as string,
    issuedAt: value.issuedAt as string,
    expiresAt: value.expiresAt as string,
  };
}

function parseExpectedConfiguration(
  value: unknown,
): ReadinessExpectedConfiguration | null {
  if (!isRecord(value)) {
    return null;
  }
  const requiredStrings = [
    "organizationId",
    "projectId",
    "modelId",
    "transport",
    "privacyPosture",
    "requiredCapability",
  ] as const;
  for (const field of requiredStrings) {
    if (!isNonEmptyString(value[field])) {
      return null;
    }
  }
  return {
    organizationId: value.organizationId as string,
    projectId: value.projectId as string,
    modelId: value.modelId as string,
    transport: value.transport as string,
    privacyPosture: value.privacyPosture as string,
    requiredCapability: value.requiredCapability as string,
  };
}

function blockedDecision(
  reason: ReadinessReason,
  checkedAtServer: string,
): ReadinessDecision {
  return {
    capturePermitted: false,
    reason,
    checkedAtServer,
    validUntilServer: checkedAtServer,
    operatingWindowSeconds: 0,
  };
}

export function createReadinessVerifier(
  deps: ReadinessDependencies,
): ReadinessVerifier {
  return {
    verify(input: ReadinessVerifyInput): ReadinessDecision {
      const rawInput: unknown = input;
      const rawServerNow = isRecord(rawInput) ? rawInput.serverNow : undefined;
      const serverNow =
        rawServerNow instanceof Date &&
        !Number.isNaN(rawServerNow.getTime())
          ? rawServerNow
          : null;
      const checkedAtServer = serverNow
        ? serverNow.toISOString()
        : EPOCH_ISO;

      if (!serverNow || !isRecord(rawInput)) {
        return blockedDecision("malformed_input", checkedAtServer);
      }

      const durationMinutes = rawInput.durationMinutes;
      if (!isSupportedDuration(durationMinutes)) {
        return blockedDecision("malformed_input", checkedAtServer);
      }

      const rawBindingContext = rawInput.bindingContext;
      if (rawBindingContext !== undefined) {
        if (
          !isRecord(rawBindingContext) ||
          !isNonEmptyString(rawBindingContext.organizationId) ||
          !isNonEmptyString(rawBindingContext.projectId) ||
          !isNonEmptyString(rawBindingContext.modelId) ||
          !isNonEmptyString(rawBindingContext.transport)
        ) {
          return blockedDecision("malformed_input", checkedAtServer);
        }
      }

      let snapshot: ReadinessFactsSnapshot;
      try {
        snapshot = deps.factSource.read(serverNow);
      } catch {
        return blockedDecision("unverifiable_configuration", checkedAtServer);
      }

      if (!isRecord(snapshot)) {
        return blockedDecision("malformed_input", checkedAtServer);
      }

      if (snapshot.configurationVerifiable !== true) {
        return blockedDecision("unverifiable_configuration", checkedAtServer);
      }

      const attestation = parseAttestation(snapshot.attestation);
      const expectedConfiguration = parseExpectedConfiguration(
        snapshot.expectedConfiguration,
      );
      if (attestation === null || expectedConfiguration === null) {
        if (
          snapshot.attestation === null ||
          snapshot.attestation === undefined ||
          snapshot.expectedConfiguration === null ||
          snapshot.expectedConfiguration === undefined
        ) {
          return blockedDecision("unverifiable_configuration", checkedAtServer);
        }
        return blockedDecision("malformed_input", checkedAtServer);
      }
      if (!Array.isArray(snapshot.supportedCapabilities)) {
        return blockedDecision("malformed_input", checkedAtServer);
      }

      const issuedAtMs = parseTimestamp(attestation.issuedAt);
      const expiresAtMs = parseTimestamp(attestation.expiresAt);
      if (
        issuedAtMs === null ||
        expiresAtMs === null ||
        expiresAtMs <= issuedAtMs
      ) {
        return blockedDecision("malformed_input", checkedAtServer);
      }

      const serverNowMs = serverNow.getTime();
      const durationMs = durationMinutes * 60 * 1000;
      const operatingWindowSeconds =
        durationMinutes * 60 + SETTLEMENT_GRACE_SECONDS;
      const operatingWindowMs = operatingWindowSeconds * 1000;

      let signatureResult: string;
      try {
        signatureResult = deps.signatureVerifier.verify(
          attestation.payload,
          attestation.signature,
        );
      } catch {
        return blockedDecision("invalid_signature", checkedAtServer);
      }
      if (signatureResult === "missing") {
        return blockedDecision("missing_signature", checkedAtServer);
      }
      if (signatureResult !== "valid") {
        return blockedDecision("invalid_signature", checkedAtServer);
      }

      if (attestation.organizationId !== expectedConfiguration.organizationId) {
        return blockedDecision("organization_mismatch", checkedAtServer);
      }
      if (attestation.projectId !== expectedConfiguration.projectId) {
        return blockedDecision("project_mismatch", checkedAtServer);
      }
      if (attestation.modelId !== expectedConfiguration.modelId) {
        return blockedDecision("model_unsupported", checkedAtServer);
      }
      if (attestation.transport !== expectedConfiguration.transport) {
        return blockedDecision("transport_unsupported", checkedAtServer);
      }
      if (attestation.privacyPosture !== expectedConfiguration.privacyPosture) {
        return blockedDecision("privacy_posture_unverified", checkedAtServer);
      }
      if (
        !snapshot.supportedCapabilities.includes(
          expectedConfiguration.requiredCapability,
        )
      ) {
        return blockedDecision("unsupported_capability", checkedAtServer);
      }

      if (
        issuedAtMs - serverNowMs >
        READINESS_FUTURE_SKEW_LIMIT_SECONDS * 1000
      ) {
        return blockedDecision("issue_time_in_future", checkedAtServer);
      }
      if (
        serverNowMs - issuedAtMs >
        ATTESTATION_MAX_AGE_HOURS * 60 * 60 * 1000
      ) {
        return blockedDecision("attestation_too_old", checkedAtServer);
      }
      if (expiresAtMs < serverNowMs + durationMs) {
        return blockedDecision(
          "expires_during_operating_window",
          checkedAtServer,
        );
      }
      if (expiresAtMs < serverNowMs + operatingWindowMs) {
        return blockedDecision(
          "insufficient_remaining_freshness",
          checkedAtServer,
        );
      }

      if (rawBindingContext !== undefined) {
        const bindingContext = rawBindingContext as Record<string, unknown>;
        if (
          bindingContext.organizationId !== attestation.organizationId ||
          bindingContext.projectId !== attestation.projectId ||
          bindingContext.modelId !== attestation.modelId ||
          bindingContext.transport !== attestation.transport
        ) {
          return blockedDecision("binding_mismatch", checkedAtServer);
        }
      }

      if (snapshot.revoked === true) {
        return blockedDecision("revoked", checkedAtServer);
      }

      return {
        capturePermitted: true,
        reason: "supported",
        checkedAtServer,
        validUntilServer: new Date(
          serverNowMs + operatingWindowMs,
        ).toISOString(),
        operatingWindowSeconds,
      };
    },
  };
}
