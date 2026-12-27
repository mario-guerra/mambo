/**
 * Rehearsal v5 — provider fact profile and capability registry
 * (MAMBO-57569-02-F1).
 *
 * `PROVIDER_FACTS` is the compiled, immutable view of the dated
 * primary-source fact record committed at
 * `docs/provider-facts/openai-realtime-gpt-realtime.md`. Every capability
 * decision is explicit: enabled capabilities are verified and carry at least
 * one primary source; disabled or unverifiable capabilities carry a required
 * reason. There is no permissive fallback.
 */

import type {
  ProviderFactClaim,
  ProviderFactRecord,
  ProviderSourceReference,
} from "../contracts";

/** Pinned provider identifiers. Every capability decision is bound to these. */
export const PINNED_PROVIDER_ID = "openai";
export const PINNED_MODEL_ID = "gpt-realtime";
export const PINNED_TRANSPORT_ID = "server-owned-websocket.v1";
export const PINNED_PRIVACY_POSTURE_ID = "zero-retention/no-training";
export const PINNED_CAPABILITY_ID = "realtime-interview";

export const MODEL_CAPABILITY_ID = `realtime-model:${PINNED_MODEL_ID}`;
export const TRANSPORT_CAPABILITY_ID = `realtime-transport:${PINNED_TRANSPORT_ID}`;
export const PRIVACY_CAPABILITY_ID = `privacy-posture:${PINNED_PRIVACY_POSTURE_ID}`;
export const ACCOUNT_ZERO_RETENTION_CAPABILITY_ID =
  "account-zero-retention-attestation";
export const TARIFF_CAPABILITY_ID = "realtime-tariff-rates";

/**
 * An enabled/disabled capability decision.
 *
 * An enabled decision must be verified and cite at least one primary source.
 * A disabled decision must carry a non-empty reason explaining what could not
 * be verified or why the capability stays off.
 */
export type CapabilityDecision =
  | {
      capabilityId: string;
      decision: "enabled";
      verified: true;
      sourceRefs: readonly [string, ...string[]];
      disabledReason?: undefined;
    }
  | {
      capabilityId: string;
      decision: "disabled";
      verified: boolean;
      sourceRefs: readonly string[];
      disabledReason: string;
    };

export interface ProviderCapabilityDecisions {
  readonly model: CapabilityDecision;
  readonly transport: CapabilityDecision;
  readonly privacyPosture: CapabilityDecision;
  readonly accountZeroRetention: CapabilityDecision;
  readonly tariffRates: CapabilityDecision;
}

/**
 * Typed provider-fact/capability decision profile carrying the pinned model,
 * transport, and privacy posture together with the dated fact records that
 * back them.
 */
export interface ProviderFactProfile {
  readonly factId: string;
  readonly provider: string;
  readonly recordedOn: string;
  readonly modelId: string;
  readonly transportId: string;
  readonly privacyPostureId: string;
  readonly capabilityId: string;
  readonly capabilities: ProviderCapabilityDecisions;
  readonly sources: readonly ProviderSourceReference[];
  readonly claims: readonly ProviderFactClaim[];
  readonly factRecords: readonly ProviderFactRecord[];
}

const ACCESS_DATE = "2026-12-27";

const SOURCES: readonly ProviderSourceReference[] = [
  {
    title: "OpenAI Realtime API guide",
    url: "https://platform.openai.com/docs/guides/realtime",
    accessedOn: ACCESS_DATE,
  },
  {
    title: "OpenAI Realtime API over WebSocket",
    url: "https://platform.openai.com/docs/guides/realtime-websocket",
    accessedOn: ACCESS_DATE,
  },
  {
    title: "OpenAI gpt-realtime model page",
    url: "https://platform.openai.com/docs/models/gpt-realtime",
    accessedOn: ACCESS_DATE,
  },
  {
    title: "OpenAI API data controls and retention",
    url: "https://platform.openai.com/docs/guides/your-data",
    accessedOn: ACCESS_DATE,
  },
];

const CLAIMS: readonly ProviderFactClaim[] = [
  {
    claim:
      "The OpenAI Realtime API documents gpt-realtime as a supported realtime model for speech-to-speech sessions.",
    status: "supported",
    sourceUrl: "https://platform.openai.com/docs/models/gpt-realtime",
    accessedOn: ACCESS_DATE,
  },
  {
    claim:
      "The Realtime API connects over WebSocket using server-side authentication with a provider API key, so a server-owned transport keeps provider authority out of the browser.",
    status: "supported",
    sourceUrl: "https://platform.openai.com/docs/guides/realtime-websocket",
    accessedOn: ACCESS_DATE,
  },
  {
    claim:
      "OpenAI states that API inputs and outputs are not used to train models by default.",
    status: "supported",
    sourceUrl: "https://platform.openai.com/docs/guides/your-data",
    accessedOn: ACCESS_DATE,
  },
  {
    claim:
      "Zero Data Retention is available for eligible API endpoints and accounts, subject to account-level approval.",
    status: "supported",
    sourceUrl: "https://platform.openai.com/docs/guides/your-data",
    accessedOn: ACCESS_DATE,
  },
  {
    claim:
      "Public primary sources cannot attest that Zero Data Retention is enabled for a specific deployment account; deployment-time attestation is required.",
    status: "unverifiable",
    sourceUrl: "https://platform.openai.com/docs/guides/your-data",
    accessedOn: ACCESS_DATE,
  },
  {
    claim:
      "Public primary sources do not publish deployment-specific per-modality tariff rates for this product's account; tariff values must come from the dated deployment tariff record at runtime.",
    status: "unverifiable",
    sourceUrl: "https://platform.openai.com/docs/guides/realtime",
    accessedOn: ACCESS_DATE,
  },
  {
    claim:
      "Public primary sources do not define a durable provider attestation revocation feed for this deployment; revocation must be supplied by the deployment configuration/transport seam.",
    status: "unverifiable",
    sourceUrl: "https://platform.openai.com/docs/guides/realtime-websocket",
    accessedOn: ACCESS_DATE,
  },
];

const FACT_RECORDS: readonly ProviderFactRecord[] = [
  {
    factId: "openai-realtime-model-gpt-realtime",
    provider: PINNED_PROVIDER_ID,
    capability: MODEL_CAPABILITY_ID,
    recordedOn: ACCESS_DATE,
    sources: SOURCES.filter((source) =>
      source.url.endsWith("/models/gpt-realtime") ||
      source.url.endsWith("/guides/realtime"),
    ),
    claims: CLAIMS.filter((claim) =>
      claim.sourceUrl.endsWith("/models/gpt-realtime"),
    ),
    capabilityDecision: "enabled",
  },
  {
    factId: "openai-realtime-transport-websocket",
    provider: PINNED_PROVIDER_ID,
    capability: TRANSPORT_CAPABILITY_ID,
    recordedOn: ACCESS_DATE,
    sources: SOURCES.filter((source) =>
      source.url.endsWith("/guides/realtime-websocket"),
    ),
    claims: CLAIMS.filter((claim) =>
      claim.sourceUrl.endsWith("/guides/realtime-websocket"),
    ),
    capabilityDecision: "enabled",
  },
  {
    factId: "openai-realtime-privacy-zero-retention-no-training",
    provider: PINNED_PROVIDER_ID,
    capability: PRIVACY_CAPABILITY_ID,
    recordedOn: ACCESS_DATE,
    sources: SOURCES.filter((source) => source.url.endsWith("/guides/your-data")),
    claims: CLAIMS.filter((claim) =>
      claim.sourceUrl.endsWith("/guides/your-data") &&
      claim.status === "supported",
    ),
    capabilityDecision: "enabled",
  },
  {
    factId: "openai-realtime-tariff-rates",
    provider: PINNED_PROVIDER_ID,
    capability: TARIFF_CAPABILITY_ID,
    recordedOn: ACCESS_DATE,
    sources: SOURCES.filter((source) => source.url.endsWith("/guides/realtime")),
    claims: CLAIMS.filter((claim) => claim.status === "unverifiable" && claim.sourceUrl.endsWith("/guides/realtime")),
    capabilityDecision: "disabled",
  },
  {
    factId: "openai-realtime-account-zero-retention-attestation",
    provider: PINNED_PROVIDER_ID,
    capability: ACCOUNT_ZERO_RETENTION_CAPABILITY_ID,
    recordedOn: ACCESS_DATE,
    sources: SOURCES.filter((source) => source.url.endsWith("/guides/your-data")),
    claims: CLAIMS.filter(
      (claim) =>
        claim.status === "unverifiable" &&
        claim.sourceUrl.endsWith("/guides/your-data"),
    ),
    capabilityDecision: "disabled",
  },
];

const MODEL_SOURCE_REF = "https://platform.openai.com/docs/models/gpt-realtime";
const TRANSPORT_SOURCE_REF =
  "https://platform.openai.com/docs/guides/realtime-websocket";
const PRIVACY_SOURCE_REFS = [
  "https://platform.openai.com/docs/guides/your-data",
  "https://platform.openai.com/docs/guides/realtime",
] as const;

const PROFILE: ProviderFactProfile = {
  factId: "openai-realtime-gpt-realtime",
  provider: PINNED_PROVIDER_ID,
  recordedOn: ACCESS_DATE,
  modelId: PINNED_MODEL_ID,
  transportId: PINNED_TRANSPORT_ID,
  privacyPostureId: PINNED_PRIVACY_POSTURE_ID,
  capabilityId: PINNED_CAPABILITY_ID,
  capabilities: {
    model: {
      capabilityId: MODEL_CAPABILITY_ID,
      decision: "enabled",
      verified: true,
      sourceRefs: [MODEL_SOURCE_REF],
    },
    transport: {
      capabilityId: TRANSPORT_CAPABILITY_ID,
      decision: "enabled",
      verified: true,
      sourceRefs: [TRANSPORT_SOURCE_REF],
    },
    privacyPosture: {
      capabilityId: PRIVACY_CAPABILITY_ID,
      decision: "enabled",
      verified: true,
      sourceRefs: PRIVACY_SOURCE_REFS,
    },
    accountZeroRetention: {
      capabilityId: ACCOUNT_ZERO_RETENTION_CAPABILITY_ID,
      decision: "disabled",
      verified: false,
      sourceRefs: ["https://platform.openai.com/docs/guides/your-data"],
      disabledReason:
        "Public primary sources cannot attest account-specific Zero Data Retention; deployment attestation is required at readiness time.",
    },
    tariffRates: {
      capabilityId: TARIFF_CAPABILITY_ID,
      decision: "disabled",
      verified: false,
      sourceRefs: ["https://platform.openai.com/docs/guides/realtime"],
      disabledReason:
        "Deployment-specific per-modality tariff rates are not published in public primary sources.",
    },
  },
  sources: SOURCES,
  claims: CLAIMS,
  factRecords: FACT_RECORDS,
};

/** Capability ids backed by an enabled provider fact decision. */
export const ENABLED_CAPABILITY_IDS: readonly string[] = Object.freeze(
  Object.values(PROFILE.capabilities)
    .filter((decision) => decision.decision === "enabled")
    .map((decision) => decision.capabilityId),
);

function isIsoCalendarDate(value: string): boolean {
  return /^\d{4}-\d{2}-\d{2}$/.test(value);
}

function isHttpsUrl(value: string): boolean {
  try {
    return new URL(value).protocol === "https:";
  } catch {
    return false;
  }
}

function assertCapabilityDecision(
  name: string,
  decision: CapabilityDecision,
): void {
  const sourceRefs: readonly string[] = decision.sourceRefs;
  for (const sourceRef of sourceRefs) {
    if (!isHttpsUrl(sourceRef)) {
      throw new Error(
        `provider-facts: ${name} sourceRef is not an https URL: ${sourceRef}`,
      );
    }
  }

  if (decision.decision === "enabled") {
    if (decision.verified !== true) {
      throw new Error(
        `provider-facts: enabled capability ${name} must carry verified true`,
      );
    }
    if (sourceRefs.length < 1) {
      throw new Error(
        `provider-facts: enabled capability ${name} must cite at least one source`,
      );
    }
    const enabledDisabledReason = (
      decision as { disabledReason?: string }
    ).disabledReason;
    if (
      typeof enabledDisabledReason === "string" &&
      enabledDisabledReason.trim().length > 0
    ) {
      throw new Error(
        `provider-facts: enabled capability ${name} must not carry a disabled reason`,
      );
    }
    return;
  }

  if (decision.decision !== "disabled") {
    throw new Error(
      `provider-facts: ${name} has an unknown decision ${String(
        (decision as { decision?: unknown }).decision,
      )}`,
    );
  }
  if (
    typeof decision.disabledReason !== "string" ||
    decision.disabledReason.trim().length === 0
  ) {
    throw new Error(
      `provider-facts: disabled capability ${name} must carry a non-empty reason`,
    );
  }
}

/**
 * Validates every profile invariant. Throws on the first violation so an
 * invalid registry fails closed at import time and in tests.
 */
export function assertProviderFactProfileInvariants(
  profile: ProviderFactProfile,
): void {
  if (profile.provider !== PINNED_PROVIDER_ID) {
    throw new Error(
      `provider-facts: provider must be ${PINNED_PROVIDER_ID}, got ${profile.provider}`,
    );
  }
  if (profile.modelId !== PINNED_MODEL_ID) {
    throw new Error(
      `provider-facts: model must be ${PINNED_MODEL_ID}, got ${profile.modelId}`,
    );
  }
  if (profile.transportId !== PINNED_TRANSPORT_ID) {
    throw new Error(
      `provider-facts: transport must be ${PINNED_TRANSPORT_ID}, got ${profile.transportId}`,
    );
  }
  if (profile.privacyPostureId !== PINNED_PRIVACY_POSTURE_ID) {
    throw new Error(
      `provider-facts: privacy posture must be ${PINNED_PRIVACY_POSTURE_ID}, got ${profile.privacyPostureId}`,
    );
  }
  if (!isIsoCalendarDate(profile.recordedOn)) {
    throw new Error(
      `provider-facts: recordedOn must be an ISO calendar date, got ${profile.recordedOn}`,
    );
  }

  for (const [name, decision] of Object.entries(profile.capabilities)) {
    assertCapabilityDecision(name, decision);
  }

  if (profile.sources.length === 0) {
    throw new Error("provider-facts: profile must cite at least one source");
  }
  for (const source of profile.sources) {
    if (!isHttpsUrl(source.url)) {
      throw new Error(
        `provider-facts: source URL must be https, got ${source.url}`,
      );
    }
    if (!isIsoCalendarDate(source.accessedOn)) {
      throw new Error(
        `provider-facts: source access date must be an ISO calendar date, got ${source.accessedOn}`,
      );
    }
  }

  if (profile.claims.length === 0) {
    throw new Error("provider-facts: profile must record at least one claim");
  }
  for (const claim of profile.claims) {
    if (!isHttpsUrl(claim.sourceUrl)) {
      throw new Error(
        `provider-facts: claim source URL must be https, got ${claim.sourceUrl}`,
      );
    }
    if (!isIsoCalendarDate(claim.accessedOn)) {
      throw new Error(
        `provider-facts: claim access date must be an ISO calendar date, got ${claim.accessedOn}`,
      );
    }
  }

  if (profile.factRecords.length === 0) {
    throw new Error("provider-facts: profile must carry fact records");
  }
  for (const record of profile.factRecords) {
    if (record.provider !== profile.provider) {
      throw new Error(
        `provider-facts: fact record ${record.factId} provider mismatch`,
      );
    }
    if (!isIsoCalendarDate(record.recordedOn)) {
      throw new Error(
        `provider-facts: fact record ${record.factId} recordedOn must be an ISO calendar date`,
      );
    }
    if (record.capabilityDecision !== "enabled" && record.capabilityDecision !== "disabled") {
      throw new Error(
        `provider-facts: fact record ${record.factId} has an unknown decision`,
      );
    }
    if (record.claims.length === 0) {
      throw new Error(
        `provider-facts: fact record ${record.factId} must carry at least one claim`,
      );
    }
    if (
      record.capabilityDecision === "disabled" &&
      !record.claims.some((claim) => claim.status === "unverifiable")
    ) {
      throw new Error(
        `provider-facts: disabled fact record ${record.factId} must carry at least one unverifiable claim`,
      );
    }
  }
}

function deepFreeze<T>(value: T): T {
  if (value !== null && typeof value === "object" && !Object.isFrozen(value)) {
    Object.freeze(value);
    for (const nested of Object.values(value as Record<string, unknown>)) {
      deepFreeze(nested);
    }
  }
  return value;
}

assertProviderFactProfileInvariants(PROFILE);

/**
 * Immutable compiled provider-fact profile. Deep-frozen at module load so
 * parallel lanes cannot mutate capability decisions or their chronology.
 */
export const PROVIDER_FACTS: ProviderFactProfile = deepFreeze(PROFILE);
