import { generateKeyPairSync, sign as signPayload } from "node:crypto";

import { describe, expect, it, vi } from "vitest";

import {
  MODEL_CAPABILITY_ID,
  PRIVACY_CAPABILITY_ID,
  TRANSPORT_CAPABILITY_ID,
} from "../provider-facts";
import {
  READINESS_ENV_KEYS,
  createDefaultReadinessDeps,
  createReadinessVerifier,
} from "./index";
import type {
  ReadinessAttestation,
  ReadinessDependencies,
  ReadinessExpectedConfiguration,
  ReadinessFactsSnapshot,
  ReadinessFactSource,
  SignatureVerifier,
} from "./index";
import type { ReadinessDecision } from "../contracts";

const SERVER_NOW = new Date("2026-01-01T00:00:00.000Z");

const EXPECTED_CONFIGURATION: ReadinessExpectedConfiguration = {
  organizationId: "org-fixture",
  projectId: "project-fixture",
  modelId: "gpt-realtime",
  transport: "server-owned-websocket.v1",
  privacyPosture: "zero-retention/no-training",
  requiredCapability: MODEL_CAPABILITY_ID,
};

const VALID_ATTESTATION: ReadinessAttestation = {
  payload: "attestation-payload-fixture",
  signature: "attestation-signature-fixture",
  organizationId: "org-fixture",
  projectId: "project-fixture",
  modelId: "gpt-realtime",
  transport: "server-owned-websocket.v1",
  privacyPosture: "zero-retention/no-training",
  issuedAt: "2026-01-01T00:00:00.000Z",
  expiresAt: "2026-01-01T01:00:00.000Z",
};

const SUPPORTED_CAPABILITIES = [
  MODEL_CAPABILITY_ID,
  TRANSPORT_CAPABILITY_ID,
  PRIVACY_CAPABILITY_ID,
];

function makeSnapshot(
  overrides: Partial<ReadinessFactsSnapshot> = {},
): ReadinessFactsSnapshot {
  return {
    configurationVerifiable: true,
    attestation: { ...VALID_ATTESTATION },
    expectedConfiguration: { ...EXPECTED_CONFIGURATION },
    supportedCapabilities: [...SUPPORTED_CAPABILITIES],
    revoked: false,
    ...overrides,
  };
}

function verifyWith(
  snapshot: ReadinessFactsSnapshot | (() => ReadinessFactsSnapshot),
  options: {
    signature?: SignatureVerifier["verify"];
    input?: Partial<{
      durationMinutes: number;
      serverNow: Date;
      bindingContext: unknown;
    }>;
  } = {},
): ReadinessDecision {
  const factSource: ReadinessFactSource = {
    read: () =>
      typeof snapshot === "function" ? snapshot() : makeSnapshot(snapshot),
  };
  const signatureVerifier: SignatureVerifier = {
    verify: options.signature ?? (() => "valid"),
  };
  const verifier = createReadinessVerifier({ factSource, signatureVerifier });
  return verifier.verify({
    durationMinutes: (options.input?.durationMinutes ?? 10) as 5 | 10 | 15,
    serverNow: options.input?.serverNow ?? SERVER_NOW,
    bindingContext: options.input?.bindingContext as never,
  });
}

function verifySnapshot(
  overrides: Partial<ReadinessFactsSnapshot>,
  options: Parameters<typeof verifyWith>[1] = {},
): ReadinessDecision {
  return verifyWith(() => makeSnapshot(overrides), options);
}

function expectBlocked(
  decision: ReadinessDecision,
  reason: ReadinessDecision["reason"],
): void {
  expect(decision.capturePermitted).toBe(false);
  expect(decision.reason).toBe(reason);
  expect(decision.operatingWindowSeconds).toBe(0);
  expect(decision.validUntilServer).toBe(decision.checkedAtServer);
}

describe("supported readiness", () => {
  it("permits capture and grants duration plus 300 seconds for every allowed duration", () => {
    const expectations: Array<[5 | 10 | 15, number]> = [
      [5, 600],
      [10, 900],
      [15, 1200],
    ];
    for (const [durationMinutes, windowSeconds] of expectations) {
      const decision = verifySnapshot({}, { input: { durationMinutes } });
      expect(decision).toEqual({
        capturePermitted: true,
        reason: "supported",
        checkedAtServer: "2026-01-01T00:00:00.000Z",
        validUntilServer: new Date(
          SERVER_NOW.getTime() + windowSeconds * 1000,
        ).toISOString(),
        operatingWindowSeconds: windowSeconds,
      });
    }
  });

  it("allows expiry exactly at the end of the operating window", () => {
    const decision = verifySnapshot({
      attestation: {
        ...VALID_ATTESTATION,
        expiresAt: "2026-01-01T00:15:00.000Z",
      },
    });
    expect(decision.capturePermitted).toBe(true);
    expect(decision.reason).toBe("supported");
    expect(decision.validUntilServer).toBe("2026-01-01T00:15:00.000Z");
  });

  it("allows a future issue time of exactly 300 seconds and rejects 301", () => {
    const atLimit = verifySnapshot({
      attestation: {
        ...VALID_ATTESTATION,
        issuedAt: "2026-01-01T00:05:00.000Z",
      },
    });
    expect(atLimit.capturePermitted).toBe(true);

    const pastLimit = verifySnapshot({
      attestation: {
        ...VALID_ATTESTATION,
        issuedAt: "2026-01-01T00:05:01.000Z",
      },
    });
    expectBlocked(pastLimit, "issue_time_in_future");
  });

  it("allows an attestation age of exactly 24 hours and rejects 86401 seconds", () => {
    const atLimit = verifySnapshot({
      attestation: {
        ...VALID_ATTESTATION,
        issuedAt: "2025-12-31T00:00:00.000Z",
      },
    });
    expect(atLimit.capturePermitted).toBe(true);

    const pastLimit = verifySnapshot({
      attestation: {
        ...VALID_ATTESTATION,
        issuedAt: "2025-12-30T23:59:59.000Z",
      },
    });
    expectBlocked(pastLimit, "attestation_too_old");
  });
});

describe("freshness boundaries", () => {
  it("rejects expiry during the call as expires_during_operating_window", () => {
    // Duration 10 minutes = 600 s; expiry at 599 s falls inside the call.
    const decision = verifySnapshot({
      attestation: {
        ...VALID_ATTESTATION,
        expiresAt: "2026-01-01T00:09:59.000Z",
      },
    });
    expectBlocked(decision, "expires_during_operating_window");
  });

  it("rejects expiry after the call but inside the grace as insufficient_remaining_freshness", () => {
    const atCallEnd = verifySnapshot({
      attestation: {
        ...VALID_ATTESTATION,
        expiresAt: "2026-01-01T00:10:00.000Z",
      },
    });
    expectBlocked(atCallEnd, "insufficient_remaining_freshness");

    const oneSecondShort = verifySnapshot({
      attestation: {
        ...VALID_ATTESTATION,
        expiresAt: "2026-01-01T00:14:59.000Z",
      },
    });
    expectBlocked(oneSecondShort, "insufficient_remaining_freshness");
  });
});

describe("signature predicate", () => {
  it("reports missing_signature when the signature verifier reports missing", () => {
    const decision = verifySnapshot(
      {
        attestation: { ...VALID_ATTESTATION, signature: undefined },
      },
      { signature: () => "missing" },
    );
    expectBlocked(decision, "missing_signature");
  });

  it("reports invalid_signature when the signature verifier reports invalid", () => {
    const decision = verifySnapshot(
      {},
      { signature: () => "invalid" },
    );
    expectBlocked(decision, "invalid_signature");
  });

  it("fails closed as invalid_signature when signature verification throws", () => {
    const decision = verifySnapshot(
      {},
      {
        signature: () => {
          throw new Error("verification backend failure");
        },
      },
    );
    expectBlocked(decision, "invalid_signature");
  });
});

describe("binding and capability predicates", () => {
  it("rejects organization, project, model, and transport mismatches", () => {
    expectBlocked(
      verifySnapshot({
        attestation: { ...VALID_ATTESTATION, organizationId: "org-other" },
      }),
      "organization_mismatch",
    );
    expectBlocked(
      verifySnapshot({
        attestation: { ...VALID_ATTESTATION, projectId: "project-other" },
      }),
      "project_mismatch",
    );
    expectBlocked(
      verifySnapshot({
        attestation: { ...VALID_ATTESTATION, modelId: "gpt-4o" },
      }),
      "model_unsupported",
    );
    expectBlocked(
      verifySnapshot({
        attestation: { ...VALID_ATTESTATION, transport: "browser-websocket" },
      }),
      "transport_unsupported",
    );
  });

  it("rejects an unverified privacy posture", () => {
    expectBlocked(
      verifySnapshot({
        attestation: {
          ...VALID_ATTESTATION,
          privacyPosture: "standard-retention",
        },
      }),
      "privacy_posture_unverified",
    );
  });

  it("rejects a capability that the provider fact registry has not enabled", () => {
    expectBlocked(
      verifySnapshot({ supportedCapabilities: [] }),
      "unsupported_capability",
    );
  });

  it("rejects each bindingContext mismatch with binding_mismatch", () => {
    const mismatches = [
      { organizationId: "org-other" },
      { projectId: "project-other" },
      { modelId: "gpt-4o" },
      { transport: "browser-websocket" },
    ];
    for (const mismatch of mismatches) {
      const decision = verifySnapshot(
        {},
        {
          input: {
            bindingContext: { ...VALID_ATTESTATION, ...mismatch },
          },
        },
      );
      expectBlocked(decision, "binding_mismatch");
    }

    const matching = verifySnapshot(
      {},
      {
        input: {
          bindingContext: {
            organizationId: VALID_ATTESTATION.organizationId,
            projectId: VALID_ATTESTATION.projectId,
            modelId: VALID_ATTESTATION.modelId,
            transport: VALID_ATTESTATION.transport,
          },
        },
      },
    );
    expect(matching.capturePermitted).toBe(true);
  });

  it("rejects a revoked attestation", () => {
    expectBlocked(verifySnapshot({ revoked: true }), "revoked");
  });
});

describe("malformed input and unverifiable configuration", () => {
  it("rejects unsupported durations and malformed server times", () => {
    expectBlocked(
      verifyWith(makeSnapshot(), { input: { durationMinutes: 7 } }),
      "malformed_input",
    );
    expectBlocked(
      verifyWith(makeSnapshot(), { input: { serverNow: new Date("invalid") } }),
      "malformed_input",
    );
    expectBlocked(
      verifyWith(makeSnapshot(), {
        input: {
          bindingContext: { organizationId: "org-fixture" },
        },
      }),
      "malformed_input",
    );
  });

  it("rejects malformed attestation and expected configuration shapes", () => {
    expectBlocked(
      verifySnapshot({
        attestation: { ...VALID_ATTESTATION, issuedAt: "not-a-timestamp" },
      }),
      "malformed_input",
    );
    expectBlocked(
      verifySnapshot({
        attestation: {
          ...VALID_ATTESTATION,
          issuedAt: "2026-01-01T01:00:00.000Z",
          expiresAt: "2026-01-01T00:00:00.000Z",
        },
      }),
      "malformed_input",
    );
    expectBlocked(
      verifySnapshot({
        expectedConfiguration: {
          ...EXPECTED_CONFIGURATION,
          requiredCapability: "",
        },
      }),
      "malformed_input",
    );
  });

  it("rejects absent or unverifiable deployment configuration", () => {
    expectBlocked(
      verifySnapshot({ configurationVerifiable: false }),
      "unverifiable_configuration",
    );
    expectBlocked(
      verifySnapshot({ attestation: null }),
      "unverifiable_configuration",
    );
    expectBlocked(
      verifySnapshot({ expectedConfiguration: null }),
      "unverifiable_configuration",
    );
  });

  it("fails closed when the fact source throws", () => {
    const factSource: ReadinessFactSource = {
      read: () => {
        throw new Error("configuration backend unavailable");
      },
    };
    const verifier = createReadinessVerifier({
      factSource,
      signatureVerifier: { verify: () => "valid" },
    });
    const decision = verifier.verify({ durationMinutes: 10, serverNow: SERVER_NOW });
    expectBlocked(decision, "unverifiable_configuration");
  });
});

describe("deterministic top-down predicate order", () => {
  it("returns the first failing predicate in the documented matrix", () => {
    // malformed input precedes unverifiable configuration.
    expectBlocked(
      verifyWith(
        makeSnapshot({ configurationVerifiable: false }),
        { input: { durationMinutes: 7 } },
      ),
      "malformed_input",
    );

    // configuration precedes signature, binding, and revocation.
    expectBlocked(
      verifySnapshot({ configurationVerifiable: false, revoked: true }),
      "unverifiable_configuration",
    );

    // signature precedes organization mismatch.
    expectBlocked(
      verifySnapshot(
        {
          attestation: {
            ...VALID_ATTESTATION,
            organizationId: "org-other",
          },
        },
        { signature: () => "invalid" },
      ),
      "invalid_signature",
    );

    // issue time precedes revocation.
    expectBlocked(
      verifySnapshot(
        {
          attestation: {
            ...VALID_ATTESTATION,
            issuedAt: "2026-01-01T00:05:01.000Z",
          },
          revoked: true,
        },
      ),
      "issue_time_in_future",
    );

    // binding mismatch precedes revocation.
    expectBlocked(
      verifySnapshot(
        { revoked: true },
        {
          input: {
            bindingContext: {
              organizationId: "org-other",
              projectId: VALID_ATTESTATION.projectId,
              modelId: VALID_ATTESTATION.modelId,
              transport: VALID_ATTESTATION.transport,
            },
          },
        },
      ),
      "binding_mismatch",
    );
  });
});

describe("fresh fact-source reads (no caching)", () => {
  it("re-reads the fact source and uses the supplied server time on every verify", () => {
    let reads = 0;
    let current = makeSnapshot();
    const factSource: ReadinessFactSource = {
      read: (serverNow) => {
        reads += 1;
        expect(serverNow).toBe(SERVER_NOW);
        return current;
      },
    };
    const verifier = createReadinessVerifier({
      factSource,
      signatureVerifier: { verify: () => "valid" },
    });

    expect(
      verifier.verify({ durationMinutes: 10, serverNow: SERVER_NOW })
        .capturePermitted,
    ).toBe(true);
    current = makeSnapshot({ revoked: true });
    expect(
      verifier.verify({ durationMinutes: 10, serverNow: SERVER_NOW }).reason,
    ).toBe("revoked");
    expect(reads).toBe(2);
  });

  it("observes server-time advance between calls", () => {
    const factSource: ReadinessFactSource = {
      read: () => makeSnapshot(),
    };
    const verifier = createReadinessVerifier({
      factSource,
      signatureVerifier: { verify: () => "valid" },
    });

    const first = verifier.verify({ durationMinutes: 10, serverNow: SERVER_NOW });
    expect(first.capturePermitted).toBe(true);

    // 20 minutes later the same attestation issue time is more than 24 hours
    // old only if the clock advanced far enough; advance by 25 hours.
    const later = new Date(SERVER_NOW.getTime() + 25 * 60 * 60 * 1000);
    const second = verifier.verify({ durationMinutes: 10, serverNow: later });
    expectBlocked(second, "attestation_too_old");
    expect(second.checkedAtServer).toBe(later.toISOString());
  });
});

describe("createDefaultReadinessDeps fail-closed production wiring", () => {
  function signWithEd25519(payload: string): {
    publicKeyBase64: string;
    signatureBase64: string;
  } {
    const { publicKey, privateKey } = generateKeyPairSync("ed25519");
    const publicKeyBase64 = publicKey
      .export({ format: "der", type: "spki" })
      .toString("base64");
    const signatureBase64 = signPayload(
      null,
      Buffer.from(payload, "utf8"),
      privateKey,
    ).toString("base64");
    return { publicKeyBase64, signatureBase64 };
  }

  function defaultEnv(
    overrides: Partial<
      {
        payload: string;
        signature: string;
        publicKeyBase64: string;
      }
    > = {},
  ): Record<string, string | undefined> {
    const payload = overrides.payload ?? VALID_ATTESTATION.payload;
    const keys = signWithEd25519(payload);
    return {
      [READINESS_ENV_KEYS.attestation]: JSON.stringify({
        ...VALID_ATTESTATION,
        payload,
        signature: overrides.signature ?? keys.signatureBase64,
      }),
      [READINESS_ENV_KEYS.deploymentConfig]: JSON.stringify(
        EXPECTED_CONFIGURATION,
      ),
      [READINESS_ENV_KEYS.verifyKey]:
        overrides.publicKeyBase64 ?? keys.publicKeyBase64,
    };
  }

  it("reports configurationVerifiable false and blocks with unverifiable_configuration when env is absent", () => {
    const deps = createDefaultReadinessDeps({ env: {} });
    expect(deps.factSource.read(SERVER_NOW).configurationVerifiable).toBe(false);
    const verifier = createReadinessVerifier(deps);
    const decision = verifier.verify({
      durationMinutes: 10,
      serverNow: SERVER_NOW,
    });
    expectBlocked(decision, "unverifiable_configuration");
  });

  it("fails closed when only one of deployment config or attestation is present", () => {
    const env = defaultEnv();
    const onlyAttestation: Record<string, string | undefined> = {
      [READINESS_ENV_KEYS.attestation]: env[READINESS_ENV_KEYS.attestation],
    };
    expect(
      createDefaultReadinessDeps({ env: onlyAttestation }).factSource.read(
        SERVER_NOW,
      ).configurationVerifiable,
    ).toBe(false);

    const onlyConfig: Record<string, string | undefined> = {
      [READINESS_ENV_KEYS.deploymentConfig]:
        env[READINESS_ENV_KEYS.deploymentConfig],
    };
    expect(
      createDefaultReadinessDeps({ env: onlyConfig }).factSource.read(
        SERVER_NOW,
      ).configurationVerifiable,
    ).toBe(false);
  });

  it("fails closed on malformed environment JSON", () => {
    const deps = createDefaultReadinessDeps({
      env: {
        [READINESS_ENV_KEYS.attestation]: "{not-json",
        [READINESS_ENV_KEYS.deploymentConfig]: JSON.stringify(
          EXPECTED_CONFIGURATION,
        ),
      },
    });
    const verifier = createReadinessVerifier(deps);
    expectBlocked(
      verifier.verify({ durationMinutes: 10, serverNow: SERVER_NOW }),
      "unverifiable_configuration",
    );
  });

  it("verifies a correctly signed attestation and rejects tampering", () => {
    const env = defaultEnv();
    const verifier = createReadinessVerifier(
      createDefaultReadinessDeps({ env }),
    );
    const supported = verifier.verify({
      durationMinutes: 10,
      serverNow: SERVER_NOW,
    });
    expect(supported.capturePermitted).toBe(true);
    expect(supported.reason).toBe("supported");

    const tamperedEnv = defaultEnv();
    const tamperedAttestation = JSON.parse(
      tamperedEnv[READINESS_ENV_KEYS.attestation] ?? "{}",
    ) as Record<string, unknown>;
    tamperedAttestation.payload = "tampered-payload-fixture";
    tamperedEnv[READINESS_ENV_KEYS.attestation] = JSON.stringify(
      tamperedAttestation,
    );
    const tamperedVerifier = createReadinessVerifier(
      createDefaultReadinessDeps({ env: tamperedEnv }),
    );
    expectBlocked(
      tamperedVerifier.verify({
        durationMinutes: 10,
        serverNow: SERVER_NOW,
      }),
      "invalid_signature",
    );
  });

  it("reports missing_signature when the attestation carries no signature", () => {
    const env = defaultEnv();
    const attestation = JSON.parse(
      env[READINESS_ENV_KEYS.attestation] ?? "{}",
    ) as Record<string, unknown>;
    delete attestation.signature;
    env[READINESS_ENV_KEYS.attestation] = JSON.stringify(attestation);
    const verifier = createReadinessVerifier(
      createDefaultReadinessDeps({ env }),
    );
    expectBlocked(
      verifier.verify({ durationMinutes: 10, serverNow: SERVER_NOW }),
      "missing_signature",
    );
  });

  it("rejects a present signature when no verification key is configured", () => {
    const env = defaultEnv();
    delete env[READINESS_ENV_KEYS.verifyKey];
    const verifier = createReadinessVerifier(
      createDefaultReadinessDeps({ env }),
    );
    expectBlocked(
      verifier.verify({ durationMinutes: 10, serverNow: SERVER_NOW }),
      "invalid_signature",
    );
  });

  it("reads revocation and configuration freshly from the environment", () => {
    const env = defaultEnv();
    const deps = createDefaultReadinessDeps({ env });
    const verifier = createReadinessVerifier(deps);
    expect(
      verifier.verify({ durationMinutes: 10, serverNow: SERVER_NOW })
        .capturePermitted,
    ).toBe(true);

    env[READINESS_ENV_KEYS.revoked] = "true";
    expectBlocked(
      verifier.verify({ durationMinutes: 10, serverNow: SERVER_NOW }),
      "revoked",
    );

    delete env[READINESS_ENV_KEYS.deploymentConfig];
    expectBlocked(
      verifier.verify({ durationMinutes: 10, serverNow: SERVER_NOW }),
      "unverifiable_configuration",
    );
  });

  it("fails closed on an unrecognized revocation flag instead of treating it as not revoked", () => {
    const explicitFalse = defaultEnv();
    explicitFalse[READINESS_ENV_KEYS.revoked] = "false";
    const allowed = createReadinessVerifier(
      createDefaultReadinessDeps({ env: explicitFalse }),
    ).verify({ durationMinutes: 10, serverNow: SERVER_NOW });
    expect(allowed.capturePermitted).toBe(true);

    const explicitTrue = defaultEnv();
    explicitTrue[READINESS_ENV_KEYS.revoked] = "true";
    expectBlocked(
      createReadinessVerifier(
        createDefaultReadinessDeps({ env: explicitTrue }),
      ).verify({ durationMinutes: 10, serverNow: SERVER_NOW }),
      "revoked",
    );

    for (const flag of ["TRUE", "1", "yes", "garbage", ""]) {
      const env = defaultEnv();
      env[READINESS_ENV_KEYS.revoked] = flag;
      const deps = createDefaultReadinessDeps({ env });
      expect(
        deps.factSource.read(SERVER_NOW).configurationVerifiable,
        `revocation flag ${JSON.stringify(flag)}`,
      ).toBe(false);
      expectBlocked(
        createReadinessVerifier(deps).verify({
          durationMinutes: 10,
          serverNow: SERVER_NOW,
        }),
        "unverifiable_configuration",
      );
    }
  });

  it("constructs deps from process.env by default", () => {
    const deps = createDefaultReadinessDeps();
    expect(typeof deps.factSource.read).toBe("function");
    expect(typeof deps.signatureVerifier.verify).toBe("function");
  });
});

describe("fact source seam contract", () => {
  it("uses the injected signature verifier payload and signature pair", () => {
    const verifySpy = vi.fn<SignatureVerifier["verify"]>(() => "valid");
    const deps: ReadinessDependencies = {
      factSource: { read: () => makeSnapshot() },
      signatureVerifier: { verify: verifySpy },
    };
    const verifier = createReadinessVerifier(deps);
    verifier.verify({ durationMinutes: 10, serverNow: SERVER_NOW });
    expect(verifySpy).toHaveBeenCalledWith(
      VALID_ATTESTATION.payload,
      VALID_ATTESTATION.signature,
    );
  });
});
