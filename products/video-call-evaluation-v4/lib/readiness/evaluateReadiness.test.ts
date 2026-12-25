/**
 * MAMBO-4752-03 — readiness verifier suite (component C2).
 *
 * PHASE-0 VERIFIED FACTS (read directly from the pinned-base tree before any
 * edit in this take; every citation is `path:line` in this repository).
 *
 * 1. Live shared contracts and import paths.
 *    - `products/video-call-evaluation-v4/lib/contracts/index.ts:38-56`
 *      declares `ReadinessDecision`; `:22` declares
 *      `ReadinessState = "supported" | "blocked"`; `:24-36` declares the
 *      closed `ReadinessReason` union; `:17-20` declares `ReadinessRequest`
 *      with `durationMinutes: 5 | 10 | 15`; `:10` declares
 *      `ReadinessSchemaVersion = "readiness.v1"`;
 *      `:46` declares the inline operating window
 *      `{ durationMinutes: 5 | 10 | 15; settlementGraceMinutes: 5 }`.
 *    - C1 provider facts: `products/video-call-evaluation-v4/lib/provider-facts/index.ts:131-141`
 *      declares `ProviderFactRecord`, `:515` the committed
 *      `PROVIDER_FACT_RECORD`, `:714` `validateProviderFactsRegistry`,
 *      `:44-55` `REQUIRED_CAPABILITY_IDS`, `:19-22` the selected
 *      providerId / modelId / transportContract.
 *    - Import paths used by the verifier and this suite: `../contracts`
 *      and `../provider-facts` from `lib/readiness/`.
 *
 * 2. Time representation and nullability.
 *    - Every shared instant is a plain ISO-8601 UTC `string`:
 *      `evaluatedAt` / `validUntil` at `lib/contracts/index.ts:44-45`, and
 *      the session/report envelopes likewise
 *      (`lib/contracts/index.ts:153`, `:166`, `:221`, `:238`). No shared
 *      `ServerInstant` type exists, so the verifier exports its own
 *      documented ISO-8601 UTC string alias.
 *    - Readiness fields are non-nullable except `reasonCodes`, an array of
 *      the closed union (`lib/contracts/index.ts:43`). Nullability lives in
 *      the C1 registry: `FactClaim.escalationId: string | null`
 *      (`lib/provider-facts/index.ts:101`) and
 *      `CapabilityRecord.disabledReason` / `.escalationId: string | null`
 *      (`lib/provider-facts/index.ts:118-119`).
 *
 * 3. Reason-code names. Closed union at
 *    `lib/contracts/index.ts:24-36`: READINESS_SUPPORTED, SIG_INVALID,
 *    BINDING_MISMATCH, PRIVACY_POSTURE_UNSUPPORTED, CAPABILITY_UNSUPPORTED,
 *    ISSUE_TIME_FUTURE_SKEW, AGE_EXCEEDS_24H, EXPIRY_INSUFFICIENT,
 *    WINDOW_EXCEEDS_REMAINING_FRESHNESS, REVOKED, CONFIG_UNVERIFIABLE,
 *    MALFORMED_INPUT. The verifier invents no new code.
 *
 * 4. C2 result type versus the full `ReadinessDecision`. Neither
 *    `lib/contracts/index.ts` nor `lib/provider-facts/index.ts` (MAMBO-4752-02)
 *    exports a dedicated C2 evaluator result or a narrow verifier input, and
 *    the full envelope mandates the generated identity `decisionId: string`
 *    (`lib/contracts/index.ts:40`). The deterministic verifier therefore
 *    exports `ReadinessVerificationDecision = Omit<ReadinessDecision,
 *    "decisionId">` and `ReadinessVerificationInput`, and emits no generated
 *    identifier.
 *
 * 5. Existing `evaluateReadiness` call sites. None:
 *    `grep -rn evaluateReadiness products/video-call-evaluation-v4` at the
 *    pinned base returns no match outside this ticket's deliverable paths, so
 *    nothing consumes the verifier yet and no call site needed updating.
 *
 * 6. `.lockedfiles` check. `.lockedfiles:5-18` lists the complete protected
 *    glob set; `products/video-call-evaluation-v4/lib/readiness/*`,
 *    `products/video-call-evaluation-v4/vitest.config.ts` and
 *    `products/video-call-evaluation-v4/lib/contracts/index.ts` (read-only
 *    consumer) match no glob. The locked root `.gitignore`
 *    (`.lockedfiles:17`) is untouched.
 *
 * 7. Registered test-command discovery and install step.
 *    - `config/test-commands.v2.toml:114-116` registers the deterministic
 *      install for this product (`pnpm install --frozen-lockfile
 *      --ignore-workspace`) and `config/test-commands.v2.toml:122-124`
 *      registers the test command (`pnpm run test`);
 *      `products/video-call-evaluation-v4/package.json:13` maps `test` to
 *      `vitest run`.
 *    - Discovery finding: at the pinned base
 *      `products/video-call-evaluation-v4/vitest.config.ts:14` restricted
 *      collection to `*.test.{ts,tsx}` files beneath `tests/`, so the registered test
 *      command did not discover this ticket's deliverable test path
 *      `lib/readiness/evaluateReadiness.test.ts` (`npx vitest list` returned
 *      no file outside `tests/`). Resolution in this take: the product-local
 *      include is widened to also collect `*.test.{ts,tsx}` files beneath
 *      `lib/` — an
 *      additive collection rule that relaxes no check; the read-only
 *      registry `config/test-commands.v2.toml` is not modified and no
 *      out-of-product configuration is edited. The registered command now
 *      discovers and runs this suite.
 *    - No live shared contract mandates a generated `decisionId` at C2 (see
 *      fact 4), so the verifier proceeds and returns deterministic,
 *      evaluator-owned fields only.
 *
 * Determinism: every instant is injected, Ed25519 signing is deterministic,
 * and no test reads an ambient clock. The signing keys are generated per test
 * run with `generateKeyPairSync`; no key material is committed.
 */

import {
  generateKeyPairSync,
  sign as signBytes,
  type KeyObject,
} from "node:crypto";
import { readFileSync } from "node:fs";
import { dirname, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { afterEach, describe, expect, expectTypeOf, it, vi } from "vitest";

import type { ReadinessDecision, ReadinessReason } from "../contracts";
import {
  FACT_SCHEMA_VERSION,
  PROVIDER_FACT_RECORD,
  modelId,
  providerId,
  transportContract,
  validateProviderFactsRegistry,
  type ProviderFactRecord,
} from "../provider-facts";
import {
  ATTESTATION_PAYLOAD_SCHEMA,
  MAX_ATTESTATION_AGE_MINUTES,
  MAX_FUTURE_SKEW_MINUTES,
  READINESS_DURATION_MINUTES,
  SETTLEMENT_GRACE_MINUTES,
  canonicalAttestationPayload,
  evaluateReadiness,
  type AttestationVerificationKey,
  type ReadinessAttestation,
  type ReadinessAttestationBody,
  type ReadinessBinding,
  type ReadinessPrivacyPosture,
  type ReadinessRevocationLookup,
  type ReadinessVerificationDecision,
  type ReadinessVerificationInput,
  type ReadinessWindow,
  type ServerInstant,
} from "./evaluateReadiness";

const testFilePath = fileURLToPath(import.meta.url);
const verifierPath = resolve(dirname(testFilePath), "evaluateReadiness.ts");

const MINUTE_MS = 60_000;
const HOUR_MS = 60 * MINUTE_MS;
const NOW_MS = Date.UTC(2026, 11, 25, 12, 0, 0, 0);
const NOW: ServerInstant = new Date(NOW_MS).toISOString();
const BASE_WINDOW: ReadinessWindow = {
  durationMinutes: 5,
  settlementGraceMinutes: 5,
};

/** Build a canonical ISO instant at a millisecond offset from the fixture `now`. */
function instant(offsetMs = 0): string {
  return new Date(NOW_MS + offsetMs).toISOString();
}

const BINDING: ReadinessBinding = {
  org: "org_mambo_rehearsal",
  project: "project_rehearsal_v4",
  model: modelId,
  transportContract,
};

const PRIVACY_POSTURE: ReadinessPrivacyPosture = {
  posture: "supported",
  summary: "Enterprise privacy posture: rehearsal data is not used for training.",
};

/** Summary the verifier composes from the verified registry and outcomes. */
function postureSummary(
  posture: ReadinessPrivacyPosture["posture"] = "supported",
  supportDecision: "supported" | "unsupported" = "supported",
): string {
  return (
    `${providerId}/${modelId}/${transportContract}` +
    ` privacy_posture=${posture} support_decision=${supportDecision}`
  );
}

type TestKey = {
  readonly key: AttestationVerificationKey;
  readonly privateKey: KeyObject;
};

function generateKey(keyId: string): TestKey {
  const { publicKey, privateKey } = generateKeyPairSync("ed25519");
  return {
    key: {
      keyId,
      algorithm: "ed25519",
      publicKey: publicKey.export({ type: "spki", format: "pem" }).toString(),
    },
    privateKey,
  };
}

const signingKey = generateKey("key_4752_03_primary");
const untrustedKey = generateKey("key_4752_03_untrusted");

function attestationBody(
  overrides: Partial<ReadinessAttestationBody> = {},
): ReadinessAttestationBody {
  return {
    attestationId: "att_4752_03_primary",
    issuedAt: instant(-15 * MINUTE_MS),
    expiresAt: instant(30 * MINUTE_MS),
    binding: { ...BINDING },
    privacyPosture: { ...PRIVACY_POSTURE },
    supportDecision: "supported",
    ...overrides,
  };
}

function signBody(
  body: ReadinessAttestationBody,
  signer: TestKey = signingKey,
): ReadinessAttestation {
  const payload = canonicalAttestationPayload(body);
  const value = signBytes(
    null,
    Buffer.from(payload, "utf8"),
    signer.privateKey,
  ).toString("base64url");
  return {
    ...body,
    signature: {
      algorithm: "ed25519",
      keyId: signer.key.keyId,
      value,
    },
  };
}

const SOURCE_RETRIEVED_NOTE =
  "Synthetic test fixture: retrieved source for the readiness suite.";

/**
 * A provider-fact registry in which every required fact is verified and every
 * required capability is enabled, so a successful readiness decision is
 * reachable. Constructed by spreading the committed C1 record.
 */
function verifiedProviderFacts(): ProviderFactRecord {
  return {
    ...PROVIDER_FACT_RECORD,
    sources: PROVIDER_FACT_RECORD.sources.map((source) => ({
      ...source,
      retrievalStatus: "retrieved" as const,
      retrievalNote: SOURCE_RETRIEVED_NOTE,
    })),
    facts: PROVIDER_FACT_RECORD.facts.map((fact) => ({
      ...fact,
      status: "verified" as const,
      escalationId: null,
    })),
    tariffs: [
      {
        tariffId: "tariff_audio_in_2026_01_01",
        modality: "audio_in" as const,
        unit: "second",
        usdNanosPerUnit: 400_000,
        tariffDecimal: "0.0004",
        effectiveFrom: "2026-01-01",
        sourceRef: "src_openai_pricing",
      },
      {
        tariffId: "tariff_audio_out_2026_01_01",
        modality: "audio_out" as const,
        unit: "second",
        usdNanosPerUnit: 1_200_000,
        tariffDecimal: "0.0012",
        effectiveFrom: "2026-01-01",
        sourceRef: "src_openai_pricing",
      },
      {
        tariffId: "tariff_visual_in_2026_01_01",
        modality: "visual_in" as const,
        unit: "second",
        usdNanosPerUnit: 2_000_000,
        tariffDecimal: "0.002",
        effectiveFrom: "2026-01-01",
        sourceRef: "src_openai_pricing",
      },
    ],
    capabilities: PROVIDER_FACT_RECORD.capabilities.map((capability) => ({
      ...capability,
      state: "enabled" as const,
      disabledReason: null,
      escalationId: null,
    })),
  };
}

function verificationInput(
  overrides: Partial<ReadinessVerificationInput> = {},
): ReadinessVerificationInput {
  return {
    attestation: signBody(attestationBody()),
    expectedBinding: { ...BINDING },
    providerFacts: verifiedProviderFacts(),
    revocation: { revokedAttestationIds: [] },
    trustedKeys: [signingKey.key],
    ...overrides,
  };
}

type Evaluation = {
  readonly input: ReadinessVerificationInput;
  readonly now?: ServerInstant;
  readonly window?: ReadinessWindow;
};

function run(evaluation: Evaluation): ReadinessVerificationDecision {
  return evaluateReadiness(
    evaluation.input,
    evaluation.now ?? NOW,
    evaluation.window ?? BASE_WINDOW,
  );
}

function evaluateRaw(
  input: unknown,
  now: unknown = NOW,
  window: unknown = BASE_WINDOW,
): ReadinessVerificationDecision {
  return evaluateReadiness(
    input as ReadinessVerificationInput,
    now as ServerInstant,
    window as ReadinessWindow,
  );
}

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

afterEach(() => {
  vi.restoreAllMocks();
});

describe("evaluateReadiness — canonical capture-permission polarity", () => {
  it("permits capture for every supported duration when all predicates pass", () => {
    for (const durationMinutes of READINESS_DURATION_MINUTES) {
      const decision = run({
        input: verificationInput(),
        window: {
          durationMinutes,
          settlementGraceMinutes: SETTLEMENT_GRACE_MINUTES,
        },
      });

      expect(decision.capturePermitted).toBe(true);
      expect(decision.state).toBe("supported");
      expect(decision.reasonCodes).toEqual(["READINESS_SUPPORTED"]);
      expect(decision.schema_version).toBe("readiness.v1");
      expect(decision.window).toEqual({
        durationMinutes,
        settlementGraceMinutes: 5,
      });
    }
  });

  it("returns deterministic evaluator-owned fields and no generated identity", () => {
    const decision = run({ input: verificationInput() });

    expect(decision).toEqual({
      schema_version: "readiness.v1",
      state: "supported",
      capturePermitted: true,
      reasonCodes: ["READINESS_SUPPORTED"],
      evaluatedAt: NOW,
      validUntil: instant(30 * MINUTE_MS),
      window: { durationMinutes: 5, settlementGraceMinutes: 5 },
      binding: {
        org: BINDING.org,
        project: BINDING.project,
        model: BINDING.model,
        transportContract: BINDING.transportContract,
      },
      providerPosture: { summary: postureSummary() },
      policyVersion: FACT_SCHEMA_VERSION,
    });
    expect("decisionId" in decision).toBe(false);
    expect(Object.keys(decision)).not.toContain("decisionId");
  });

  it("narrows the shared envelope by omitting only the generated decisionId", () => {
    type HasDecisionId =
      "decisionId" extends keyof ReadinessVerificationDecision ? true : false;

    expectTypeOf<HasDecisionId>().toEqualTypeOf<false>();
    expectTypeOf<keyof ReadinessVerificationDecision>().toEqualTypeOf<
      Exclude<keyof ReadinessDecision, "decisionId">
    >();
    expectTypeOf<ReadinessVerificationDecision>().toEqualTypeOf<
      Omit<ReadinessDecision, "decisionId">
    >();
    expectTypeOf<ReadinessVerificationDecision["window"]>().toEqualTypeOf<{
      durationMinutes: 5 | 10 | 15;
      settlementGraceMinutes: 5;
    }>();
    expectTypeOf<ReadinessVerificationDecision["binding"]>().toEqualTypeOf<{
      org: string;
      project: string;
      model: string;
      transportContract: string;
    }>();
  });

  it("supports exactly the 5, 10 and 15 minute windows with a 5 minute grace", () => {
    expect(READINESS_DURATION_MINUTES).toEqual([5, 10, 15]);
    expect(SETTLEMENT_GRACE_MINUTES).toBe(5);
    expect(MAX_FUTURE_SKEW_MINUTES).toBe(5);
    expect(MAX_ATTESTATION_AGE_MINUTES).toBe(24 * 60);
    expect(ATTESTATION_PAYLOAD_SCHEMA).toBe("readiness.attestation.v1");

    for (const durationMinutes of [1, 3, 4, 6, 7, 9, 11, 14, 16, 20, 30]) {
      const decision = evaluateRaw(verificationInput(), NOW, {
        durationMinutes,
        settlementGraceMinutes: 5,
      });
      expect(decision.capturePermitted).toBe(false);
      expect(decision.reasonCodes).toEqual(["MALFORMED_INPUT"]);
    }
    for (const settlementGraceMinutes of [0, 1, 4, 6, 10]) {
      const decision = evaluateRaw(verificationInput(), NOW, {
        durationMinutes: 5,
        settlementGraceMinutes,
      });
      expect(decision.capturePermitted).toBe(false);
      expect(decision.reasonCodes).toEqual(["MALFORMED_INPUT"]);
    }
  });

  it("normalizes evaluatedAt from the injected server instant, never a clock", () => {
    const withoutMillis = run({
      input: verificationInput(),
      now: "2026-12-25T12:00:00Z",
    });
    expect(withoutMillis.evaluatedAt).toBe("2026-12-25T12:00:00.000Z");
    expect(withoutMillis.capturePermitted).toBe(true);
  });

  it("derives validUntil from the verified freshness bound, capped by the 24 h age", () => {
    const expiryBound = run({ input: verificationInput() });
    expect(expiryBound.validUntil).toBe(instant(30 * MINUTE_MS));

    const ageBound = run({
      input: verificationInput({
        attestation: signBody(
          attestationBody({
            issuedAt: instant(-23 * HOUR_MS),
            expiresAt: instant(2 * HOUR_MS),
          }),
        ),
      }),
    });
    expect(ageBound.capturePermitted).toBe(true);
    expect(ageBound.validUntil).toBe(instant(HOUR_MS));
  });
});

describe("evaluateReadiness — boundary semantics", () => {
  it("tolerates an issue time exactly 5 minutes ahead and rejects 1 ms more", () => {
    const atBoundary = run({
      input: verificationInput({
        attestation: signBody(
          attestationBody({ issuedAt: instant(5 * MINUTE_MS) }),
        ),
      }),
    });
    expect(atBoundary.capturePermitted).toBe(true);
    expect(atBoundary.reasonCodes).toEqual(["READINESS_SUPPORTED"]);

    const pastBoundary = run({
      input: verificationInput({
        attestation: signBody(
          attestationBody({ issuedAt: instant(5 * MINUTE_MS + 1) }),
        ),
      }),
    });
    expect(pastBoundary.capturePermitted).toBe(false);
    expect(pastBoundary.reasonCodes).toEqual(["ISSUE_TIME_FUTURE_SKEW"]);
  });

  it("tolerates an age of exactly 24 hours and rejects 1 ms more", () => {
    const atBoundary = run({
      input: verificationInput({
        attestation: signBody(
          attestationBody({
            issuedAt: instant(-24 * HOUR_MS),
            expiresAt: instant(30 * MINUTE_MS),
          }),
        ),
      }),
    });
    expect(atBoundary.capturePermitted).toBe(false);
    expect(atBoundary.reasonCodes).toEqual([
      "WINDOW_EXCEEDS_REMAINING_FRESHNESS",
    ]);

    const pastBoundary = run({
      input: verificationInput({
        attestation: signBody(
          attestationBody({
            issuedAt: instant(-24 * HOUR_MS - 1),
            expiresAt: instant(30 * MINUTE_MS),
          }),
        ),
      }),
    });
    expect(pastBoundary.capturePermitted).toBe(false);
    expect(pastBoundary.reasonCodes).toEqual([
      "AGE_EXCEEDS_24H",
      "WINDOW_EXCEEDS_REMAINING_FRESHNESS",
    ]);
  });

  it("passes remaining freshness at exact equality and rejects 1 ms short", () => {
    const exact = run({
      input: verificationInput({
        attestation: signBody(
          attestationBody({ expiresAt: instant(10 * MINUTE_MS) }),
        ),
      }),
      window: { durationMinutes: 5, settlementGraceMinutes: 5 },
    });
    expect(exact.capturePermitted).toBe(true);
    expect(exact.reasonCodes).toEqual(["READINESS_SUPPORTED"]);
    expect(exact.validUntil).toBe(instant(10 * MINUTE_MS));

    const oneMsShort = run({
      input: verificationInput({
        attestation: signBody(
          attestationBody({ expiresAt: instant(10 * MINUTE_MS - 1) }),
        ),
      }),
      window: { durationMinutes: 5, settlementGraceMinutes: 5 },
    });
    expect(oneMsShort.capturePermitted).toBe(false);
    expect(oneMsShort.reasonCodes).toEqual([
      "WINDOW_EXCEEDS_REMAINING_FRESHNESS",
    ]);
  });

  it("requires duration plus 5 minutes of grace for each selected duration", () => {
    const tenMinutesLeft = verificationInput({
      attestation: signBody(
        attestationBody({ expiresAt: instant(10 * MINUTE_MS) }),
      ),
    });

    const fiveMinuteWindow = run({
      input: tenMinutesLeft,
      window: { durationMinutes: 5, settlementGraceMinutes: 5 },
    });
    expect(fiveMinuteWindow.capturePermitted).toBe(true);

    for (const durationMinutes of [10, 15] as const) {
      const decision = run({
        input: tenMinutesLeft,
        window: { durationMinutes, settlementGraceMinutes: 5 },
      });
      expect(decision.capturePermitted).toBe(false);
      expect(decision.reasonCodes).toEqual([
        "WINDOW_EXCEEDS_REMAINING_FRESHNESS",
      ]);
    }

    const fifteenMinutesLeft = verificationInput({
      attestation: signBody(
        attestationBody({ expiresAt: instant(15 * MINUTE_MS) }),
      ),
    });
    expect(
      run({
        input: fifteenMinutesLeft,
        window: { durationMinutes: 10, settlementGraceMinutes: 5 },
      }).capturePermitted,
    ).toBe(true);
    expect(
      run({
        input: fifteenMinutesLeft,
        window: { durationMinutes: 15, settlementGraceMinutes: 5 },
      }).capturePermitted,
    ).toBe(false);
  });

  it("fails an already-expired attestation at expiresAt <= now", () => {
    const expiringNow = run({
      input: verificationInput({
        attestation: signBody(
          attestationBody({ expiresAt: instant(0) }),
        ),
      }),
    });
    expect(expiringNow.capturePermitted).toBe(false);
    expect(expiringNow.reasonCodes).toEqual([
      "EXPIRY_INSUFFICIENT",
      "WINDOW_EXCEEDS_REMAINING_FRESHNESS",
    ]);

    const expired = run({
      input: verificationInput({
        attestation: signBody(
          attestationBody({ expiresAt: instant(-1) }),
        ),
      }),
    });
    expect(expired.capturePermitted).toBe(false);
    expect(expired.reasonCodes).toEqual([
      "EXPIRY_INSUFFICIENT",
      "WINDOW_EXCEEDS_REMAINING_FRESHNESS",
    ]);
  });

  it("rejects an expiry that is still in the future but does not cover the window", () => {
    const decision = run({
      input: verificationInput({
        attestation: signBody(
          attestationBody({ expiresAt: instant(HOUR_MS) }),
        ),
        providerFacts: verifiedProviderFacts(),
      }),
      window: { durationMinutes: 15, settlementGraceMinutes: 5 },
    });
    expect(decision.capturePermitted).toBe(true);

    const short = run({
      input: verificationInput({
        attestation: signBody(
          attestationBody({ expiresAt: instant(MINUTE_MS) }),
        ),
      }),
    });
    expect(short.capturePermitted).toBe(false);
    expect(short.reasonCodes).toEqual(["WINDOW_EXCEEDS_REMAINING_FRESHNESS"]);
  });

  it("rejects an attestation whose expiry is not after its issue time", () => {
    const decision = run({
      input: verificationInput({
        attestation: signBody(
          attestationBody({
            issuedAt: instant(2 * MINUTE_MS),
            expiresAt: instant(MINUTE_MS),
          }),
        ),
      }),
    });
    expect(decision.capturePermitted).toBe(false);
    expect(decision.reasonCodes).toEqual([
      "EXPIRY_INSUFFICIENT",
      "WINDOW_EXCEEDS_REMAINING_FRESHNESS",
    ]);
  });
});

describe("evaluateReadiness — every negative predicate", () => {
  const clientConfigDisabled = (): ProviderFactRecord => {
    const record = verifiedProviderFacts();
    return {
      ...record,
      capabilities: record.capabilities.map((capability) =>
        capability.capabilityId === "revocation_check"
          ? {
              ...capability,
              state: "disabled" as const,
              disabledReason: "operator_disabled_for_test",
              escalationId: "esc_source_retrieval",
            }
          : capability,
      ),
    };
  };

  const unverifiedGroundingFact = (): ProviderFactRecord => {
    const record = verifiedProviderFacts();
    return {
      ...record,
      facts: record.facts.map((fact) =>
        fact.factId === "fact_revocation"
          ? {
              ...fact,
              status: "unverifiable" as const,
              escalationId: "esc_source_retrieval",
            }
          : fact,
      ),
      capabilities: record.capabilities.map((capability) =>
        capability.capabilityId === "revocation_check"
          ? {
              ...capability,
              state: "disabled" as const,
              disabledReason: "grounding_fact_unverifiable",
              escalationId: "esc_source_retrieval",
            }
          : capability,
      ),
    };
  };

  const invalidRegistry = (): ProviderFactRecord => {
    const record = verifiedProviderFacts();
    return {
      ...record,
      provider: { ...record.provider, providerName: "Undeclared Provider" },
    };
  };

  const cases: readonly {
    readonly label: string;
    readonly build: () => Evaluation;
    readonly expected: readonly ReadinessReason[];
  }[] = [
    {
      label: "attestation body tampered after signing",
      build: () => {
        const signed = signBody(attestationBody());
        return {
          input: verificationInput({
            attestation: { ...signed, attestationId: "att_4752_03_tampered" },
          }),
        };
      },
      expected: ["SIG_INVALID"],
    },
    {
      label: "signature produced by an untrusted key",
      build: () => ({
        input: verificationInput({
          attestation: signBody(attestationBody(), untrustedKey),
        }),
      }),
      expected: ["SIG_INVALID"],
    },
    {
      label: "trusted key id is ambiguous",
      build: () => ({
        input: verificationInput({
          trustedKeys: [signingKey.key, { ...signingKey.key }],
        }),
      }),
      expected: ["SIG_INVALID"],
    },
    {
      label: "trusted key carries a non-PEM public key",
      build: () => ({
        input: verificationInput({
          trustedKeys: [{ ...signingKey.key, publicKey: "not-a-public-key" }],
        }),
      }),
      expected: ["SIG_INVALID"],
    },
    {
      label: "signature value is truncated",
      build: () => {
        const signed = signBody(attestationBody());
        return {
          input: verificationInput({
            attestation: {
              ...signed,
              signature: { ...signed.signature, value: "AAAA" },
            },
          }),
        };
      },
      expected: ["SIG_INVALID"],
    },
    {
      label: "provider-fact registry is invalid",
      build: () => ({
        input: verificationInput({ providerFacts: invalidRegistry() }),
      }),
      expected: ["CONFIG_UNVERIFIABLE"],
    },
    {
      label: "a required grounding fact is unverifiable",
      build: () => ({
        input: verificationInput({ providerFacts: unverifiedGroundingFact() }),
      }),
      expected: ["CONFIG_UNVERIFIABLE", "CAPABILITY_UNSUPPORTED"],
    },
    {
      label: "the committed provider-fact registry is unverifiable and unsupported",
      build: () => ({
        input: verificationInput({ providerFacts: PROVIDER_FACT_RECORD }),
      }),
      expected: ["CONFIG_UNVERIFIABLE", "CAPABILITY_UNSUPPORTED"],
    },
    {
      label: "organization binding mismatch",
      build: () => ({
        input: verificationInput({
          expectedBinding: { ...BINDING, org: "org_other" },
        }),
      }),
      expected: ["BINDING_MISMATCH"],
    },
    {
      label: "project binding mismatch",
      build: () => ({
        input: verificationInput({
          expectedBinding: { ...BINDING, project: "project_other" },
        }),
      }),
      expected: ["BINDING_MISMATCH"],
    },
    {
      label: "attested model binding mismatch",
      build: () => ({
        input: verificationInput({
          attestation: signBody(
            attestationBody({ binding: { ...BINDING, model: "gpt-other" } }),
          ),
        }),
      }),
      expected: ["BINDING_MISMATCH"],
    },
    {
      label: "expected model disagrees with the verified provider facts",
      build: () => ({
        input: verificationInput({
          expectedBinding: { ...BINDING, model: "gpt-other" },
        }),
      }),
      expected: ["BINDING_MISMATCH"],
    },
    {
      label: "transport contract binding mismatch",
      build: () => ({
        input: verificationInput({
          expectedBinding: {
            ...BINDING,
            transportContract: "client-owned-websocket.v1",
          },
        }),
      }),
      expected: ["BINDING_MISMATCH"],
    },
    {
      label: "privacy posture unsupported",
      build: () => ({
        input: verificationInput({
          attestation: signBody(
            attestationBody({
              privacyPosture: {
                posture: "unsupported",
                summary: "Retention posture not supported for this deployment.",
              },
            }),
          ),
        }),
      }),
      expected: ["PRIVACY_POSTURE_UNSUPPORTED"],
    },
    {
      label: "attested support decision unsupported",
      build: () => ({
        input: verificationInput({
          attestation: signBody(
            attestationBody({ supportDecision: "unsupported" }),
          ),
        }),
      }),
      expected: ["CAPABILITY_UNSUPPORTED"],
    },
    {
      label: "a required provider capability is disabled",
      build: () => ({
        input: verificationInput({ providerFacts: clientConfigDisabled() }),
      }),
      expected: ["CAPABILITY_UNSUPPORTED"],
    },
    {
      label: "issue time ahead of server time beyond the skew allowance",
      build: () => ({
        input: verificationInput({
          attestation: signBody(
            attestationBody({ issuedAt: instant(6 * MINUTE_MS) }),
          ),
        }),
      }),
      expected: ["ISSUE_TIME_FUTURE_SKEW"],
    },
    {
      label: "attestation older than 24 hours",
      build: () => ({
        input: verificationInput({
          attestation: signBody(
            attestationBody({
              issuedAt: instant(-24 * HOUR_MS - 1),
              expiresAt: instant(30 * MINUTE_MS),
            }),
          ),
        }),
      }),
      expected: ["AGE_EXCEEDS_24H", "WINDOW_EXCEEDS_REMAINING_FRESHNESS"],
    },
    {
      label: "expired attestation",
      build: () => ({
        input: verificationInput({
          attestation: signBody(
            attestationBody({ expiresAt: instant(-MINUTE_MS) }),
          ),
        }),
      }),
      expected: ["EXPIRY_INSUFFICIENT", "WINDOW_EXCEEDS_REMAINING_FRESHNESS"],
    },
    {
      label: "remaining freshness short of duration plus grace",
      build: () => ({
        input: verificationInput({
          attestation: signBody(
            attestationBody({ expiresAt: instant(9 * MINUTE_MS) }),
          ),
        }),
      }),
      expected: ["WINDOW_EXCEEDS_REMAINING_FRESHNESS"],
    },
    {
      label: "revoked attestation",
      build: () => ({
        input: verificationInput({
          revocation: {
            revokedAttestationIds: ["att_4752_03_primary"],
          },
        }),
      }),
      expected: ["REVOKED"],
    },
  ];

  it.each(cases)("denies capture for $label", ({ build, expected }) => {
    const decision = run(build());

    expect(decision.capturePermitted).toBe(false);
    expect(decision.state).toBe("blocked");
    expect(decision.reasonCodes).toEqual(expected);
    expect(decision.reasonCodes).not.toContain("READINESS_SUPPORTED");
  });

  it("denies capture for every listed failure without any permissive fallback", () => {
    for (const { build } of cases) {
      const decision = run(build());
      expect(decision.capturePermitted).toBe(false);
      expect(decision.state).toBe("blocked");
      expect(decision.reasonCodes.length).toBeGreaterThan(0);
    }
  });

  it("does not permit capture for an attestation revoked alongside an unrelated revocation entry", () => {
    const unrelated = run({
      input: verificationInput({
        revocation: { revokedAttestationIds: ["att_4752_03_other"] },
      }),
    });
    expect(unrelated.capturePermitted).toBe(true);

    const revoked = run({
      input: verificationInput({
        revocation: {
          revokedAttestationIds: [
            "att_4752_03_other",
            "att_4752_03_primary",
          ],
        },
      }),
    });
    expect(revoked.capturePermitted).toBe(false);
    expect(revoked.reasonCodes).toEqual(["REVOKED"]);
  });
});

describe("evaluateReadiness — combined failures", () => {
  it("reports each failed predicate once, in a fixed order", () => {
    const decision = run({
      input: verificationInput({
        attestation: signBody(
          attestationBody({
            privacyPosture: {
              posture: "unsupported",
              summary: "Unsupported privacy posture in this fixture.",
            },
            supportDecision: "unsupported",
          }),
        ),
        expectedBinding: { ...BINDING, org: "org_other" },
        revocation: { revokedAttestationIds: ["att_4752_03_primary"] },
      }),
    });

    expect(decision.capturePermitted).toBe(false);
    expect(decision.state).toBe("blocked");
    expect(decision.reasonCodes).toEqual([
      "BINDING_MISMATCH",
      "PRIVACY_POSTURE_UNSUPPORTED",
      "CAPABILITY_UNSUPPORTED",
      "REVOKED",
    ]);
  });

  it("reports signature, configuration, binding and revocation failures together", () => {
    const signed = signBody(attestationBody());
    const decision = run({
      input: verificationInput({
        attestation: { ...signed, attestationId: "att_4752_03_tampered" },
        expectedBinding: {
          ...BINDING,
          transportContract: "client-owned-websocket.v1",
        },
        providerFacts: PROVIDER_FACT_RECORD,
        revocation: { revokedAttestationIds: ["att_4752_03_tampered"] },
      }),
    });

    expect(decision.capturePermitted).toBe(false);
    expect(decision.reasonCodes).toEqual([
      "SIG_INVALID",
      "CONFIG_UNVERIFIABLE",
      "BINDING_MISMATCH",
      "CAPABILITY_UNSUPPORTED",
      "REVOKED",
    ]);
  });

  it("reports time failures together with a misbound attestation", () => {
    const decision = run({
      input: verificationInput({
        attestation: signBody(
          attestationBody({
            issuedAt: instant(6 * MINUTE_MS),
            expiresAt: instant(3 * MINUTE_MS),
          }),
        ),
        expectedBinding: { ...BINDING, project: "project_other" },
      }),
    });

    expect(decision.reasonCodes).toEqual([
      "BINDING_MISMATCH",
      "ISSUE_TIME_FUTURE_SKEW",
      "EXPIRY_INSUFFICIENT",
      "WINDOW_EXCEEDS_REMAINING_FRESHNESS",
    ]);
  });
});

describe("evaluateReadiness — malformed input never throws", () => {
  const signedAttestation = signBody(attestationBody());

  const malformedInputs: readonly {
    readonly label: string;
    readonly build: () => unknown;
  }[] = [
    { label: "null input", build: () => null },
    { label: "undefined input", build: () => undefined },
    { label: "array input", build: () => [] },
    { label: "string input", build: () => "readiness" },
    { label: "number input", build: () => 42 },
    { label: "empty object input", build: () => ({}) },
    {
      label: "missing attestation",
      build: () => ({ ...verificationInput(), attestation: undefined }),
    },
    {
      label: "attestation is not an object",
      build: () => ({ ...verificationInput(), attestation: "attestation" }),
    },
    {
      label: "empty attestation id",
      build: () => ({
        ...verificationInput(),
        attestation: { ...signedAttestation, attestationId: "  " },
      }),
    },
    {
      label: "numeric attestation id",
      build: () => ({
        ...verificationInput(),
        attestation: { ...signedAttestation, attestationId: 42 },
      }),
    },
    {
      label: "issuedAt without a Z designator",
      build: () => ({
        ...verificationInput(),
        attestation: { ...signedAttestation, issuedAt: "2026-12-25 11:45:00" },
      }),
    },
    {
      label: "issuedAt with a numeric offset",
      build: () => ({
        ...verificationInput(),
        attestation: {
          ...signedAttestation,
          issuedAt: "2026-12-25T11:45:00+00:00",
        },
      }),
    },
    {
      label: "issuedAt on a non-existent calendar day",
      build: () => ({
        ...verificationInput(),
        attestation: {
          ...signedAttestation,
          issuedAt: "2026-02-30T11:45:00.000Z",
        },
      }),
    },
    {
      label: "expiresAt is a number",
      build: () => ({
        ...verificationInput(),
        attestation: { ...signedAttestation, expiresAt: 1_797_000_000_000 },
      }),
    },
    {
      label: "binding misses the project",
      build: () => ({
        ...verificationInput(),
        attestation: {
          ...signedAttestation,
          binding: { ...BINDING, project: undefined },
        },
      }),
    },
    {
      label: "attested binding carries a blank model",
      build: () => ({
        ...verificationInput(),
        attestation: {
          ...signedAttestation,
          binding: { ...BINDING, model: "" },
        },
      }),
    },
    {
      label: "privacy posture is unknown",
      build: () => ({
        ...verificationInput(),
        attestation: {
          ...signedAttestation,
          privacyPosture: { posture: "maybe", summary: "unclear" },
        },
      }),
    },
    {
      label: "privacy posture summary is not a string",
      build: () => ({
        ...verificationInput(),
        attestation: {
          ...signedAttestation,
          privacyPosture: { posture: "supported", summary: 7 },
        },
      }),
    },
    {
      label: "support decision is unknown",
      build: () => ({
        ...verificationInput(),
        attestation: { ...signedAttestation, supportDecision: "unknown" },
      }),
    },
    {
      label: "signature is missing",
      build: () => ({
        ...verificationInput(),
        attestation: { ...signedAttestation, signature: undefined },
      }),
    },
    {
      label: "signature algorithm is unsupported",
      build: () => ({
        ...verificationInput(),
        attestation: {
          ...signedAttestation,
          signature: { ...signedAttestation.signature, algorithm: "rsa" },
        },
      }),
    },
    {
      label: "signature value is not a string",
      build: () => ({
        ...verificationInput(),
        attestation: {
          ...signedAttestation,
          signature: { ...signedAttestation.signature, value: 12 },
        },
      }),
    },
    {
      label: "expected binding is missing",
      build: () => ({ ...verificationInput(), expectedBinding: undefined }),
    },
    {
      label: "expected binding carries a numeric field",
      build: () => ({
        ...verificationInput(),
        expectedBinding: { ...BINDING, transportContract: 9 },
      }),
    },
    {
      label: "provider facts are null",
      build: () => ({ ...verificationInput(), providerFacts: null }),
    },
    {
      label: "provider facts are a string",
      build: () => ({ ...verificationInput(), providerFacts: "facts" }),
    },
    {
      label: "revocation lookup is missing",
      build: () => ({ ...verificationInput(), revocation: undefined }),
    },
    {
      label: "revoked attestation ids are not an array",
      build: () => ({
        ...verificationInput(),
        revocation: { revokedAttestationIds: "att_4752_03_primary" },
      }),
    },
    {
      label: "revoked attestation ids contain a non-string",
      build: () => ({
        ...verificationInput(),
        revocation: { revokedAttestationIds: ["att_1", 2] },
      }),
    },
    {
      label: "trusted keys are not an array",
      build: () => ({ ...verificationInput(), trustedKeys: signingKey.key }),
    },
    {
      label: "trusted key is not an object",
      build: () => ({ ...verificationInput(), trustedKeys: ["key"] }),
    },
    {
      label: "trusted key algorithm is unsupported",
      build: () => ({
        ...verificationInput(),
        trustedKeys: [{ ...signingKey.key, algorithm: "rsa" }],
      }),
    },
    {
      label: "trusted key public key is blank",
      build: () => ({
        ...verificationInput(),
        trustedKeys: [{ ...signingKey.key, publicKey: " " }],
      }),
    },
  ];

  it.each(malformedInputs)("rejects $label as MALFORMED_INPUT", ({ build }) => {
    expect(() => evaluateRaw(build())).not.toThrow();
    const decision = evaluateRaw(build());

    expect(decision.capturePermitted).toBe(false);
    expect(decision.state).toBe("blocked");
    expect(decision.reasonCodes).toEqual(["MALFORMED_INPUT"]);
    expect(decision.schema_version).toBe("readiness.v1");
    expect(decision.evaluatedAt).toBe(NOW);
  });

  const malformedClocks: readonly {
    readonly label: string;
    readonly now: unknown;
  }[] = [
    { label: "null now", now: null },
    { label: "numeric now", now: 1_797_000_000_000 },
    { label: "non-instant now", now: "not-an-instant" },
    { label: "now with a numeric offset", now: "2026-12-25T12:00:00+00:00" },
    { label: "now on a non-existent day", now: "2026-02-30T12:00:00.000Z" },
    { label: "now with an out-of-range second", now: "2026-12-25T12:00:60.000Z" },
  ];

  it.each(malformedClocks)("rejects $label as MALFORMED_INPUT", ({ now }) => {
    const decision = evaluateRaw(verificationInput(), now);
    expect(decision.capturePermitted).toBe(false);
    expect(decision.reasonCodes).toEqual(["MALFORMED_INPUT"]);
    expect(decision.evaluatedAt).toBe("");
    expect(decision.validUntil).toBe(instant(30 * MINUTE_MS));
  });

  const malformedWindows: readonly {
    readonly label: string;
    readonly window: unknown;
  }[] = [
    { label: "null window", window: null },
    { label: "string window", window: "5" },
    { label: "window without duration", window: { settlementGraceMinutes: 5 } },
    { label: "numeric-string duration", window: { durationMinutes: "5", settlementGraceMinutes: 5 } },
    { label: "zero duration", window: { durationMinutes: 0, settlementGraceMinutes: 5 } },
    { label: "window missing the grace", window: { durationMinutes: 5 } },
    { label: "grace of 4 minutes", window: { durationMinutes: 5, settlementGraceMinutes: 4 } },
    { label: "grace of 6 minutes", window: { durationMinutes: 5, settlementGraceMinutes: 6 } },
    { label: "grace as a string", window: { durationMinutes: 5, settlementGraceMinutes: "5" } },
  ];

  it.each(malformedWindows)("rejects a $label as MALFORMED_INPUT", ({ window }) => {
    const decision = evaluateRaw(verificationInput(), NOW, window);
    expect(decision.capturePermitted).toBe(false);
    expect(decision.reasonCodes).toEqual(["MALFORMED_INPUT"]);
    expect(decision.window).toEqual({
      durationMinutes: 5,
      settlementGraceMinutes: 5,
    });
  });

  it("returns canonical zero-valued echo fields for an unusable input", () => {
    const decision = evaluateRaw(null, "not-an-instant", null);

    expect(decision).toEqual({
      schema_version: "readiness.v1",
      state: "blocked",
      capturePermitted: false,
      reasonCodes: ["MALFORMED_INPUT"],
      evaluatedAt: "",
      validUntil: "",
      window: { durationMinutes: 5, settlementGraceMinutes: 5 },
      binding: {
        org: "",
        project: "",
        model: "",
        transportContract: "",
      },
      providerPosture: { summary: "" },
      policyVersion: "",
    });
  });

  it("echoes well-formed binding fields verbatim when only the window is malformed", () => {
    const decision = evaluateRaw(verificationInput(), NOW, {
      durationMinutes: 7,
      settlementGraceMinutes: 5,
    });

    expect(decision.binding).toEqual(BINDING);
    expect(decision.providerPosture).toEqual({ summary: postureSummary() });
    expect(decision.policyVersion).toBe(FACT_SCHEMA_VERSION);
  });

  it("never echoes attested free text into the provider posture summary", () => {
    const decision = run({
      input: verificationInput({
        attestation: signBody(
          attestationBody({
            privacyPosture: {
              posture: "unsupported",
              summary: "ATTESTATION_FREE_TEXT_MARKER",
            },
          }),
        ),
      }),
    });

    expect(decision.capturePermitted).toBe(false);
    expect(decision.reasonCodes).toEqual(["PRIVACY_POSTURE_UNSUPPORTED"]);
    expect(decision.providerPosture.summary).toBe(
      postureSummary("unsupported", "supported"),
    );
    expect(JSON.stringify(decision)).not.toContain(
      "ATTESTATION_FREE_TEXT_MARKER",
    );
  });

  it("reports an empty provider posture when no provider-fact registry verifies", () => {
    const decision = evaluateRaw(verificationInput(), NOW, {
      durationMinutes: 7,
      settlementGraceMinutes: 5,
    });
    expect(decision.providerPosture).toEqual({ summary: postureSummary() });

    const invalidFacts = evaluateRaw(
      { ...verificationInput(), providerFacts: { schemaVersion: "nope" } },
      NOW,
      BASE_WINDOW,
    );
    expect(invalidFacts.capturePermitted).toBe(false);
    expect(invalidFacts.providerPosture).toEqual({ summary: "" });
    expect(invalidFacts.policyVersion).toBe("");
  });
});

describe("evaluateReadiness — purity and determinism", () => {
  it("is deterministic across repeated calls for the same input", () => {
    const permitted = verificationInput();
    const firstPermitted = evaluateReadiness(permitted, NOW, BASE_WINDOW);
    const secondPermitted = evaluateReadiness(permitted, NOW, BASE_WINDOW);

    expect(secondPermitted).toEqual(firstPermitted);
    expect(JSON.stringify(secondPermitted)).toBe(JSON.stringify(firstPermitted));
    expect(secondPermitted.reasonCodes).not.toBe(firstPermitted.reasonCodes);

    const blocked = verificationInput({
      revocation: { revokedAttestationIds: ["att_4752_03_primary"] },
      expectedBinding: { ...BINDING, org: "org_other" },
    });
    const firstBlocked = evaluateReadiness(blocked, NOW, BASE_WINDOW);
    const secondBlocked = evaluateReadiness(blocked, NOW, BASE_WINDOW);

    expect(secondBlocked).toEqual(firstBlocked);
    expect(JSON.stringify(secondBlocked)).toBe(JSON.stringify(firstBlocked));
    expect(secondBlocked.reasonCodes).toEqual([
      "BINDING_MISMATCH",
      "REVOKED",
    ]);
  });

  it("does not mutate its inputs, now, window or revocation set", () => {
    const revocation = deepFreeze<ReadinessRevocationLookup>({
      revokedAttestationIds: ["att_4752_03_primary"],
    });
    const input = deepFreeze(verificationInput({ revocation }));
    const window = deepFreeze<ReadinessWindow>({
      durationMinutes: 10,
      settlementGraceMinutes: 5,
    });
    const before = JSON.stringify({ input, window, now: NOW });

    const decision = evaluateReadiness(input, NOW, window);

    expect(decision.capturePermitted).toBe(false);
    expect(decision.reasonCodes).toEqual(["REVOKED"]);
    expect(JSON.stringify({ input, window, now: NOW })).toBe(before);
    expect(Object.isFrozen(input.attestation.signature)).toBe(true);
    expect(Object.isFrozen(input.revocation.revokedAttestationIds)).toBe(true);
    expect(Object.isFrozen(input.providerFacts.facts)).toBe(true);
    expect(Object.isFrozen(window)).toBe(true);
  });

  it("does not mutate a deep-frozen permitting input", () => {
    const input = deepFreeze(verificationInput());
    const before = JSON.stringify(input);

    const decision = evaluateReadiness(input, NOW, BASE_WINDOW);

    expect(decision.capturePermitted).toBe(true);
    expect(JSON.stringify(input)).toBe(before);
  });

  it("reads no ambient clock and no randomness", () => {
    const dateNow = vi.spyOn(Date, "now");
    const mathRandom = vi.spyOn(Math, "random");
    const decision = evaluateReadiness(verificationInput(), NOW, {
      durationMinutes: 10,
      settlementGraceMinutes: 5,
    });

    expect(decision.capturePermitted).toBe(true);
    expect(dateNow).not.toHaveBeenCalled();
    expect(mathRandom).not.toHaveBeenCalled();
  });

  it("contains no clock, randomness, environment, filesystem, network or logging access", () => {
    const source = readFileSync(verifierPath, "utf8");

    for (const forbidden of [
      "Date.now",
      "new Date()",
      "Math.random",
      "randomUUID",
      "randomBytes",
      "randomFillSync",
      "getRandomValues",
      "process.env",
      "process.argv",
      "fetch(",
      "console.",
      "performance.now",
      "readFileSync",
      "writeFileSync",
      "setTimeout",
      "setInterval",
      "require(",
    ]) {
      expect(source).not.toContain(forbidden);
    }

    const nodeImports = [...source.matchAll(/from "(node:[^"]+)"/g)].map(
      (match) => match[1],
    );
    expect(nodeImports).toEqual(["node:crypto"]);
  });

  it("verifies signatures with a deterministic canonical payload", () => {
    const body = attestationBody();
    const payload = canonicalAttestationPayload(body);

    expect(payload).toBe(canonicalAttestationPayload(attestationBody()));
    expect(JSON.parse(payload)).toEqual({
      schema: "readiness.attestation.v1",
      attestationId: body.attestationId,
      issuedAt: body.issuedAt,
      expiresAt: body.expiresAt,
      binding: { ...BINDING },
      privacyPosture: { ...PRIVACY_POSTURE },
      supportDecision: "supported",
    });

    const reordered: ReadinessAttestationBody = {
      supportDecision: body.supportDecision,
      privacyPosture: {
        summary: body.privacyPosture.summary,
        posture: body.privacyPosture.posture,
      },
      binding: {
        transportContract: body.binding.transportContract,
        model: body.binding.model,
        project: body.binding.project,
        org: body.binding.org,
      },
      expiresAt: body.expiresAt,
      issuedAt: body.issuedAt,
      attestationId: body.attestationId,
    };
    expect(canonicalAttestationPayload(reordered)).toBe(payload);
  });

  it("treats the verified provider-fact fixture as a valid registry", () => {
    expect(validateProviderFactsRegistry(verifiedProviderFacts()).ok).toBe(true);
    expect(validateProviderFactsRegistry(PROVIDER_FACT_RECORD).ok).toBe(true);
  });
});
