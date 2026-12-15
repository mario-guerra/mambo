import { describe, it, expect } from "vitest";
import {
  blockedReadiness,
  readinessEnvelope,
  verifyReadiness,
  createFixedClock,
  type VerificationInput,
  type VerificationReason,
} from "@/src/readiness";
import {
  createValidVerificationInput,
  createMatchingLiveFacts,
  createInMemoryKeyDirectory,
  createInMemoryRevocationLookup,
  createThrowingRevocationLookup,
  VALID_FIXTURE_ATTESTATION,
  MATCHING_DEPLOYED_CONFIG,
  ALWAYS_VALID_SIGNATURE_ADAPTER,
} from "./fixtures/verificationInput";
import { FIXTURE_KEY_ID, FIXTURE_PUBLIC_KEY_JWK_X } from "./fixtures/signatureVectors";

const ISO_8601_UTC = /^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}\.\d{3}Z$/;

const SUPPORT_BLOCKER_REASONS: VerificationReason[] = [
  "missing_attestation",
  "live_provider_facts_absent",
  "invalid_timestamp",
  "invalid_signature",
  "binding_mismatch",
  "privacy_mismatch",
  "unsupported_contract",
  "verification_unavailable",
];

const TEMPORAL_BLOCKER_REASONS: VerificationReason[] = [
  "future_issued",
  "stale",
  "expired",
  "credential_lifetime_exceeded",
  "revoked",
  "insufficient_remaining_freshness",
];

describe("verifyReadiness — valid simulated attestation (direct injected test seam)", () => {
  it("reports a fully permitted decision when every field is valid and matching", () => {
    const readiness = verifyReadiness(createValidVerificationInput());
    expect(readiness).toEqual({
      state: "ready",
      supported: true,
      fresh: true,
      capturePermitted: true,
      reasons: [],
      checkedAt: "2026-01-01T00:00:30.000Z",
      expiresAt: "2026-01-01T00:05:00.000Z",
    });
  });
});

describe("verifyReadiness — default runtime (blockedReadiness / readinessEnvelope with no injection)", () => {
  it("blockedReadiness reports live_provider_facts_absent with every boolean false", () => {
    const readiness = blockedReadiness(createFixedClock("2026-06-01T00:00:00.000Z"));
    expect(readiness.state).toBe("blocked");
    expect(readiness.supported).toBe(false);
    expect(readiness.fresh).toBe(false);
    expect(readiness.capturePermitted).toBe(false);
    expect(readiness.reasons).toEqual(["live_provider_facts_absent"]);
    expect(readiness.expiresAt).toBeUndefined();
  });

  it("readinessEnvelope wraps the same decision in the versioned envelope", () => {
    // Both calls independently read the real system clock (neither
    // `readinessEnvelope()` nor `blockedReadiness()` is given a fixed
    // clock here, by design: this asserts the two real default-production
    // call paths agree). `checkedAt` is therefore compared only for
    // well-formedness, not byte-for-byte equality: two independent reads
    // of `Date.now()` may legitimately land on different milliseconds, and
    // asserting exact equality on that field would make this test flaky
    // without testing anything the envelope-wrapping behavior actually
    // guarantees.
    const envelope = readinessEnvelope();
    const direct = blockedReadiness();
    expect(envelope.schemaVersion).toBe("rehearsal-v3.v1");
    expect(envelope.data.state).toBe(direct.state);
    expect(envelope.data.supported).toBe(direct.supported);
    expect(envelope.data.fresh).toBe(direct.fresh);
    expect(envelope.data.capturePermitted).toBe(direct.capturePermitted);
    expect(envelope.data.reasons).toEqual(direct.reasons);
    expect(envelope.data.expiresAt).toBe(direct.expiresAt);
    expect(Number.isNaN(Date.parse(envelope.data.checkedAt))).toBe(false);
  });

  it("never influences the decision with any value other than the clock (a real default production assembly)", () => {
    // blockedReadiness's only parameter is the clock; there is no other
    // production seam to inject, and the decision never varies beyond checkedAt.
    const a = blockedReadiness(createFixedClock("2020-01-01T00:00:00.000Z"));
    const b = blockedReadiness(createFixedClock("2099-01-01T00:00:00.000Z"));
    expect(a.reasons).toEqual(["live_provider_facts_absent"]);
    expect(b.reasons).toEqual(["live_provider_facts_absent"]);
  });
});

describe("verifyReadiness — missing attestation against an otherwise-live deployment", () => {
  it("reports missing_attestation, not live_provider_facts_absent, when liveFacts exist but no attestation was presented", () => {
    const readiness = verifyReadiness(createValidVerificationInput({ attestation: null }));
    expect(readiness.reasons).toEqual(["missing_attestation"]);
    expect(readiness.supported).toBe(false);
    expect(readiness.fresh).toBe(false);
    expect(readiness.capturePermitted).toBe(false);
  });
});

describe("verifyReadiness — centralized boolean derivation", () => {
  it.each(SUPPORT_BLOCKER_REASONS)("every support blocker (%s) sets supported=false, fresh=false, capturePermitted=false, state=blocked", (reason) => {
    // Construct a minimal scenario for each support blocker directly.
    let input: VerificationInput;
    switch (reason) {
      case "missing_attestation":
        input = createValidVerificationInput({ attestation: null });
        break;
      case "live_provider_facts_absent":
        input = createValidVerificationInput({ liveFacts: null });
        break;
      case "invalid_timestamp":
        input = createValidVerificationInput({
          attestation: { ...VALID_FIXTURE_ATTESTATION, issuedAt: "not-a-timestamp" },
        });
        break;
      case "invalid_signature":
        input = createValidVerificationInput({
          attestation: { ...VALID_FIXTURE_ATTESTATION, signature: "not-base64url!!" },
        });
        break;
      case "binding_mismatch":
        input = createValidVerificationInput({
          liveFacts: createMatchingLiveFacts({
            deployedConfig: { ...MATCHING_DEPLOYED_CONFIG, organizationId: "org_other" },
          }),
        });
        break;
      case "privacy_mismatch":
        input = createValidVerificationInput({
          liveFacts: createMatchingLiveFacts({
            deployedConfig: { ...MATCHING_DEPLOYED_CONFIG, privacyCondition: "unsupported_condition" },
          }),
        });
        break;
      case "unsupported_contract":
        input = createValidVerificationInput({
          liveFacts: createMatchingLiveFacts({ contractManifest: { supportedContractVersions: ["v2"] } }),
        });
        break;
      case "verification_unavailable":
        input = createValidVerificationInput({ capturePolicy: null });
        break;
      default:
        throw new Error(`unhandled support blocker in test: ${reason}`);
    }
    const readiness = verifyReadiness(input);
    expect(readiness.reasons).toContain(reason);
    expect(readiness.supported).toBe(false);
    expect(readiness.fresh).toBe(false);
    expect(readiness.capturePermitted).toBe(false);
    expect(readiness.state).toBe("blocked");
  });

  it.each(TEMPORAL_BLOCKER_REASONS)("every temporal/authorization blocker (%s) retains supported=true (no support blocker present) but sets fresh=false, capturePermitted=false, state=blocked", (reason) => {
    let input: VerificationInput;
    switch (reason) {
      case "future_issued":
        input = createValidVerificationInput({
          attestation: { ...VALID_FIXTURE_ATTESTATION, issuedAt: "2026-01-01T00:10:00.000Z" },
          signatureVerificationAdapter: ALWAYS_VALID_SIGNATURE_ADAPTER,
        });
        break;
      case "stale":
        input = createValidVerificationInput({
          attestation: {
            ...VALID_FIXTURE_ATTESTATION,
            issuedAt: "2025-12-01T00:00:00.000Z",
            expiresAt: "2025-12-01T00:05:00.000Z",
          },
          clock: createFixedClock("2025-12-02T01:00:00.000Z"),
          capturePolicy: { selectedMaxDurationSeconds: 1, settlementGraceSeconds: 1 },
          signatureVerificationAdapter: ALWAYS_VALID_SIGNATURE_ADAPTER,
        });
        break;
      case "expired":
        input = createValidVerificationInput({ clock: createFixedClock("2026-01-01T00:05:00.000Z") });
        break;
      case "credential_lifetime_exceeded":
        input = createValidVerificationInput({
          attestation: { ...VALID_FIXTURE_ATTESTATION, expiresAt: "2026-01-01T00:05:00.001Z" },
          signatureVerificationAdapter: ALWAYS_VALID_SIGNATURE_ADAPTER,
        });
        break;
      case "revoked":
        input = createValidVerificationInput({
          liveFacts: createMatchingLiveFacts({ revocationLookup: createInMemoryRevocationLookup(new Set(["rev_fixture_1"])) }),
        });
        break;
      case "insufficient_remaining_freshness":
        input = createValidVerificationInput({ capturePolicy: { selectedMaxDurationSeconds: 269, settlementGraceSeconds: 2 } });
        break;
      default:
        throw new Error(`unhandled temporal blocker in test: ${reason}`);
    }
    const readiness = verifyReadiness(input);
    expect(readiness.reasons).toContain(reason);
    expect(readiness.supported).toBe(true);
    expect(readiness.fresh).toBe(false);
    expect(readiness.capturePermitted).toBe(false);
    expect(readiness.state).toBe("blocked");
  });

  it("no reasons yields supported=true, fresh=true, capturePermitted=true, state=ready", () => {
    const readiness = verifyReadiness(createValidVerificationInput());
    expect(readiness.reasons).toEqual([]);
    expect(readiness.supported).toBe(true);
    expect(readiness.fresh).toBe(true);
    expect(readiness.capturePermitted).toBe(true);
    expect(readiness.state).toBe("ready");
  });

  it("combines multiple independent reasons in one decision (support blocker + temporal blocker both present)", () => {
    const readiness = verifyReadiness(
      createValidVerificationInput({
        liveFacts: createMatchingLiveFacts({ revocationLookup: createInMemoryRevocationLookup(new Set(["rev_fixture_1"])) }),
        attestation: { ...VALID_FIXTURE_ATTESTATION, signature: "not-base64url!!" },
      }),
    );
    expect(readiness.reasons).toEqual(expect.arrayContaining(["invalid_signature", "revoked"]));
    expect(readiness.supported).toBe(false);
    expect(readiness.fresh).toBe(false);
    expect(readiness.capturePermitted).toBe(false);
  });

  it("de-duplicates a reason independently raised by two different checks (capture policy and signature adapter both fail closed to verification_unavailable)", () => {
    const readiness = verifyReadiness(
      createValidVerificationInput({
        capturePolicy: null,
        signatureVerificationAdapter: {
          verify() {
            throw new Error("simulated adapter crash");
          },
        },
      }),
    );
    expect(readiness.reasons.filter((r) => r === "verification_unavailable")).toHaveLength(1);
  });
});

describe("verifyReadiness — timestamp boundaries", () => {
  it("accepts future issuance exactly at the 300-second skew boundary", () => {
    const readiness = verifyReadiness(
      createValidVerificationInput({
        attestation: { ...VALID_FIXTURE_ATTESTATION, issuedAt: "2026-01-01T00:05:30.000Z" },
        clock: createFixedClock("2026-01-01T00:00:30.000Z"),
        signatureVerificationAdapter: ALWAYS_VALID_SIGNATURE_ADAPTER,
      }),
    );
    expect(readiness.reasons).not.toContain("future_issued");
  });

  it("rejects future issuance one millisecond beyond the 300-second skew boundary", () => {
    const readiness = verifyReadiness(
      createValidVerificationInput({
        attestation: { ...VALID_FIXTURE_ATTESTATION, issuedAt: "2026-01-01T00:05:30.001Z" },
        clock: createFixedClock("2026-01-01T00:00:30.000Z"),
        signatureVerificationAdapter: ALWAYS_VALID_SIGNATURE_ADAPTER,
      }),
    );
    expect(readiness.reasons).toContain("future_issued");
  });

  it("accepts staleness exactly at the 24-hour boundary", () => {
    const readiness = verifyReadiness(
      createValidVerificationInput({
        attestation: {
          ...VALID_FIXTURE_ATTESTATION,
          issuedAt: "2026-01-01T00:00:00.000Z",
          expiresAt: "2026-01-02T00:30:00.000Z",
        },
        clock: createFixedClock("2026-01-02T00:00:00.000Z"),
        capturePolicy: { selectedMaxDurationSeconds: 1, settlementGraceSeconds: 1 },
        signatureVerificationAdapter: ALWAYS_VALID_SIGNATURE_ADAPTER,
      }),
    );
    expect(readiness.reasons).not.toContain("stale");
  });

  it("rejects staleness one millisecond beyond the 24-hour boundary", () => {
    const readiness = verifyReadiness(
      createValidVerificationInput({
        attestation: {
          ...VALID_FIXTURE_ATTESTATION,
          issuedAt: "2026-01-01T00:00:00.000Z",
          expiresAt: "2026-01-02T00:30:00.001Z",
        },
        clock: createFixedClock("2026-01-02T00:00:00.001Z"),
        capturePolicy: { selectedMaxDurationSeconds: 1, settlementGraceSeconds: 1 },
        signatureVerificationAdapter: ALWAYS_VALID_SIGNATURE_ADAPTER,
      }),
    );
    expect(readiness.reasons).toContain("stale");
  });

  it("rejects strict expiry equality (expiresAt === serverNow)", () => {
    const readiness = verifyReadiness(createValidVerificationInput({ clock: createFixedClock("2026-01-01T00:05:00.000Z") }));
    expect(readiness.reasons).toContain("expired");
  });

  it("rejects expiry one millisecond after server time as still blocked by insufficient remaining freshness even though strict expiry alone passes", () => {
    const readiness = verifyReadiness(
      createValidVerificationInput({ clock: createFixedClock("2026-01-01T00:04:59.999Z") }),
    );
    expect(readiness.reasons).not.toContain("expired");
    expect(readiness.reasons).toContain("insufficient_remaining_freshness");
  });

  it("accepts credential lifetime exactly at the 300-second maximum", () => {
    const readiness = verifyReadiness(createValidVerificationInput());
    expect(readiness.reasons).not.toContain("credential_lifetime_exceeded");
  });

  it("rejects credential lifetime one millisecond beyond the 300-second maximum", () => {
    const readiness = verifyReadiness(
      createValidVerificationInput({
        attestation: { ...VALID_FIXTURE_ATTESTATION, expiresAt: "2026-01-01T00:05:00.001Z" },
        signatureVerificationAdapter: ALWAYS_VALID_SIGNATURE_ADAPTER,
      }),
    );
    expect(readiness.reasons).toContain("credential_lifetime_exceeded");
  });
});

describe("verifyReadiness — no parsed-temporal signature processing after invalid_timestamp", () => {
  // MAMBO-69249-02 Technical: "Do not perform timestamp subtraction,
  // expiry/freshness arithmetic, or parsed-temporal signature processing
  // after strict timestamp validation fails." Each case below presents an
  // otherwise-valid, well-formed signature (so the adapter would be
  // reached were it not gated on `timestampsValid`) and asserts the
  // adapter is never invoked once any one of serverNow/issuedAt/expiresAt
  // fails strict parsing.
  function spyAdapter() {
    let calls = 0;
    return {
      adapter: {
        verify() {
          calls += 1;
          return true;
        },
      },
      callCount: () => calls,
    };
  }

  it("does not invoke the signature adapter when issuedAt fails strict timestamp parsing", () => {
    const { adapter, callCount } = spyAdapter();
    const readiness = verifyReadiness(
      createValidVerificationInput({
        attestation: { ...VALID_FIXTURE_ATTESTATION, issuedAt: "not-a-timestamp" },
        signatureVerificationAdapter: adapter,
      }),
    );
    expect(readiness.reasons).toContain("invalid_timestamp");
    expect(callCount()).toBe(0);
  });

  it("does not invoke the signature adapter when expiresAt fails strict timestamp parsing", () => {
    const { adapter, callCount } = spyAdapter();
    const readiness = verifyReadiness(
      createValidVerificationInput({
        attestation: { ...VALID_FIXTURE_ATTESTATION, expiresAt: "2026-13-40T99:99:99.000Z" },
        signatureVerificationAdapter: adapter,
      }),
    );
    expect(readiness.reasons).toContain("invalid_timestamp");
    expect(callCount()).toBe(0);
  });

  it("does not invoke the signature adapter when the server clock fails strict timestamp parsing", () => {
    const { adapter, callCount } = spyAdapter();
    const readiness = verifyReadiness(
      createValidVerificationInput({
        clock: { nowIso: () => "not-a-timestamp" },
        signatureVerificationAdapter: adapter,
      }),
    );
    expect(readiness.reasons).toContain("invalid_timestamp");
    expect(callCount()).toBe(0);
  });

  it("still reports invalid_signature for a malformed signature encoding even when timestamps are also invalid, without reaching the adapter", () => {
    const { adapter, callCount } = spyAdapter();
    const readiness = verifyReadiness(
      createValidVerificationInput({
        attestation: {
          ...VALID_FIXTURE_ATTESTATION,
          issuedAt: "not-a-timestamp",
          signature: "not-base64url!!",
        },
        signatureVerificationAdapter: adapter,
      }),
    );
    expect(readiness.reasons).toEqual(expect.arrayContaining(["invalid_timestamp", "invalid_signature"]));
    expect(callCount()).toBe(0);
  });
});

describe("verifyReadiness — remaining-freshness boundary", () => {
  it("permits readiness when remaining freshness equals the required duration-plus-grace exactly (strict expiry independently succeeds)", () => {
    // remaining = expiresAt(00:05:00) - now(00:00:30) = 270s; require exactly 270s.
    const readiness = verifyReadiness(
      createValidVerificationInput({ capturePolicy: { selectedMaxDurationSeconds: 270, settlementGraceSeconds: 0 } }),
    );
    expect(readiness.reasons).not.toContain("insufficient_remaining_freshness");
    expect(readiness.reasons).not.toContain("expired");
    expect(readiness.state).toBe("ready");
  });

  it("blocks readiness when remaining freshness is one millisecond below the required duration-plus-grace", () => {
    const readiness = verifyReadiness(
      createValidVerificationInput({
        clock: createFixedClock("2026-01-01T00:00:30.001Z"),
        capturePolicy: { selectedMaxDurationSeconds: 270, settlementGraceSeconds: 0 },
      }),
    );
    expect(readiness.reasons).toContain("insufficient_remaining_freshness");
  });
});

describe("verifyReadiness — capture-policy invalidity and unavailability", () => {
  it("fails closed with verification_unavailable when the capture policy is absent (null)", () => {
    const readiness = verifyReadiness(createValidVerificationInput({ capturePolicy: null }));
    expect(readiness.reasons).toContain("verification_unavailable");
  });

  it.each([
    { selectedMaxDurationSeconds: -1, settlementGraceSeconds: 10 },
    { selectedMaxDurationSeconds: 1.5, settlementGraceSeconds: 10 },
    { selectedMaxDurationSeconds: Number.POSITIVE_INFINITY, settlementGraceSeconds: 10 },
    { selectedMaxDurationSeconds: 0, settlementGraceSeconds: 0 },
    { selectedMaxDurationSeconds: Number.MAX_SAFE_INTEGER + 2, settlementGraceSeconds: 10 },
  ])("fails closed with verification_unavailable for an invalid capture policy %j", (policy) => {
    const readiness = verifyReadiness(createValidVerificationInput({ capturePolicy: policy }));
    expect(readiness.reasons).toContain("verification_unavailable");
  });
});

describe("verifyReadiness — signature adapter and revocation lookup exceptions", () => {
  it("maps a throwing signature-verification adapter to verification_unavailable, not invalid_signature", () => {
    const readiness = verifyReadiness(
      createValidVerificationInput({
        signatureVerificationAdapter: {
          verify() {
            throw new Error("simulated signature-verification adapter crash");
          },
        },
      }),
    );
    expect(readiness.reasons).toContain("verification_unavailable");
    expect(readiness.reasons).not.toContain("invalid_signature");
  });

  it("maps a throwing revocation lookup to verification_unavailable, not revoked", () => {
    const readiness = verifyReadiness(
      createValidVerificationInput({
        liveFacts: createMatchingLiveFacts({ revocationLookup: createThrowingRevocationLookup() }),
      }),
    );
    expect(readiness.reasons).toContain("verification_unavailable");
    expect(readiness.reasons).not.toContain("revoked");
  });
});

describe("verifyReadiness — signature contract edge cases beyond malformed encoding", () => {
  it("maps an unknown verification-key id to invalid_signature", () => {
    const readiness = verifyReadiness(
      createValidVerificationInput({
        liveFacts: createMatchingLiveFacts({
          deployedConfig: { ...MATCHING_DEPLOYED_CONFIG, verificationPublicKeyId: "no-such-key" },
        }),
      }),
    );
    expect(readiness.reasons).toContain("invalid_signature");
  });

  it("maps a key record declaring an unsupported algorithm to invalid_signature without calling the adapter", () => {
    let adapterCalled = false;
    const readiness = verifyReadiness(
      createValidVerificationInput({
        liveFacts: createMatchingLiveFacts({
          keyDirectory: createInMemoryKeyDirectory([
            { keyId: FIXTURE_KEY_ID, algorithm: "RSA-SHA256", publicKeyJwkX: FIXTURE_PUBLIC_KEY_JWK_X },
          ]),
        }),
        signatureVerificationAdapter: {
          verify() {
            adapterCalled = true;
            return true;
          },
        },
      }),
    );
    expect(readiness.reasons).toContain("invalid_signature");
    expect(adapterCalled).toBe(false);
  });

  it("maps a signed field containing a lone UTF-16 surrogate to invalid_signature without calling the adapter or throwing", () => {
    let adapterCalled = false;
    expect(() => {
      const readiness = verifyReadiness(
        createValidVerificationInput({
          // revocationId is not independently checked against any other
          // field, so this isolates the JCS-canonicalization failure as
          // the sole cause of the resulting reason.
          attestation: { ...VALID_FIXTURE_ATTESTATION, revocationId: "rev-\uD800-invalid-unicode" },
          signatureVerificationAdapter: {
            verify() {
              adapterCalled = true;
              return true;
            },
          },
        }),
      );
      expect(readiness.reasons).toEqual(["invalid_signature"]);
      expect(readiness.capturePermitted).toBe(false);
    }).not.toThrow();
    expect(adapterCalled).toBe(false);
  });
});

describe("server-time authority inside verifyReadiness", () => {
  it("uses exactly one server-clock reading per evaluation, never any other time source", () => {
    let callCount = 0;
    const clock = {
      nowIso: () => {
        callCount += 1;
        return "2026-01-01T00:00:30.000Z";
      },
    };
    verifyReadiness(createValidVerificationInput({ clock }));
    expect(callCount).toBe(1);
  });
});
