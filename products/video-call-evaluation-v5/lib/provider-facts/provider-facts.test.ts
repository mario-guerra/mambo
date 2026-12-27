import { describe, expect, it } from "vitest";

import {
  ACCOUNT_ZERO_RETENTION_CAPABILITY_ID,
  ENABLED_CAPABILITY_IDS,
  MODEL_CAPABILITY_ID,
  PINNED_MODEL_ID,
  PINNED_PRIVACY_POSTURE_ID,
  PINNED_PROVIDER_ID,
  PINNED_TRANSPORT_ID,
  PRIVACY_CAPABILITY_ID,
  PROVIDER_FACTS,
  TARIFF_CAPABILITY_ID,
  TRANSPORT_CAPABILITY_ID,
  assertProviderFactProfileInvariants,
} from "./index";
import type { CapabilityDecision, ProviderFactProfile } from "./index";

interface MutableProfile {
  provider: string;
  recordedOn: string;
  modelId: string;
  transportId: string;
  privacyPostureId: string;
  capabilities: {
    model: {
      capabilityId: string;
      decision: "enabled" | "disabled";
      verified: boolean;
      sourceRefs: string[];
      disabledReason?: string;
    };
    accountZeroRetention: {
      decision: "enabled" | "disabled";
      verified: boolean;
      sourceRefs: string[];
      disabledReason?: string;
    };
  };
  sources: { url: string; accessedOn: string }[];
  claims: { claim: string; status: string; sourceUrl: string; accessedOn: string }[];
  factRecords: {
    factId: string;
    capability: string;
    capabilityDecision: "enabled" | "disabled";
    recordedOn: string;
    claims: {
      claim: string;
      status: string;
      sourceUrl: string;
      accessedOn: string;
    }[];
  }[];
}

function cloneProfile(): MutableProfile {
  return structuredClone(PROVIDER_FACTS) as unknown as MutableProfile;
}

function profileFrom(mutable: MutableProfile): ProviderFactProfile {
  return mutable as unknown as ProviderFactProfile;
}

describe("provider fact profile", () => {
  it("pins the provider, model, transport, and privacy posture identifiers", () => {
    expect(PROVIDER_FACTS.provider).toBe(PINNED_PROVIDER_ID);
    expect(PROVIDER_FACTS.modelId).toBe("gpt-realtime");
    expect(PROVIDER_FACTS.transportId).toBe("server-owned-websocket.v1");
    expect(PROVIDER_FACTS.privacyPostureId).toBe("zero-retention/no-training");
    expect(PINNED_MODEL_ID).toBe("gpt-realtime");
    expect(PINNED_TRANSPORT_ID).toBe("server-owned-websocket.v1");
    expect(PINNED_PRIVACY_POSTURE_ID).toBe("zero-retention/no-training");
  });

  it("rejects a profile whose pinned identifiers drift from the record", () => {
    const wrongModel = cloneProfile();
    wrongModel.modelId = "gpt-4o";
    expect(() =>
      assertProviderFactProfileInvariants(profileFrom(wrongModel)),
    ).toThrow(/model must be gpt-realtime/);

    const wrongTransport = cloneProfile();
    wrongTransport.transportId = "browser-websocket.v1";
    expect(() =>
      assertProviderFactProfileInvariants(profileFrom(wrongTransport)),
    ).toThrow(/transport must be server-owned-websocket\.v1/);

    const wrongPrivacy = cloneProfile();
    wrongPrivacy.privacyPostureId = "standard-retention";
    expect(() =>
      assertProviderFactProfileInvariants(profileFrom(wrongPrivacy)),
    ).toThrow(/privacy posture must be zero-retention\/no-training/);
  });

  it("passes every invariant for the committed profile", () => {
    expect(() => assertProviderFactProfileInvariants(PROVIDER_FACTS)).not.toThrow();
  });

  it("backs each enabled capability with verified true and at least one source", () => {
    const decisions = Object.values(PROVIDER_FACTS.capabilities);
    const enabled = decisions.filter(
      (decision): decision is Extract<CapabilityDecision, { decision: "enabled" }> =>
        decision.decision === "enabled",
    );

    expect(enabled.length).toBeGreaterThanOrEqual(3);
    for (const decision of enabled) {
      expect(decision.verified).toBe(true);
      expect(decision.sourceRefs.length).toBeGreaterThan(0);
      for (const sourceRef of decision.sourceRefs) {
        expect(sourceRef).toMatch(/^https:\/\//);
      }
      expect(
        PROVIDER_FACTS.sources.some((source) => source.url === decision.sourceRefs[0]),
      ).toBe(true);
    }

    expect(enabled.map((decision) => decision.capabilityId)).toEqual(
      expect.arrayContaining([
        MODEL_CAPABILITY_ID,
        TRANSPORT_CAPABILITY_ID,
        PRIVACY_CAPABILITY_ID,
      ]),
    );
    expect(ENABLED_CAPABILITY_IDS).toEqual(
      expect.arrayContaining([
        MODEL_CAPABILITY_ID,
        TRANSPORT_CAPABILITY_ID,
        PRIVACY_CAPABILITY_ID,
      ]),
    );
    expect(ENABLED_CAPABILITY_IDS).not.toContain(
      ACCOUNT_ZERO_RETENTION_CAPABILITY_ID,
    );
  });

  it("refuses an enabled capability that is unverified or unbacked", () => {
    const unverified = cloneProfile();
    unverified.capabilities.model.verified = false;
    expect(() =>
      assertProviderFactProfileInvariants(profileFrom(unverified)),
    ).toThrow(/must carry verified true/);

    const unbacked = cloneProfile();
    unbacked.capabilities.model.sourceRefs = [];
    expect(() =>
      assertProviderFactProfileInvariants(profileFrom(unbacked)),
    ).toThrow(/cite at least one source/);
  });

  it("records disabled/unverifiable capabilities with a non-empty reason", () => {
    const disabled = PROVIDER_FACTS.capabilities.accountZeroRetention;
    expect(disabled.decision).toBe("disabled");
    expect((disabled.disabledReason ?? "").trim().length).toBeGreaterThan(0);

    const emptyReason = cloneProfile();
    emptyReason.capabilities.accountZeroRetention.disabledReason = "   ";
    expect(() =>
      assertProviderFactProfileInvariants(profileFrom(emptyReason)),
    ).toThrow(/disabled capability accountZeroRetention must carry a non-empty reason/);

    const missingReason = cloneProfile();
    delete missingReason.capabilities.accountZeroRetention.disabledReason;
    expect(() =>
      assertProviderFactProfileInvariants(profileFrom(missingReason)),
    ).toThrow(/disabled capability accountZeroRetention must carry a non-empty reason/);
  });

  it("records dated claims with https primary-source URLs and UTC access dates", () => {
    expect(PROVIDER_FACTS.claims.length).toBeGreaterThan(0);
    for (const claim of PROVIDER_FACTS.claims) {
      expect(claim.claim.trim().length).toBeGreaterThan(0);
      expect(claim.sourceUrl).toMatch(/^https:\/\//);
      expect(claim.accessedOn).toMatch(/^\d{4}-\d{2}-\d{2}$/);
      expect(["supported", "unsupported", "unverifiable"]).toContain(claim.status);
    }
    for (const source of PROVIDER_FACTS.sources) {
      expect(source.url).toMatch(/^https:\/\//);
      expect(source.accessedOn).toMatch(/^\d{4}-\d{2}-\d{2}$/);
    }
    // The enabled model and transport decisions must each be backed by a
    // supported primary-source claim and a matching committed fact record.
    const modelRecord = PROVIDER_FACTS.factRecords.find(
      (record) => record.capability === MODEL_CAPABILITY_ID,
    );
    const transportRecord = PROVIDER_FACTS.factRecords.find(
      (record) => record.capability === TRANSPORT_CAPABILITY_ID,
    );
    expect(modelRecord?.capabilityDecision).toBe("enabled");
    expect(modelRecord?.claims.some((claim) => claim.status === "supported")).toBe(
      true,
    );
    expect(transportRecord?.capabilityDecision).toBe("enabled");
    expect(
      transportRecord?.claims.some((claim) => claim.status === "supported"),
    ).toBe(true);
  });

  it("compiles the committed C1-C7 claims into fact records, including tariff and revocation", () => {
    expect(PROVIDER_FACTS.claims).toHaveLength(7);
    for (const record of PROVIDER_FACTS.factRecords) {
      expect(record.claims.length, record.factId).toBeGreaterThan(0);
    }

    const tariffRecord = PROVIDER_FACTS.factRecords.find(
      (record) => record.capability === TARIFF_CAPABILITY_ID,
    );
    expect(tariffRecord?.capabilityDecision).toBe("disabled");
    expect(tariffRecord?.claims.length).toBeGreaterThan(0);
    expect(
      tariffRecord?.claims.some(
        (claim) =>
          claim.status === "unverifiable" &&
          claim.sourceUrl === "https://platform.openai.com/docs/guides/realtime",
      ),
    ).toBe(true);

    const attestationRecord = PROVIDER_FACTS.factRecords.find(
      (record) => record.capability === ACCOUNT_ZERO_RETENTION_CAPABILITY_ID,
    );
    expect(attestationRecord?.claims.length).toBeGreaterThan(0);
    expect(
      attestationRecord?.claims.some(
        (claim) =>
          claim.status === "unverifiable" &&
          claim.sourceUrl === "https://platform.openai.com/docs/guides/your-data",
      ),
    ).toBe(true);

    // C7 (no durable revocation feed) is part of the compiled profile.
    expect(
      PROVIDER_FACTS.claims.some(
        (claim) =>
          claim.status === "unverifiable" &&
          claim.sourceUrl ===
            "https://platform.openai.com/docs/guides/realtime-websocket" &&
          claim.claim.includes("revocation"),
      ),
    ).toBe(true);
  });

  it("requires every fact record to carry claims and disabled records to carry unverifiable claims", () => {
    const unclaimed = cloneProfile();
    unclaimed.factRecords[0].claims = [];
    expect(() =>
      assertProviderFactProfileInvariants(profileFrom(unclaimed)),
    ).toThrow(/fact record .* must carry at least one claim/);

    const disabledWithoutUnverifiable = cloneProfile();
    const tariffRecord = disabledWithoutUnverifiable.factRecords.find(
      (record) => record.capability === TARIFF_CAPABILITY_ID,
    );
    expect(tariffRecord).toBeDefined();
    tariffRecord!.claims = [
      {
        claim: "A fabricated supported tariff claim.",
        status: "supported",
        sourceUrl: "https://platform.openai.com/docs/guides/realtime",
        accessedOn: "2026-12-27",
      },
    ];
    expect(() =>
      assertProviderFactProfileInvariants(
        profileFrom(disabledWithoutUnverifiable),
      ),
    ).toThrow(/disabled fact record .* must carry at least one unverifiable claim/);
  });

  it("fails closed on malformed source URLs and dates", () => {
    const badUrl = cloneProfile();
    badUrl.sources[0].url = "http://insecure.example";
    expect(() =>
      assertProviderFactProfileInvariants(profileFrom(badUrl)),
    ).toThrow(/source URL must be https/);

    const badDate = cloneProfile();
    badDate.recordedOn = "2026/12/27";
    expect(() =>
      assertProviderFactProfileInvariants(profileFrom(badDate)),
    ).toThrow(/recordedOn must be an ISO calendar date/);
  });

  it("deep-freezes the profile so decisions cannot be mutated at runtime", () => {
    expect(Object.isFrozen(PROVIDER_FACTS)).toBe(true);
    expect(Object.isFrozen(PROVIDER_FACTS.capabilities.model)).toBe(true);
    expect(Object.isFrozen(PROVIDER_FACTS.capabilities.model.sourceRefs)).toBe(
      true,
    );
    expect(Object.isFrozen(PROVIDER_FACTS.factRecords[0])).toBe(true);

    const sourceRefs = PROVIDER_FACTS.capabilities.model
      .sourceRefs as unknown as string[];
    expect(() => sourceRefs.push("https://example.invalid")).toThrow(TypeError);

    const mutable = PROVIDER_FACTS as unknown as { modelId: string };
    expect(() => {
      mutable.modelId = "tampered";
    }).toThrow(TypeError);
    expect(PROVIDER_FACTS.modelId).toBe("gpt-realtime");
  });
});
