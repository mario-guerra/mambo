import { spawnSync } from "node:child_process";
import {
  mkdtempSync,
  readFileSync,
  readdirSync,
  rmSync,
  writeFileSync,
} from "node:fs";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";

import { afterAll, describe, expect, it, vi } from "vitest";

import {
  EVIDENCE_FIXTURES,
  INTERVIEW_EVENT_EVIDENCE_FIXTURE,
  LIFECYCLE_EVENT_EVIDENCE_FIXTURE,
  SESSION_CREATION_RESPONSE_FIXTURE,
  STATEMENT_SUMMARY_EVIDENCE_FIXTURE,
  VISUAL_OBSERVATION_EVIDENCE_FIXTURE,
} from "../lib/contracts/fixtures";
import {
  createMockDryRunBoundaries,
  runDryRunProbe,
} from "../scripts/probes/dry-run-probe";
import type {
  DryRunBoundaries,
  DryRunProbeOutcome,
} from "../scripts/probes/dry-run-probe";
import {
  LIVE_PROBE_REQUIRED_ENV_KEYS,
  LIVE_PROVIDER_PROBE_URL,
  LiveProbeError,
  createDefaultLiveProbeBoundaries,
  isLiveProbeError,
  runLiveProbe,
  safeLiveProbeErrorMessage,
} from "../scripts/probes/live-probe";
import type { LiveProbeBoundaries } from "../scripts/probes/live-probe";
import {
  LIVE_OUTCOME_EXAMPLE_PATH,
  LIVE_OUTCOME_SCHEMA_PATH,
  runValidateLiveOutcomeCli,
  validateLiveOutcomeFile,
  validateLiveOutcomeObject,
} from "../scripts/probes/validate-live-outcome-lib";

const PRODUCT_ROOT = path.resolve(
  path.dirname(fileURLToPath(import.meta.url)),
  "..",
);
const PROBES_DIR = path.join(PRODUCT_ROOT, "scripts", "probes");
const PROBE_FIXTURES_DIR = path.join(PROBES_DIR, "fixtures");
const VALIDATION_DOCS_DIR = path.join(PRODUCT_ROOT, "docs", "validation");
const TEMPLATE_PATH = path.join(VALIDATION_DOCS_DIR, "live-outcome.template.json");

/** Low-entropy synthetic value used only to prove it is never echoed. */
const SYNTHETIC_CREDENTIAL = "test-only-value";

const LIVE_CONFIG_ENV: Readonly<Record<string, string>> = {
  REHEARSAL_PROVIDER_API_KEY: SYNTHETIC_CREDENTIAL,
  REHEARSAL_PROVIDER_ATTESTATION: JSON.stringify({ fixture: "attestation" }),
  REHEARSAL_PROVIDER_DEPLOYMENT_CONFIG: JSON.stringify({
    fixture: "deployment",
  }),
  REHEARSAL_PROVIDER_VERIFY_KEY_BASE64: SYNTHETIC_CREDENTIAL,
  REHEARSAL_LIVE_CAPTURE_CONSENT: "true",
};

const tempDirs: string[] = [];

afterAll(() => {
  for (const dir of tempDirs) {
    rmSync(dir, { recursive: true, force: true });
  }
});

function makeTempDir(): string {
  const dir = mkdtempSync(path.join(os.tmpdir(), "v5-validation-"));
  tempDirs.push(dir);
  return dir;
}

interface CliRun {
  readonly status: number | null;
  readonly stdout: string;
  readonly stderr: string;
}

/**
 * Each probe CLI invocation is a fresh Node process that boots Vite's SSR
 * loader (`scripts/probes/run-ts-module.mjs`) and compiles the probe's
 * TypeScript graph, so a single spawn costs seconds and a test that spawns
 * the CLI once per fixture costs tens of seconds. These budgets are sized
 * from measured spawn cost and keep the assertions unchanged.
 */
const CLI_TEST_TIMEOUT_MS = 60_000;
const MULTI_CLI_TEST_TIMEOUT_MS = 120_000;

function runProbeScript(
  script: string,
  args: readonly string[] = [],
  env: Readonly<Record<string, string>> = {},
): CliRun {
  const result = spawnSync(
    process.execPath,
    [path.join(PROBES_DIR, script), ...args],
    {
      cwd: PRODUCT_ROOT,
      env: {
        NODE_ENV: process.env.NODE_ENV ?? "test",
        PATH: process.env.PATH ?? "",
        HOME: process.env.HOME ?? "",
        ...env,
      },
      encoding: "utf8",
    },
  );
  if (result.error !== undefined) {
    throw result.error;
  }
  return {
    status: result.status,
    stdout: result.stdout,
    stderr: result.stderr,
  };
}

function makeSpyBoundaries(
  calls: string[],
  credentials: string[],
  endpoints: string[],
): LiveProbeBoundaries {
  return {
    network: {
      async probeProvider(endpoint, credential) {
        calls.push("network");
        endpoints.push(endpoint);
        credentials.push(credential);
        return { reachable: true };
      },
    },
    capture: {
      async probeCapture() {
        calls.push("capture");
        return { active: true };
      },
    },
  };
}

/* -------------------------------------------------------------------------- */
/* Dry-run probe                                                              */
/* -------------------------------------------------------------------------- */

describe("dry-run probe", () => {
  it("exercises evidence -> evaluation -> retention over golden fixtures deterministically", async () => {
    const first = await runDryRunProbe();
    const second = await runDryRunProbe();

    expect(second).toEqual(first);
    expect(first.probe).toBe("dry-run");
    expect(first.credentialFree).toBe(true);
    expect(first.offline).toBe(true);
    expect(first.sessionId).toBe(SESSION_CREATION_RESPONSE_FIXTURE.sessionId);
    expect(first.evidenceIds).toEqual(
      EVIDENCE_FIXTURES.map((record) => record.evidenceId),
    );
    expect(first.reportId.length).toBeGreaterThan(0);
    expect(first.reportItemCount).toBe(11);
    expect(first.reportEvidenceLinkCount).toBe(12);
    expect(first.retention).toEqual({
      atEvaluationTime: {
        expiredEvidence: 0,
        expiredReports: 0,
        expiredOperationalRecords: 0,
      },
      afterEvidenceAndReportExpiry: {
        expiredEvidence: 4,
        expiredReports: 1,
        expiredOperationalRecords: 0,
      },
      afterOperationalExpiry: {
        expiredEvidence: 0,
        expiredReports: 0,
        expiredOperationalRecords: 1,
      },
      repeatedAfterOperationalExpiry: {
        expiredEvidence: 0,
        expiredReports: 0,
        expiredOperationalRecords: 0,
      },
    });
  });

  it("routes every evidence sample through the injected mocked boundaries", async () => {
    const mock = createMockDryRunBoundaries();
    const statement = vi.fn(() => mock.provider.readStatementSummary());
    const lifecycle = vi.fn(() => mock.provider.readLifecycleEvent());
    const interview = vi.fn(() => mock.provider.readInterviewEvent());
    const visual = vi.fn(() => mock.browser.readVisualObservation());
    const boundaries: DryRunBoundaries = {
      provider: {
        readStatementSummary: statement,
        readLifecycleEvent: lifecycle,
        readInterviewEvent: interview,
      },
      browser: { readVisualObservation: visual },
    };

    const outcome = await runDryRunProbe({ boundaries });

    expect(statement).toHaveBeenCalledTimes(1);
    expect(lifecycle).toHaveBeenCalledTimes(1);
    expect(interview).toHaveBeenCalledTimes(1);
    expect(visual).toHaveBeenCalledTimes(1);
    expect(outcome.evidenceIds).toEqual(
      EVIDENCE_FIXTURES.map((record) => record.evidenceId),
    );
  });

  it("backs the mocked boundaries with the golden fixtures", async () => {
    const mock = createMockDryRunBoundaries();

    await expect(mock.provider.readStatementSummary()).resolves.toEqual({
      statementSummary: STATEMENT_SUMMARY_EVIDENCE_FIXTURE.statementSummary,
    });
    await expect(mock.provider.readLifecycleEvent()).resolves.toEqual({
      event: LIFECYCLE_EVENT_EVIDENCE_FIXTURE.event,
      sourceKind: LIFECYCLE_EVENT_EVIDENCE_FIXTURE.sourceKind,
      sourceState: LIFECYCLE_EVENT_EVIDENCE_FIXTURE.sourceState,
    });
    await expect(mock.provider.readInterviewEvent()).resolves.toEqual({
      event: INTERVIEW_EVENT_EVIDENCE_FIXTURE.event,
      sourceKind: INTERVIEW_EVENT_EVIDENCE_FIXTURE.sourceKind,
      sourceState: INTERVIEW_EVENT_EVIDENCE_FIXTURE.sourceState,
    });
    await expect(mock.browser.readVisualObservation()).resolves.toEqual({
      observation: VISUAL_OBSERVATION_EVIDENCE_FIXTURE.observation,
      sourceKind: VISUAL_OBSERVATION_EVIDENCE_FIXTURE.sourceKind,
      sourceState: VISUAL_OBSERVATION_EVIDENCE_FIXTURE.sourceState,
      transmissionProofId:
        VISUAL_OBSERVATION_EVIDENCE_FIXTURE.transmissionProofId,
    });
  });

  it("rejects unusable samples returned by a mocked boundary", async () => {
    const mock = createMockDryRunBoundaries();
    const boundaries: DryRunBoundaries = {
      provider: {
        ...mock.provider,
        readStatementSummary: async () => ({ statementSummary: "   " }),
      },
      browser: mock.browser,
    };

    await expect(runDryRunProbe({ boundaries })).rejects.toMatchObject({
      reason: "malformed",
    });
  });

  it(
    "exits 0 offline with no credentials or hardware via its CLI",
    () => {
      const run = runProbeScript("dry-run.mjs");

      expect(run.status).toBe(0);
      expect(run.stderr).toBe("");
      const outcome = JSON.parse(run.stdout) as DryRunProbeOutcome;
      expect(outcome.probe).toBe("dry-run");
      expect(outcome.credentialFree).toBe(true);
      expect(outcome.offline).toBe(true);
      expect(outcome.evidenceIds).toEqual(
        EVIDENCE_FIXTURES.map((record) => record.evidenceId),
      );
      expect(outcome.reportItemCount).toBe(11);
    },
    CLI_TEST_TIMEOUT_MS,
  );
});

/* -------------------------------------------------------------------------- */
/* Live probe                                                                 */
/* -------------------------------------------------------------------------- */

describe("live probe configuration gate", () => {
  it("fails closed before any boundary call when configuration is absent", async () => {
    const calls: string[] = [];
    const credentials: string[] = [];
    const endpoints: string[] = [];
    const boundaries = makeSpyBoundaries(calls, credentials, endpoints);

    let caught: unknown;
    try {
      await runLiveProbe({ env: {}, boundaries });
    } catch (error) {
      caught = error;
    }

    expect(isLiveProbeError(caught)).toBe(true);
    const message = safeLiveProbeErrorMessage(caught);
    expect(message).toContain("live probe failed closed");
    for (const key of LIVE_PROBE_REQUIRED_ENV_KEYS) {
      expect(message).toContain(key);
    }
    expect(calls).toEqual([]);
    expect(credentials).toEqual([]);
    expect(endpoints).toEqual([]);
  });

  it("names only offending keys and never echoes supplied values", async () => {
    const calls: string[] = [];
    const credentials: string[] = [];
    const endpoints: string[] = [];
    const boundaries = makeSpyBoundaries(calls, credentials, endpoints);
    const env = {
      REHEARSAL_PROVIDER_API_KEY: SYNTHETIC_CREDENTIAL,
      REHEARSAL_PROVIDER_ATTESTATION: "{not-json",
      REHEARSAL_PROVIDER_DEPLOYMENT_CONFIG: "[]",
      REHEARSAL_PROVIDER_VERIFY_KEY_BASE64: SYNTHETIC_CREDENTIAL,
      REHEARSAL_LIVE_CAPTURE_CONSENT: "false",
    };

    let caught: unknown;
    try {
      await runLiveProbe({ env, boundaries });
    } catch (error) {
      caught = error;
    }

    expect(caught).toBeInstanceOf(LiveProbeError);
    const message = safeLiveProbeErrorMessage(caught);
    expect(message).toContain("invalid configuration:");
    expect(message).toContain("REHEARSAL_PROVIDER_ATTESTATION");
    expect(message).toContain("REHEARSAL_PROVIDER_DEPLOYMENT_CONFIG");
    expect(message).toContain("REHEARSAL_LIVE_CAPTURE_CONSENT");
    expect(message).not.toContain(SYNTHETIC_CREDENTIAL);
    expect(message).not.toContain("{not-json");
    expect(calls).toEqual([]);
    expect(credentials).toEqual([]);
  });

  it("invokes network then capture only after configuration validates", async () => {
    const calls: string[] = [];
    const credentials: string[] = [];
    const endpoints: string[] = [];
    const boundaries = makeSpyBoundaries(calls, credentials, endpoints);

    const outcome = await runLiveProbe({
      env: LIVE_CONFIG_ENV,
      boundaries,
    });

    expect(calls).toEqual(["network", "capture"]);
    expect(endpoints).toEqual([LIVE_PROVIDER_PROBE_URL]);
    expect(credentials).toEqual([SYNTHETIC_CREDENTIAL]);
    expect(outcome).toEqual({
      probe: "live",
      configurationValidated: true,
      networkReachable: true,
      captureActive: true,
      liveSuccess: true,
    });
    expect(JSON.stringify(outcome)).not.toContain(SYNTHETIC_CREDENTIAL);
  });

  it("stops before capture when the network boundary fails closed", async () => {
    const calls: string[] = [];
    const boundaries: LiveProbeBoundaries = {
      network: {
        async probeProvider() {
          calls.push("network");
          throw new LiveProbeError(
            "live probe failed closed: provider network boundary returned HTTP 401",
          );
        },
      },
      capture: {
        async probeCapture() {
          calls.push("capture");
          return { active: true };
        },
      },
    };

    await expect(
      runLiveProbe({ env: LIVE_CONFIG_ENV, boundaries }),
    ).rejects.toBeInstanceOf(LiveProbeError);
    expect(calls).toEqual(["network"]);
  });

  it("maps unexpected boundary failures to a credential-free message", async () => {
    const boundaries: LiveProbeBoundaries = {
      network: {
        async probeProvider() {
          throw new Error(`unexpected ${SYNTHETIC_CREDENTIAL}`);
        },
      },
      capture: {
        async probeCapture() {
          return { active: true };
        },
      },
    };

    let caught: unknown;
    try {
      await runLiveProbe({ env: LIVE_CONFIG_ENV, boundaries });
    } catch (error) {
      caught = error;
    }

    const message = safeLiveProbeErrorMessage(caught);
    expect(message).toBe("live probe failed closed: unexpected error");
    expect(message).not.toContain(SYNTHETIC_CREDENTIAL);
  });

  it("exercises the default network boundary with a stubbed fetch and never echoes the credential", async () => {
    const seen: { endpoint: string; init: RequestInit | undefined }[] = [];
    const fetchStub = (async (input: string | URL | Request, init?: RequestInit) => {
      seen.push({ endpoint: String(input), init });
      return new Response("ok", { status: 200 });
    }) as typeof fetch;
    const boundaries = createDefaultLiveProbeBoundaries(fetchStub);

    const result = await boundaries.network.probeProvider(
      LIVE_PROVIDER_PROBE_URL,
      SYNTHETIC_CREDENTIAL,
    );

    expect(result).toEqual({ reachable: true });
    expect(seen).toHaveLength(1);
    expect(seen[0].endpoint).toBe(LIVE_PROVIDER_PROBE_URL);
    expect(seen[0].init).toMatchObject({
      method: "GET",
      headers: { authorization: `Bearer ${SYNTHETIC_CREDENTIAL}` },
    });
    expect(JSON.stringify(result)).not.toContain(SYNTHETIC_CREDENTIAL);

    const rejectingFetch = (async () =>
      new Response("denied", { status: 401 })) as typeof fetch;
    const rejecting = createDefaultLiveProbeBoundaries(rejectingFetch);
    let caught: unknown;
    try {
      await rejecting.network.probeProvider(
        LIVE_PROVIDER_PROBE_URL,
        SYNTHETIC_CREDENTIAL,
      );
    } catch (error) {
      caught = error;
    }
    const message = safeLiveProbeErrorMessage(caught);
    expect(message).toContain("HTTP 401");
    expect(message).not.toContain(SYNTHETIC_CREDENTIAL);

    const throwingFetch = (async () => {
      throw new Error(`transport ${SYNTHETIC_CREDENTIAL}`);
    }) as typeof fetch;
    const throwing = createDefaultLiveProbeBoundaries(throwingFetch);
    let thrown: unknown;
    try {
      await throwing.network.probeProvider(
        LIVE_PROVIDER_PROBE_URL,
        SYNTHETIC_CREDENTIAL,
      );
    } catch (error) {
      thrown = error;
    }
    const thrownMessage = safeLiveProbeErrorMessage(thrown);
    expect(thrownMessage).toContain("provider network boundary error");
    expect(thrownMessage).not.toContain(SYNTHETIC_CREDENTIAL);
  });

  it("fails the default capture boundary closed in a headless Node environment", async () => {
    const boundaries = createDefaultLiveProbeBoundaries();

    await expect(boundaries.capture.probeCapture()).rejects.toMatchObject({
      name: "LiveProbeError",
      message: expect.stringContaining(
        "browser capture boundary is unavailable in this environment",
      ),
    });
  });

  it(
    "exits non-zero via its CLI when configuration is absent",
    () => {
      const run = runProbeScript("live.mjs");

      expect(run.status).toBe(1);
      expect(run.stdout).toBe("");
      expect(run.stderr).toContain("live probe failed closed");
      for (const key of LIVE_PROBE_REQUIRED_ENV_KEYS) {
        expect(run.stderr).toContain(key);
      }
    },
    CLI_TEST_TIMEOUT_MS,
  );

  it(
    "never echoes an injected credential value on the CLI failure path",
    () => {
      const run = runProbeScript("live.mjs", [], {
        REHEARSAL_PROVIDER_API_KEY: SYNTHETIC_CREDENTIAL,
      });

      expect(run.status).toBe(1);
      expect(run.stdout).toBe("");
      expect(run.stderr).toContain("missing required configuration:");
      expect(run.stderr).toContain("REHEARSAL_PROVIDER_ATTESTATION");
      expect(run.stderr).not.toContain(SYNTHETIC_CREDENTIAL);
    },
    CLI_TEST_TIMEOUT_MS,
  );
});

/* -------------------------------------------------------------------------- */
/* Live outcome schema validation                                             */
/* -------------------------------------------------------------------------- */

function executedOutcome(
  overrides: Readonly<Record<string, unknown>> = {},
): Record<string, unknown> {
  return {
    schemaVersion: "live-outcome.v1",
    status: "executed",
    executed: true,
    liveSuccess: true,
    recordedAtServer: "2026-01-01T00:00:00.000Z",
    executedAtServer: "2026-01-01T00:10:00.000Z",
    pendingReason: null,
    environment: {
      commit: "fixture-commit",
      runtime: "operator-live-harness",
      operator: "fixture-operator",
    },
    checks: [
      {
        checkId: "provider-transport",
        category: "provider",
        status: "passed",
        detail: "Observed in the synthetic test.",
      },
    ],
    notes: ["Synthetic inline fixture; not a live claim."],
    ...overrides,
  };
}

describe("live-outcome schema", () => {
  it("ships a draft 2020-12 schema that forbids additional properties", () => {
    const schema = JSON.parse(
      readFileSync(LIVE_OUTCOME_SCHEMA_PATH, "utf8"),
    ) as {
      $schema: string;
      additionalProperties: boolean;
      properties: Record<string, unknown>;
    };

    expect(schema.$schema).toBe(
      "https://json-schema.org/draft/2020-12/schema",
    );
    expect(schema.additionalProperties).toBe(false);
    expect(schema.properties).toHaveProperty("status");
    expect(schema.properties).toHaveProperty("executed");
    expect(schema.properties).toHaveProperty("liveSuccess");
    expect(schema.properties).toHaveProperty("executedAtServer");
    expect(schema.properties).toHaveProperty("pendingReason");
  });

  it("accepts the pending example and template with zero live-success claims", () => {
    for (const documentPath of [LIVE_OUTCOME_EXAMPLE_PATH, TEMPLATE_PATH]) {
      const result = validateLiveOutcomeFile(documentPath);
      expect(result.valid, documentPath).toBe(true);
      expect(result.errors).toEqual([]);
      const document = JSON.parse(readFileSync(documentPath, "utf8")) as {
        status: string;
        executed: boolean;
        liveSuccess: boolean;
        executedAtServer: null;
        pendingReason: string;
        checks: { status: string }[];
      };
      expect(document.status).toBe("pending");
      expect(document.executed).toBe(false);
      expect(document.liveSuccess).toBe(false);
      expect(document.executedAtServer).toBeNull();
      expect(document.pendingReason.length).toBeGreaterThan(0);
      expect(document.checks.length).toBeGreaterThan(0);
      expect(document.checks.every((check) => check.status === "pending")).toBe(
        true,
      );
    }
  });

  it("accepts an inline synthetic executed outcome and pending object", () => {
    expect(validateLiveOutcomeObject(executedOutcome())).toEqual({
      valid: true,
      errors: [],
    });

    const pending = executedOutcome({
      status: "pending",
      executed: false,
      liveSuccess: false,
      executedAtServer: null,
      pendingReason: "Pending inline synthetic fixture.",
      checks: [
        {
          checkId: "provider-transport",
          category: "provider",
          status: "pending",
          detail: "Pending inline synthetic check.",
        },
      ],
    });
    expect(validateLiveOutcomeObject(pending).valid).toBe(true);
  });

  it("rejects inline outcomes that violate the pending/executed contract", () => {
    const cases: Record<string, unknown>[] = [
      executedOutcome({ liveSuccess: true, executed: true, status: "pending" }),
      executedOutcome({ executedAtServer: null }),
      executedOutcome({ unexpectedField: "not-allowed" }),
      executedOutcome({
        checks: [
          {
            checkId: "provider-transport",
            category: "provider",
            status: "failed",
            detail: "Failed check cannot back live success.",
          },
        ],
      }),
      executedOutcome({ schemaVersion: "live-outcome.v2" }),
      executedOutcome({ checks: [] }),
    ];

    for (const candidate of cases) {
      const result = validateLiveOutcomeObject(candidate);
      expect(result.valid, JSON.stringify(candidate)).toBe(false);
      expect(result.errors.length).toBeGreaterThan(0);
    }
  });

  it("rejects every committed negative fixture", () => {
    const fixtures = readdirSync(PROBE_FIXTURES_DIR)
      .filter((name) => name.endsWith(".json"))
      .sort();
    expect(fixtures.length).toBeGreaterThanOrEqual(3);

    for (const fixture of fixtures) {
      const result = validateLiveOutcomeFile(
        path.join(PROBE_FIXTURES_DIR, fixture),
      );
      expect(result.valid, fixture).toBe(false);
      expect(result.errors.length, fixture).toBeGreaterThan(0);
    }
  });

  it(
    "asserts schema validation exit codes through the CLI",
    () => {
      const positive = runProbeScript("validate-live-outcome.mjs", [
        path.relative(PRODUCT_ROOT, LIVE_OUTCOME_EXAMPLE_PATH),
      ]);
      expect(positive.status).toBe(0);
      expect(positive.stdout).toContain("valid:");

      const negativeFixtures = readdirSync(PROBE_FIXTURES_DIR)
        .filter((name) => name.endsWith(".json"))
        .sort();
      for (const fixture of negativeFixtures) {
        const run = runProbeScript("validate-live-outcome.mjs", [
          path.relative(PRODUCT_ROOT, path.join(PROBE_FIXTURES_DIR, fixture)),
        ]);
        expect(run.status, fixture).toBe(1);
        expect(run.stdout, fixture).toContain("invalid:");
      }

      const usage = runProbeScript("validate-live-outcome.mjs");
      expect(usage.status).toBe(2);
      expect(usage.stderr).toContain("usage:");

      const unreadable = runProbeScript("validate-live-outcome.mjs", [
        "does-not-exist.json",
      ]);
      expect(unreadable.status).toBe(2);

      const tempDir = makeTempDir();
      const malformedPath = path.join(tempDir, "not-json.json");
      writeFileSync(malformedPath, "{ not json", "utf8");
      const malformed = runProbeScript("validate-live-outcome.mjs", [
        malformedPath,
      ]);
      expect(malformed.status).toBe(1);
      expect(malformed.stdout).toContain("invalid:");
    },
    MULTI_CLI_TEST_TIMEOUT_MS,
  );

  it("rejects malformed JSON files through the file validator", () => {
    const tempDir = makeTempDir();
    const malformedPath = path.join(tempDir, "malformed.json");
    writeFileSync(malformedPath, "{ not json", "utf8");

    const result = validateLiveOutcomeFile(malformedPath);

    expect(result.valid).toBe(false);
    expect(result.errors[0]?.keyword).toBe("json");
  });

  it("returns usage and unreadable-file results from the CLI helper", () => {
    const usage = runValidateLiveOutcomeCli([]);
    expect(usage.exitCode).toBe(2);
    expect(usage.stderr).toContain("usage:");

    const missing = runValidateLiveOutcomeCli(["missing-file.json"]);
    expect(missing.exitCode).toBe(2);
    expect(missing.stderr).toContain("cannot read");
  });
});

/* -------------------------------------------------------------------------- */
/* Documentation                                                              */
/* -------------------------------------------------------------------------- */

describe("validation documentation", () => {
  const readme = readFileSync(
    path.join(VALIDATION_DOCS_DIR, "README.md"),
    "utf8",
  );

  it("separately records deterministic merge evidence, pending live work, and later committed outcomes", () => {
    const mergeIndex = readme.indexOf("Deterministic merge evidence");
    const pendingIndex = readme.indexOf("Pending live work");
    const laterIndex = readme.indexOf("Later committed live outcomes");

    expect(mergeIndex).toBeGreaterThanOrEqual(0);
    expect(pendingIndex).toBeGreaterThan(mergeIndex);
    expect(laterIndex).toBeGreaterThan(pendingIndex);
    expect(readme).toContain("not** live-validation success");
    expect(readme).toContain("pending-versus-executed");
  });

  it("ships the runbook and checklist and records C1 integration notes for I0", () => {
    const runbook = readFileSync(
      path.join(VALIDATION_DOCS_DIR, "runbook.md"),
      "utf8",
    );
    const checklist = readFileSync(
      path.join(VALIDATION_DOCS_DIR, "checklist.md"),
      "utf8",
    );

    expect(runbook).toContain("REHEARSAL_PROVIDER_API_KEY");
    expect(runbook).toContain("node scripts/probes/live.mjs");
    expect(runbook).toContain("validate-live-outcome");
    expect(checklist).toContain("pnpm run test");
    expect(checklist).toContain("live-outcome.pending.example.json");
    expect(readme).toContain("C1 integration notes for I0");
    expect(readme).toContain("SetupView");
  });

  it("matches the registered v5 commands in config/test-commands.v2.toml", () => {
    const registry = readFileSync(
      path.resolve(PRODUCT_ROOT, "..", "..", "config", "test-commands.v2.toml"),
      "utf8",
    );
    const blockStart = registry.indexOf('cwd = "products/video-call-evaluation-v5"');
    expect(blockStart).toBeGreaterThan(0);
    const block = registry.slice(
      registry.lastIndexOf("[[repositories", blockStart),
      blockStart + 400,
    );
    const commands = [...block.matchAll(/argv = \[([^\]]+)\]/g)].map(
      (match) =>
        match[1]
          .split(",")
          .map((part) => part.trim().replace(/^"|"$/g, ""))
          .join(" "),
    );

    expect(commands).toEqual([
      "pnpm install --frozen-lockfile --ignore-workspace",
      "pnpm run build",
      "pnpm run test",
      "pnpm run lint",
    ]);
    for (const command of commands) {
      expect(readme).toContain(command);
    }
  });
});

/* -------------------------------------------------------------------------- */
/* C1 hygiene scan                                                            */
/* -------------------------------------------------------------------------- */

const C1_OWNED_ROOTS = [
  "lib/evidence",
  "lib/evaluation",
  "lib/retention",
  "lib/observability",
  "components/setup",
  "components/interview",
  "components/states",
  "components/report",
  "scripts/probes",
] as const;

const FORBIDDEN_IMPORT_SEGMENTS = new Set([
  "session",
  "relay",
  "capability",
  "spend",
  "readiness",
  "provider-facts",
  "provider_facts",
  "app-api",
]);

const FORBIDDEN_IMPORT_PATTERN =
  /\bfrom\s+["']([^"']+)["']|\bimport\s*\(\s*["']([^"']+)["']\s*\)|\bimport\s+["']([^"']+)["']|\brequire\s*\(\s*["']([^"']+)["']\s*\)/g;

const PLACEHOLDER_SUCCESS_PATTERNS: readonly RegExp[] = [
  /\bplaceholder\b/i,
  /\bcoming soon\b/i,
  /\bnot implemented\b/i,
  /\btbd\b/i,
  /\btodo\b/i,
  /\blorem ipsum\b/i,
  /\b(?:mock|fake|simulated|stub)\s+success\b/i,
];

function isForbiddenImportSpecifier(specifier: string): boolean {
  if (!specifier.startsWith(".") && !specifier.startsWith("@/")) {
    return false;
  }
  const segments = specifier
    .replace(/^@\//, "")
    .split("/")
    .filter((segment) => segment.length > 0 && segment !== "." && segment !== "..");
  if (segments.some((segment) => FORBIDDEN_IMPORT_SEGMENTS.has(segment))) {
    return true;
  }
  for (let index = 0; index < segments.length - 1; index += 1) {
    if (segments[index] === "app" && segments[index + 1] === "api") {
      return true;
    }
  }
  return false;
}

function findForbiddenImports(source: string): string[] {
  const found: string[] = [];
  for (const match of source.matchAll(FORBIDDEN_IMPORT_PATTERN)) {
    const specifier = match[1] ?? match[2] ?? match[3] ?? match[4];
    if (specifier !== undefined && isForbiddenImportSpecifier(specifier)) {
      found.push(specifier);
    }
  }
  return found;
}

function findPlaceholderSuccessLabels(source: string): string[] {
  const found: string[] = [];
  for (const pattern of PLACEHOLDER_SUCCESS_PATTERNS) {
    const match = pattern.exec(source);
    if (match !== null) {
      found.push(match[0]);
    }
  }
  return found;
}

function listFilesRecursively(root: string): string[] {
  const files: string[] = [];
  for (const entry of readdirSync(root, { withFileTypes: true })) {
    const fullPath = path.join(root, entry.name);
    if (entry.isDirectory()) {
      files.push(...listFilesRecursively(fullPath));
    } else if (entry.isFile()) {
      files.push(fullPath);
    }
  }
  return files.sort();
}

describe("C1 hygiene", () => {
  it("detects forbidden imports and placeholder success labels in synthetic samples", () => {
    expect(
      findForbiddenImports('import { x } from "../lib/readiness";'),
    ).toEqual(["../lib/readiness"]);
    expect(
      findForbiddenImports('import { y } from "../../app/api/readiness/route";'),
    ).toEqual(["../../app/api/readiness/route"]);
    expect(
      findForbiddenImports('const relay = require("@/lib/relay/transport");'),
    ).toEqual(["@/lib/relay/transport"]);
    expect(findForbiddenImports('import "../lib/spend/ledger";')).toEqual([
      "../lib/spend/ledger",
    ]);
    expect(
      findForbiddenImports('import { z } from "../lib/session/store";'),
    ).toEqual(["../lib/session/store"]);
    expect(findForbiddenImports('import { a } from "../lib/contracts";')).toEqual(
      [],
    );
    expect(findForbiddenImports('import Ajv from "ajv/dist/2020.js";')).toEqual(
      [],
    );

    expect(
      findPlaceholderSuccessLabels('const label = "Placeholder success";'),
    ).not.toEqual([]);
    expect(findPlaceholderSuccessLabels('const message = "Coming soon";')).not.toEqual(
      [],
    );
    expect(
      findPlaceholderSuccessLabels('const message = "No success is implied.";'),
    ).toEqual([]);
  });

  it("scans every C1-owned file for forbidden imports and placeholder labels", () => {
    const allFiles = C1_OWNED_ROOTS.flatMap((root) =>
      listFilesRecursively(path.join(PRODUCT_ROOT, root)),
    );
    expect(allFiles.length).toBeGreaterThan(20);
    expect(
      allFiles.some((file) => file.endsWith("lib/evaluation/evaluator.ts")),
    ).toBe(true);
    expect(
      allFiles.some((file) => file.endsWith("components/setup/SetupView.tsx")),
    ).toBe(true);
    expect(
      allFiles.some((file) => file.endsWith("scripts/probes/dry-run-probe.ts")),
    ).toBe(true);

    const importViolations: string[] = [];
    const labelViolations: string[] = [];
    for (const file of allFiles) {
      const source = readFileSync(file, "utf8");
      const relative = path.relative(PRODUCT_ROOT, file);
      for (const specifier of findForbiddenImports(source)) {
        importViolations.push(`${relative}: ${specifier}`);
      }
      for (const label of findPlaceholderSuccessLabels(source)) {
        labelViolations.push(`${relative}: ${label}`);
      }
    }

    expect(importViolations).toEqual([]);
    expect(labelViolations).toEqual([]);
  });
});
