/**
 * MAMBO-4752-16-F2 — probe orchestration, fail-closed guard, and schema
 * validation suite.
 *
 * All assertions exercise the production public seams:
 *
 * - `runDryRunProbe` / `runDryRunCli` drive the shared orchestration over the
 *   mocked provider and browser-capture boundaries and prove no credential or
 *   hardware is touched;
 * - `runNonDryRunProbe` / `runNonDryRunCli` prove the guard fails closed before
 *   any boundary call on every missing-configuration path and that the
 *   configured production path reuses the same orchestration;
 * - `validateLiveOutcomeDocument` is the exact validator the positive and
 *   negative CLI commands call, exercised over the committed pending example
 *   and the required invalid-document categories.
 */

import { mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { afterEach, describe, expect, it, vi } from "vitest";

import {
  PROVIDER_FACT_RECORD,
  type ProviderFactRecord,
} from "../../lib/provider-facts";
import {
  createProviderTransport,
  PROVIDER_CREDENTIAL_ENV_VAR,
  type ProviderEnvironment,
  type ProviderSocketFactory,
  type ProviderTransport,
  type ProviderUsageSink,
  type ProviderUsageSinkResult,
} from "../../lib/provider/transport";
import {
  createDryRunBoundaries,
  DELIBERATELY_INVALID_LIVE_OUTCOME_DOCUMENT,
  runDryRunCli,
  runDryRunProbe,
  validateLiveOutcomeDocument,
} from "./dry-run";
import {
  assertNonDryRunConfigured,
  isNonDryRunGuardError,
  PROBE_OPERATOR_INTENT_ENV_VAR,
  PROBE_OPERATOR_INTENT_VALUE,
  runNonDryRunCli,
  runNonDryRunProbe,
} from "./non-dry-run";
import {
  PROBE_CLOCK_ISO,
  PROBE_SESSION_ID,
  runProbeOrchestration,
  type ProbeBoundaries,
} from "./orchestration";

const EXAMPLE_PATH = fileURLToPath(
  new URL("../../docs/live-outcome.pending.example.json", import.meta.url),
);
const TEMPLATE_PATH = fileURLToPath(
  new URL("../../docs/live-outcome.pending.template.json", import.meta.url),
);

const PLACEHOLDER = "test-placeholder";

function validIntentEnv(
  overrides: Record<string, string | undefined> = {},
): ProviderEnvironment {
  return {
    [PROBE_OPERATOR_INTENT_ENV_VAR]: PROBE_OPERATOR_INTENT_VALUE,
    [PROVIDER_CREDENTIAL_ENV_VAR]: PLACEHOLDER,
    ...overrides,
  };
}

afterEach(() => {
  vi.unstubAllEnvs();
});

describe("dry-run probe", () => {
  it("runs the shared orchestration over mocked provider and browser boundaries", async () => {
    const boundaries = createDryRunBoundaries();
    const result = await runDryRunProbe(boundaries);

    expect(result.probe).toBe("dry_run");
    expect(result.sessionId).toBe(PROBE_SESSION_ID);
    expect(result.providerMode).toBe("test");
    expect(result.providerStarted).toBe(true);
    expect(result.providerStopped).toBe(true);
    expect(result.envelopesSent).toBe(1);
    expect(result.captureSources).toEqual(["microphone", "camera", "screen"]);
    expect(result.captureStates).toEqual({
      microphone: "active",
      camera: "active",
      screen: "active",
    });
    expect(result.captureStopped).toBe(true);

    expect(boundaries.counters.socketFactoryCalls).toBe(1);
    expect(boundaries.counters.socketRequestsWithCredential).toBe(0);
    expect(boundaries.counters.socketSendCalls).toBe(1);
    expect(boundaries.counters.socketCloseCalls).toBe(1);
    expect(boundaries.counters.userMediaCalls).toBe(2);
    expect(boundaries.counters.displayMediaCalls).toBe(1);
    expect(boundaries.counters.trackStopCalls).toBe(3);
    expect(boundaries.counters.pageHideListenersAttached).toBeGreaterThanOrEqual(
      1,
    );
  });

  it("uses mocked boundaries by default and needs no credential in the environment", async () => {
    vi.stubEnv(PROVIDER_CREDENTIAL_ENV_VAR, "");

    const result = await runDryRunProbe();

    expect(result.probe).toBe("dry_run");
    expect(result.providerMode).toBe("test");
    expect(result.sessionId).toBe(PROBE_SESSION_ID);
    expect(result.captureStopped).toBe(true);
  });

  it("CLI exits 0 and emits only a non-secret placeholder summary", async () => {
    const boundaries = createDryRunBoundaries();
    const stdout: string[] = [];
    const stderr: string[] = [];

    const code = await runDryRunCli([], {
      boundaries,
      writeStdout: (text) => stdout.push(text),
      writeStderr: (text) => stderr.push(text),
    });

    expect(code).toBe(0);
    expect(stderr).toEqual([]);
    const text = stdout.join("");
    const parsed = JSON.parse(text) as Record<string, unknown>;
    expect(parsed.command).toBe("dry-run");
    expect(parsed.probe).toBe("dry_run");
    expect(parsed.sessionId).toBe(PROBE_SESSION_ID);
    expect(parsed.providerMode).toBe("test");
    expect(parsed.envelopesSent).toBe(1);
    expect(parsed.captureStopped).toBe(true);
    expect(boundaries.counters.socketSendCalls).toBe(1);
    expect(boundaries.counters.userMediaCalls).toBe(2);
    expect(boundaries.counters.displayMediaCalls).toBe(1);
    expect(text).not.toContain("OPENAI_API_KEY");
    expect(text).not.toContain("payload");
    expect(text).not.toContain("data:");
  });

  it("CLI exits non-zero for unknown commands", async () => {
    const stdout: string[] = [];
    const stderr: string[] = [];

    const code = await runDryRunCli(["--unknown"], {
      writeStdout: (text) => stdout.push(text),
      writeStderr: (text) => stderr.push(text),
    });

    expect(code).toBe(1);
    expect(stdout).toEqual([]);
    expect(JSON.parse(stderr.join(""))).toMatchObject({
      error: "UNKNOWN_COMMAND",
    });
  });
});

describe("shared probe orchestration", () => {
  it("stops the provider and skips capture when provider send fails", async () => {
    let startCalls = 0;
    let stopCalls = 0;
    const provider: ProviderTransport = {
      mode: "test",
      start: async () => {
        startCalls += 1;
      },
      send: async () => {
        throw new Error("synthetic send failure");
      },
      stop: async () => {
        stopCalls += 1;
      },
      onUsageEvent: () => () => undefined,
    };
    const mockedCapture = createDryRunBoundaries();

    await expect(
      runProbeOrchestration({
        provider,
        capture: mockedCapture.capture,
      }),
    ).rejects.toThrow("synthetic send failure");

    expect(startCalls).toBe(1);
    expect(stopCalls).toBe(1);
    expect(mockedCapture.counters.pageHideListenersAttached).toBe(0);
    expect(mockedCapture.counters.userMediaCalls).toBe(0);
    expect(mockedCapture.counters.displayMediaCalls).toBe(0);
  });
});

describe("non-dry-run fail-closed guard", () => {
  it("rejects absent operator intent with a typed error and zero boundary calls", async () => {
    const boundaries = createDryRunBoundaries();
    const createBoundaries = vi.fn(() => boundaries);

    await expect(
      runNonDryRunProbe({
        env: { [PROVIDER_CREDENTIAL_ENV_VAR]: PLACEHOLDER },
        createBoundaries,
      }),
    ).rejects.toMatchObject({
      name: "NonDryRunGuardError",
      code: "OPERATOR_INTENT_REQUIRED",
    });

    expect(createBoundaries).not.toHaveBeenCalled();
    expect(boundaries.counters.socketFactoryCalls).toBe(0);
    expect(boundaries.counters.socketSendCalls).toBe(0);
    expect(boundaries.counters.socketCloseCalls).toBe(0);
    expect(boundaries.counters.userMediaCalls).toBe(0);
    expect(boundaries.counters.displayMediaCalls).toBe(0);
    expect(boundaries.counters.trackStopCalls).toBe(0);
    expect(boundaries.counters.pageHideListenersAttached).toBe(0);
  });

  it("rejects a non-matching operator intent value with zero boundary calls", async () => {
    const boundaries = createDryRunBoundaries();
    const createBoundaries = vi.fn(() => boundaries);

    await expect(
      runNonDryRunProbe({
        env: validIntentEnv({
          [PROBE_OPERATOR_INTENT_ENV_VAR]: "not-confirmed",
        }),
        createBoundaries,
      }),
    ).rejects.toMatchObject({
      name: "NonDryRunGuardError",
      code: "OPERATOR_INTENT_REQUIRED",
    });

    expect(createBoundaries).not.toHaveBeenCalled();
    expect(boundaries.counters.socketFactoryCalls).toBe(0);
    expect(boundaries.counters.userMediaCalls).toBe(0);
  });

  it("rejects a missing or blank provider credential with zero boundary calls", async () => {
    for (const credential of [undefined, "", "   "]) {
      const boundaries = createDryRunBoundaries();
      const createBoundaries = vi.fn(() => boundaries);
      const env: ProviderEnvironment = {
        [PROBE_OPERATOR_INTENT_ENV_VAR]: PROBE_OPERATOR_INTENT_VALUE,
        [PROVIDER_CREDENTIAL_ENV_VAR]: credential,
      };

      await expect(
        runNonDryRunProbe({ env, createBoundaries }),
      ).rejects.toMatchObject({
        name: "NonDryRunGuardError",
        code: "PROVIDER_CREDENTIAL_UNAVAILABLE",
      });

      expect(createBoundaries).not.toHaveBeenCalled();
      expect(boundaries.counters.socketFactoryCalls).toBe(0);
      expect(boundaries.counters.userMediaCalls).toBe(0);
      expect(boundaries.counters.pageHideListenersAttached).toBe(0);
    }
  });

  it("rejects provider configuration violations from the existing validator", async () => {
    const boundaries = createDryRunBoundaries();
    const createBoundaries = vi.fn(() => boundaries);
    const invalidFacts = {
      ...PROVIDER_FACT_RECORD,
      schemaVersion: "provider-facts.v0",
    } as unknown as ProviderFactRecord;

    let caught: unknown;
    try {
      await runNonDryRunProbe({
        env: validIntentEnv(),
        providerFacts: invalidFacts,
        createBoundaries,
      });
    } catch (error) {
      caught = error;
    }

    expect(isNonDryRunGuardError(caught)).toBe(true);
    if (!isNonDryRunGuardError(caught)) throw new Error("guard error expected");
    expect(caught.code).toBe("PROVIDER_CONFIGURATION_INVALID");
    expect(caught.violations.some((v) => v.code === "invalid_schema_version")).toBe(
      true,
    );
    expect(createBoundaries).not.toHaveBeenCalled();
    expect(boundaries.counters.socketFactoryCalls).toBe(0);
    expect(boundaries.counters.userMediaCalls).toBe(0);
  });

  it("fails closed when the configuration validator cannot read the record", async () => {
    const unreadableFacts = {
      get schemaVersion(): string {
        throw new Error("unreadable configuration");
      },
    } as unknown as ProviderFactRecord;

    await expect(
      runNonDryRunProbe({
        env: validIntentEnv(),
        providerFacts: unreadableFacts,
      }),
    ).rejects.toMatchObject({
      name: "NonDryRunGuardError",
      code: "PROVIDER_CONFIGURATION_INVALID",
    });
  });

  it("rejects a registry missing required capabilities", async () => {
    const incompleteFacts = {
      ...PROVIDER_FACT_RECORD,
      capabilities: [],
    } as unknown as ProviderFactRecord;

    await expect(
      runNonDryRunProbe({
        env: validIntentEnv(),
        providerFacts: incompleteFacts,
      }),
    ).rejects.toMatchObject({
      name: "NonDryRunGuardError",
      code: "PROVIDER_CONFIGURATION_INVALID",
    });
  });

  it("checks only the injected environment, never the ambient process environment", async () => {
    vi.stubEnv(PROBE_OPERATOR_INTENT_ENV_VAR, PROBE_OPERATOR_INTENT_VALUE);
    vi.stubEnv(PROVIDER_CREDENTIAL_ENV_VAR, PLACEHOLDER);

    await expect(
      runNonDryRunProbe({ env: {}, createBoundaries: () => createDryRunBoundaries() }),
    ).rejects.toMatchObject({
      name: "NonDryRunGuardError",
      code: "OPERATOR_INTENT_REQUIRED",
    });
  });

  it("carries only the credential into the provider environment", () => {
    const configuration = assertNonDryRunConfigured({
      env: validIntentEnv({ UNRELATED_VALUE: PLACEHOLDER }),
    });

    expect(Object.keys(configuration.providerEnv)).toEqual([
      PROVIDER_CREDENTIAL_ENV_VAR,
    ]);
  });

  it("CLI exits non-zero with a typed non-secret error and zero boundary calls", async () => {
    const boundaries = createDryRunBoundaries();
    const createBoundaries = vi.fn(() => boundaries);
    const stdout: string[] = [];
    const stderr: string[] = [];

    const code = await runNonDryRunCli([], {
      env: { [PROVIDER_CREDENTIAL_ENV_VAR]: PLACEHOLDER },
      createBoundaries,
      writeStdout: (text) => stdout.push(text),
      writeStderr: (text) => stderr.push(text),
    });

    expect(code).toBe(1);
    expect(stdout).toEqual([]);
    const errorText = stderr.join("");
    expect(errorText).not.toContain(PLACEHOLDER);
    expect(JSON.parse(errorText)).toMatchObject({
      command: "non-dry-run",
      error: "NON_DRY_RUN_GUARD_FAILED",
      code: "OPERATOR_INTENT_REQUIRED",
    });
    expect(createBoundaries).not.toHaveBeenCalled();
    expect(boundaries.counters.socketFactoryCalls).toBe(0);
    expect(boundaries.counters.userMediaCalls).toBe(0);
  });

  it("runs the shared orchestration with configured production boundaries after the guard passes", async () => {
    const env = validIntentEnv();
    const configuration = assertNonDryRunConfigured({ env });
    let socketFactoryCalls = 0;
    let socketSendCalls = 0;
    let socketCloseCalls = 0;
    let credentialPresentInRequest = false;
    const socketFactory: ProviderSocketFactory = (request) => {
      socketFactoryCalls += 1;
      credentialPresentInRequest =
        typeof request.credential === "string" &&
        request.credential.length > 0;
      return {
        send: async () => {
          socketSendCalls += 1;
        },
        close: async () => {
          socketCloseCalls += 1;
        },
        addEventListener: () => undefined,
        removeEventListener: () => undefined,
      };
    };
    const usageSink: ProviderUsageSink = {
      applyUsageEvent: (): ProviderUsageSinkResult => ({ accepted: true }),
    };
    const provider = createProviderTransport({
      mode: "production",
      sessionId: PROBE_SESSION_ID,
      socketFactory,
      clock: { now: () => PROBE_CLOCK_ISO },
      usageSink,
      env: configuration.providerEnv,
    });
    const mockedCapture = createDryRunBoundaries();
    const boundaries: ProbeBoundaries = {
      provider,
      capture: mockedCapture.capture,
    };
    const createBoundaries = vi.fn(() => boundaries);

    const result = await runNonDryRunProbe({ env, createBoundaries });

    expect(createBoundaries).toHaveBeenCalledTimes(1);
    expect(result.probe).toBe("non_dry_run");
    expect(result.providerMode).toBe("production");
    expect(result.sessionId).toBe(PROBE_SESSION_ID);
    expect(result.envelopesSent).toBe(1);
    expect(result.captureStates).toEqual({
      microphone: "active",
      camera: "active",
      screen: "active",
    });
    expect(socketFactoryCalls).toBe(1);
    expect(socketSendCalls).toBe(1);
    expect(socketCloseCalls).toBe(1);
    expect(credentialPresentInRequest).toBe(true);
    expect(mockedCapture.counters.userMediaCalls).toBe(2);
    expect(mockedCapture.counters.displayMediaCalls).toBe(1);
    expect(mockedCapture.counters.trackStopCalls).toBe(3);
  });
});

describe("live-outcome schema validation", () => {
  const pendingDocument = JSON.parse(
    readFileSync(EXAMPLE_PATH, "utf8"),
  ) as Record<string, unknown>;

  it("accepts the committed pending example and template", () => {
    expect(validateLiveOutcomeDocument(pendingDocument)).toEqual({ ok: true });
    expect(
      validateLiveOutcomeDocument(
        JSON.parse(readFileSync(TEMPLATE_PATH, "utf8")) as unknown,
      ),
    ).toEqual({ ok: true });
  });

  it("accepts a valid executed record", () => {
    const executed = {
      schema_version: "live-outcome.v1",
      status: "executed",
      result: "passed",
      executed_at: "2026-01-01T00:00:00.000Z",
      evidence: [
        {
          recorded_at: "2026-01-01T00:00:00.000Z",
          path: "docs/live-outcome.pending.example.json",
          sha256: `sha256:${"a".repeat(64)}`,
        },
      ],
    };

    expect(validateLiveOutcomeDocument(executed)).toEqual({ ok: true });
  });

  it.each([
    ["a pending record claiming passed", { ...pendingDocument, result: "passed" }],
    ["a pending record claiming failed", { ...pendingDocument, result: "failed" }],
    ["a pending record with executed_at", { ...pendingDocument, executed_at: "2026-01-01T00:00:00.000Z" }],
    ["a pending record with evidence", { ...pendingDocument, evidence: [] }],
    ["a wrong-typed status", { ...pendingDocument, status: 1 }],
    ["a wrong-typed result", { ...pendingDocument, result: true }],
    ["a missing schema_version", { status: "pending", result: "not_run" }],
    ["a missing status", { schema_version: "live-outcome.v1", result: "not_run" }],
    ["a missing result", { schema_version: "live-outcome.v1", status: "pending" }],
    ["an unexpected top-level field", { ...pendingDocument, transcript: PLACEHOLDER }],
    ["an executed record missing evidence", {
      schema_version: "live-outcome.v1",
      status: "executed",
      result: "passed",
      executed_at: "2026-01-01T00:00:00.000Z",
    }],
    ["an unexpected evidence field", {
      schema_version: "live-outcome.v1",
      status: "executed",
      result: "passed",
      executed_at: "2026-01-01T00:00:00.000Z",
      evidence: [
        {
          recorded_at: "2026-01-01T00:00:00.000Z",
          path: "docs/live-outcome.pending.example.json",
          sha256: `sha256:${"a".repeat(64)}`,
          raw_media: PLACEHOLDER,
        },
      ],
    }],
  ])("rejects %s", (_name, document) => {
    const result = validateLiveOutcomeDocument(document);
    expect(result.ok).toBe(false);
    if (result.ok) throw new Error("document should have been rejected");
    expect(result.errors.length).toBeGreaterThan(0);
  });

  it("positive CLI validates the committed pending example and exits 0", async () => {
    const stdout: string[] = [];
    const stderr: string[] = [];

    const code = await runDryRunCli(["--validate-schema", EXAMPLE_PATH], {
      writeStdout: (text) => stdout.push(text),
      writeStderr: (text) => stderr.push(text),
    });

    expect(code).toBe(0);
    expect(stderr).toEqual([]);
    expect(JSON.parse(stdout.join(""))).toEqual({
      command: "validate-schema",
      valid: true,
    });
  });

  it("positive CLI exits non-zero for an invalid document and an unreadable file", async () => {
    const directory = mkdtempSync(join(tmpdir(), "mambo-probe-"));
    try {
      const invalidPath = join(directory, "invalid.json");
      writeFileSync(
        invalidPath,
        JSON.stringify(DELIBERATELY_INVALID_LIVE_OUTCOME_DOCUMENT),
        "utf8",
      );
      const stdout: string[] = [];
      const stderr: string[] = [];

      const invalidCode = await runDryRunCli(["--validate-schema", invalidPath], {
        writeStdout: (text) => stdout.push(text),
        writeStderr: (text) => stderr.push(text),
      });

      expect(invalidCode).toBe(1);
      expect(stdout).toEqual([]);
      expect(JSON.parse(stderr.join(""))).toMatchObject({
        command: "validate-schema",
        valid: false,
      });

      const missingStdout: string[] = [];
      const missingStderr: string[] = [];
      const missingCode = await runDryRunCli(
        ["--validate-schema", join(directory, "absent.json")],
        {
          writeStdout: (text) => missingStdout.push(text),
          writeStderr: (text) => missingStderr.push(text),
        },
      );
      expect(missingCode).toBe(1);
      expect(missingStdout).toEqual([]);
      expect(JSON.parse(missingStderr.join(""))).toMatchObject({
        error: "SCHEMA_DOCUMENT_UNREADABLE",
      });
    } finally {
      rmSync(directory, { recursive: true, force: true });
    }
  });

  it("negative CLI succeeds only on rejection of the deliberately invalid document", async () => {
    const stdout: string[] = [];
    const stderr: string[] = [];

    const rejectedCode = await runDryRunCli(["--validate-schema-reject"], {
      writeStdout: (text) => stdout.push(text),
      writeStderr: (text) => stderr.push(text),
    });

    expect(rejectedCode).toBe(0);
    expect(stderr).toEqual([]);
    const rejected = JSON.parse(stdout.join("")) as Record<string, unknown>;
    expect(rejected.command).toBe("validate-schema-reject");
    expect(rejected.rejected).toBe(true);
    expect(Array.isArray(rejected.errors)).toBe(true);

    const validStdout: string[] = [];
    const validStderr: string[] = [];
    const acceptedCode = await runDryRunCli(
      ["--validate-schema-reject", EXAMPLE_PATH],
      {
        writeStdout: (text) => validStdout.push(text),
        writeStderr: (text) => validStderr.push(text),
      },
    );

    expect(acceptedCode).toBe(1);
    expect(validStdout).toEqual([]);
    expect(JSON.parse(validStderr.join(""))).toMatchObject({
      command: "validate-schema-reject",
      rejected: false,
      error: "EXPECTED_REJECTION",
    });
  });
});
