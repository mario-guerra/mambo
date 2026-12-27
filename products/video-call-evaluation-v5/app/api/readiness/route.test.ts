/**
 * Rehearsal v5 — POST /api/readiness route suite (MAMBO-57569-02-F2).
 *
 * Exercises the handler factory's public seam (`createReadinessPost`) with an
 * injected server clock and verifier, plus the Next.js route entry point's
 * default fail-closed wiring (`createDefaultReadinessPost` through
 * `app/api/readiness/route.ts`).
 *
 * Determinism: each test injects its own clock and verifier; the default
 * route tests stub the readiness environment and pin the system clock. No
 * live provider call, credential, or network access occurs.
 */

import { generateKeyPairSync, sign as signPayload } from "node:crypto";

import { afterEach, describe, expect, it, vi } from "vitest";

import {
  NO_STORE_CACHE_CONTROL,
  SUPPORTED_DURATION_MINUTES,
} from "../../../lib/contracts";
import type {
  Clock,
  ReadinessDecision,
  ReadinessVerifier,
} from "../../../lib/contracts";
import { MODEL_CAPABILITY_ID } from "../../../lib/provider-facts";
import { READINESS_ENV_KEYS } from "../../../lib/readiness";
import { createReadinessPost } from "./_lib/handler";
import type { ReadinessPostHandler } from "./_lib/handler";

const READINESS_URL = "https://rehearsal.test/api/readiness";
const SERVER_NOW = new Date("2026-01-01T00:00:00.000Z");
const EPOCH_ISO = "1970-01-01T00:00:00.000Z";

const SUPPORTED_DECISION: ReadinessDecision = {
  capturePermitted: true,
  reason: "supported",
  checkedAtServer: SERVER_NOW.toISOString(),
  validUntilServer: new Date(SERVER_NOW.getTime() + 900_000).toISOString(),
  operatingWindowSeconds: 900,
};

const REVOKED_DECISION: ReadinessDecision = {
  capturePermitted: false,
  reason: "revoked",
  checkedAtServer: SERVER_NOW.toISOString(),
  validUntilServer: SERVER_NOW.toISOString(),
  operatingWindowSeconds: 0,
};

const MALFORMED_DECISION: ReadinessDecision = {
  capturePermitted: false,
  reason: "malformed_input",
  checkedAtServer: SERVER_NOW.toISOString(),
  validUntilServer: SERVER_NOW.toISOString(),
  operatingWindowSeconds: 0,
};

const UNVERIFIABLE_DECISION: ReadinessDecision = {
  capturePermitted: false,
  reason: "unverifiable_configuration",
  checkedAtServer: SERVER_NOW.toISOString(),
  validUntilServer: SERVER_NOW.toISOString(),
  operatingWindowSeconds: 0,
};

type VerifyFn = ReadinessVerifier["verify"];

function postRequest(body?: string): Request {
  return new Request(READINESS_URL, {
    method: "POST",
    headers: { "content-type": "application/json" },
    body,
  });
}

function buildHandler(
  options: {
    clock?: Clock;
    verify?: VerifyFn;
  } = {},
): { handler: ReadinessPostHandler; verify: ReturnType<typeof vi.fn<VerifyFn>> } {
  const verify = vi.fn<VerifyFn>(options.verify ?? (() => SUPPORTED_DECISION));
  const handler = createReadinessPost({
    clock: options.clock ?? { nowServer: () => SERVER_NOW },
    verifier: { verify },
  });
  return { handler, verify };
}

async function readDecision(response: Response): Promise<ReadinessDecision> {
  return (await response.json()) as ReadinessDecision;
}

async function loadDefaultRoutePost(): Promise<ReadinessPostHandler> {
  vi.resetModules();
  const route = await import("./route");
  return route.POST;
}

afterEach(() => {
  vi.useRealTimers();
  vi.unstubAllEnvs();
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
  vi.resetModules();
});

describe("valid duration requests", () => {
  it("accepts each supported duration and returns the verifier decision unchanged", async () => {
    for (const durationMinutes of SUPPORTED_DURATION_MINUTES) {
      const operatingWindowSeconds = durationMinutes * 60 + 300;
      const decision: ReadinessDecision = {
        capturePermitted: true,
        reason: "supported",
        checkedAtServer: SERVER_NOW.toISOString(),
        validUntilServer: new Date(
          SERVER_NOW.getTime() + operatingWindowSeconds * 1000,
        ).toISOString(),
        operatingWindowSeconds,
      };
      const { handler, verify } = buildHandler({ verify: () => decision });

      const response = await handler(
        postRequest(JSON.stringify({ durationMinutes })),
      );

      expect(response.status).toBe(200);
      expect(response.status).toBeLessThan(500);
      expect(response.headers.get("Cache-Control")).toBe(
        NO_STORE_CACHE_CONTROL,
      );
      expect(await readDecision(response)).toEqual(decision);
      expect(verify).toHaveBeenCalledTimes(1);
      expect(verify).toHaveBeenCalledWith({
        durationMinutes,
        serverNow: SERVER_NOW,
      });
    }
  });

  it("returns a blocked verifier decision unchanged", async () => {
    const { handler, verify } = buildHandler({
      verify: () => REVOKED_DECISION,
    });

    const response = await handler(
      postRequest(JSON.stringify({ durationMinutes: 5 })),
    );

    expect(response.status).toBe(200);
    expect(response.headers.get("Cache-Control")).toBe(NO_STORE_CACHE_CONTROL);
    expect(await readDecision(response)).toEqual(REVOKED_DECISION);
    expect(verify).toHaveBeenCalledWith({
      durationMinutes: 5,
      serverNow: SERVER_NOW,
    });
  });

  it("uses the injected server clock and never a client-supplied time", async () => {
    const injectedNow = new Date("2031-06-15T12:34:56.000Z");
    const { handler, verify } = buildHandler({
      clock: { nowServer: () => injectedNow },
    });

    const response = await handler(postRequest(JSON.stringify({ durationMinutes: 15 })));

    expect(response.status).toBe(200);
    expect(verify).toHaveBeenCalledTimes(1);
    expect(verify.mock.calls[0][0].serverNow).toBe(injectedNow);
    expect(verify.mock.calls[0][0].serverNow.toISOString()).toBe(
      injectedNow.toISOString(),
    );
  });

  it("accepts a supported duration body without relying on the content-type header", async () => {
    const { handler, verify } = buildHandler();
    const request = new Request(READINESS_URL, {
      method: "POST",
      body: JSON.stringify({ durationMinutes: 10 }),
    });

    const response = await handler(request);

    expect(response.status).toBe(200);
    expect(await readDecision(response)).toEqual(SUPPORTED_DECISION);
    expect(verify).toHaveBeenCalledTimes(1);
  });
});

describe("malformed input fails closed", () => {
  const cases: Array<[string, string]> = [
    ["invalid JSON", "{not-json"],
    ["empty body", ""],
    ["whitespace-only body", "   "],
    ["JSON null", "null"],
    ["JSON array", "[10]"],
    ["JSON string", '"10"'],
    ["JSON number", "10"],
    ["JSON boolean", "true"],
    ["missing durationMinutes", "{}"],
    ["wrong-type string duration", '{"durationMinutes":"10"}'],
    ["wrong-type null duration", '{"durationMinutes":null}'],
    ["wrong-type boolean duration", '{"durationMinutes":true}'],
    ["wrong-type object duration", '{"durationMinutes":{"value":10}}'],
    ["non-integer duration", '{"durationMinutes":10.5}'],
    ["unsupported duration 0", '{"durationMinutes":0}'],
    ["unsupported duration 7", '{"durationMinutes":7}'],
    ["unsupported duration 20", '{"durationMinutes":20}'],
    ["unsupported negative duration", '{"durationMinutes":-5}'],
    [
      "extra client clock field",
      '{"durationMinutes":10,"clock":"2026-01-01T00:00:00.000Z"}',
    ],
    [
      "extra client serverNow field",
      '{"durationMinutes":10,"serverNow":"2026-01-01T00:00:00.000Z"}',
    ],
    [
      "extra client time field",
      '{"durationMinutes":10,"time":"2026-01-01T00:00:00.000Z"}',
    ],
    ["extra arbitrary field", '{"durationMinutes":10,"unexpected":true}'],
    ["duplicate duration alias", '{"durationMinutes":10,"duration":10}'],
  ];

  it.each(cases)(
    "returns malformed_input for %s",
    async (_label, body) => {
      const { handler, verify } = buildHandler();

      const response = await handler(postRequest(body));

      expect(response.status).toBe(200);
      expect(response.status).toBeLessThan(500);
      expect(response.headers.get("Cache-Control")).toBe(
        NO_STORE_CACHE_CONTROL,
      );
      expect(await readDecision(response)).toEqual(MALFORMED_DECISION);
      expect(verify).not.toHaveBeenCalled();
    },
  );

  it("returns malformed_input without throwing when the body stream cannot be read", async () => {
    const { handler, verify } = buildHandler();
    const failingRequest = {
      text: () => Promise.reject(new Error("request stream failed")),
    } as unknown as Request;

    const response = await handler(failingRequest);

    expect(response.status).toBe(200);
    expect(response.headers.get("Cache-Control")).toBe(NO_STORE_CACHE_CONTROL);
    expect(await readDecision(response)).toEqual(MALFORMED_DECISION);
    expect(verify).not.toHaveBeenCalled();
  });

  it("checks each unsupported duration boundary around the supported set", async () => {
    const { handler, verify } = buildHandler();
    for (const durationMinutes of [4, 6, 9, 11, 14, 16]) {
      const response = await handler(
        postRequest(JSON.stringify({ durationMinutes })),
      );
      expect(await readDecision(response)).toEqual(MALFORMED_DECISION);
    }
    expect(verify).not.toHaveBeenCalled();
  });
});

describe("fail-closed verifier and clock handling", () => {
  it("maps an unexpected verifier exception to unverifiable_configuration with no-store", async () => {
    const { handler, verify } = buildHandler({
      verify: () => {
        throw new Error("verifier crashed");
      },
    });

    const response = await handler(
      postRequest(JSON.stringify({ durationMinutes: 10 })),
    );

    expect(response.status).toBe(200);
    expect(response.status).toBeLessThan(500);
    expect(response.headers.get("Cache-Control")).toBe(NO_STORE_CACHE_CONTROL);
    expect(await readDecision(response)).toEqual(UNVERIFIABLE_DECISION);
    expect(verify).toHaveBeenCalledWith({
      durationMinutes: 10,
      serverNow: SERVER_NOW,
    });
  });

  it("fails closed when the injected clock throws or returns an invalid instant", async () => {
    const throwingClock: Clock = {
      nowServer: () => {
        throw new Error("clock failure");
      },
    };
    const invalidClock: Clock = { nowServer: () => new Date(Number.NaN) };
    const expected: ReadinessDecision = {
      capturePermitted: false,
      reason: "unverifiable_configuration",
      checkedAtServer: EPOCH_ISO,
      validUntilServer: EPOCH_ISO,
      operatingWindowSeconds: 0,
    };

    for (const clock of [throwingClock, invalidClock]) {
      const { handler, verify } = buildHandler({ clock });
      const response = await handler(
        postRequest(JSON.stringify({ durationMinutes: 10 })),
      );

      expect(response.status).toBe(200);
      expect(response.headers.get("Cache-Control")).toBe(
        NO_STORE_CACHE_CONTROL,
      );
      expect(await readDecision(response)).toEqual(expected);
      expect(verify).not.toHaveBeenCalled();
    }
  });
});

describe("fresh re-evaluation without caching", () => {
  it("re-reads the clock and re-invokes the verifier on every request", async () => {
    let currentNow = new Date("2026-01-01T00:00:00.000Z");
    let callCount = 0;
    const decisions: ReadinessDecision[] = [
      SUPPORTED_DECISION,
      {
        ...REVOKED_DECISION,
        checkedAtServer: "2026-01-01T00:00:05.000Z",
      },
    ];
    const { handler, verify } = buildHandler({
      clock: { nowServer: () => currentNow },
      verify: () => decisions[callCount++],
    });

    const first = await handler(
      postRequest(JSON.stringify({ durationMinutes: 10 })),
    );
    currentNow = new Date("2026-01-01T00:00:05.000Z");
    const second = await handler(
      postRequest(JSON.stringify({ durationMinutes: 10 })),
    );

    expect(verify).toHaveBeenCalledTimes(2);
    expect(verify.mock.calls[0][0].serverNow.toISOString()).toBe(
      "2026-01-01T00:00:00.000Z",
    );
    expect(verify.mock.calls[1][0].serverNow.toISOString()).toBe(
      "2026-01-01T00:00:05.000Z",
    );
    expect(await readDecision(first)).toEqual(SUPPORTED_DECISION);
    expect(await readDecision(second)).toEqual(decisions[1]);
  });

  it("does not cache even when identical requests share a server instant", async () => {
    let callCount = 0;
    const { handler, verify } = buildHandler({
      verify: () => (callCount++ === 0 ? SUPPORTED_DECISION : REVOKED_DECISION),
    });

    const first = await handler(
      postRequest(JSON.stringify({ durationMinutes: 10 })),
    );
    const second = await handler(
      postRequest(JSON.stringify({ durationMinutes: 10 })),
    );

    expect(verify).toHaveBeenCalledTimes(2);
    expect(await readDecision(first)).toEqual(SUPPORTED_DECISION);
    expect(await readDecision(second)).toEqual(REVOKED_DECISION);
  });
});

describe("no side effects", () => {
  it("emits no console output and never touches browser capture globals", async () => {
    const consoleSpies = (
      ["log", "info", "warn", "error", "debug"] as const
    ).map((method) => vi.spyOn(console, method));
    let mediaDevicesRead = false;
    const getUserMedia = vi.fn(() => {
      throw new Error("browser capture must not be invoked");
    });
    const getDisplayMedia = vi.fn(() => {
      throw new Error("browser capture must not be invoked");
    });
    vi.stubGlobal("navigator", {
      get mediaDevices() {
        mediaDevicesRead = true;
        return { getUserMedia, getDisplayMedia };
      },
    });
    vi.stubGlobal("getUserMedia", getUserMedia);
    vi.stubGlobal("getDisplayMedia", getDisplayMedia);

    const { handler } = buildHandler();
    await handler(postRequest(JSON.stringify({ durationMinutes: 10 })));
    await handler(postRequest("{not-json"));

    const failing = buildHandler({
      verify: () => {
        throw new Error("verifier crashed");
      },
    });
    await failing.handler(postRequest(JSON.stringify({ durationMinutes: 15 })));

    expect(mediaDevicesRead).toBe(false);
    expect(getUserMedia).not.toHaveBeenCalled();
    expect(getDisplayMedia).not.toHaveBeenCalled();
    for (const spy of consoleSpies) {
      expect(spy).not.toHaveBeenCalled();
    }
  });
});

describe("default POST /api/readiness route", () => {
  it("fails closed with unverifiable_configuration when no deployment configuration exists", async () => {
    vi.useFakeTimers({ toFake: ["Date"] });
    vi.setSystemTime(SERVER_NOW);
    vi.stubEnv(READINESS_ENV_KEYS.attestation, "");
    vi.stubEnv(READINESS_ENV_KEYS.deploymentConfig, "");
    vi.stubEnv(READINESS_ENV_KEYS.verifyKey, "");
    vi.stubEnv(READINESS_ENV_KEYS.revoked, "");

    const POST = await loadDefaultRoutePost();
    const response = await POST(
      postRequest(JSON.stringify({ durationMinutes: 10 })),
    );

    expect(response.status).toBe(200);
    expect(response.headers.get("Cache-Control")).toBe(NO_STORE_CACHE_CONTROL);
    expect(await readDecision(response)).toEqual(UNVERIFIABLE_DECISION);
  });

  it("returns malformed_input for a malformed body through the route entry point", async () => {
    vi.stubEnv(READINESS_ENV_KEYS.attestation, "");
    vi.stubEnv(READINESS_ENV_KEYS.deploymentConfig, "");
    vi.stubEnv(READINESS_ENV_KEYS.verifyKey, "");
    vi.stubEnv(READINESS_ENV_KEYS.revoked, "");

    const POST = await loadDefaultRoutePost();
    const response = await POST(postRequest("{not-json"));

    expect(response.status).toBe(200);
    expect(response.status).toBeLessThan(500);
    expect(response.headers.get("Cache-Control")).toBe(NO_STORE_CACHE_CONTROL);
    const decision = await readDecision(response);
    expect(decision.capturePermitted).toBe(false);
    expect(decision.reason).toBe("malformed_input");
  });

  it("verifies readiness with the production wiring when deployment configuration is present", async () => {
    vi.useFakeTimers({ toFake: ["Date"] });
    vi.setSystemTime(SERVER_NOW);
    const { publicKey, privateKey } = generateKeyPairSync("ed25519");
    const payload = "route-default-attestation-payload";
    const signature = signPayload(
      null,
      Buffer.from(payload, "utf8"),
      privateKey,
    ).toString("base64");
    const publicKeyBase64 = publicKey
      .export({ format: "der", type: "spki" })
      .toString("base64");

    vi.stubEnv(
      READINESS_ENV_KEYS.attestation,
      JSON.stringify({
        payload,
        signature,
        organizationId: "org-fixture",
        projectId: "project-fixture",
        modelId: "gpt-realtime",
        transport: "server-owned-websocket.v1",
        privacyPosture: "zero-retention/no-training",
        issuedAt: SERVER_NOW.toISOString(),
        expiresAt: "2026-01-01T01:00:00.000Z",
      }),
    );
    vi.stubEnv(
      READINESS_ENV_KEYS.deploymentConfig,
      JSON.stringify({
        organizationId: "org-fixture",
        projectId: "project-fixture",
        modelId: "gpt-realtime",
        transport: "server-owned-websocket.v1",
        privacyPosture: "zero-retention/no-training",
        requiredCapability: MODEL_CAPABILITY_ID,
      }),
    );
    vi.stubEnv(READINESS_ENV_KEYS.verifyKey, publicKeyBase64);
    vi.stubEnv(READINESS_ENV_KEYS.revoked, "false");

    const POST = await loadDefaultRoutePost();
    const response = await POST(
      postRequest(JSON.stringify({ durationMinutes: 10 })),
    );

    expect(response.status).toBe(200);
    expect(response.headers.get("Cache-Control")).toBe(NO_STORE_CACHE_CONTROL);
    expect(await readDecision(response)).toEqual({
      capturePermitted: true,
      reason: "supported",
      checkedAtServer: SERVER_NOW.toISOString(),
      validUntilServer: "2026-01-01T00:15:00.000Z",
      operatingWindowSeconds: 900,
    });
  });
});
