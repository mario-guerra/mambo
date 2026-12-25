/**
 * Provider facts and tariff registry (C1, MAMBO-4752-02).
 *
 * This module is the single source of truth for the committed provider fact
 * record. It is a pure, dependency-free module: zero imports and no network,
 * clock, environment, console or filesystem access. Consumers must read the
 * exported record verbatim; state is never reinterpreted or defaulted.
 */

export const FACT_SCHEMA_VERSION = "provider-facts.v1";
export const FACT_ACCESS_DATE = "2026-12-25";
export const TARIFF_EFFECTIVE_DATE = "2026-12-25";

/** Integer money constants: 1 USD = 10^9 nanos, 1 cent = 10^7 nanos. */
export const USD_NANOS_PER_CENT = 10_000_000;
export const USD_NANOS_PER_USD = 1_000_000_000;

/** The one selected provider, model and server-owned transport contract (D-1). */
export const providerId = "openai_realtime";
export const providerName = "OpenAI Realtime API";
export const modelId = "gpt-realtime";
export const transportContract = "server-owned-websocket.v1";

export const MODALITIES = Object.freeze([
  "audio_in",
  "audio_out",
  "visual_in",
] as const);
export type Modality = (typeof MODALITIES)[number];

export const FACT_TOPICS = Object.freeze([
  "model_and_transport",
  "authentication_boundary",
  "usage_event_semantics",
  "modality_tariffs",
  "attestation_or_deployed_configuration",
  "revocation",
  "privacy_posture",
  "retention_controls",
  "unsupported_claims",
] as const);
export type FactTopic = (typeof FACT_TOPICS)[number];

export const REQUIRED_CAPABILITY_IDS = Object.freeze([
  "provider_model_and_transport",
  "authentication_boundary",
  "usage_event_intake",
  "signed_deployment_attestation",
  "revocation_check",
  "privacy_posture",
  "enterprise_retention_configuration",
  "audio_in_tariff",
  "audio_out_tariff",
  "visual_in_tariff",
] as const);
export type RequiredCapabilityId = (typeof REQUIRED_CAPABILITY_IDS)[number];

export const PROVIDER_FACTS_DOC_REQUIRED_HEADINGS = Object.freeze([
  "## 1. Record scope and access date",
  "## 2. Provider, model, and transport selection",
  "## 3. Primary sources",
  "## 4. Supported model and transport",
  "## 5. Authentication boundary",
  "## 6. Usage event semantics",
  "## 7. Modality tariffs",
  "## 8. Attestation and deployed-configuration facts",
  "## 9. Revocation",
  "## 10. Privacy posture",
  "## 11. Retention controls",
  "## 12. Unsupported claims, conflicts and escalations",
  "## §Verification record",
] as const);

export type FactStatus = "verified" | "unverifiable" | "unsupported";
export type RetrievalStatus = "retrieved" | "unavailable";
export type CapabilityState = "enabled" | "disabled";

export type ProviderSelection = {
  readonly providerId: string;
  readonly providerName: string;
  readonly modelId: string;
  readonly transportContract: string;
};

export type SourceRecord = {
  readonly sourceId: string;
  readonly title: string;
  readonly url: string;
  readonly publisher: string;
  readonly accessedOn: string;
  readonly retrievalStatus: RetrievalStatus;
  readonly retrievalNote: string;
};

export type FactClaim = {
  readonly factId: string;
  readonly topic: FactTopic;
  readonly claim: string;
  readonly status: FactStatus;
  readonly sourceRef: string;
  readonly escalationId: string | null;
};

export type TariffEntry = {
  readonly tariffId: string;
  readonly modality: Modality;
  readonly unit: string;
  readonly usdNanosPerUnit: number;
  readonly tariffDecimal: string;
  readonly effectiveFrom: string;
  readonly sourceRef: string;
};

export type CapabilityRecord = {
  readonly capabilityId: string;
  readonly state: CapabilityState;
  readonly groundingFactId: string;
  readonly disabledReason: string | null;
  readonly escalationId: string | null;
};

export type EscalationCondition = {
  readonly escalationId: string;
  readonly summary: string;
  readonly affectedEpicIds: readonly string[];
  readonly requiredDecision: string;
  readonly safeDefault: string;
  readonly rollbackTrigger: string;
};

export type ProviderFactRecord = {
  readonly schemaVersion: "provider-facts.v1";
  readonly recordId: string;
  readonly accessedOn: "2026-12-25";
  readonly provider: ProviderSelection;
  readonly sources: readonly SourceRecord[];
  readonly facts: readonly FactClaim[];
  readonly tariffs: readonly TariffEntry[];
  readonly capabilities: readonly CapabilityRecord[];
  readonly escalations: readonly EscalationCondition[];
};

export type TariffUnavailableReason =
  | "unknown_modality"
  | "invalid_date"
  | "no_effective_tariff"
  | "ambiguous_effective_date"
  | "unknown_tariff";

export type TariffLookupResult =
  | { readonly status: "found"; readonly tariff: TariffEntry }
  | { readonly status: "unavailable"; readonly reason: TariffUnavailableReason };

export type EntityLookup<T> =
  | { readonly status: "found"; readonly value: T }
  | { readonly status: "unknown"; readonly id: string };

export type RegistryViolationCode =
  | "invalid_schema_version"
  | "invalid_record_id"
  | "invalid_access_date"
  | "invalid_provider_selection"
  | "invalid_source"
  | "duplicate_source_id"
  | "source_access_date_mismatch"
  | "invalid_fact"
  | "duplicate_fact_id"
  | "unknown_fact_topic"
  | "invalid_fact_status"
  | "missing_required_topic_claim"
  | "unknown_source_ref"
  | "unknown_escalation_ref"
  | "verified_claim_unretrieved_source"
  | "unverified_claim_missing_escalation"
  | "invalid_escalation"
  | "duplicate_escalation_id"
  | "invalid_tariff"
  | "duplicate_tariff_id"
  | "invalid_tariff_modality"
  | "invalid_tariff_amount"
  | "invalid_tariff_effective_date"
  | "ambiguous_tariff_effective_date"
  | "invalid_capability"
  | "duplicate_capability_id"
  | "missing_required_capability"
  | "unknown_fact_ref"
  | "enabled_capability_unverified"
  | "enabled_capability_without_tariff"
  | "disabled_capability_missing_reason"
  | "disabled_capability_missing_escalation";

export type RegistryViolation = {
  readonly code: RegistryViolationCode;
  readonly path: string;
  readonly message: string;
};

export type ValidationResult = {
  readonly ok: boolean;
  readonly violations: readonly RegistryViolation[];
};

const RETRIEVAL_NOTE =
  "Source retrieval was attempted on 2026-12-25 and denied by the stage sandbox network policy; page content was not read.";

const selection: ProviderSelection = Object.freeze({
  providerId,
  providerName,
  modelId,
  transportContract,
});

const sources = [
  {
    sourceId: "src_openai_realtime_guide",
    title: "OpenAI Realtime API guide",
    url: "https://platform.openai.com/docs/guides/realtime",
    publisher: "OpenAI",
    accessedOn: FACT_ACCESS_DATE,
    retrievalStatus: "unavailable",
    retrievalNote: RETRIEVAL_NOTE,
  },
  {
    sourceId: "src_openai_realtime_api",
    title: "OpenAI Realtime API reference",
    url: "https://platform.openai.com/docs/api-reference/realtime",
    publisher: "OpenAI",
    accessedOn: FACT_ACCESS_DATE,
    retrievalStatus: "unavailable",
    retrievalNote: RETRIEVAL_NOTE,
  },
  {
    sourceId: "src_openai_pricing",
    title: "OpenAI API pricing",
    url: "https://platform.openai.com/docs/pricing",
    publisher: "OpenAI",
    accessedOn: FACT_ACCESS_DATE,
    retrievalStatus: "unavailable",
    retrievalNote: RETRIEVAL_NOTE,
  },
  {
    sourceId: "src_openai_enterprise_privacy",
    title: "OpenAI enterprise privacy commitments",
    url: "https://openai.com/policies/enterprise-privacy/",
    publisher: "OpenAI",
    accessedOn: FACT_ACCESS_DATE,
    retrievalStatus: "unavailable",
    retrievalNote: RETRIEVAL_NOTE,
  },
  {
    sourceId: "src_openai_data_controls",
    title: "OpenAI data controls and retention",
    url: "https://platform.openai.com/docs/guides/your-data",
    publisher: "OpenAI",
    accessedOn: FACT_ACCESS_DATE,
    retrievalStatus: "unavailable",
    retrievalNote: RETRIEVAL_NOTE,
  },
  {
    sourceId: "src_openai_security",
    title: "OpenAI security and privacy",
    url: "https://openai.com/security-and-privacy/",
    publisher: "OpenAI",
    accessedOn: FACT_ACCESS_DATE,
    retrievalStatus: "unavailable",
    retrievalNote: RETRIEVAL_NOTE,
  },
] as const satisfies readonly SourceRecord[];

const facts = [
  {
    factId: "fact_model_and_transport",
    topic: "model_and_transport",
    claim:
      "The selected provider exposes the selected realtime model over the server-owned transport contract.",
    status: "unverifiable",
    sourceRef: "src_openai_realtime_guide",
    escalationId: "esc_source_retrieval",
  },
  {
    factId: "fact_authentication_boundary",
    topic: "authentication_boundary",
    claim:
      "Provider authentication stays server-side so browser code receives no provider key, session secret or reusable authority.",
    status: "unverifiable",
    sourceRef: "src_openai_realtime_api",
    escalationId: "esc_source_retrieval",
  },
  {
    factId: "fact_usage_event_semantics",
    topic: "usage_event_semantics",
    claim:
      "Provider usage events are server-observable per modality with sufficient identifiers to attribute them to one session.",
    status: "unverifiable",
    sourceRef: "src_openai_realtime_api",
    escalationId: "esc_source_retrieval",
  },
  {
    factId: "fact_modality_tariffs",
    topic: "modality_tariffs",
    claim:
      "The provider publishes tariff-dated per-modality rates for audio_in, audio_out and visual_in.",
    status: "unverifiable",
    sourceRef: "src_openai_pricing",
    escalationId: "esc_source_retrieval",
  },
  {
    factId: "fact_signed_deployment_attestation",
    topic: "attestation_or_deployed_configuration",
    claim:
      "The provider issues a signed deployment attestation or equivalent deployed-configuration proof usable by server-side readiness verification.",
    status: "unverifiable",
    sourceRef: "src_openai_security",
    escalationId: "esc_signed_deployment_attestation",
  },
  {
    factId: "fact_revocation",
    topic: "revocation",
    claim:
      "The provider exposes a revocation signal or status that readiness verification can check against server time.",
    status: "unverifiable",
    sourceRef: "src_openai_security",
    escalationId: "esc_source_retrieval",
  },
  {
    factId: "fact_privacy_posture",
    topic: "privacy_posture",
    claim:
      "The provider's documented data-control posture supports transient processing and the required setup disclosures.",
    status: "unverifiable",
    sourceRef: "src_openai_enterprise_privacy",
    escalationId: "esc_source_retrieval",
  },
  {
    factId: "fact_retention_controls",
    topic: "retention_controls",
    claim:
      "The provider exposes enterprise retention configuration that bounds provider-side retention independently of application retention.",
    status: "unverifiable",
    sourceRef: "src_openai_data_controls",
    escalationId: "esc_enterprise_retention_configuration",
  },
  {
    factId: "fact_unsupported_claims",
    topic: "unsupported_claims",
    claim:
      "No additional provider capability relied on by the product is asserted unsupported without primary-source confirmation.",
    status: "unverifiable",
    sourceRef: "src_openai_security",
    escalationId: "esc_source_retrieval",
  },
] as const satisfies readonly FactClaim[];

const escalations = [
  {
    escalationId: "esc_source_retrieval",
    summary:
      "Primary-source provider documentation could not be retrieved at access date 2026-12-25 because the stage sandbox denied outbound network access, so every provider claim remains unverifiable.",
    affectedEpicIds: ["AC-27", "AC-23", "INV-01", "INV-11"],
    requiredDecision:
      "Operator retrieves the cited primary sources at the recorded access date and confirms or corrects each provider claim, or parks the provider-dependent feature.",
    safeDefault:
      "Every provider capability remains disabled; readiness blocks capture and no tariff figure is used.",
    rollbackTrigger:
      "Epic Rollback: provider facts cannot verify a required capability.",
  },
  {
    escalationId: "esc_signed_deployment_attestation",
    summary:
      "The epic requires signed deployment attestation or deployed-configuration verification, but no primary source could be retrieved to confirm that the selected provider offers it.",
    affectedEpicIds: ["AC-01", "AC-27", "INV-01"],
    requiredDecision:
      "Operator confirms a primary-source signed deployment attestation mechanism or selects a provider that offers one.",
    safeDefault:
      "The signed_deployment_attestation capability remains disabled and readiness cannot permit capture.",
    rollbackTrigger:
      "Epic Rollback: a provider conflict would weaken the readiness contract.",
  },
  {
    escalationId: "esc_enterprise_retention_configuration",
    summary:
      "The epic requires provider retention controls, but no primary source could be retrieved to confirm an enterprise retention configuration for the selected provider.",
    affectedEpicIds: ["AC-13", "AC-27", "INV-01"],
    requiredDecision:
      "Operator confirms a primary-source enterprise retention configuration or accepts the documented retention limitation without weakening the contract.",
    safeDefault:
      "The enterprise_retention_configuration capability remains disabled and provider retention is not represented as enforced.",
    rollbackTrigger:
      "Epic Rollback: retention or redaction cannot be enforced from verified provider facts.",
  },
  {
    escalationId: "esc_audio_in_tariff",
    summary:
      "The epic requires a tariff-dated audio_in modality tariff, but no primary-source tariff figure was retrievable at 2026-12-25 and no figure was authored from memory.",
    affectedEpicIds: ["AC-23", "AC-14", "AC-27", "INV-11"],
    requiredDecision:
      "Operator records a primary-source audio_in tariff effective on the tariff effective date and confirms the access date.",
    safeDefault:
      "The audio_in_tariff capability remains disabled and audio_in usage cannot be priced or settled.",
    rollbackTrigger:
      "Epic Rollback: provider facts cannot verify a required capability, so settlement remains blocked.",
  },
  {
    escalationId: "esc_audio_out_tariff",
    summary:
      "The epic requires a tariff-dated audio_out modality tariff, but no primary-source tariff figure was retrievable at 2026-12-25 and no figure was authored from memory.",
    affectedEpicIds: ["AC-23", "AC-14", "AC-27", "INV-11"],
    requiredDecision:
      "Operator records a primary-source audio_out tariff effective on the tariff effective date and confirms the access date.",
    safeDefault:
      "The audio_out_tariff capability remains disabled and audio_out usage cannot be priced or settled.",
    rollbackTrigger:
      "Epic Rollback: provider facts cannot verify a required capability, so settlement remains blocked.",
  },
  {
    escalationId: "esc_visual_in_tariff",
    summary:
      "The epic requires a tariff-dated visual_in modality tariff, but no primary-source tariff figure was retrievable at 2026-12-25 and no figure was authored from memory.",
    affectedEpicIds: ["AC-23", "AC-14", "AC-27", "INV-11"],
    requiredDecision:
      "Operator records a primary-source visual_in tariff effective on the tariff effective date and confirms the access date.",
    safeDefault:
      "The visual_in_tariff capability remains disabled and visual_in usage cannot be priced or settled.",
    rollbackTrigger:
      "Epic Rollback: provider facts cannot verify a required capability, so settlement remains blocked.",
  },
] as const satisfies readonly EscalationCondition[];

const capabilities = [
  {
    capabilityId: "provider_model_and_transport",
    state: "disabled",
    groundingFactId: "fact_model_and_transport",
    disabledReason: "grounding_fact_unverifiable",
    escalationId: "esc_source_retrieval",
  },
  {
    capabilityId: "authentication_boundary",
    state: "disabled",
    groundingFactId: "fact_authentication_boundary",
    disabledReason: "grounding_fact_unverifiable",
    escalationId: "esc_source_retrieval",
  },
  {
    capabilityId: "usage_event_intake",
    state: "disabled",
    groundingFactId: "fact_usage_event_semantics",
    disabledReason: "grounding_fact_unverifiable",
    escalationId: "esc_source_retrieval",
  },
  {
    capabilityId: "signed_deployment_attestation",
    state: "disabled",
    groundingFactId: "fact_signed_deployment_attestation",
    disabledReason: "grounding_fact_unverifiable",
    escalationId: "esc_signed_deployment_attestation",
  },
  {
    capabilityId: "revocation_check",
    state: "disabled",
    groundingFactId: "fact_revocation",
    disabledReason: "grounding_fact_unverifiable",
    escalationId: "esc_source_retrieval",
  },
  {
    capabilityId: "privacy_posture",
    state: "disabled",
    groundingFactId: "fact_privacy_posture",
    disabledReason: "grounding_fact_unverifiable",
    escalationId: "esc_source_retrieval",
  },
  {
    capabilityId: "enterprise_retention_configuration",
    state: "disabled",
    groundingFactId: "fact_retention_controls",
    disabledReason: "grounding_fact_unverifiable",
    escalationId: "esc_enterprise_retention_configuration",
  },
  {
    capabilityId: "audio_in_tariff",
    state: "disabled",
    groundingFactId: "fact_modality_tariffs",
    disabledReason: "no_verified_tariff",
    escalationId: "esc_audio_in_tariff",
  },
  {
    capabilityId: "audio_out_tariff",
    state: "disabled",
    groundingFactId: "fact_modality_tariffs",
    disabledReason: "no_verified_tariff",
    escalationId: "esc_audio_out_tariff",
  },
  {
    capabilityId: "visual_in_tariff",
    state: "disabled",
    groundingFactId: "fact_modality_tariffs",
    disabledReason: "no_verified_tariff",
    escalationId: "esc_visual_in_tariff",
  },
] as const satisfies readonly CapabilityRecord[];

const tariffs: readonly TariffEntry[] = [];

function deepFreeze<T>(value: T): T {
  if (value !== null && typeof value === "object") {
    const record = value as unknown as Record<string, unknown>;
    for (const key of Object.keys(record)) {
      deepFreeze(record[key]);
    }
    Object.freeze(record);
  }
  return value;
}

export const PROVIDER_FACT_RECORD: ProviderFactRecord = deepFreeze({
  schemaVersion: FACT_SCHEMA_VERSION,
  recordId: "provider-facts.v1/openai_realtime/2026-12-25",
  accessedOn: FACT_ACCESS_DATE,
  provider: selection,
  sources,
  facts,
  tariffs,
  capabilities,
  escalations,
});

const CALENDAR_DATE_PATTERN = /^(\d{4})-(\d{2})-(\d{2})$/;
const DECIMAL_PATTERN = /^(\d+)(?:\.(\d{1,9}))?$/;

function isValidCalendarDate(value: string): boolean {
  const match = CALENDAR_DATE_PATTERN.exec(value);
  if (match === null) return false;
  const year = Number(match[1]);
  const month = Number(match[2]);
  const day = Number(match[3]);
  if (month < 1 || month > 12) return false;
  const leap = (year % 4 === 0 && year % 100 !== 0) || year % 400 === 0;
  const daysInMonth = [
    31,
    leap ? 29 : 28,
    31,
    30,
    31,
    30,
    31,
    31,
    30,
    31,
    30,
    31,
  ];
  const maxDay = daysInMonth[month - 1] ?? 0;
  return day >= 1 && day <= maxDay;
}

function parseDecimalToNanos(value: string): number | null {
  const match = DECIMAL_PATTERN.exec(value);
  if (match === null) return null;
  const whole = match[1] ?? "";
  const fraction = (match[2] ?? "").padEnd(9, "0");
  const total = Number(whole) * USD_NANOS_PER_USD + Number(fraction);
  return Number.isSafeInteger(total) ? total : null;
}

function isHttpsUrl(value: string): boolean {
  return (
    typeof value === "string" &&
    value.startsWith("https://") &&
    value.length > "https://".length &&
    !/\s/.test(value)
  );
}

function isModality(value: string): value is Modality {
  return (MODALITIES as readonly string[]).includes(value);
}

function isFactTopic(value: string): value is FactTopic {
  return (FACT_TOPICS as readonly string[]).includes(value);
}

function isFactStatus(value: string): value is FactStatus {
  return (
    value === "verified" || value === "unverifiable" || value === "unsupported"
  );
}

function modalityForTariffCapability(capabilityId: string): Modality | null {
  for (const modality of MODALITIES) {
    if (capabilityId === `${modality}_tariff`) return modality;
  }
  return null;
}

function unavailable(reason: TariffUnavailableReason): TariffLookupResult {
  return { status: "unavailable", reason };
}

export function selectEffectiveTariff(
  entries: readonly TariffEntry[],
  modality: string,
  at: string,
): TariffLookupResult {
  if (!isModality(modality)) return unavailable("unknown_modality");
  if (!isValidCalendarDate(at)) return unavailable("invalid_date");

  const modalityEntries = entries.filter((entry) => entry.modality === modality);
  const seenDates = new Set<string>();
  for (const entry of modalityEntries) {
    if (!isValidCalendarDate(entry.effectiveFrom)) {
      return unavailable("invalid_date");
    }
    if (seenDates.has(entry.effectiveFrom)) {
      return unavailable("ambiguous_effective_date");
    }
    seenDates.add(entry.effectiveFrom);
  }

  let selected: TariffEntry | null = null;
  for (const entry of modalityEntries) {
    if (entry.effectiveFrom > at) continue;
    if (selected === null || entry.effectiveFrom > selected.effectiveFrom) {
      selected = entry;
    }
  }
  if (selected === null) return unavailable("no_effective_tariff");
  return { status: "found", tariff: selected };
}

export function getProviderFactRecord(): ProviderFactRecord {
  return PROVIDER_FACT_RECORD;
}

export function listSources(): readonly SourceRecord[] {
  return PROVIDER_FACT_RECORD.sources;
}

export function getSource(sourceId: string): EntityLookup<SourceRecord> {
  const source = PROVIDER_FACT_RECORD.sources.find(
    (candidate) => candidate.sourceId === sourceId,
  );
  if (source === undefined) return { status: "unknown", id: sourceId };
  return { status: "found", value: source };
}

export function listFacts(): readonly FactClaim[] {
  return PROVIDER_FACT_RECORD.facts;
}

export function listFactsByTopic(topic: string): readonly FactClaim[] {
  return PROVIDER_FACT_RECORD.facts.filter((fact) => fact.topic === topic);
}

export function getFact(factId: string): EntityLookup<FactClaim> {
  const fact = PROVIDER_FACT_RECORD.facts.find(
    (candidate) => candidate.factId === factId,
  );
  if (fact === undefined) return { status: "unknown", id: factId };
  return { status: "found", value: fact };
}

export function listCapabilities(): readonly CapabilityRecord[] {
  return PROVIDER_FACT_RECORD.capabilities;
}

export function getCapability(
  capabilityId: string,
): EntityLookup<CapabilityRecord> {
  const capability = PROVIDER_FACT_RECORD.capabilities.find(
    (candidate) => candidate.capabilityId === capabilityId,
  );
  if (capability === undefined) return { status: "unknown", id: capabilityId };
  return { status: "found", value: capability };
}

export function isCapabilityEnabled(capabilityId: string): boolean {
  const capability = getCapability(capabilityId);
  return capability.status === "found" && capability.value.state === "enabled";
}

export function listEscalations(): readonly EscalationCondition[] {
  return PROVIDER_FACT_RECORD.escalations;
}

export function getEscalation(
  escalationId: string,
): EntityLookup<EscalationCondition> {
  const escalation = PROVIDER_FACT_RECORD.escalations.find(
    (candidate) => candidate.escalationId === escalationId,
  );
  if (escalation === undefined) return { status: "unknown", id: escalationId };
  return { status: "found", value: escalation };
}

export function listTariffs(): readonly TariffEntry[] {
  return PROVIDER_FACT_RECORD.tariffs;
}

export function getTariffById(tariffId: string): TariffLookupResult {
  const tariff = PROVIDER_FACT_RECORD.tariffs.find(
    (candidate) => candidate.tariffId === tariffId,
  );
  if (tariff === undefined) return unavailable("unknown_tariff");
  return { status: "found", tariff };
}

export function getTariffFor(
  modality: string,
  at: string,
): TariffLookupResult {
  return selectEffectiveTariff(PROVIDER_FACT_RECORD.tariffs, modality, at);
}

export function validateProviderFactsRegistry(
  record: ProviderFactRecord,
): ValidationResult {
  const violations: RegistryViolation[] = [];
  const add = (
    code: RegistryViolationCode,
    path: string,
    message: string,
  ): void => {
    violations.push({ code, path, message });
  };

  if (record.schemaVersion !== FACT_SCHEMA_VERSION) {
    add(
      "invalid_schema_version",
      "schemaVersion",
      `schemaVersion must be ${FACT_SCHEMA_VERSION}`,
    );
  }
  if (
    typeof record.recordId !== "string" ||
    record.recordId.trim().length === 0
  ) {
    add("invalid_record_id", "recordId", "recordId must be a non-empty string");
  }
  if (record.accessedOn !== FACT_ACCESS_DATE) {
    add(
      "invalid_access_date",
      "accessedOn",
      `accessedOn must be ${FACT_ACCESS_DATE}`,
    );
  }
  if (
    record.provider.providerId !== providerId ||
    record.provider.providerName !== providerName ||
    record.provider.modelId !== modelId ||
    record.provider.transportContract !== transportContract
  ) {
    add(
      "invalid_provider_selection",
      "provider",
      "provider selection must match the selected provider constants",
    );
  }

  const sourceIds = new Set<string>();
  const sourcesById = new Map<string, SourceRecord>();
  record.sources.forEach((source, index) => {
    const path = `sources[${index}]`;
    if (sourceIds.has(source.sourceId)) {
      add("duplicate_source_id", `${path}.sourceId`, "sourceId must be unique");
    }
    sourceIds.add(source.sourceId);
    sourcesById.set(source.sourceId, source);
    if (
      source.sourceId.trim().length === 0 ||
      source.title.trim().length === 0 ||
      source.publisher.trim().length === 0 ||
      !isHttpsUrl(source.url) ||
      source.retrievalNote.trim().length === 0 ||
      (source.retrievalStatus !== "retrieved" &&
        source.retrievalStatus !== "unavailable")
    ) {
      add("invalid_source", path, "source record is incomplete or malformed");
    }
    if (source.accessedOn !== FACT_ACCESS_DATE) {
      add(
        "source_access_date_mismatch",
        `${path}.accessedOn`,
        `source access date must be ${FACT_ACCESS_DATE}`,
      );
    }
  });

  const escalationIds = new Set<string>();
  record.escalations.forEach((escalation, index) => {
    const path = `escalations[${index}]`;
    if (escalationIds.has(escalation.escalationId)) {
      add(
        "duplicate_escalation_id",
        `${path}.escalationId`,
        "escalationId must be unique",
      );
    }
    escalationIds.add(escalation.escalationId);
    if (
      escalation.escalationId.trim().length === 0 ||
      escalation.summary.trim().length === 0 ||
      escalation.affectedEpicIds.length === 0 ||
      escalation.affectedEpicIds.some((id) => id.trim().length === 0) ||
      escalation.requiredDecision.trim().length === 0 ||
      escalation.safeDefault.trim().length === 0 ||
      escalation.rollbackTrigger.trim().length === 0
    ) {
      add(
        "invalid_escalation",
        path,
        "escalation must carry affectedEpicIds, requiredDecision, safeDefault and rollbackTrigger",
      );
    }
  });

  const factIds = new Set<string>();
  const topicsCovered = new Set<FactTopic>();
  record.facts.forEach((fact, index) => {
    const path = `facts[${index}]`;
    if (factIds.has(fact.factId)) {
      add("duplicate_fact_id", `${path}.factId`, "factId must be unique");
    }
    factIds.add(fact.factId);
    if (
      fact.factId.trim().length === 0 ||
      fact.claim.trim().length === 0 ||
      fact.sourceRef.trim().length === 0
    ) {
      add("invalid_fact", path, "fact claim is incomplete");
    }
    if (!isFactTopic(fact.topic)) {
      add(
        "unknown_fact_topic",
        `${path}.topic`,
        "fact topic must be one of FACT_TOPICS",
      );
    } else {
      topicsCovered.add(fact.topic);
    }
    if (!isFactStatus(fact.status)) {
      add(
        "invalid_fact_status",
        `${path}.status`,
        "fact status must be verified, unverifiable or unsupported",
      );
    }
    if (!sourceIds.has(fact.sourceRef)) {
      add(
        "unknown_source_ref",
        `${path}.sourceRef`,
        "fact must reference a committed source",
      );
    }
    if (fact.escalationId !== null && !escalationIds.has(fact.escalationId)) {
      add(
        "unknown_escalation_ref",
        `${path}.escalationId`,
        "fact must reference a committed escalation",
      );
    }
    if (
      (fact.status === "unverifiable" || fact.status === "unsupported") &&
      fact.escalationId === null
    ) {
      add(
        "unverified_claim_missing_escalation",
        `${path}.escalationId`,
        "an unsupported or unverifiable claim requires an escalation",
      );
    }
    if (fact.status === "verified") {
      const source = sourcesById.get(fact.sourceRef);
      if (source === undefined || source.retrievalStatus !== "retrieved") {
        add(
          "verified_claim_unretrieved_source",
          `${path}.status`,
          "a verified claim requires a retrieved primary source",
        );
      }
    }
  });
  for (const topic of FACT_TOPICS) {
    if (!topicsCovered.has(topic)) {
      add(
        "missing_required_topic_claim",
        "facts",
        `missing claim for required fact topic ${topic}`,
      );
    }
  }

  const tariffIds = new Set<string>();
  const datesByModality = new Map<string, Set<string>>();
  record.tariffs.forEach((tariff, index) => {
    const path = `tariffs[${index}]`;
    if (tariffIds.has(tariff.tariffId)) {
      add("duplicate_tariff_id", `${path}.tariffId`, "tariffId must be unique");
    }
    tariffIds.add(tariff.tariffId);
    if (tariff.tariffId.trim().length === 0 || tariff.unit.trim().length === 0) {
      add("invalid_tariff", path, "tariff entry is incomplete");
    }
    if (!isModality(tariff.modality)) {
      add(
        "invalid_tariff_modality",
        `${path}.modality`,
        "tariff modality must be one of MODALITIES",
      );
    }
    const decimalNanos = parseDecimalToNanos(tariff.tariffDecimal);
    if (
      !Number.isSafeInteger(tariff.usdNanosPerUnit) ||
      tariff.usdNanosPerUnit <= 0 ||
      decimalNanos === null ||
      decimalNanos !== tariff.usdNanosPerUnit
    ) {
      add(
        "invalid_tariff_amount",
        `${path}.usdNanosPerUnit`,
        "tariff amount must be a positive integer nanos value consistent with tariffDecimal",
      );
    }
    if (!isValidCalendarDate(tariff.effectiveFrom)) {
      add(
        "invalid_tariff_effective_date",
        `${path}.effectiveFrom`,
        "tariff effective date must be a valid calendar date",
      );
    } else {
      const dates = datesByModality.get(tariff.modality) ?? new Set<string>();
      if (dates.has(tariff.effectiveFrom)) {
        add(
          "ambiguous_tariff_effective_date",
          `${path}.effectiveFrom`,
          "effective-from date must be unique within a modality",
        );
      }
      dates.add(tariff.effectiveFrom);
      datesByModality.set(tariff.modality, dates);
    }
    if (!sourceIds.has(tariff.sourceRef)) {
      add(
        "unknown_source_ref",
        `${path}.sourceRef`,
        "tariff must reference a committed source",
      );
    }
  });

  const capabilityIds = new Set<string>();
  record.capabilities.forEach((capability, index) => {
    const path = `capabilities[${index}]`;
    if (capabilityIds.has(capability.capabilityId)) {
      add(
        "duplicate_capability_id",
        `${path}.capabilityId`,
        "capabilityId must be unique",
      );
    }
    capabilityIds.add(capability.capabilityId);
    if (
      capability.capabilityId.trim().length === 0 ||
      (capability.state !== "enabled" && capability.state !== "disabled")
    ) {
      add(
        "invalid_capability",
        path,
        "capability must carry a valid state and id",
      );
    }
    const groundingFact = record.facts.find(
      (fact) => fact.factId === capability.groundingFactId,
    );
    if (groundingFact === undefined) {
      add(
        "unknown_fact_ref",
        `${path}.groundingFactId`,
        "capability must reference a committed grounding fact",
      );
    }
    if (capability.state === "enabled") {
      if (groundingFact === undefined || groundingFact.status !== "verified") {
        add(
          "enabled_capability_unverified",
          `${path}.state`,
          "an enabled capability requires a verified grounding fact",
        );
      }
      const modality = modalityForTariffCapability(capability.capabilityId);
      if (modality !== null) {
        const lookup = selectEffectiveTariff(
          record.tariffs,
          modality,
          TARIFF_EFFECTIVE_DATE,
        );
        if (lookup.status !== "found") {
          add(
            "enabled_capability_without_tariff",
            `${path}.state`,
            "an enabled modality tariff capability requires a tariff found at the tariff effective date",
          );
        }
      }
    }
    if (capability.state === "disabled") {
      if (
        capability.disabledReason === null ||
        capability.disabledReason.trim().length === 0
      ) {
        add(
          "disabled_capability_missing_reason",
          `${path}.disabledReason`,
          "a disabled capability requires a disabledReason",
        );
      }
      if (capability.escalationId === null) {
        add(
          "disabled_capability_missing_escalation",
          `${path}.escalationId`,
          "a disabled capability requires an escalation",
        );
      } else if (!escalationIds.has(capability.escalationId)) {
        add(
          "unknown_escalation_ref",
          `${path}.escalationId`,
          "capability must reference a committed escalation",
        );
      }
    }
  });
  for (const requiredId of REQUIRED_CAPABILITY_IDS) {
    if (!capabilityIds.has(requiredId)) {
      add(
        "missing_required_capability",
        "capabilities",
        `missing required capability ${requiredId}`,
      );
    }
  }

  return { ok: violations.length === 0, violations };
}
