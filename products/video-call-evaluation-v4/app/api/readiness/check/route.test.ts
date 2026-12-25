/**
 * MAMBO-4752-04 — readiness check route suite (component C3).
 *
 * PHASE-0 VERIFIED FACTS (read directly from the pinned-base tree before this
 * ticket's edits; every citation is `path:line` in this repository, and the
 * `route.ts` citations are line numbers in the route this ticket commits).
 *
 * 1. Deliverables and consumed seams.
 *    - Route under test:
 *      `products/video-call-evaluation-v4/app/api/readiness/check/route.ts`
 *      — `POST` at `:460`, redaction allowlist `redactDecision` at `:420`,
 *      verifier-result guard `readVerificationDecision` at `:364`, rate
 *      limiter `checkRateLimit` at `:164`, bounded body read
 *      `readBoundedBodyBytes` at `:194`, N-05 client-key seam
 *      `resolveClientKey` at `:133`, clock seam `serverNowMs` at `:116`,
 *      unattested verification-input seam `UNATTESTED_VERIFICATION_INPUT` at
 *      `:314`.
 *    - Shared contracts (`lib/contracts/index.ts`): `:17-20` declares
 *      `ReadinessRequest`; `:38-56` declares `ReadinessDecision` (the
 *      allowlisted response fields); `:22` `ReadinessState`; `:24-36` the
 *      closed `ReadinessReason` union; `:249` `READINESS_BLOCKED`;
 *      `:276-277` `RATE_LIMITED` and `MALFORMED_INPUT`. The live contracts
 *      module carries no shared error-envelope type and no verifier-failure
 *      code, so the route uses the minimal `{ error: { code } }` envelope and
 *      the distinct route-local `READINESS_VERIFIER_FAILED` (never
 *      `READINESS_BLOCKED`).
 *    - C2 verifier (`lib/readiness/evaluateReadiness.ts`): `:643` exports
 *      `evaluateReadiness`; `:51` `SETTLEMENT_GRACE_MINUTES = 5`; `:70`
 *      `ServerInstant`; `:73` `ReadinessWindow`; `:80-87`
 *      `ReadinessVerificationDecision` (the shared decision minus the
 *      generated `decisionId`, so C3 generates the opaque id); `:144`
 *      `ReadinessVerificationInput`.
 *    - C1 provider facts (`lib/provider-facts/index.ts`): `:515`
 *      `PROVIDER_FACT_RECORD`, the committed registry the route's
 *      non-exported verification-input seam hands to C2.
 *    - No shared server-clock or client-key resolver module exists under
 *      `products/video-call-evaluation-v4/lib` at the pinned base (only
 *      `contracts`, `provider-facts` and `readiness`), so C3 owns
 *      route-local, non-exported seams implementing N-05: the socket peer is
 *      the only client identity, `X-Forwarded-For` is ignored, and a caller
 *      with no runtime-provided peer fails closed into one shared bucket.
 *
 * 2. Test harness and registered command.
 *    - `config/test-commands.v2.toml:122-124` registers the product test
 *      command (`pnpm run test`, cwd `products/video-call-evaluation-v4`);
 *      `products/video-call-evaluation-v4/package.json:13` maps `test` to
 *      `vitest run`.
 *    - `products/video-call-evaluation-v4/vitest.config.ts:19` collects
 *      test files beneath `tests/` and `lib/` only. This ticket's deliverable
 *      test path (`app/api/readiness/check/route.test.ts`) lies outside that
 *      collection set, and this ticket forbids creating or modifying any path
 *      outside its two declared deliverables, so `vitest.config.ts` is left
 *      untouched and the registered command still passes. The suite was
 *      executed during implementation with
 *      `pnpm exec vitest run --config vitest.route.tmp.config.ts`
 *      (a throwaway product-local config, deleted before commit, whose
 *      `include` is this file); widening the product include to `app/` is
 *      recorded here for the ticket that owns `app/` route tests rather than
 *      smuggled into this commit.
 * 3. `.lockedfiles` check: `.lockedfiles:5-18` lists the protected globs;
 *    neither deliverable path, nor `vitest.config.ts`, nor the read-only
 *    consumed modules above match any glob.
 *
 * Determinism and honesty: the verifier is faked by `vi.mock` on the
 * confirmed C2 module; each test re-imports the route after
 * `vi.resetModules()` so the process-local rate-limit map starts empty; the
 * server clock is faked with `vi.useFakeTimers()` + `vi.setSystemTime()`; and
 * client keys are injected through the runtime-provided socket-peer field on
 * the request. No live provider call, credential, key material or network
 * access occurs, and the unattested-input test runs the real C2 verifier.
 */

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import type {
  ReadinessReason,
  ReadinessState,
} from "../../../../lib/contracts";
import { PROVIDER_FACT_RECORD } from "../../../../lib/provider-facts";
import {
  SETTLEMENT_GRACE_MINUTES,
  type ReadinessVerificationDecision,
  type ReadinessVerificationInput,
  type ReadinessWindow,
  type ServerInstant,
} from "../../../../lib/readiness/evaluateReadiness";

const { verifierSpy, actualVerifier } = vi.hoisted(() => ({
  verifierSpy: vi.fn<
    (
      input: ReadinessVerificationInput,
      now: ServerInstant,
      window: ReadinessWindow,
    ) => unknown
  >(),
  actualVerifier: {
    current: null as
      | (typeof import("../../../../lib/readiness/evaluateReadiness"))["evaluateReadiness"]
      | null,
  },
}));

// Fakes the confirmed C2 verifier seam; every other export of the module
// (constants, types) stays the real one.
vi.mock("../../../../lib/readiness/evaluateReadiness", async (importOriginal) => {
  const actual =
    await importOriginal<typeof import("../../../../lib/readiness/evaluateReadiness")>();
  actualVerifier.current = actual.evaluateReadiness;
  return {
    ...actual,
    evaluateReadiness: (
      input: ReadinessVerificationInput,
      now: ServerInstant,
      window: ReadinessWindow,
    ): unknown => verifierSpy(input, now, window),
  };
});

const CHECK_URL = "https://rehearsal.test/api/readiness/check";

/** Fixed server instant at a minute boundary: the fixed window starts here. */
const NOW_MS = Date.UTC(2026, 11, 25, 12, 0, 0, 0);
const NOW: ServerInstant = "2026-12-25T12:00:00.000Z";

/** Rate-limit constants mirrored from the route for readable assertions. */
const MAX_CHECKS_PER_WINDOW = 30;
const WINDOW_MS = 60_000;
const MAX_LIVE_KEYS = 1_000;

const TEST_PEER = "203.0.113.10";

const VALID_BODY = JSON.stringify({
  schema_version: "readiness.v1",
  durationMinutes: 5,
});

const SUPPORTED_DECISION: ReadinessVerificationDecision = {
  schema_version: "readiness.v1",
  state: "supported",
  capturePermitted: true,
  reasonCodes: ["READINESS_SUPPORTED"],
  evaluatedAt: NOW,
  validUntil: "2026-12-25T13:00:00.000Z",
  window: { durationMinutes: 5, settlementGraceMinutes: 5 },
  binding: {
    org: "org_rehearsal",
    project: "project_4752",
    model: "gpt-realtime",
    transportContract: "server-owned-websocket.v1",
  },
  providerPosture: {
    summary:
      "openai_realtime/gpt-realtime/server-owned-websocket.v1 privacy_posture=supported support_decision=supported",
  },
  policyVersion: "provider-facts.v1",
};

/** The eleven allowlisted `ReadinessDecision` fields, sorted. */
const ALLOWLISTED_RESPONSE_FIELDS = [
  "binding",
  "capturePermitted",
  "decisionId",
  "evaluatedAt",
  "policyVersion",
  "providerPosture",
  "reasonCodes",
  "schema_version",
  "state",
  "validUntil",
  "window",
];

type RequestSpec = {
  readonly body?: BodyInit | null;
  readonly contentType?: string | null;
  readonly headers?: Record<string, string>;
  readonly peer?: string | null;
};

function buildRequest(spec: RequestSpec = {}): Request {
  const {
    body = VALID_BODY,
    contentType = "application/json",
    headers = {},
    peer = TEST_PEER,
  } = spec;

  const allHeaders: Record<string, string> = { ...headers };
  if (contentType !== null) {
    allHeaders["content-type"] = contentType;
  }

  const request = new Request(CHECK_URL, {
    method: "POST",
    headers: allHeaders,
    body,
  });
  if (peer !== null) {
    // The hosting runtime attaches the socket peer to the request; tests
    // inject stable keys through the same server-owned field.
    Object.defineProperty(request, "ip", { value: peer });
  }
  return request;
}

/** JSON body padded with trailing whitespace to exactly `size` bytes. */
function paddedValidBody(size: number): string {
  const baseBytes = Buffer.byteLength(VALID_BODY, "utf8");
  return VALID_BODY + " ".repeat(size - baseBytes);
}

function decision(
  overrides: Partial<ReadinessVerificationDecision> & {
    readonly extra?: Record<string, unknown>;
  } = {},
): ReadinessVerificationDecision {
  const { extra, ...rest } = overrides;
  return { ...SUPPORTED_DECISION, ...rest, ...(extra ?? {}) };
}

type RouteModule = typeof import("./route");

let route: RouteModule;

async function post(spec: RequestSpec = {}): Promise<Response> {
  return route.POST(buildRequest(spec));
}

async function readJson(
  response: Response,
): Promise<Record<string, unknown>> {
  return (await response.json()) as Record<string, unknown>;
}

function collectKeys(value: unknown, keys = new Set<string>()): Set<string> {
  if (Array.isArray(value)) {
    for (const item of value) collectKeys(item, keys);
    return keys;
  }
  if (typeof value === "object" && value !== null) {
    for (const [key, nested] of Object.entries(value)) {
      keys.add(key);
      collectKeys(nested, keys);
    }
  }
  return keys;
}

const UUID_PATTERN =
  /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/;

beforeEach(async () => {
  verifierSpy.mockReset();
  verifierSpy.mockReturnValue(SUPPORTED_DECISION);
  vi.resetModules();
  route = await import("./route");
  vi.useFakeTimers();
  vi.setSystemTime(NOW_MS);
});

afterEach(() => {
  vi.useRealTimers();
});

describe("POST /api/readiness/check — valid readiness.v1 requests", () => {
  it.each([5, 10, 15])(
    "invokes the verifier for durationMinutes %i and returns 200 with the verifier decision",
    async (durationMinutes) => {
      const response = await post({
        body: JSON.stringify({ schema_version: "readiness.v1", durationMinutes }),
      });

      expect(response.status).toBe(200);
      expect(response.headers.get("cache-control")).toBe("no-store");

      expect(verifierSpy).toHaveBeenCalledTimes(1);
      const [input, now, window] = verifierSpy.mock.calls[0];
      expect(now).toBe(NOW);
      expect(window).toEqual({
        durationMinutes,
        settlementGraceMinutes: SETTLEMENT_GRACE_MINUTES,
      });
      expect(input.providerFacts).toEqual(PROVIDER_FACT_RECORD);
      expect(input.trustedKeys).toEqual([]);
      expect(input.revocation).toEqual({ revokedAttestationIds: [] });

      const body = await readJson(response);
      expect(Object.keys(body).sort()).toEqual(ALLOWLISTED_RESPONSE_FIELDS);
      expect(body).toMatchObject({
        schema_version: "readiness.v1",
        state: "supported",
        capturePermitted: true,
        reasonCodes: ["READINESS_SUPPORTED"],
        evaluatedAt: SUPPORTED_DECISION.evaluatedAt,
        validUntil: SUPPORTED_DECISION.validUntil,
        window: { durationMinutes: 5, settlementGraceMinutes: 5 },
        binding: SUPPORTED_DECISION.binding,
        providerPosture: SUPPORTED_DECISION.providerPosture,
        policyVersion: SUPPORTED_DECISION.policyVersion,
      });
      expect(body.decisionId).toMatch(UUID_PATTERN);
    },
  );

  it("accepts an application/json content type carrying parameters", async () => {
    const response = await post({ contentType: "application/json; charset=utf-8" });
    expect(response.status).toBe(200);
    expect(verifierSpy).toHaveBeenCalledTimes(1);
  });

  it("accepts a body of exactly 32,768 bytes", async () => {
    const response = await post({ body: paddedValidBody(32_768) });
    expect(response.status).toBe(200);
    expect(verifierSpy).toHaveBeenCalledTimes(1);
  });

  it("returns supported readiness with the verifier-supplied capturePermitted and reason codes", async () => {
    verifierSpy.mockReturnValue(SUPPORTED_DECISION);
    const response = await post();
    const body = await readJson(response);

    expect(response.status).toBe(200);
    expect(body.state).toBe("supported");
    expect(body.capturePermitted).toBe(true);
    expect(body.reasonCodes).toEqual(["READINESS_SUPPORTED"]);
  });

  it("returns blocked readiness as 200 with verifier reason codes, never as an error response", async () => {
    const blockedReasons: ReadinessReason[] = ["SIG_INVALID", "REVOKED"];
    verifierSpy.mockReturnValue(
      decision({
        state: "blocked",
        capturePermitted: false,
        reasonCodes: blockedReasons,
      }),
    );

    const response = await post();
    const body = await readJson(response);

    expect(response.status).toBe(200);
    expect(body).not.toHaveProperty("error");
    expect(body.state).toBe("blocked");
    expect(body.capturePermitted).toBe(false);
    expect(body.reasonCodes).toEqual(blockedReasons);
  });

  it("copies capturePermitted verbatim from an inconsistent verifier fixture", async () => {
    verifierSpy.mockReturnValue(
      decision({ state: "supported", capturePermitted: false }),
    );

    const response = await post();
    const body = await readJson(response);

    expect(response.status).toBe(200);
    expect(body.state).toBe("supported");
    expect(body.capturePermitted).toBe(false);
  });

  it("returns a distinct opaque decisionId for every response", async () => {
    const first = await readJson(await post());
    const second = await readJson(await post({ peer: "203.0.113.11" }));

    expect(first.decisionId).toMatch(UUID_PATTERN);
    expect(second.decisionId).toMatch(UUID_PATTERN);
    expect(first.decisionId).not.toBe(second.decisionId);
    expect(verifierSpy).toHaveBeenCalledTimes(2);
  });
});

describe("POST /api/readiness/check — malformed input", () => {
  const malformedCases: Array<{ label: string; spec: RequestSpec }> = [
    { label: "invalid JSON", spec: { body: "{not json" } },
    { label: "empty body", spec: { body: "" } },
    { label: "JSON null", spec: { body: "null" } },
    { label: "JSON array of scalars", spec: { body: "[5]" } },
    {
      label: "JSON array of valid requests",
      spec: {
        body: JSON.stringify([
          { schema_version: "readiness.v1", durationMinutes: 5 },
        ]),
      },
    },
    { label: "JSON string scalar", spec: { body: '"readiness.v1"' } },
    { label: "JSON number scalar", spec: { body: "5" } },
    { label: "JSON boolean scalar", spec: { body: "true" } },
    {
      label: "missing durationMinutes",
      spec: { body: JSON.stringify({ schema_version: "readiness.v1" }) },
    },
    {
      label: "missing schema_version",
      spec: { body: JSON.stringify({ durationMinutes: 5 }) },
    },
    {
      label: "unknown field",
      spec: {
        body: JSON.stringify({
          schema_version: "readiness.v1",
          durationMinutes: 5,
          extra: true,
        }),
      },
    },
    {
      label: "wrong schema_version",
      spec: {
        body: JSON.stringify({
          schema_version: "readiness.v2",
          durationMinutes: 5,
        }),
      },
    },
    {
      label: "null schema_version",
      spec: {
        body: JSON.stringify({ schema_version: null, durationMinutes: 5 }),
      },
    },
    {
      label: "unsupported duration 7",
      spec: {
        body: JSON.stringify({
          schema_version: "readiness.v1",
          durationMinutes: 7,
        }),
      },
    },
    {
      label: "unsupported duration 0",
      spec: {
        body: JSON.stringify({
          schema_version: "readiness.v1",
          durationMinutes: 0,
        }),
      },
    },
    {
      label: "unsupported duration 20",
      spec: {
        body: JSON.stringify({
          schema_version: "readiness.v1",
          durationMinutes: 20,
        }),
      },
    },
    {
      label: "negative duration",
      spec: {
        body: JSON.stringify({
          schema_version: "readiness.v1",
          durationMinutes: -5,
        }),
      },
    },
    {
      label: "non-integer duration",
      spec: {
        body: JSON.stringify({
          schema_version: "readiness.v1",
          durationMinutes: 5.5,
        }),
      },
    },
    {
      label: "string duration",
      spec: {
        body: JSON.stringify({
          schema_version: "readiness.v1",
          durationMinutes: "5",
        }),
      },
    },
    {
      label: "null duration",
      spec: {
        body: JSON.stringify({
          schema_version: "readiness.v1",
          durationMinutes: null,
        }),
      },
    },
    {
      label: "boolean duration",
      spec: {
        body: JSON.stringify({
          schema_version: "readiness.v1",
          durationMinutes: true,
        }),
      },
    },
    { label: "missing content type", spec: { contentType: null } },
    { label: "text/plain content type", spec: { contentType: "text/plain" } },
    {
      label: "form-urlencoded content type",
      spec: { contentType: "application/x-www-form-urlencoded" },
    },
    {
      label: "json-prefixed content type",
      spec: { contentType: "application/jsonx" },
    },
    {
      label: "body that is not valid UTF-8",
      spec: { body: new Uint8Array([0xff, 0xfe, 0x7b]) },
    },
    {
      label: "chunked body of 32,769 bytes",
      spec: { body: paddedValidBody(32_769) },
    },
    {
      label: "declared content-length over the 32,768-byte cap",
      spec: { body: VALID_BODY, headers: { "content-length": "32769" } },
    },
    {
      label: "non-numeric declared content-length",
      spec: { body: VALID_BODY, headers: { "content-length": "abc" } },
    },
  ];

  it.each(malformedCases)(
    "rejects $label with 400 MALFORMED_INPUT without invoking the verifier",
    async ({ spec }) => {
      const response = await post(spec);

      expect(response.status).toBe(400);
      expect(response.headers.get("cache-control")).toBe("no-store");
      expect(await response.json()).toEqual({
        error: { code: "MALFORMED_INPUT" },
      });
      expect(verifierSpy).not.toHaveBeenCalled();
    },
  );

  it("rejects an aborted body stream with 400 MALFORMED_INPUT without invoking the verifier", async () => {
    const erroredBody = new ReadableStream<Uint8Array>({
      start(controller) {
        controller.enqueue(new TextEncoder().encode(VALID_BODY));
        controller.error(new Error("client aborted the request body"));
      },
    });
    const request = new Request(CHECK_URL, {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: erroredBody,
      duplex: "half",
    } as RequestInit);
    Object.defineProperty(request, "ip", { value: TEST_PEER });

    const response = await route.POST(request);

    expect(response.status).toBe(400);
    expect(await response.json()).toEqual({
      error: { code: "MALFORMED_INPUT" },
    });
    expect(verifierSpy).not.toHaveBeenCalled();
  });
});

describe("POST /api/readiness/check — response redaction", () => {
  it("returns exactly the allowlisted ReadinessDecision fields", async () => {
    const body = await readJson(await post());
    expect(Object.keys(body).sort()).toEqual(ALLOWLISTED_RESPONSE_FIELDS);
  });

  it("drops verifier-supplied attestation, signature, authority and credential fields", async () => {
    const secrets = {
      attestationBody: { attestationId: "ATTESTATION_BODY_SECRET" },
      signature: { value: "SIGNATURE_SECRET" },
      providerAuthority: "PROVIDER_AUTHORITY_SECRET",
      apiKey: "API_KEY_SECRET",
      token: "TOKEN_SECRET",
      providerPosture: {
        summary: "redacted posture summary",
        authority: "NESTED_AUTHORITY_SECRET",
      },
    };
    verifierSpy.mockReturnValue(
      decision({ extra: secrets as Record<string, unknown> }),
    );

    const response = await post();
    const body = await readJson(response);
    const serialized = JSON.stringify(body);
    const keys = collectKeys(body);

    expect(response.status).toBe(200);
    expect(Object.keys(body).sort()).toEqual(ALLOWLISTED_RESPONSE_FIELDS);
    expect(body.providerPosture).toEqual({
      summary: "redacted posture summary",
    });
    for (const forbiddenKey of [
      "attestationBody",
      "signature",
      "providerAuthority",
      "apiKey",
      "token",
      "authority",
    ]) {
      expect(keys.has(forbiddenKey)).toBe(false);
      expect(serialized).not.toContain(forbiddenKey);
    }
    for (const secret of [
      "ATTESTATION_BODY_SECRET",
      "SIGNATURE_SECRET",
      "PROVIDER_AUTHORITY_SECRET",
      "API_KEY_SECRET",
      "TOKEN_SECRET",
      "NESTED_AUTHORITY_SECRET",
    ]) {
      expect(serialized).not.toContain(secret);
    }
  });

  it("never spreads the verifier result into the response", async () => {
    const verifierResult = decision({
      extra: { attestationBody: { attestationId: "ATTESTATION_BODY_SECRET" } },
    });
    verifierSpy.mockReturnValue(verifierResult);

    const body = await readJson(await post());

    expect(body).not.toEqual(verifierResult);
    expect(body.decisionId).toMatch(UUID_PATTERN);
    expect(Object.keys(body).sort()).toEqual(ALLOWLISTED_RESPONSE_FIELDS);
  });
});

describe("POST /api/readiness/check — verifier infrastructure failure", () => {
  it("returns 500 READINESS_VERIFIER_FAILED when the verifier throws", async () => {
    verifierSpy.mockImplementation(() => {
      throw new Error("verifier exploded");
    });

    const response = await post();
    const body = await readJson(response);

    expect(response.status).toBe(500);
    expect(response.headers.get("cache-control")).toBe("no-store");
    expect(body).toEqual({ error: { code: "READINESS_VERIFIER_FAILED" } });
    expect(JSON.stringify(body)).not.toContain("READINESS_BLOCKED");
    expect(verifierSpy).toHaveBeenCalledTimes(1);
  });

  const nonDecisionResults: Array<{ label: string; value: unknown }> = [
    { label: "null", value: null },
    { label: "undefined", value: undefined },
    { label: "a string", value: "supported" },
    { label: "a number", value: 200 },
    { label: "an array", value: [] },
    { label: "an empty object", value: {} },
    { label: "an object with only state", value: { state: "supported" } },
    {
      label: "an unknown state",
      value: { ...SUPPORTED_DECISION, state: "maybe" },
    },
    {
      label: "a non-boolean capturePermitted",
      value: { ...SUPPORTED_DECISION, capturePermitted: "true" },
    },
    {
      label: "non-string reason codes",
      value: { ...SUPPORTED_DECISION, reasonCodes: [1] },
    },
    {
      label: "a non-array reasonCodes",
      value: { ...SUPPORTED_DECISION, reasonCodes: "READINESS_SUPPORTED" },
    },
    {
      label: "a duration outside the closed window set",
      value: {
        ...SUPPORTED_DECISION,
        window: { durationMinutes: 7, settlementGraceMinutes: 5 },
      },
    },
    {
      label: "a settlement grace other than five minutes",
      value: {
        ...SUPPORTED_DECISION,
        window: { durationMinutes: 5, settlementGraceMinutes: 10 },
      },
    },
    {
      label: "a missing binding",
      value: { ...SUPPORTED_DECISION, binding: null },
    },
    {
      label: "an incomplete binding",
      value: {
        ...SUPPORTED_DECISION,
        binding: { org: "org_rehearsal", project: "project_4752" },
      },
    },
    {
      label: "a non-string provider posture summary",
      value: { ...SUPPORTED_DECISION, providerPosture: { summary: 5 } },
    },
    {
      label: "a foreign schema_version",
      value: { ...SUPPORTED_DECISION, schema_version: "readiness.v2" },
    },
  ];

  it.each(nonDecisionResults)(
    "returns 500 READINESS_VERIFIER_FAILED for a non-decision verifier result: $label",
    async ({ value }) => {
      verifierSpy.mockReturnValue(value);

      const response = await post();
      const body = await readJson(response);

      expect(response.status).toBe(500);
      expect(body).toEqual({ error: { code: "READINESS_VERIFIER_FAILED" } });
      expect(JSON.stringify(body)).not.toContain("READINESS_BLOCKED");
      expect(verifierSpy).toHaveBeenCalledTimes(1);
    },
  );

  it("fails closed to a blocked decision, not an error, when the real verifier rejects the unattested input", async () => {
    verifierSpy.mockImplementation((input, now, window) => {
      const actual = actualVerifier.current;
      if (actual === null) throw new Error("actual verifier unavailable");
      return actual(input, now, window);
    });

    const response = await post();
    const body = await readJson(response);

    expect(response.status).toBe(200);
    expect(body).not.toHaveProperty("error");
    expect(body.state).toBe("blocked");
    expect(body.capturePermitted).toBe(false);
    expect(body.reasonCodes).toContain("MALFORMED_INPUT");
    expect(verifierSpy).toHaveBeenCalledTimes(1);
  });
});

describe("POST /api/readiness/check — rate limiting (N-05)", () => {
  it("admits 30 checks per minute and rejects the 31st without invoking the verifier", async () => {
    for (let index = 0; index < MAX_CHECKS_PER_WINDOW; index += 1) {
      const allowed = await post();
      expect(allowed.status).toBe(200);
    }
    expect(verifierSpy).toHaveBeenCalledTimes(MAX_CHECKS_PER_WINDOW);

    const limited = await post();

    expect(limited.status).toBe(429);
    expect(limited.headers.get("cache-control")).toBe("no-store");
    expect(await limited.json()).toEqual({ error: { code: "RATE_LIMITED" } });
    expect(verifierSpy).toHaveBeenCalledTimes(MAX_CHECKS_PER_WINDOW);
  });

  it("answers 429 before parsing or verifying for a limited caller", async () => {
    for (let index = 0; index < MAX_CHECKS_PER_WINDOW; index += 1) {
      expect((await post()).status).toBe(200);
    }

    const limitedMalformed = await post({ body: "{not json" });

    expect(limitedMalformed.status).toBe(429);
    expect(await limitedMalformed.json()).toEqual({
      error: { code: "RATE_LIMITED" },
    });
    expect(verifierSpy).toHaveBeenCalledTimes(MAX_CHECKS_PER_WINDOW);
  });

  it("keeps the window fixed until the injected clock passes the boundary", async () => {
    for (let index = 0; index < MAX_CHECKS_PER_WINDOW; index += 1) {
      await post();
    }

    vi.setSystemTime(NOW_MS + WINDOW_MS - 1);
    expect((await post()).status).toBe(429);
    expect(verifierSpy).toHaveBeenCalledTimes(MAX_CHECKS_PER_WINDOW);

    vi.setSystemTime(NOW_MS + WINDOW_MS);
    const afterWindow = await post();

    expect(afterWindow.status).toBe(200);
    expect(verifierSpy).toHaveBeenCalledTimes(MAX_CHECKS_PER_WINDOW + 1);
  });

  it("keys the limit per server-resolved socket peer", async () => {
    for (let index = 0; index < MAX_CHECKS_PER_WINDOW; index += 1) {
      expect((await post({ peer: TEST_PEER })).status).toBe(200);
    }
    expect((await post({ peer: TEST_PEER })).status).toBe(429);
    expect((await post({ peer: "203.0.113.20" })).status).toBe(200);
    expect(verifierSpy).toHaveBeenCalledTimes(MAX_CHECKS_PER_WINDOW + 1);
  });

  it("ignores untrusted X-Forwarded-For when resolving the client key", async () => {
    for (let index = 0; index < MAX_CHECKS_PER_WINDOW; index += 1) {
      const response = await post({
        peer: TEST_PEER,
        headers: { "x-forwarded-for": `198.51.100.${index}` },
      });
      expect(response.status).toBe(200);
    }

    const spoofed = await post({
      peer: TEST_PEER,
      headers: { "x-forwarded-for": "198.51.100.200" },
    });

    expect(spoofed.status).toBe(429);
    expect(await spoofed.json()).toEqual({ error: { code: "RATE_LIMITED" } });
    expect(verifierSpy).toHaveBeenCalledTimes(MAX_CHECKS_PER_WINDOW);

    // A different peer is unaffected by the exhausted bucket.
    const otherPeer = await post({
      peer: "203.0.113.21",
      headers: { "x-forwarded-for": "198.51.100.200" },
    });
    expect(otherPeer.status).toBe(200);
  });

  it("fails closed into one shared bucket when the runtime exposes no socket peer", async () => {
    for (let index = 0; index < MAX_CHECKS_PER_WINDOW; index += 1) {
      const response = await post({
        peer: null,
        headers: { "x-forwarded-for": `192.0.2.${index}` },
      });
      expect(response.status).toBe(200);
    }

    const limited = await post({
      peer: null,
      headers: { "x-forwarded-for": "192.0.2.250" },
    });

    expect(limited.status).toBe(429);
    expect(verifierSpy).toHaveBeenCalledTimes(MAX_CHECKS_PER_WINDOW);
  });

  it("keeps process-local state: a fresh module instance starts with an empty limiter", async () => {
    for (let index = 0; index < MAX_CHECKS_PER_WINDOW; index += 1) {
      await post();
    }
    expect((await post()).status).toBe(429);

    vi.resetModules();
    route = await import("./route");

    expect((await post()).status).toBe(200);
  });

  it("fails closed with RATE_LIMITED when the live-key cardinality bound is reached", async () => {
    for (let index = 0; index < MAX_LIVE_KEYS; index += 1) {
      const response = await post({ peer: `peer-${index}` });
      expect(response.status).toBe(200);
    }
    expect(verifierSpy).toHaveBeenCalledTimes(MAX_LIVE_KEYS);

    const unseenKey = await post({ peer: "peer-over-bound" });

    expect(unseenKey.status).toBe(429);
    expect(await unseenKey.json()).toEqual({ error: { code: "RATE_LIMITED" } });
    expect(verifierSpy).toHaveBeenCalledTimes(MAX_LIVE_KEYS);

    // An already-tracked key is still admitted inside its own budget.
    const trackedKey = await post({ peer: "peer-0" });
    expect(trackedKey.status).toBe(200);
    expect(verifierSpy).toHaveBeenCalledTimes(MAX_LIVE_KEYS + 1);
  });

  it("sweeps expired buckets on access so a new key is admitted in the next window", async () => {
    for (let index = 0; index < MAX_LIVE_KEYS; index += 1) {
      expect((await post({ peer: `peer-${index}` })).status).toBe(200);
    }
    expect((await post({ peer: "peer-over-bound" })).status).toBe(429);

    vi.setSystemTime(NOW_MS + WINDOW_MS);
    const afterSweep = await post({ peer: "peer-over-bound" });

    expect(afterSweep.status).toBe(200);
    expect(verifierSpy).toHaveBeenCalledTimes(MAX_LIVE_KEYS + 1);
  });
});

describe("POST /api/readiness/check — server clock seam", () => {
  it("stamps the verifier instant from the injected server clock, not from client headers", async () => {
    const response = await post({
      headers: {
        date: "Thu, 01 Jan 1970 00:00:00 GMT",
        "x-request-time": "1999-01-01T00:00:00.000Z",
      },
    });

    expect(response.status).toBe(200);
    expect(verifierSpy.mock.calls[0][1]).toBe(NOW);

    vi.setSystemTime(Date.UTC(2026, 11, 25, 12, 0, 17, 0));
    await post({ peer: "203.0.113.30" });

    expect(verifierSpy.mock.calls[1][1]).toBe("2026-12-25T12:00:17.000Z");
  });

  it("reports the verifier state and capturePermitted for the requested duration window", async () => {
    const states: Array<{ state: ReadinessState; capturePermitted: boolean }> = [
      { state: "supported", capturePermitted: true },
      { state: "blocked", capturePermitted: false },
    ];
    for (const [index, entry] of states.entries()) {
      verifierSpy.mockReturnValue(
        decision({
          state: entry.state,
          capturePermitted: entry.capturePermitted,
          reasonCodes: [entry.capturePermitted ? "READINESS_SUPPORTED" : "EXPIRY_INSUFFICIENT"],
        }),
      );
      const response = await post({
        peer: `203.0.113.${40 + index}`,
        body: JSON.stringify({
          schema_version: "readiness.v1",
          durationMinutes: 15,
        }),
      });
      const body = await readJson(response);

      expect(response.status).toBe(200);
      expect(body.state).toBe(entry.state);
      expect(body.capturePermitted).toBe(entry.capturePermitted);
    }

    expect(verifierSpy.mock.calls[0][2]).toEqual({
      durationMinutes: 15,
      settlementGraceMinutes: SETTLEMENT_GRACE_MINUTES,
    });
  });
});
