/**
 * Rehearsal v5 — readiness verifier public surface (MAMBO-57569-02-F1).
 *
 * Exports the injected readiness seams, the canonical verifier factory, and
 * the fail-closed production wiring. The production fact source only reports
 * `configurationVerifiable: true` when both deployment configuration and a
 * signed provider attestation are present and parseable; otherwise readiness
 * blocks with `unverifiable_configuration`.
 */

import { createPublicKey, verify as verifySignature } from "node:crypto";

import { ENABLED_CAPABILITY_IDS } from "../provider-facts";
import type {
  ReadinessAttestation,
  ReadinessExpectedConfiguration,
  ReadinessFactSource,
  ReadinessFactsSnapshot,
  SignatureVerifier,
  SignatureVerificationResult,
} from "./seam";
import { createReadinessVerifier } from "./verifier";

export * from "./seam";
export { createReadinessVerifier };

/** Environment variables consumed by the default fail-closed wiring. */
export const READINESS_ENV_KEYS = {
  attestation: "REHEARSAL_PROVIDER_ATTESTATION",
  deploymentConfig: "REHEARSAL_PROVIDER_DEPLOYMENT_CONFIG",
  verifyKey: "REHEARSAL_PROVIDER_VERIFY_KEY_BASE64",
  revoked: "REHEARSAL_PROVIDER_REVOKED",
} as const;

export interface DefaultReadinessOptions {
  /** Environment lookup; defaults to `process.env`. Read fresh on every call. */
  env?: Readonly<Record<string, string | undefined>>;
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

function nonEmptyString(value: unknown): string | null {
  return typeof value === "string" && value.trim().length > 0 ? value : null;
}

function parseAttestation(value: unknown): ReadinessAttestation | null {
  if (!isRecord(value)) {
    return null;
  }
  const payload = nonEmptyString(value.payload);
  const organizationId = nonEmptyString(value.organizationId);
  const projectId = nonEmptyString(value.projectId);
  const modelId = nonEmptyString(value.modelId);
  const transport = nonEmptyString(value.transport);
  const privacyPosture = nonEmptyString(value.privacyPosture);
  const issuedAt = nonEmptyString(value.issuedAt);
  const expiresAt = nonEmptyString(value.expiresAt);
  if (
    payload === null ||
    organizationId === null ||
    projectId === null ||
    modelId === null ||
    transport === null ||
    privacyPosture === null ||
    issuedAt === null ||
    expiresAt === null
  ) {
    return null;
  }
  if (
    value.signature !== undefined &&
    value.signature !== null &&
    typeof value.signature !== "string"
  ) {
    return null;
  }
  return {
    payload,
    signature: typeof value.signature === "string" ? value.signature : undefined,
    organizationId,
    projectId,
    modelId,
    transport,
    privacyPosture,
    issuedAt,
    expiresAt,
  };
}

function parseExpectedConfiguration(
  value: unknown,
): ReadinessExpectedConfiguration | null {
  if (!isRecord(value)) {
    return null;
  }
  const organizationId = nonEmptyString(value.organizationId);
  const projectId = nonEmptyString(value.projectId);
  const modelId = nonEmptyString(value.modelId);
  const transport = nonEmptyString(value.transport);
  const privacyPosture = nonEmptyString(value.privacyPosture);
  const requiredCapability = nonEmptyString(value.requiredCapability);
  if (
    organizationId === null ||
    projectId === null ||
    modelId === null ||
    transport === null ||
    privacyPosture === null ||
    requiredCapability === null
  ) {
    return null;
  }
  return {
    organizationId,
    projectId,
    modelId,
    transport,
    privacyPosture,
    requiredCapability,
  };
}

function unverifiableSnapshot(): ReadinessFactsSnapshot {
  return {
    configurationVerifiable: false,
    attestation: null,
    expectedConfiguration: null,
    supportedCapabilities: [],
    revoked: false,
  };
}

function parseJsonEnv(
  env: Readonly<Record<string, string | undefined>>,
  key: string,
): unknown {
  const raw = env[key];
  if (raw === undefined || raw.trim().length === 0) {
    return null;
  }
  try {
    return JSON.parse(raw) as unknown;
  } catch {
    return null;
  }
}

/**
 * Parses the revocation flag fail-closed: absent means not revoked, the exact
 * lowercase strings `"true"`/`"false"` are honored, and every other value is
 * rejected as unverifiable configuration rather than silently treated as
 * not-revoked.
 */
function parseRevokedFlag(
  env: Readonly<Record<string, string | undefined>>,
): boolean | null {
  const raw = env[READINESS_ENV_KEYS.revoked];
  if (raw === undefined) {
    return false;
  }
  const value = raw.trim();
  if (value === "true") {
    return true;
  }
  if (value === "false") {
    return false;
  }
  return null;
}

function createEnvironmentFactSource(
  env: Readonly<Record<string, string | undefined>>,
): ReadinessFactSource {
  return {
    read(serverNow: Date): ReadinessFactsSnapshot {
      // The snapshot is rebuilt from the environment on every read so a
      // rotation, revocation, or attestation expiry is observed fresh.
      void serverNow;

      const attestation = parseAttestation(
        parseJsonEnv(env, READINESS_ENV_KEYS.attestation),
      );
      const expectedConfiguration = parseExpectedConfiguration(
        parseJsonEnv(env, READINESS_ENV_KEYS.deploymentConfig),
      );
      const revoked = parseRevokedFlag(env);
      if (
        attestation === null ||
        expectedConfiguration === null ||
        revoked === null
      ) {
        return unverifiableSnapshot();
      }

      return {
        configurationVerifiable: true,
        attestation,
        expectedConfiguration,
        supportedCapabilities: ENABLED_CAPABILITY_IDS,
        revoked,
      };
    },
  };
}

function createEnvironmentSignatureVerifier(
  env: Readonly<Record<string, string | undefined>>,
): SignatureVerifier {
  return {
    verify(payload, signature): SignatureVerificationResult {
      if (
        typeof signature !== "string" ||
        signature.trim().length === 0
      ) {
        return "missing";
      }
      const publicKeyBase64 =
        env[READINESS_ENV_KEYS.verifyKey]?.trim() ?? "";
      if (publicKeyBase64.length === 0) {
        // A present signature with no configured verification key never
        // passes: production wiring fails closed.
        return "invalid";
      }
      try {
        const publicKey = createPublicKey({
          key: Buffer.from(publicKeyBase64, "base64"),
          format: "der",
          type: "spki",
        });
        const valid = verifySignature(
          null,
          Buffer.from(payload, "utf8"),
          publicKey,
          Buffer.from(signature, "base64"),
        );
        return valid ? "valid" : "invalid";
      } catch {
        return "invalid";
      }
    },
  };
}

/**
 * Fail-closed production wiring. With no deployment configuration, attestation,
 * or verification key in the environment the fact source reports
 * `configurationVerifiable: false` and the verifier returns
 * `capturePermitted: false` with `unverifiable_configuration`.
 */
export function createDefaultReadinessDeps(
  options: DefaultReadinessOptions = {},
): {
  factSource: ReadinessFactSource;
  signatureVerifier: SignatureVerifier;
} {
  const env = options.env ?? process.env;
  return {
    factSource: createEnvironmentFactSource(env),
    signatureVerifier: createEnvironmentSignatureVerifier(env),
  };
}
