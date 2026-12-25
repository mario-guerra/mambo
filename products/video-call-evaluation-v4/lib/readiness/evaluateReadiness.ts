/**
 * Readiness verifier — component C2 (MAMBO-4752-03).
 *
 * `evaluateReadiness(input, now, window)` is a pure, deterministic, in-process
 * predicate evaluator. It reads no clock, environment, filesystem, network,
 * logging sink or randomness source: the server instant (`now`), the operating
 * window and the revocation lookup are injected, and the attestation signature
 * is checked against caller-supplied trusted Ed25519 keys. The function never
 * mutates its inputs, `now`, `window` or the revocation lookup.
 *
 * `capturePermitted` is the canonical polarity (INV-01): it is `true` if and
 * only if every required predicate passes. Any failed predicate, missing
 * field, malformed input, unavailable provider fact or unverifiable
 * configuration yields `capturePermitted === false` with deterministic reason
 * codes. There is no permissive fallback.
 *
 * `ReadinessVerificationDecision` narrows the shared API-envelope
 * `ReadinessDecision` (lib/contracts/index.ts:38-56) by omitting only the
 * generated envelope identity `decisionId` (lib/contracts/index.ts:40): the
 * evaluator is deterministic and owns no generated identifiers.
 *
 * Decision field derivations, all deterministic and evaluator-owned:
 * - `evaluatedAt` is the canonical ISO-8601 form of the injected `now`.
 * - `validUntil` is the verified freshness bound, `min(expiresAt,
 *   issuedAt + 24 h)`.
 * - `binding` is the server-owned `expectedBinding`, never the attested copy.
 * - `providerPosture.summary` is composed from the verified provider-fact
 *   registry and the evaluated posture/support outcomes; no attested free text
 *   enters the decision.
 * - `policyVersion` is the verified provider-fact registry schema version. The
 *   shared `ProviderFactRecord` (lib/provider-facts/index.ts:131-141) carries
 *   no dedicated policy-version field, so it is `""` when no registry verifies.
 */

import { createPublicKey, verify as verifySignedMessage } from "node:crypto";

import type { ReadinessDecision, ReadinessReason } from "../contracts";
import {
  REQUIRED_CAPABILITY_IDS,
  validateProviderFactsRegistry,
} from "../provider-facts";
import type { ProviderFactRecord } from "../provider-facts";

/** Canonical schema tag of the signed attestation body. */
export const ATTESTATION_PAYLOAD_SCHEMA = "readiness.attestation.v1";

/** Supported operating-window durations in minutes: exactly 5, 10 or 15. */
export const READINESS_DURATION_MINUTES = Object.freeze([5, 10, 15] as const);

/** Settlement grace in minutes: fixed at 5. */
export const SETTLEMENT_GRACE_MINUTES = 5;

/** Largest tolerated attestation issue time ahead of server time (5 minutes). */
export const MAX_FUTURE_SKEW_MINUTES = 5;

/** Largest tolerated attestation age (24 hours). */
export const MAX_ATTESTATION_AGE_MINUTES = 24 * 60;

const MINUTE_MS = 60_000;
const MAX_FUTURE_SKEW_MS = MAX_FUTURE_SKEW_MINUTES * MINUTE_MS;
const MAX_ATTESTATION_AGE_MS = MAX_ATTESTATION_AGE_MINUTES * MINUTE_MS;

/**
 * Injected server-time instant: an ISO-8601 UTC timestamp with an explicit
 * `Z` designator (`YYYY-MM-DDTHH:MM:SS(.sss)Z`). The shared contracts carry
 * instant fields as plain strings (lib/contracts/index.ts:44-45), so this
 * alias documents which strings are acceptable here; the module never reads an
 * ambient clock.
 */
export type ServerInstant = string;

/** Selected operating window; derived from the shared decision envelope. */
export type ReadinessWindow = ReadinessDecision["window"];

/** Supported operating-window duration in minutes. */
export type ReadinessDurationMinutes = ReadinessWindow["durationMinutes"];

/** Exact organization/project/model/transport binding; shared envelope shape. */
export type ReadinessBinding = ReadinessDecision["binding"];

/**
 * Narrowed C2 readiness decision: the shared `ReadinessDecision`
 * (lib/contracts/index.ts:38-56) without the generated envelope identity
 * `decisionId` (lib/contracts/index.ts:40). No dedicated C2 result type exists
 * in the shared contracts, so the narrowed type is derived by omission.
 */
export type ReadinessVerificationDecision = Omit<ReadinessDecision, "decisionId">;

/** Attestation signature material: Ed25519 over the canonical body bytes. */
export type AttestationSignature = {
  readonly algorithm: "ed25519";
  readonly keyId: string;
  /** Unpadded base64url encoding of the 64-byte Ed25519 signature. */
  readonly value: string;
};

/** Trusted Ed25519 verification key, injected with the verification input. */
export type AttestationVerificationKey = {
  readonly keyId: string;
  readonly algorithm: "ed25519";
  /** PEM-encoded SPKI public key. */
  readonly publicKey: string;
};

/** Provider privacy posture attested for the bound deployment. */
export type ReadinessPrivacyPosture = {
  readonly posture: "supported" | "unsupported";
  /**
   * Redacted human summary carried inside the signed body; it is never copied
   * verbatim into the decision.
   */
  readonly summary: string;
};

/** Support decision attested for the bound deployment. */
export type ReadinessSupportDecision = "supported" | "unsupported";

/** Attestation body covered by `signature`. */
export type ReadinessAttestationBody = {
  readonly attestationId: string;
  readonly issuedAt: ServerInstant;
  readonly expiresAt: ServerInstant;
  readonly binding: ReadinessBinding;
  readonly privacyPosture: ReadinessPrivacyPosture;
  readonly supportDecision: ReadinessSupportDecision;
};

/** Signed provider attestation presented to the readiness verifier. */
export type ReadinessAttestation = ReadinessAttestationBody & {
  readonly signature: AttestationSignature;
};

/** Injected revocation lookup; read-only for the verifier. */
export type ReadinessRevocationLookup = {
  readonly revokedAttestationIds: readonly string[];
};

/**
 * Input to `evaluateReadiness`. No MAMBO-4752-02 module exports a narrow
 * verifier input, so this local type composes the shared provider-fact record
 * with the attestation, binding, support, privacy, revocation and server-time
 * types.
 */
export type ReadinessVerificationInput = {
  /** Signed attestation whose signed body carries the evaluated claims. */
  readonly attestation: ReadinessAttestation;
  /**
   * Server-owned expectation for the exact organization, project, model and
   * transport contract. Reported as the decision's `binding`.
   */
  readonly expectedBinding: ReadinessBinding;
  /** Committed provider-fact registry (C1) the deployment is verified against. */
  readonly providerFacts: ProviderFactRecord;
  /** Injected revocation lookup. */
  readonly revocation: ReadinessRevocationLookup;
  /** Trusted Ed25519 verification keys. */
  readonly trustedKeys: readonly AttestationVerificationKey[];
};

const ISO_INSTANT_PATTERN =
  /^(\d{4})-(\d{2})-(\d{2})T(\d{2}):(\d{2}):(\d{2})(?:\.(\d{1,3}))?Z$/;

/** Unpadded base64url of exactly 64 bytes is 86 characters. */
const SIGNATURE_VALUE_PATTERN = /^[A-Za-z0-9_-]{86}$/;

const ED25519_SIGNATURE_BYTES = 64;

type UnknownRecord = Record<string, unknown>;

type ParsedInstant = {
  readonly text: string;
  readonly ms: number;
};

type AttestationEnvelope = {
  readonly body: ReadinessAttestationBody;
  readonly signature: AttestationSignature;
  readonly issuedAtMs: number;
  readonly expiresAtMs: number;
};

type VerificationEnvelope = {
  readonly attestation: AttestationEnvelope;
  readonly expectedBinding: ReadinessBinding;
  readonly providerFacts: ProviderFactRecord;
  readonly revokedAttestationIds: readonly string[];
  readonly trustedKeys: readonly AttestationVerificationKey[];
};

type DecisionBase = {
  readonly evaluatedAt: string;
  readonly validUntil: string;
  readonly window: ReadinessWindow;
  readonly binding: ReadinessBinding;
  readonly providerPosture: { readonly summary: string };
  readonly policyVersion: string;
};

function isRecord(value: unknown): value is UnknownRecord {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

function isNonEmptyString(value: unknown): value is string {
  return typeof value === "string" && value.trim().length > 0;
}

function daysInMonth(year: number, month: number): number {
  if (month === 2) {
    const leap = (year % 4 === 0 && year % 100 !== 0) || year % 400 === 0;
    return leap ? 29 : 28;
  }
  return month === 4 || month === 6 || month === 9 || month === 11 ? 30 : 31;
}

/**
 * Parse an ISO-8601 UTC instant without any ambient clock read. Calendar
 * components are validated explicitly so that out-of-range dates (for example
 * `2026-02-30T00:00:00Z`) are rejected rather than normalized by the runtime.
 */
function parseInstant(value: unknown): ParsedInstant | null {
  if (typeof value !== "string") return null;
  const match = ISO_INSTANT_PATTERN.exec(value);
  if (match === null) return null;
  const year = Number(match[1]);
  const month = Number(match[2]);
  const day = Number(match[3]);
  const hour = Number(match[4]);
  const minute = Number(match[5]);
  const second = Number(match[6]);
  const millis = match[7] === undefined ? 0 : Number(match[7].padEnd(3, "0"));
  // `Date.UTC` maps years 0-99 onto 1900-1999; four-digit years below 1000 are
  // rejected so the parsed instant never silently shifts by a millennium.
  if (year < 1000) return null;
  if (month < 1 || month > 12) return null;
  if (day < 1 || day > daysInMonth(year, month)) return null;
  if (hour > 23 || minute > 59 || second > 59) return null;
  return {
    text: value,
    ms: Date.UTC(year, month - 1, day, hour, minute, second, millis),
  };
}

function formatInstant(ms: number): string {
  return new Date(ms).toISOString();
}

/** Freshness bound of a verified attestation: its expiry or its 24 h age cap. */
function freshnessBoundMs(issuedAtMs: number, expiresAtMs: number): number {
  return Math.min(expiresAtMs, issuedAtMs + MAX_ATTESTATION_AGE_MS);
}

function readWindow(value: unknown): ReadinessWindow | null {
  if (!isRecord(value)) return null;
  const { durationMinutes, settlementGraceMinutes } = value;
  if (
    durationMinutes !== 5 &&
    durationMinutes !== 10 &&
    durationMinutes !== 15
  ) {
    return null;
  }
  if (settlementGraceMinutes !== SETTLEMENT_GRACE_MINUTES) return null;
  return {
    durationMinutes,
    settlementGraceMinutes: SETTLEMENT_GRACE_MINUTES,
  };
}

function readBinding(value: unknown): ReadinessBinding | null {
  if (!isRecord(value)) return null;
  const { org, project, model, transportContract } = value;
  if (
    !isNonEmptyString(org) ||
    !isNonEmptyString(project) ||
    !isNonEmptyString(model) ||
    !isNonEmptyString(transportContract)
  ) {
    return null;
  }
  return { org, project, model, transportContract };
}

function readPrivacyPosture(value: unknown): ReadinessPrivacyPosture | null {
  if (!isRecord(value)) return null;
  const { posture, summary } = value;
  if (posture !== "supported" && posture !== "unsupported") return null;
  if (typeof summary !== "string") return null;
  return { posture, summary };
}

function readSignature(value: unknown): AttestationSignature | null {
  if (!isRecord(value)) return null;
  const { algorithm, keyId, value: encoded } = value;
  if (algorithm !== "ed25519") return null;
  if (!isNonEmptyString(keyId)) return null;
  if (typeof encoded !== "string") return null;
  return { algorithm, keyId, value: encoded };
}

function readAttestation(value: unknown): AttestationEnvelope | null {
  if (!isRecord(value)) return null;
  const {
    attestationId,
    issuedAt,
    expiresAt,
    binding,
    privacyPosture,
    supportDecision,
    signature,
  } = value;
  if (!isNonEmptyString(attestationId)) return null;
  const parsedIssuedAt = parseInstant(issuedAt);
  const parsedExpiresAt = parseInstant(expiresAt);
  if (parsedIssuedAt === null || parsedExpiresAt === null) return null;
  const parsedBinding = readBinding(binding);
  const parsedPosture = readPrivacyPosture(privacyPosture);
  if (parsedBinding === null || parsedPosture === null) return null;
  if (supportDecision !== "supported" && supportDecision !== "unsupported") {
    return null;
  }
  const parsedSignature = readSignature(signature);
  if (parsedSignature === null) return null;
  return {
    body: {
      attestationId,
      issuedAt: parsedIssuedAt.text,
      expiresAt: parsedExpiresAt.text,
      binding: parsedBinding,
      privacyPosture: parsedPosture,
      supportDecision,
    },
    signature: parsedSignature,
    issuedAtMs: parsedIssuedAt.ms,
    expiresAtMs: parsedExpiresAt.ms,
  };
}

function readRevocationLookup(value: unknown): readonly string[] | null {
  if (!isRecord(value)) return null;
  const revoked = value.revokedAttestationIds;
  if (!Array.isArray(revoked)) return null;
  if (!revoked.every((id): id is string => typeof id === "string")) return null;
  return revoked;
}

function readTrustedKeys(
  value: unknown,
): readonly AttestationVerificationKey[] | null {
  if (!Array.isArray(value)) return null;
  const keys: AttestationVerificationKey[] = [];
  for (const entry of value) {
    if (!isRecord(entry)) return null;
    const { keyId, algorithm, publicKey } = entry;
    if (!isNonEmptyString(keyId) || !isNonEmptyString(publicKey)) return null;
    if (algorithm !== "ed25519") return null;
    keys.push({ keyId, algorithm, publicKey });
  }
  return keys;
}

function readEnvelope(input: unknown): VerificationEnvelope | null {
  if (!isRecord(input)) return null;
  const attestation = readAttestation(input.attestation);
  const expectedBinding = readBinding(input.expectedBinding);
  const revokedAttestationIds = readRevocationLookup(input.revocation);
  const trustedKeys = readTrustedKeys(input.trustedKeys);
  if (
    attestation === null ||
    expectedBinding === null ||
    revokedAttestationIds === null ||
    trustedKeys === null
  ) {
    return null;
  }
  if (!isRecord(input.providerFacts)) return null;
  return {
    attestation,
    expectedBinding,
    providerFacts: input.providerFacts as unknown as ProviderFactRecord,
    revokedAttestationIds,
    trustedKeys,
  };
}

/**
 * Validate the injected provider-fact registry. Returns `null` when the record
 * fails registry validation (or cannot be validated at all), which makes the
 * deployment configuration unverifiable.
 */
function readVerifiedProviderFacts(
  value: unknown,
): ProviderFactRecord | null {
  if (!isRecord(value)) return null;
  const record = value as unknown as ProviderFactRecord;
  try {
    return validateProviderFactsRegistry(record).ok ? record : null;
  } catch {
    return null;
  }
}

/**
 * Canonical byte payload signed by the provider attestation. The object is
 * assembled here in a fixed key order so `JSON.stringify` is deterministic.
 */
export function canonicalAttestationPayload(
  body: ReadinessAttestationBody,
): string {
  return JSON.stringify({
    schema: ATTESTATION_PAYLOAD_SCHEMA,
    attestationId: body.attestationId,
    issuedAt: body.issuedAt,
    expiresAt: body.expiresAt,
    binding: {
      org: body.binding.org,
      project: body.binding.project,
      model: body.binding.model,
      transportContract: body.binding.transportContract,
    },
    privacyPosture: {
      posture: body.privacyPosture.posture,
      summary: body.privacyPosture.summary,
    },
    supportDecision: body.supportDecision,
  });
}

function isSignatureValid(
  body: ReadinessAttestationBody,
  signature: AttestationSignature,
  trustedKeys: readonly AttestationVerificationKey[],
): boolean {
  if (signature.algorithm !== "ed25519") return false;
  const matchingKeys = trustedKeys.filter(
    (key) => key.keyId === signature.keyId,
  );
  if (matchingKeys.length !== 1) return false;
  const key = matchingKeys[0];
  if (key.algorithm !== "ed25519") return false;
  if (!SIGNATURE_VALUE_PATTERN.test(signature.value)) return false;
  const signatureBytes = Buffer.from(signature.value, "base64url");
  if (signatureBytes.length !== ED25519_SIGNATURE_BYTES) return false;
  try {
    const publicKey = createPublicKey({ key: key.publicKey, format: "pem" });
    if (publicKey.asymmetricKeyType !== "ed25519") return false;
    return verifySignedMessage(
      null,
      Buffer.from(canonicalAttestationPayload(body), "utf8"),
      publicKey,
      signatureBytes,
    );
  } catch {
    return false;
  }
}

function hasUnverifiedGroundingFact(record: ProviderFactRecord): boolean {
  for (const capabilityId of REQUIRED_CAPABILITY_IDS) {
    const capability = record.capabilities.find(
      (candidate) => candidate.capabilityId === capabilityId,
    );
    if (capability === undefined) return true;
    const fact = record.facts.find(
      (candidate) => candidate.factId === capability.groundingFactId,
    );
    if (fact === undefined || fact.status !== "verified") return true;
  }
  return false;
}

function hasDisabledRequiredCapability(record: ProviderFactRecord): boolean {
  for (const capabilityId of REQUIRED_CAPABILITY_IDS) {
    const capability = record.capabilities.find(
      (candidate) => candidate.capabilityId === capabilityId,
    );
    if (capability === undefined || capability.state !== "enabled") return true;
  }
  return false;
}

function isBindingMismatched(
  expected: ReadinessBinding,
  attested: ReadinessBinding,
  verifiedProviderFacts: ProviderFactRecord | null,
): boolean {
  if (
    expected.org !== attested.org ||
    expected.project !== attested.project ||
    expected.model !== attested.model ||
    expected.transportContract !== attested.transportContract
  ) {
    return true;
  }
  if (verifiedProviderFacts === null) return false;
  const provider = verifiedProviderFacts.provider;
  return (
    expected.model !== provider.modelId ||
    expected.transportContract !== provider.transportContract
  );
}

/**
 * Evaluate every predicate independently, in a fixed order, so a decision
 * carries all failed reason codes deterministically.
 */
function evaluatePredicates(
  envelope: VerificationEnvelope,
  verifiedProviderFacts: ProviderFactRecord | null,
  nowMs: number,
  window: ReadinessWindow,
): ReadinessReason[] {
  const reasons: ReadinessReason[] = [];
  const { body, signature, issuedAtMs, expiresAtMs } = envelope.attestation;

  if (!isSignatureValid(body, signature, envelope.trustedKeys)) {
    reasons.push("SIG_INVALID");
  }

  if (
    verifiedProviderFacts === null ||
    hasUnverifiedGroundingFact(verifiedProviderFacts)
  ) {
    reasons.push("CONFIG_UNVERIFIABLE");
  }

  if (
    isBindingMismatched(
      envelope.expectedBinding,
      body.binding,
      verifiedProviderFacts,
    )
  ) {
    reasons.push("BINDING_MISMATCH");
  }

  if (body.privacyPosture.posture !== "supported") {
    reasons.push("PRIVACY_POSTURE_UNSUPPORTED");
  }

  const registrySupportsCapabilities =
    verifiedProviderFacts === null
      ? null
      : !hasDisabledRequiredCapability(verifiedProviderFacts);
  if (
    body.supportDecision !== "supported" ||
    registrySupportsCapabilities === false
  ) {
    reasons.push("CAPABILITY_UNSUPPORTED");
  }

  if (issuedAtMs - nowMs > MAX_FUTURE_SKEW_MS) {
    reasons.push("ISSUE_TIME_FUTURE_SKEW");
  }

  if (nowMs - issuedAtMs > MAX_ATTESTATION_AGE_MS) {
    reasons.push("AGE_EXCEEDS_24H");
  }

  if (expiresAtMs <= nowMs || expiresAtMs <= issuedAtMs) {
    reasons.push("EXPIRY_INSUFFICIENT");
  }

  const requiredFreshnessMs =
    (window.durationMinutes + window.settlementGraceMinutes) * MINUTE_MS;
  if (
    freshnessBoundMs(issuedAtMs, expiresAtMs) - nowMs <
    requiredFreshnessMs
  ) {
    reasons.push("WINDOW_EXCEEDS_REMAINING_FRESHNESS");
  }

  if (envelope.revokedAttestationIds.includes(body.attestationId)) {
    reasons.push("REVOKED");
  }

  return reasons;
}

function echoBinding(value: unknown): ReadinessBinding {
  const record = isRecord(value) ? value : {};
  return {
    org: typeof record.org === "string" ? record.org : "",
    project: typeof record.project === "string" ? record.project : "",
    model: typeof record.model === "string" ? record.model : "",
    transportContract:
      typeof record.transportContract === "string"
        ? record.transportContract
        : "",
  };
}

function echoValidUntil(attestation: unknown): string {
  if (!isRecord(attestation)) return "";
  const issuedAt = parseInstant(attestation.issuedAt);
  const expiresAt = parseInstant(attestation.expiresAt);
  if (issuedAt === null || expiresAt === null) return "";
  return formatInstant(freshnessBoundMs(issuedAt.ms, expiresAt.ms));
}

/**
 * Compose the redacted provider posture summary from the verified provider-fact
 * registry and the evaluated posture/support outcomes. Attested free text never
 * enters the decision.
 */
function providerPostureSummary(
  verifiedProviderFacts: ProviderFactRecord | null,
  envelope: VerificationEnvelope | null,
): string {
  if (verifiedProviderFacts === null || envelope === null) return "";
  const provider = verifiedProviderFacts.provider;
  const { posture } = envelope.attestation.body.privacyPosture;
  const supportDecision = envelope.attestation.body.supportDecision;
  return (
    `${provider.providerId}/${provider.modelId}/${provider.transportContract}` +
    ` privacy_posture=${posture} support_decision=${supportDecision}`
  );
}

function buildDecision(
  base: DecisionBase,
  capturePermitted: boolean,
  reasonCodes: readonly ReadinessReason[],
): ReadinessVerificationDecision {
  return {
    schema_version: "readiness.v1",
    state: capturePermitted ? "supported" : "blocked",
    capturePermitted,
    reasonCodes: [...reasonCodes],
    evaluatedAt: base.evaluatedAt,
    validUntil: base.validUntil,
    window: { ...base.window },
    binding: { ...base.binding },
    providerPosture: { summary: base.providerPosture.summary },
    policyVersion: base.policyVersion,
  };
}

/**
 * Evaluate readiness for one operating window against the injected server
 * instant. Pure and deterministic: returns the canonical C2 decision with
 * `capturePermitted === true` only when every predicate passes.
 */
export function evaluateReadiness(
  input: ReadinessVerificationInput,
  now: ServerInstant,
  window: ReadinessWindow,
): ReadinessVerificationDecision {
  const parsedNow = parseInstant(now);
  const parsedWindow = readWindow(window);
  const envelope = readEnvelope(input);
  const verifiedProviderFacts = readVerifiedProviderFacts(
    isRecord(input) ? input.providerFacts : undefined,
  );

  const base: DecisionBase = {
    evaluatedAt: parsedNow === null ? "" : formatInstant(parsedNow.ms),
    validUntil: echoValidUntil(isRecord(input) ? input.attestation : undefined),
    window: parsedWindow ?? {
      durationMinutes: 5,
      settlementGraceMinutes: SETTLEMENT_GRACE_MINUTES,
    },
    binding: echoBinding(
      isRecord(input) ? input.expectedBinding : undefined,
    ),
    providerPosture: {
      summary: providerPostureSummary(verifiedProviderFacts, envelope),
    },
    policyVersion:
      verifiedProviderFacts === null ? "" : verifiedProviderFacts.schemaVersion,
  };

  if (parsedNow === null || parsedWindow === null || envelope === null) {
    return buildDecision(base, false, ["MALFORMED_INPUT"]);
  }

  const reasons = evaluatePredicates(
    envelope,
    verifiedProviderFacts,
    parsedNow.ms,
    parsedWindow,
  );
  if (reasons.length === 0) {
    return buildDecision(base, true, ["READINESS_SUPPORTED"]);
  }
  return buildDecision(base, false, reasons);
}
