import { readFileSync } from "node:fs";
import { dirname, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { afterEach, describe, expect, expectTypeOf, it, vi } from "vitest";

import {
  FACT_ACCESS_DATE,
  FACT_SCHEMA_VERSION,
  FACT_TOPICS,
  MODALITIES,
  PROVIDER_FACTS_DOC_REQUIRED_HEADINGS,
  PROVIDER_FACT_RECORD,
  REQUIRED_CAPABILITY_IDS,
  TARIFF_EFFECTIVE_DATE,
  USD_NANOS_PER_CENT,
  USD_NANOS_PER_USD,
  getCapability,
  getEscalation,
  getFact,
  getProviderFactRecord,
  getSource,
  getTariffById,
  getTariffFor,
  isCapabilityEnabled,
  listCapabilities,
  listEscalations,
  listFacts,
  listFactsByTopic,
  listSources,
  listTariffs,
  modelId,
  providerId,
  providerName,
  selectEffectiveTariff,
  transportContract,
  validateProviderFactsRegistry,
  type ProviderFactRecord,
  type RegistryViolationCode,
  type TariffEntry,
} from "../lib/provider-facts";

const testFilePath = fileURLToPath(import.meta.url);
const productRoot = resolve(dirname(testFilePath), "..");
const docPath = resolve(productRoot, "docs/provider-facts/provider-facts.md");
const libPath = resolve(productRoot, "lib/provider-facts/index.ts");

const docText = readFileSync(docPath, "utf8");
const libSource = readFileSync(libPath, "utf8");
const testSource = readFileSync(testFilePath, "utf8");

afterEach(() => {
  vi.restoreAllMocks();
});

const FIXTURE_TARIFFS: readonly TariffEntry[] = Object.freeze([
  {
    tariffId: "tariff_audio_in_2026_01_01",
    modality: "audio_in",
    unit: "second",
    usdNanosPerUnit: 400_000,
    tariffDecimal: "0.0004",
    effectiveFrom: "2026-01-01",
    sourceRef: "src_openai_pricing",
  },
  {
    tariffId: "tariff_audio_in_2026_06_01",
    modality: "audio_in",
    unit: "second",
    usdNanosPerUnit: 500_000,
    tariffDecimal: "0.0005",
    effectiveFrom: "2026-06-01",
    sourceRef: "src_openai_pricing",
  },
  {
    tariffId: "tariff_audio_out_2026_01_01",
    modality: "audio_out",
    unit: "second",
    usdNanosPerUnit: 1_200_000,
    tariffDecimal: "0.0012",
    effectiveFrom: "2026-01-01",
    sourceRef: "src_openai_pricing",
  },
  {
    tariffId: "tariff_visual_in_2026_01_01",
    modality: "visual_in",
    unit: "image",
    usdNanosPerUnit: 2_000_000,
    tariffDecimal: "0.002",
    effectiveFrom: "2026-01-01",
    sourceRef: "src_openai_pricing",
  },
]);

describe("committed provider fact record", () => {
  it("carries the required record shape and selected provider constants", () => {
    const record = getProviderFactRecord();

    expect(record).toBe(PROVIDER_FACT_RECORD);
    expect(record.schemaVersion).toBe("provider-facts.v1");
    expect(record.schemaVersion).toBe(FACT_SCHEMA_VERSION);
    expectTypeOf(record.schemaVersion).toEqualTypeOf<"provider-facts.v1">();
    expectTypeOf(record.accessedOn).toEqualTypeOf<"2026-12-25">();
    expect(record.recordId).toBe("provider-facts.v1/openai_realtime/2026-12-25");
    expect(record.accessedOn).toBe("2026-12-25");
    expect(record.accessedOn).toBe(FACT_ACCESS_DATE);
    expect(record.provider).toEqual({
      providerId,
      providerName,
      modelId,
      transportContract,
    });
    expect(record.provider).toEqual({
      providerId: "openai_realtime",
      providerName: "OpenAI Realtime API",
      modelId: "gpt-realtime",
      transportContract: "server-owned-websocket.v1",
    });
    expect(record.sources.length).toBeGreaterThan(0);
    expect(record.facts.length).toBeGreaterThan(0);
    expect(Array.isArray(record.tariffs)).toBe(true);
    expect(record.capabilities.length).toBe(REQUIRED_CAPABILITY_IDS.length);
    expect(record.escalations.length).toBeGreaterThan(0);
  });

  it("deep-freezes the record and every nested collection", () => {
    const record = PROVIDER_FACT_RECORD;
    const frozenValues: readonly object[] = [
      record,
      record.provider,
      record.sources,
      record.sources[0],
      record.facts,
      record.facts[0],
      record.tariffs,
      record.capabilities,
      record.capabilities[0],
      record.escalations,
      record.escalations[0],
      record.escalations[0].affectedEpicIds,
    ];

    for (const value of frozenValues) {
      expect(Object.isFrozen(value)).toBe(true);
    }
    expect(Reflect.set(record, "recordId", "mutated")).toBe(false);
    expect(Reflect.set(record.provider, "modelId", "mutated")).toBe(false);
    expect(Reflect.set(record.facts, "0", null)).toBe(false);
    expect(Reflect.set(record.sources, "0", null)).toBe(false);
    expect(record.recordId).toBe("provider-facts.v1/openai_realtime/2026-12-25");
    expect(record.provider.modelId).toBe("gpt-realtime");
  });

  it("records every required fact topic with status, source and escalation", () => {
    const sourceIds = new Set(listSources().map((source) => source.sourceId));

    for (const topic of FACT_TOPICS) {
      expect(listFactsByTopic(topic).length).toBeGreaterThan(0);
    }
    for (const fact of listFacts()) {
      expect(FACT_TOPICS).toContain(fact.topic);
      expect(sourceIds.has(fact.sourceRef)).toBe(true);
      expect(["verified", "unverifiable", "unsupported"]).toContain(fact.status);
      expect(fact.claim.length).toBeGreaterThan(0);
      if (fact.status !== "verified") {
        expect(fact.escalationId).not.toBeNull();
        const escalation = getEscalation(fact.escalationId ?? "");
        expect(escalation.status).toBe("found");
      }
    }
    for (const source of listSources()) {
      expect(source.accessedOn).toBe(FACT_ACCESS_DATE);
      expect(source.url.startsWith("https://")).toBe(true);
      expect(source.retrievalStatus).toBe("unavailable");
      expect(source.retrievalNote.length).toBeGreaterThan(0);
    }
  });

  it("marks every committed claim unverifiable while primary sources were not retrieved", () => {
    expect(listFacts().every((fact) => fact.status === "unverifiable")).toBe(
      true,
    );
    expect(
      listSources().every((source) => source.retrievalStatus === "unavailable"),
    ).toBe(true);
  });

  it("disables every required capability with a reason and resolvable escalation", () => {
    for (const capabilityId of REQUIRED_CAPABILITY_IDS) {
      const capability = getCapability(capabilityId);
      expect(capability.status).toBe("found");
      if (capability.status !== "found") continue;

      expect(capability.value.state).toBe("disabled");
      expect(capability.value.disabledReason).not.toBeNull();
      expect(capability.value.disabledReason?.length ?? 0).toBeGreaterThan(0);
      expect(capability.value.escalationId).not.toBeNull();
      expect(
        getEscalation(capability.value.escalationId ?? "").status,
      ).toBe("found");
      expect(isCapabilityEnabled(capabilityId)).toBe(false);
    }
  });

  it("disables signed_deployment_attestation and enterprise_retention_configuration behind unverified claims", () => {
    const required = [
      "signed_deployment_attestation",
      "enterprise_retention_configuration",
    ];

    for (const capabilityId of required) {
      expect(REQUIRED_CAPABILITY_IDS).toContain(capabilityId);
      expect(isCapabilityEnabled(capabilityId)).toBe(false);
      const capability = getCapability(capabilityId);
      expect(capability.status).toBe("found");
      if (capability.status !== "found") continue;

      expect(capability.value.disabledReason).not.toBeNull();
      const escalation = getEscalation(capability.value.escalationId ?? "");
      expect(escalation.status).toBe("found");
      const grounding = getFact(capability.value.groundingFactId);
      expect(grounding.status).toBe("found");
      if (grounding.status !== "found") continue;
      expect(grounding.value.status).toBe("unverifiable");
    }
  });

  it("enables each modality tariff capability only when its grounding fact is verified and a tariff is found", () => {
    for (const modality of MODALITIES) {
      const capabilityId = `${modality}_tariff`;
      expect(REQUIRED_CAPABILITY_IDS).toContain(capabilityId);
      const lookup = getTariffFor(modality, TARIFF_EFFECTIVE_DATE);
      expect(lookup).toEqual({
        status: "unavailable",
        reason: "no_effective_tariff",
      });
      const capability = getCapability(capabilityId);
      expect(capability.status).toBe("found");
      if (capability.status !== "found") continue;

      const grounding = getFact(capability.value.groundingFactId);
      expect(grounding.status).toBe("found");
      if (grounding.status !== "found") continue;

      const shouldBeEnabled =
        grounding.value.status === "verified" && lookup.status === "found";
      expect(capability.value.state === "enabled").toBe(shouldBeEnabled);
      expect(isCapabilityEnabled(capabilityId)).toBe(shouldBeEnabled);
      expect(capability.value.disabledReason).not.toBeNull();
      expect(
        getEscalation(capability.value.escalationId ?? "").status,
      ).toBe("found");
    }
  });

  it("carries conflicts as escalation conditions with epic ids, required decision and safe default", () => {
    const escalations = listEscalations();
    expect(escalations.length).toBeGreaterThan(0);

    for (const escalation of escalations) {
      expect(escalation.escalationId.length).toBeGreaterThan(0);
      expect(escalation.summary.length).toBeGreaterThan(0);
      expect(escalation.affectedEpicIds.length).toBeGreaterThan(0);
      for (const epicId of escalation.affectedEpicIds) {
        expect(epicId).toMatch(/^(AC|INV)-\d{2}$/);
      }
      expect(escalation.requiredDecision.length).toBeGreaterThan(0);
      expect(escalation.safeDefault.length).toBeGreaterThan(0);
      expect(escalation.rollbackTrigger).toContain("Epic Rollback");
      expect(getEscalation(escalation.escalationId)).toEqual({
        status: "found",
        value: escalation,
      });
    }
  });

  it("exposes integer-money constants for exact per-charge arithmetic", () => {
    expect(USD_NANOS_PER_CENT).toBe(10_000_000);
    expect(USD_NANOS_PER_USD).toBe(1_000_000_000);
    expect(Number.isSafeInteger(USD_NANOS_PER_CENT)).toBe(true);
    expect(Number.isSafeInteger(USD_NANOS_PER_USD)).toBe(true);
    expect(USD_NANOS_PER_USD / USD_NANOS_PER_CENT).toBe(100);
  });
});

describe("provider fact accessors", () => {
  it("lists the committed collections verbatim", () => {
    expect(listSources()).toBe(PROVIDER_FACT_RECORD.sources);
    expect(listFacts()).toBe(PROVIDER_FACT_RECORD.facts);
    expect(listCapabilities()).toBe(PROVIDER_FACT_RECORD.capabilities);
    expect(listEscalations()).toBe(PROVIDER_FACT_RECORD.escalations);
    expect(listTariffs()).toBe(PROVIDER_FACT_RECORD.tariffs);
  });

  it("resolves committed sources, facts, capabilities and escalations", () => {
    const source = listSources()[0];
    expect(getSource(source.sourceId)).toEqual({
      status: "found",
      value: source,
    });

    const fact = listFacts()[0];
    expect(getFact(fact.factId)).toEqual({ status: "found", value: fact });

    const capability = listCapabilities()[0];
    expect(getCapability(capability.capabilityId)).toEqual({
      status: "found",
      value: capability,
    });

    const escalation = listEscalations()[0];
    expect(getEscalation(escalation.escalationId)).toEqual({
      status: "found",
      value: escalation,
    });
  });

  it("filters facts by topic and returns an empty list for an unknown topic", () => {
    const facts = listFactsByTopic("modality_tariffs");
    expect(facts.length).toBeGreaterThan(0);
    expect(facts.every((fact) => fact.topic === "modality_tariffs")).toBe(true);
    expect(facts.length).toBeLessThan(listFacts().length);
    expect(listFactsByTopic("unknown_topic")).toEqual([]);
  });

  it("fails closed with unknown or false for unknown identifiers and never throws", () => {
    expect(getSource("src_missing")).toEqual({
      status: "unknown",
      id: "src_missing",
    });
    expect(getFact("fact_missing")).toEqual({
      status: "unknown",
      id: "fact_missing",
    });
    expect(getCapability("capability_missing")).toEqual({
      status: "unknown",
      id: "capability_missing",
    });
    expect(getEscalation("esc_missing")).toEqual({
      status: "unknown",
      id: "esc_missing",
    });
    expect(getTariffById("tariff_missing")).toEqual({
      status: "unavailable",
      reason: "unknown_tariff",
    });
    expect(isCapabilityEnabled("capability_missing")).toBe(false);
    expect(listTariffs()).toEqual([]);
  });
});

describe("tariff lookup surface", () => {
  it("selects the entry with the greatest effectiveFrom at or before the date", () => {
    expect(selectEffectiveTariff(FIXTURE_TARIFFS, "audio_in", "2026-01-01")).toEqual({
      status: "found",
      tariff: FIXTURE_TARIFFS[0],
    });
    expect(selectEffectiveTariff(FIXTURE_TARIFFS, "audio_in", "2026-05-31")).toEqual({
      status: "found",
      tariff: FIXTURE_TARIFFS[0],
    });
    expect(selectEffectiveTariff(FIXTURE_TARIFFS, "audio_in", "2026-06-01")).toEqual({
      status: "found",
      tariff: FIXTURE_TARIFFS[1],
    });
    expect(selectEffectiveTariff(FIXTURE_TARIFFS, "audio_in", "2026-12-31")).toEqual({
      status: "found",
      tariff: FIXTURE_TARIFFS[1],
    });
  });

  it("ignores other modalities and returns an exact integer nanos tariff", () => {
    const result = selectEffectiveTariff(
      FIXTURE_TARIFFS,
      "visual_in",
      "2026-03-01",
    );
    expect(result.status).toBe("found");
    if (result.status !== "found") {
      expect.unreachable("expected a found visual_in tariff");
      return;
    }
    expect(result.tariff.tariffId).toBe("tariff_visual_in_2026_01_01");
    expect(Number.isSafeInteger(result.tariff.usdNanosPerUnit)).toBe(true);
    expect(result.tariff.usdNanosPerUnit).toBe(2_000_000);
    expect(result.tariff.tariffDecimal).toBe("0.002");
  });

  it("returns no_effective_tariff before the earliest effective entry", () => {
    expect(
      selectEffectiveTariff(FIXTURE_TARIFFS, "audio_in", "2025-12-31"),
    ).toEqual({ status: "unavailable", reason: "no_effective_tariff" });
    expect(selectEffectiveTariff([], "audio_in", "2026-12-25")).toEqual({
      status: "unavailable",
      reason: "no_effective_tariff",
    });
  });

  it("returns unknown_modality for an unknown modality", () => {
    expect(
      selectEffectiveTariff(FIXTURE_TARIFFS, "video_in", "2026-12-25"),
    ).toEqual({ status: "unavailable", reason: "unknown_modality" });
    expect(selectEffectiveTariff(FIXTURE_TARIFFS, "", "2026-12-25")).toEqual({
      status: "unavailable",
      reason: "unknown_modality",
    });
  });

  it.each([
    "2026-02-30",
    "2026-13-01",
    "2026-1-01",
    "2026-12-32",
    "not-a-date",
    "",
  ])("returns invalid_date for malformed calendar date %s", (at) => {
    expect(selectEffectiveTariff(FIXTURE_TARIFFS, "audio_in", at)).toEqual({
      status: "unavailable",
      reason: "invalid_date",
    });
  });

  it("returns ambiguous_effective_date for a duplicate effective-from within one modality", () => {
    const entries: readonly TariffEntry[] = [
      ...FIXTURE_TARIFFS,
      {
        tariffId: "tariff_audio_in_duplicate",
        modality: "audio_in",
        unit: "second",
        usdNanosPerUnit: 600_000,
        tariffDecimal: "0.0006",
        effectiveFrom: "2026-06-01",
        sourceRef: "src_openai_pricing",
      },
    ];
    expect(selectEffectiveTariff(entries, "audio_in", "2026-12-25")).toEqual({
      status: "unavailable",
      reason: "ambiguous_effective_date",
    });
  });

  it("accepts a valid leap-day effective date and rejects a non-leap February 29", () => {
    const leapTariff: TariffEntry = {
      tariffId: "tariff_audio_in_2024_02_29",
      modality: "audio_in",
      unit: "second",
      usdNanosPerUnit: 400_000,
      tariffDecimal: "0.0004",
      effectiveFrom: "2024-02-29",
      sourceRef: "src_openai_pricing",
    };
    expect(selectEffectiveTariff([leapTariff], "audio_in", "2024-02-29")).toEqual({
      status: "found",
      tariff: leapTariff,
    });
    expect(selectEffectiveTariff([leapTariff], "audio_in", "2025-02-29")).toEqual({
      status: "unavailable",
      reason: "invalid_date",
    });
  });

  it("fails closed when an entry for the modality carries a malformed effective date", () => {
    const malformedEntries: readonly TariffEntry[] = [
      ...FIXTURE_TARIFFS,
      {
        tariffId: "tariff_audio_in_malformed_date",
        modality: "audio_in",
        unit: "second",
        usdNanosPerUnit: 600_000,
        tariffDecimal: "0.0006",
        effectiveFrom: "2026-02-30",
        sourceRef: "src_openai_pricing",
      },
    ];
    expect(
      selectEffectiveTariff(malformedEntries, "audio_in", "2026-12-25"),
    ).toEqual({ status: "unavailable", reason: "invalid_date" });
  });

  it("does not mutate the entries it reads", () => {
    const entries = [...FIXTURE_TARIFFS];
    const snapshot = entries.map((entry) => ({ ...entry }));
    selectEffectiveTariff(entries, "audio_in", "2026-07-01");
    expect(entries).toEqual(snapshot);
  });

  it("fails closed for the committed registry because no verified tariff exists", () => {
    for (const modality of MODALITIES) {
      expect(getTariffFor(modality, TARIFF_EFFECTIVE_DATE)).toEqual({
        status: "unavailable",
        reason: "no_effective_tariff",
      });
    }
    expect(getTariffFor("audio_in", "bad-date")).toEqual({
      status: "unavailable",
      reason: "invalid_date",
    });
    expect(getTariffFor("unknown", TARIFF_EFFECTIVE_DATE)).toEqual({
      status: "unavailable",
      reason: "unknown_modality",
    });
  });
});

type DeepMutable<T> = T extends readonly (infer U)[]
  ? DeepMutable<U>[]
  : T extends object
    ? { -readonly [K in keyof T]: DeepMutable<T[K]> }
    : T;

type MutableRecord = DeepMutable<ProviderFactRecord>;

type MutableFact = {
  factId: string;
  topic: string;
  claim: string;
  status: string;
  sourceRef: string;
  escalationId: string | null;
};

type MutableSource = {
  sourceId: string;
  title: string;
  url: string;
  publisher: string;
  accessedOn: string;
  retrievalStatus: string;
  retrievalNote: string;
};

type MutableCapability = {
  capabilityId: string;
  state: string;
  groundingFactId: string;
  disabledReason: string | null;
  escalationId: string | null;
};

type MutableEscalation = {
  escalationId: string;
  summary: string;
  affectedEpicIds: string[];
  requiredDecision: string;
  safeDefault: string;
  rollbackTrigger: string;
};

function cloneRecord(): MutableRecord {
  return structuredClone(PROVIDER_FACT_RECORD) as unknown as MutableRecord;
}

function factAt(record: MutableRecord, index = 0): MutableFact {
  return record.facts[index] as unknown as MutableFact;
}

function sourceAt(record: MutableRecord, index = 0): MutableSource {
  return record.sources[index] as unknown as MutableSource;
}

function capabilityAt(record: MutableRecord, index = 0): MutableCapability {
  return record.capabilities[index] as unknown as MutableCapability;
}

function escalationAt(record: MutableRecord, index = 0): MutableEscalation {
  return record.escalations[index] as unknown as MutableEscalation;
}

function tariffFixture(overrides: Partial<TariffEntry> = {}): TariffEntry {
  return {
    tariffId: "tariff_fixture",
    modality: "audio_in",
    unit: "second",
    usdNanosPerUnit: 400_000,
    tariffDecimal: "0.0004",
    effectiveFrom: "2026-01-01",
    sourceRef: "src_openai_pricing",
    ...overrides,
  };
}

function requireFact(record: MutableRecord, factId: string): MutableFact {
  const fact = record.facts.find((candidate) => candidate.factId === factId);
  if (fact === undefined) {
    throw new Error(`fixture precondition failed: fact ${factId} is absent`);
  }
  return fact as unknown as MutableFact;
}

function requireSource(
  record: MutableRecord,
  sourceId: string,
): MutableSource {
  const source = record.sources.find(
    (candidate) => candidate.sourceId === sourceId,
  );
  if (source === undefined) {
    throw new Error(`fixture precondition failed: source ${sourceId} is absent`);
  }
  return source as unknown as MutableSource;
}

const violationFixtures = {
  invalid_schema_version: (record: MutableRecord) => {
    (record as unknown as { schemaVersion: string }).schemaVersion =
      "provider-facts.v2";
  },
  invalid_record_id: (record: MutableRecord) => {
    (record as unknown as { recordId: string }).recordId = "   ";
  },
  invalid_access_date: (record: MutableRecord) => {
    (record as unknown as { accessedOn: string }).accessedOn = "2026-12-24";
  },
  invalid_provider_selection: (record: MutableRecord) => {
    record.provider.modelId = "other-model";
  },
  invalid_source: (record: MutableRecord) => {
    sourceAt(record).url = "http://insecure.example/guide";
  },
  duplicate_source_id: (record: MutableRecord) => {
    record.sources.push({ ...record.sources[0] });
  },
  source_access_date_mismatch: (record: MutableRecord) => {
    sourceAt(record).accessedOn = "2026-12-24";
  },
  invalid_fact: (record: MutableRecord) => {
    factAt(record).claim = "";
  },
  duplicate_fact_id: (record: MutableRecord) => {
    record.facts.push({ ...record.facts[0] });
  },
  unknown_fact_topic: (record: MutableRecord) => {
    factAt(record).topic = "unknown_topic";
  },
  invalid_fact_status: (record: MutableRecord) => {
    factAt(record).status = "assumed";
  },
  missing_required_topic_claim: (record: MutableRecord) => {
    record.facts = record.facts.filter((fact) => fact.topic !== "revocation");
  },
  unknown_source_ref: (record: MutableRecord) => {
    factAt(record).sourceRef = "src_missing";
  },
  unknown_escalation_ref: (record: MutableRecord) => {
    factAt(record).escalationId = "esc_missing";
  },
  verified_claim_unretrieved_source: (record: MutableRecord) => {
    factAt(record).status = "verified";
  },
  unverified_claim_missing_escalation: (record: MutableRecord) => {
    factAt(record).escalationId = null;
  },
  invalid_escalation: (record: MutableRecord) => {
    escalationAt(record).requiredDecision = "";
  },
  duplicate_escalation_id: (record: MutableRecord) => {
    const first = record.escalations[0];
    record.escalations.push({
      ...first,
      affectedEpicIds: [...first.affectedEpicIds],
    });
  },
  invalid_tariff: (record: MutableRecord) => {
    record.tariffs.push(tariffFixture({ unit: "" }));
  },
  duplicate_tariff_id: (record: MutableRecord) => {
    record.tariffs.push(
      tariffFixture({ tariffId: "tariff_duplicate", modality: "audio_in" }),
    );
    record.tariffs.push(
      tariffFixture({
        tariffId: "tariff_duplicate",
        modality: "audio_out",
        effectiveFrom: "2026-02-01",
      }),
    );
  },
  invalid_tariff_modality: (record: MutableRecord) => {
    record.tariffs.push(
      tariffFixture({
        modality: "video_in" as unknown as TariffEntry["modality"],
      }),
    );
  },
  invalid_tariff_amount: (record: MutableRecord) => {
    record.tariffs.push(
      tariffFixture({ usdNanosPerUnit: 400_000, tariffDecimal: "0.0005" }),
    );
  },
  invalid_tariff_effective_date: (record: MutableRecord) => {
    record.tariffs.push(tariffFixture({ effectiveFrom: "2026-02-30" }));
  },
  ambiguous_tariff_effective_date: (record: MutableRecord) => {
    record.tariffs.push(tariffFixture({ tariffId: "tariff_first" }));
    record.tariffs.push(tariffFixture({ tariffId: "tariff_second" }));
  },
  invalid_capability: (record: MutableRecord) => {
    capabilityAt(record).state = "paused";
  },
  duplicate_capability_id: (record: MutableRecord) => {
    record.capabilities.push({ ...record.capabilities[0] });
  },
  missing_required_capability: (record: MutableRecord) => {
    record.capabilities = record.capabilities.filter(
      (capability) => capability.capabilityId !== "privacy_posture",
    );
  },
  unknown_fact_ref: (record: MutableRecord) => {
    capabilityAt(record).groundingFactId = "fact_missing";
  },
  enabled_capability_unverified: (record: MutableRecord) => {
    capabilityAt(record).state = "enabled";
  },
  enabled_capability_without_tariff: (record: MutableRecord) => {
    const capability = record.capabilities.find(
      (candidate) => candidate.capabilityId === "audio_in_tariff",
    );
    if (capability === undefined) {
      throw new Error("fixture precondition failed: audio_in_tariff is absent");
    }
    capability.state = "enabled";
    requireFact(record, "fact_modality_tariffs").status = "verified";
    requireSource(record, "src_openai_pricing").retrievalStatus = "retrieved";
  },
  disabled_capability_missing_reason: (record: MutableRecord) => {
    capabilityAt(record).disabledReason = null;
  },
  disabled_capability_missing_escalation: (record: MutableRecord) => {
    capabilityAt(record).escalationId = null;
  },
} satisfies Record<RegistryViolationCode, (record: MutableRecord) => void>;

const violationFixtureEntries = Object.entries(violationFixtures) as [
  RegistryViolationCode,
  (record: MutableRecord) => void,
][];

describe("validateProviderFactsRegistry", () => {
  it("accepts the committed record with zero violations and does not mutate it", () => {
    const before = JSON.stringify(PROVIDER_FACT_RECORD);
    const result = validateProviderFactsRegistry(PROVIDER_FACT_RECORD);

    expect(result).toEqual({ ok: true, violations: [] });
    expect(result.ok).toBe(true);
    expect(result.violations).toHaveLength(0);
    expect(JSON.stringify(PROVIDER_FACT_RECORD)).toBe(before);
  });

  it("pins one fixture per enumerated violation code", () => {
    expect(violationFixtureEntries).toHaveLength(32);
    expect(new Set(violationFixtureEntries.map(([code]) => code)).size).toBe(
      violationFixtureEntries.length,
    );
  });

  it.each(violationFixtureEntries)(
    "reports %s with a path and message when a fixture exhibits it",
    (code, mutate) => {
      const record = cloneRecord();
      mutate(record);
      const result = validateProviderFactsRegistry(record);

      expect(result.ok).toBe(false);
      const violation = result.violations.find(
        (candidate) => candidate.code === code,
      );
      expect(violation).toBeDefined();
      expect(violation?.path.length ?? 0).toBeGreaterThan(0);
      expect(violation?.message.length ?? 0).toBeGreaterThan(0);
    },
  );
});

describe("provider-facts document parity", () => {
  it("carries exactly the thirteen required headings", () => {
    expect(PROVIDER_FACTS_DOC_REQUIRED_HEADINGS).toHaveLength(13);
    const headings = docText
      .split("\n")
      .filter((line) => line.startsWith("## "));
    expect(headings).toEqual([...PROVIDER_FACTS_DOC_REQUIRED_HEADINGS]);
  });

  it("records the selected provider, model, transport and dates verbatim", () => {
    expect(docText).toContain(providerId);
    expect(docText).toContain(providerName);
    expect(docText).toContain(modelId);
    expect(docText).toContain(transportContract);
    expect(docText).toContain(FACT_ACCESS_DATE);
    expect(docText).toContain(TARIFF_EFFECTIVE_DATE);
    expect(docText).toContain(PROVIDER_FACT_RECORD.recordId);
    expect(docText).toContain(FACT_SCHEMA_VERSION);
  });

  it("records every source url, fact id, status, tariff row, capability and escalation verbatim", () => {
    for (const source of listSources()) {
      expect(docText).toContain(source.sourceId);
      expect(docText).toContain(source.url);
      expect(docText).toContain(source.accessedOn);
    }
    for (const fact of listFacts()) {
      expect(docText).toContain(fact.factId);
      expect(docText).toContain(fact.status);
      if (fact.escalationId !== null) {
        expect(docText).toContain(fact.escalationId);
      }
    }
    for (const tariff of listTariffs()) {
      expect(docText).toContain(tariff.tariffId);
    }
    for (const modality of MODALITIES) {
      expect(docText).toContain(`| ${modality} | ${modality}_tariff |`);
    }
    for (const capability of listCapabilities()) {
      expect(docText).toContain(capability.capabilityId);
      if (capability.disabledReason !== null) {
        expect(docText).toContain(capability.disabledReason);
      }
      if (capability.escalationId !== null) {
        expect(docText).toContain(capability.escalationId);
      }
    }
    for (const escalation of listEscalations()) {
      expect(docText).toContain(escalation.escalationId);
      for (const epicId of escalation.affectedEpicIds) {
        expect(docText).toContain(epicId);
      }
      expect(docText).toContain(escalation.requiredDecision);
      expect(docText).toContain(escalation.safeDefault);
      expect(docText).toContain(escalation.rollbackTrigger);
    }
  });

  it("contains no unfilled template token or secret-shaped string in any deliverable file", () => {
    const prohibitedTokens = [
      "T" + "BD",
      "TO" + "DO",
      "FIX" + "ME",
      "XX" + "X",
      "PLAC" + "EHOLDER",
      "lorem" + " ipsum",
      "<" + "insert",
      "{" + "{",
      "}" + "}",
    ];
    const secretPatterns = [
      new RegExp("sk" + "-[A-Za-z0-9_-]{16,}"),
      new RegExp("pk" + "_[A-Za-z0-9_-]{16,}"),
      new RegExp("ghp" + "_[A-Za-z0-9]{20,}"),
      new RegExp("AKIA" + "[A-Z0-9]{16}"),
      new RegExp("----" + "-BEGIN [A-Z ]*PRIVATE KEY----" + "-"),
      new RegExp("api" + "[_-]?key\\s*[=:]\\s*[A-Za-z0-9]{16,}", "i"),
      new RegExp("Bearer" + "\\s+[A-Za-z0-9._-]{20,}"),
    ];
    const files: readonly [string, string][] = [
      ["provider-facts.md", docText],
      ["lib/provider-facts/index.ts", libSource],
      ["tests/provider-facts.test.ts", testSource],
    ];

    for (const [name, content] of files) {
      const lowered = content.toLowerCase();
      for (const token of prohibitedTokens) {
        expect(lowered, `${name} contains token ${token}`).not.toContain(
          token.toLowerCase(),
        );
      }
      for (const pattern of secretPatterns) {
        expect(content, `${name} matches ${pattern.source}`).not.toMatch(
          pattern,
        );
      }
    }
  });

  it("keeps the registry module dependency-free and free of network, clock, environment, console and filesystem access", () => {
    expect(libSource).not.toMatch(/^\s*import\b/m);
    expect(libSource).not.toMatch(/\brequire\s*\(/);
    expect(libSource).not.toMatch(/node:/);
    expect(libSource).not.toMatch(/\bfetch\s*\(/);
    expect(libSource).not.toMatch(/\bXMLHttpRequest\b/);
    expect(libSource).not.toMatch(/\bWebSocket\b/);
    expect(libSource).not.toMatch(/\bDate\b/);
    expect(libSource).not.toMatch(/\bperformance\s*\./);
    expect(libSource).not.toMatch(/\bprocess\s*\./);
    expect(libSource).not.toMatch(/\bconsole\s*\./);
    expect(libSource).not.toMatch(/\bwindow\s*\./);
  });

  it("performs no console, network or clock side effect when accessors and validator run", () => {
    const consoleSpies = [
      vi.spyOn(console, "log"),
      vi.spyOn(console, "info"),
      vi.spyOn(console, "warn"),
      vi.spyOn(console, "error"),
      vi.spyOn(console, "debug"),
      vi.spyOn(console, "trace"),
    ];
    const fetchSpy = vi.spyOn(globalThis, "fetch");

    getProviderFactRecord();
    listSources();
    getSource("src_missing");
    listFacts();
    listFactsByTopic("unknown_topic");
    getFact("fact_missing");
    listCapabilities();
    getCapability("capability_missing");
    isCapabilityEnabled("capability_missing");
    listEscalations();
    getEscalation("esc_missing");
    listTariffs();
    getTariffById("tariff_missing");
    getTariffFor("audio_in", FACT_ACCESS_DATE);
    selectEffectiveTariff([], "audio_in", FACT_ACCESS_DATE);
    validateProviderFactsRegistry(PROVIDER_FACT_RECORD);

    for (const spy of consoleSpies) {
      expect(spy).not.toHaveBeenCalled();
    }
    expect(fetchSpy).not.toHaveBeenCalled();
  });
});
