/**
 * MAMBO-4752-08-TESTSUITE — deterministic route-level verification suite.
 *
 * VERIFIED FACTS (read directly from the live tree before this ticket's
 * edits; every citation is `path:line` in this repository):
 *
 * Seams under test:
 * - `app/api/sessions/route.ts` `POST` :652 (`POST /api/sessions`), strict
 *   request reader `readCreateSessionRequest` :345, bounded body reader
 *   `readBoundedBodyBytes` (32_768 cap, `MAX_BODY_BYTES` :71), create
 *   limiter 6/min :74, create seam key :147, error envelope `errorResponse`
 *   :637-643.
 * - `app/api/sessions/[id]/lifecycle/route.ts` `POST` :584, strict request
 *   reader `readLifecycleMutationRequest` :358, bounded body cap :64,
 *   lifecycle limiter 30/min :67, lifecycle seam key :158, error envelope
 *   `errorResponse` :570-576.
 * - `app/api/sessions/[id]/recovery/route.ts` `POST` :57, limiter 10/min :41.
 * - `app/api/sessions/[id]/snapshot/route.ts` `GET` :55, limiter 12/min :39.
 *
 * Committed contracts (`lib/contracts/index.ts`):
 * - `CreateSessionRequest` :57-64; `CreateSessionResponse` :66-75;
 *   `LifecycleAction` :77-81; `LifecycleMutationRequest` :83-92;
 *   `LifecycleMutationResponse` :94-101; `Phase` :103-115;
 *   `SettlementState` :117-122; `LimitView` :124-132; `SourceState` :134-141;
 *   `RecoveryView` :143-155; `SessionSnapshot` :157-168; `ErrorCode`
 *   :248-277; `noopLog` :342-344. The module exports no `ErrorEnvelope` type
 *   at this tree state; the committed route envelope shape is
 *   `{ error: { code } }` (`app/api/sessions/route.ts:637-643`,
 *   `app/api/sessions/[id]/lifecycle/route.ts:570-576`,
 *   `lib/session/read-only-route.ts:109-115`) and is modelled locally below.
 *
 * Authorities consumed:
 * - `lib/readiness/evaluateReadiness.ts`: `SETTLEMENT_GRACE_MINUTES = 5` :51;
 *   `ReadinessVerificationDecision` :87; `ReadinessVerificationInput` :144;
 *   `evaluateReadiness(input, now, window)` :643.
 * - `lib/session/repository.ts`: `SessionRepository` :69;
 *   `simulateProcessLoss` :146; `createSession` :157; `getSession` :237;
 *   `transition` :263.
 * - `lib/session/lifecycle.ts`: `DEFAULT_MAX_EVALUATION_RETRIES = 2` :35;
 *   `DEFAULT_SESSION_TTL_MS` :38; `parseSessionInstantMs` :175;
 *   `LIFECYCLE_TRANSITION_TABLE` :275; `canRetryEvaluation` :367;
 *   `applyTransition` :385.
 * - `lib/session/runtime.ts`: `RECOVERY_ROUTE_TEST_SEAMS_GLOBAL_KEYS` :44;
 *   `SNAPSHOT_ROUTE_TEST_SEAMS_GLOBAL_KEYS` :54; `runtimeNowMs` :143;
 *   `runtimeNowIso` :153; `sessionRepository` :158; `capabilityChain` :163;
 *   `recoveryAuthority` :174.
 * - `lib/session/read-only-route.ts`: `readOnlyErrorResponse` :109;
 *   `createFixedWindowRateLimiter` :259; `authorizeReadOnlyRequest` :304;
 *   `isRecoveryRequestBodyAcceptable` :344; `loadReadOnlySessionView` :503.
 * - `lib/capability/chain.ts`: `CAPABILITY_TOKEN_LENGTH = 43` :65;
 *   `issueInitial` :283; `consume` :357; `supersedeHead` :380;
 *   `revokeSession` :393; `readHeadForRecovery` :406.
 * - `lib/capability/recovery.ts`: `RECOVERY_COOKIE_NAME = "recovery"` :49;
 *   `issueCookie` :290; `verifyRecoveryCookie` :380; `recover` :392;
 *   `revokeCookie` :464; `Set-Cookie` attributes :351-360.
 * - `lib/spend/authority.ts`: `SpendAuthority` :337; `deriveLimits(now)` :519.
 *
 * Registered commands (`config/test-commands.v2.toml:115-128`): pnpm
 * install --frozen-lockfile --ignore-workspace, build, test and lint for
 * `products/video-call-evaluation-v4`; `package.json:9-16` maps them.
 * `vitest.config.ts:19` previously collected `tests/**` and `lib/**` only;
 * this ticket widens collection to `app/**` (widening only, relaxing no
 * check) so this suite executes under the registered `pnpm run test`.
 *
 * `.lockedfiles:5-18` protects `contracts/schemas/*`, `contracts/tests/*`,
 * `docs/policies/*`, `docs/architecture/adr/*`,
 * `docs/architecture/reference-architecture.md`, `docs/critiques/*`,
 * `docs/tickets/phase-1/*`, `.agent/workflows/*`, `.github/workflows/*`,
 * `infra/plane-b/*`, `infra/plane-b/sudoers.d/*`, `.lockedfiles`, `.gitignore`
 * and `AGENTS.md`. Neither this suite nor `vitest.config.ts` matches any
 * protected glob.
 *
 * Determinism and honesty: C4, C5, C6 and the recovery authority run for
 * real; only C2's verifier is wrapped by a spy so permitted/blocked decisions
 * can be injected (the real committed verifier is still invoked directly for
 * F-01 and N-03). One injected server clock and deterministic key resolvers
 * drive every route through the route-local `globalThis` seams. Tests are
 * offline, credential-free, and make no network or browser calls.
 */

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { MockInstance } from "vitest";

import type {
  CreateSessionResponse,
  LifecycleAction,
  LifecycleMutationResponse,
  LimitView,
  RecoveryView,
  SessionSnapshot,
} from "../../../lib/contracts";
import { RECOVERY_COOKIE_NAME } from "../../../lib/capability/recovery";
import { PROVIDER_FACT_RECORD } from "../../../lib/provider-facts";
import {
  SETTLEMENT_GRACE_MINUTES,
  type ReadinessVerificationDecision,
  type ReadinessVerificationInput,
  type ReadinessWindow,
  type ServerInstant,
} from "../../../lib/readiness/evaluateReadiness";
import { DEFAULT_SESSION_TTL_MS } from "../../../lib/session/lifecycle";

const {
  verifierSpy,
  actualVerifier,
} = vi.hoisted(() => ({
  verifierSpy: vi.fn<
    (
      input: ReadinessVerificationInput,
      now: ServerInstant,
      window: ReadinessWindow,
    ) => unknown
  >(),
  actualVerifier: {
    current: null as
      | (typeof import("../../../lib/readiness/evaluateReadiness"))["evaluateReadiness"]
      | null,
  },
}));

// Wraps the confirmed C2 verifier seam; every other export (constants, types)
// stays real. Tests may inspect the call, inject a decision, or invoke the
// real verifier through `actualVerifier`.
vi.mock("../../../lib/readiness/evaluateReadiness", async (importOriginal) => {
  const actual =
    await importOriginal<
      typeof import("../../../lib/readiness/evaluateReadiness")
    >();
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

const CREATE_URL = "https://rehearsal.test/api/sessions";
const NOW_MS = Date.UTC(2026, 11, 25, 12, 0, 0, 0);
const NOW_ISO: ServerInstant = "2026-12-25T12:00:00.000Z";
const WINDOW_MS = 60_000;
const BODY_LIMIT_BYTES = 32_768;
const TEST_PEER = "203.0.113.10";
const TOPIC_MARKER = "practice-topic-marker";
const INTERNAL_DETAIL_MARKER = "INTERNAL_FAILURE_DETAIL_MARKER";
const UNKNOWN_CAPABILITY = "A".repeat(43);
const WRONG_CAPABILITY = "B".repeat(43);
const TOKEN_PATTERN = /^[A-Za-z0-9_-]{43}$/;
const UUID_PATTERN =
  /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/;

const CREATE_HOOK_KEY = "__MAMBO_4752_CREATE_SESSION_TEST_SEAMS__";
const LIFECYCLE_HOOK_KEY = "__MAMBO_4752_LIFECYCLE_TEST_SEAMS__";
const RECOVERY_HOOK_KEY = "__MAMBO_4752_RECOVERY_TEST_SEAMS__";
const SNAPSHOT_HOOK_KEY = "__MAMBO_4752_SNAPSHOT_TEST_SEAMS__";

const CREATE_RESPONSE_KEYS: readonly (keyof CreateSessionResponse)[] = [
  "schema_version",
  "sessionId",
  "phase",
  "bounds",
  "capability",
  "capabilityExpiresAt",
  "readiness",
  "limits",
];

const LIFECYCLE_RESPONSE_KEYS: readonly (keyof LifecycleMutationResponse)[] = [
  "schema_version",
  "phase",
  "successor",
  "limits",
  "settlementState",
  "allowedNextActions",
];

const RECOVERY_VIEW_KEYS: readonly (keyof RecoveryView)[] = [
  "schema_version",
  "phase",
  "headCapability",
  "chainEpoch",
  "bounds",
  "limits",
  "settlementState",
  "readinessState",
  "retryCount",
  "expiresAt",
  "allowedNextActions",
];

const SNAPSHOT_KEYS: readonly (keyof SessionSnapshot)[] = [
  "schema_version",
  "phase",
  "chainEpoch",
  "bounds",
  "limits",
  "settlementState",
  "readinessState",
  "retryCount",
  "expiresAt",
  "allowedNextActions",
];

const LIMIT_VIEW_KEYS: readonly (keyof LimitView)[] = [
  "elapsedSeconds",
  "durationSeconds",
  "trustedSpendDollars",
  "spendCapDollars",
  "inFlightAttributableDollars",
  "warning",
  "cutoffReached",
];

const READINESS_DECISION_KEYS = [
  "schema_version",
  "decisionId",
  "state",
  "capturePermitted",
  "reasonCodes",
  "evaluatedAt",
  "validUntil",
  "window",
  "binding",
  "providerPosture",
  "policyVersion",
];

const FORBIDDEN_RESPONSE_KEYS = [
  "attestation",
  "attestationSignature",
  "signature",
  "providerAuthority",
  "providerSecret",
  "apiKey",
  "secret",
  "credential",
  "privateKey",
  "trustedKeys",
  "cookie",
  "recoveryCookie",
  "recovery",
];

type JsonObject = Record<string, unknown>;

type CreateSeams = {
  readonly nowMs: () => number;
  resolveClientKey?: (request: Request) => unknown;
};

type SessionKeySeams = {
  readonly nowMs: () => number;
  resolveSessionKey?: (sessionId: string, request: Request) => unknown;
};

type CreateRequestSpec = {
  readonly body?: BodyInit | null;
  readonly contentType?: string | null;
  readonly headers?: Record<string, string>;
  readonly peer?: string | null;
};

type LifecycleCallSpec = {
  readonly contentType?: string | null;
  readonly headers?: Record<string, string>;
  readonly query?: string;
  readonly plainParams?: boolean;
  readonly params?: unknown;
  readonly rawBody?: BodyInit | null;
};

type ReadOnlyCallOptions = {
  readonly cookie?: string | null;
  readonly headers?: Record<string, string>;
  readonly body?: BodyInit | null;
  readonly contentType?: string | null;
  readonly query?: string;
  readonly plainParams?: boolean;
  readonly params?: unknown;
};

type SeedOptions = {
  readonly durationMinutes?: 5 | 10 | 15;
  readonly spendCapDollars?: 1 | 2 | 3 | 4 | 5;
  readonly sessionExpiresAt?: string;
  readonly chainExpiresAt?: string;
};

type SeededSession = {
  readonly sessionId: string;
  readonly capability: string;
  readonly cookieValue: string;
  readonly expiresAt: string;
};

type RuntimeModule = typeof import("../../../lib/session/runtime");
type ChainModule = typeof import("../../../lib/capability/chain");
type RepositoryModule = typeof import("../../../lib/session/repository");
type RecoveryAuthorityModule = typeof import("../../../lib/capability/recovery");
type AuthorityModule = typeof import("../../../lib/spend/authority");
type CreateRouteModule = typeof import("./route");
type LifecycleRouteModule = typeof import("./[id]/lifecycle/route");
type RecoveryRouteModule = typeof import("./[id]/recovery/route");
type SnapshotRouteModule = typeof import("./[id]/snapshot/route");
type RepositoryAction = Parameters<
  RuntimeModule["sessionRepository"]["transition"]
>[1];
type LifecycleContext = Parameters<LifecycleRouteModule["POST"]>[1];
type RecoveryContext = Parameters<RecoveryRouteModule["POST"]>[1];
type SnapshotContext = Parameters<SnapshotRouteModule["GET"]>[1];

let runtimeModule: RuntimeModule;
let chainModule: ChainModule;
let repositoryModule: RepositoryModule;
let recoveryAuthorityModule: RecoveryAuthorityModule;
let authorityModule: AuthorityModule;
let createRoute: CreateRouteModule;
let lifecycleRoute: LifecycleRouteModule;
let recoveryRoute: RecoveryRouteModule;
let snapshotRoute: SnapshotRouteModule;

let verifierDecision: (
  input: ReadinessVerificationInput,
  now: ServerInstant,
  window: ReadinessWindow,
) => unknown;
let createSessionSpy: MockInstance;
let transitionSpy: MockInstance;
let issueInitialSpy: MockInstance;
let consumeSpy: MockInstance;
let supersedeSpy: MockInstance;
let revokeSpy: MockInstance;
let readHeadSpy: MockInstance;
let issueCookieSpy: MockInstance;
let verifyCookieSpy: MockInstance;
let deriveLimitsSpy: MockInstance;

let currentNowMs = NOW_MS;
let keyCounter = 0;

let createSeams: CreateSeams;
let lifecycleSeams: SessionKeySeams;
let recoverySeams: SessionKeySeams;
let snapshotSeams: SessionKeySeams;

function supportedDecision(
  now: ServerInstant,
  window: ReadinessWindow,
  overrides: Partial<ReadinessVerificationDecision> = {},
): ReadinessVerificationDecision {
  const nowMs = Date.parse(now);
  return {
    schema_version: "readiness.v1",
    state: "supported",
    capturePermitted: true,
    reasonCodes: ["READINESS_SUPPORTED"],
    evaluatedAt: now,
    validUntil: new Date(nowMs + 60 * 60 * 1000).toISOString(),
    window: {
      durationMinutes: window.durationMinutes,
      settlementGraceMinutes: window.settlementGraceMinutes,
    },
    binding: {
      org: "org_rehearsal",
      project: "project_4752",
      model: "gpt-realtime",
      transportContract: "server-owned-websocket.v1",
    },
    providerPosture: { summary: "local readiness posture" },
    policyVersion: "provider-facts.v1",
    ...overrides,
  };
}

function installSeams(): void {
  createSeams = { nowMs: () => currentNowMs };
  lifecycleSeams = { nowMs: () => currentNowMs };
  recoverySeams = { nowMs: () => currentNowMs };
  snapshotSeams = { nowMs: () => currentNowMs };
  const globals = globalThis as Record<string, unknown>;
  globals[CREATE_HOOK_KEY] = createSeams;
  globals[LIFECYCLE_HOOK_KEY] = lifecycleSeams;
  globals[RECOVERY_HOOK_KEY] = recoverySeams;
  globals[SNAPSHOT_HOOK_KEY] = snapshotSeams;
}

function setNow(nextMs: number): void {
  currentNowMs = nextMs;
}

function setCreateResolver(
  resolver: ((request: Request) => unknown) | undefined,
): void {
  if (resolver === undefined) delete createSeams.resolveClientKey;
  else createSeams.resolveClientKey = resolver;
}

function setLifecycleResolver(
  resolver:
    | ((sessionId: string, request: Request) => unknown)
    | undefined,
): void {
  if (resolver === undefined) delete lifecycleSeams.resolveSessionKey;
  else lifecycleSeams.resolveSessionKey = resolver;
}

function setRecoveryResolver(
  resolver:
    | ((sessionId: string, request: Request) => unknown)
    | undefined,
): void {
  if (resolver === undefined) delete recoverySeams.resolveSessionKey;
  else recoverySeams.resolveSessionKey = resolver;
}

function setSnapshotResolver(
  resolver:
    | ((sessionId: string, request: Request) => unknown)
    | undefined,
): void {
  if (resolver === undefined) delete snapshotSeams.resolveSessionKey;
  else snapshotSeams.resolveSessionKey = resolver;
}

function validCreateBody(overrides: Record<string, unknown> = {}): JsonObject {
  return {
    schema_version: "session.v1",
    durationMinutes: 10,
    spendCapDollars: 3,
    presetId: "behavioral",
    topic: TOPIC_MARKER,
    sourceSelection: { camera: true, screen: false },
    ...overrides,
  };
}

function omitCreateKey(key: string): string {
  const body = validCreateBody();
  delete body[key];
  return JSON.stringify(body);
}

function padToBytes(serialized: string, size: number): string {
  const baseBytes = Buffer.byteLength(serialized, "utf8");
  if (baseBytes > size) {
    throw new RangeError(`body of ${baseBytes} bytes exceeds cap ${size}`);
  }
  return serialized + " ".repeat(size - baseBytes);
}

function buildCreateRequest(spec: CreateRequestSpec = {}): Request {
  const {
    body = JSON.stringify(validCreateBody()),
    contentType = "application/json",
    headers = {},
    peer = TEST_PEER,
  } = spec;
  const allHeaders = new Headers(headers);
  if (contentType !== null) allHeaders.set("content-type", contentType);
  const request = new Request(CREATE_URL, {
    method: "POST",
    headers: allHeaders,
    body,
  });
  if (peer !== null) Object.defineProperty(request, "ip", { value: peer });
  return request;
}

function postCreate(spec: CreateRequestSpec = {}): Promise<Response> {
  return createRoute.POST(buildCreateRequest(spec));
}

function mutationBody(
  capability: string,
  action: LifecycleAction,
  overrides: Record<string, unknown> = {},
): JsonObject {
  return {
    schema_version: "session.v1",
    capability,
    action,
    ...overrides,
  };
}

function buildLifecycleRequest(
  sessionId: string,
  payload: unknown,
  spec: LifecycleCallSpec = {},
): { request: Request; context: LifecycleContext } {
  const headers = new Headers(spec.headers ?? {});
  const contentType = spec.contentType === undefined ? "application/json" : spec.contentType;
  if (contentType !== null) headers.set("content-type", contentType);
  const url =
    `https://rehearsal.test/api/sessions/${encodeURIComponent(sessionId)}/lifecycle` +
    (spec.query ?? "");
  let body: BodyInit | undefined;
  if (spec.rawBody !== undefined) {
    body = spec.rawBody ?? undefined;
  } else if (payload !== undefined) {
    body = typeof payload === "string" ? payload : JSON.stringify(payload);
  }
  const request = new Request(url, {
    method: "POST",
    headers,
    ...(body === undefined ? {} : { body }),
  });
  const context = (
    spec.params !== undefined
      ? { params: spec.params }
      : spec.plainParams
        ? { params: { id: sessionId } }
        : { params: Promise.resolve({ id: sessionId }) }
  ) as LifecycleContext;
  return { request, context };
}

function postLifecycle(
  sessionId: string,
  payload: unknown,
  spec: LifecycleCallSpec = {},
): Promise<Response> {
  const { request, context } = buildLifecycleRequest(sessionId, payload, spec);
  return lifecycleRoute.POST(request, context);
}

function cookieHeader(value: string): string {
  return `${RECOVERY_COOKIE_NAME}=${value}`;
}

function buildReadOnlyRequest(
  method: "GET" | "POST",
  endpoint: "recovery" | "snapshot",
  sessionId: string,
  options: ReadOnlyCallOptions = {},
): { request: Request; context: RecoveryContext | SnapshotContext } {
  const headers = new Headers(options.headers ?? {});
  if (options.cookie !== undefined && options.cookie !== null) {
    headers.set("cookie", options.cookie);
  }
  const contentType =
    options.contentType === undefined ? "application/json" : options.contentType;
  if (options.body !== undefined && contentType !== null) {
    headers.set("content-type", contentType);
  }
  const url =
    `https://rehearsal.test/api/sessions/${encodeURIComponent(sessionId)}/${endpoint}` +
    (options.query ?? "");
  const request = new Request(url, {
    method,
    headers,
    ...(options.body === undefined ? {} : { body: options.body }),
  });
  const context = (
    options.params !== undefined
      ? { params: options.params }
      : options.plainParams
        ? { params: { id: sessionId } }
        : { params: Promise.resolve({ id: sessionId }) }
  ) as RecoveryContext | SnapshotContext;
  return { request, context };
}

function callRecovery(
  sessionId: string,
  options: ReadOnlyCallOptions = {},
): Promise<Response> {
  const { request, context } = buildReadOnlyRequest(
    "POST",
    "recovery",
    sessionId,
    options,
  );
  return recoveryRoute.POST(request, context as RecoveryContext);
}

function callSnapshot(
  sessionId: string,
  options: ReadOnlyCallOptions = {},
): Promise<Response> {
  const { request, context } = buildReadOnlyRequest(
    "GET",
    "snapshot",
    sessionId,
    options,
  );
  return snapshotRoute.GET(request, context as SnapshotContext);
}

async function readJson(response: Response): Promise<JsonObject> {
  return (await response.json()) as JsonObject;
}

function requireString(value: unknown, label: string): string {
  if (typeof value !== "string") {
    throw new Error(`expected ${label} to be a string`);
  }
  return value;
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

function parseSetCookie(response: Response): {
  raw: string;
  name: string;
  value: string;
  attributes: string[];
} {
  const raw = response.headers.get("set-cookie");
  if (raw === null) throw new Error("expected a Set-Cookie header");
  const parts = raw.split(";").map((part) => part.trim());
  const pair = parts[0] ?? "";
  const separator = pair.indexOf("=");
  if (separator <= 0) throw new Error("malformed Set-Cookie pair");
  return {
    raw,
    name: pair.slice(0, separator),
    value: pair.slice(separator + 1),
    attributes: parts.slice(1),
  };
}

async function expectTypedError(
  response: Response,
  status: number,
  code: string,
): Promise<{ body: JsonObject; text: string }> {
  const text = await response.text();
  const body = JSON.parse(text) as JsonObject;
  expect(response.status).toBe(status);
  expect(response.headers.get("cache-control")).toBe("no-store");
  expect(response.headers.get("set-cookie")).toBeNull();
  expect(body).toEqual({ error: { code } });
  expect(collectKeys(body)).toEqual(new Set(["error", "code"]));
  return { body, text };
}

function expectedLimits(
  durationMinutes: 5 | 10 | 15,
  spendCapDollars: 1 | 2 | 3 | 4 | 5,
  elapsedSeconds = 0,
): LimitView {
  return {
    elapsedSeconds,
    durationSeconds: durationMinutes * 60,
    trustedSpendDollars: "$0",
    spendCapDollars: `$${spendCapDollars}`,
    inFlightAttributableDollars: "$0",
    warning: "none",
    cutoffReached: false,
  };
}

async function seedSession(options: SeedOptions = {}): Promise<SeededSession> {
  const created = runtimeModule.sessionRepository.createSession({
    bounds: {
      durationMinutes: options.durationMinutes ?? 10,
      spendCapDollars: options.spendCapDollars ?? 3,
    },
    ...(options.sessionExpiresAt === undefined
      ? {}
      : { expiresAt: options.sessionExpiresAt }),
  });
  if (!created.ok) throw new Error(`seed create failed: ${created.error}`);
  const issued = runtimeModule.capabilityChain.issueInitial(
    created.session.sessionId,
    {
      expiresAt: options.chainExpiresAt ?? created.session.expiresAt,
    },
  );
  if (!issued.ok) throw new Error(`seed issue failed: ${issued.error}`);
  const cookie = await runtimeModule.recoveryAuthority.issueCookie(
    created.session.sessionId,
  );
  if (!cookie.ok) throw new Error(`seed cookie failed: ${cookie.error}`);
  return {
    sessionId: created.session.sessionId,
    capability: issued.capability,
    cookieValue: cookie.value,
    expiresAt: created.session.expiresAt,
  };
}

function currentSession(sessionId: string) {
  const result = runtimeModule.sessionRepository.getSession(sessionId);
  if (!result.ok) throw new Error(`expected session, got ${result.error}`);
  return result.session;
}

function requireTransition(sessionId: string, action: RepositoryAction): void {
  const outcome = runtimeModule.sessionRepository.transition(sessionId, action);
  if (!outcome.ok) {
    throw new Error(`setup transition ${action} failed: ${outcome.error}`);
  }
}

async function readHead(sessionId: string) {
  const head = await runtimeModule.capabilityChain.readHeadForRecovery(sessionId);
  if (!head.ok) throw new Error(`expected recovery head, got ${head.error}`);
  return head;
}

beforeEach(async () => {
  vi.restoreAllMocks();
  verifierSpy.mockReset();
  currentNowMs = NOW_MS;
  keyCounter = 0;
  installSeams();
  setCreateResolver(() => `client-${++keyCounter}`);
  verifierDecision = (_input, now, window) => supportedDecision(now, window);
  verifierSpy.mockImplementation((input, now, window) =>
    verifierDecision(input, now, window),
  );

  vi.resetModules();
  runtimeModule = await import("../../../lib/session/runtime");
  chainModule = await import("../../../lib/capability/chain");
  repositoryModule = await import("../../../lib/session/repository");
  recoveryAuthorityModule = await import("../../../lib/capability/recovery");
  authorityModule = await import("../../../lib/spend/authority");
  createRoute = await import("./route");
  lifecycleRoute = await import("./[id]/lifecycle/route");
  recoveryRoute = await import("./[id]/recovery/route");
  snapshotRoute = await import("./[id]/snapshot/route");

  createSessionSpy = vi.spyOn(
    repositoryModule.SessionRepository.prototype,
    "createSession",
  );
  transitionSpy = vi.spyOn(
    repositoryModule.SessionRepository.prototype,
    "transition",
  );
  issueInitialSpy = vi.spyOn(
    chainModule.CapabilityChain.prototype,
    "issueInitial",
  );
  consumeSpy = vi.spyOn(chainModule.CapabilityChain.prototype, "consume");
  supersedeSpy = vi.spyOn(chainModule.CapabilityChain.prototype, "supersedeHead");
  revokeSpy = vi.spyOn(chainModule.CapabilityChain.prototype, "revokeSession");
  readHeadSpy = vi.spyOn(
    chainModule.CapabilityChain.prototype,
    "readHeadForRecovery",
  );
  issueCookieSpy = vi.spyOn(
    recoveryAuthorityModule.RecoveryAuthority.prototype,
    "issueCookie",
  );
  verifyCookieSpy = vi.spyOn(
    recoveryAuthorityModule.RecoveryAuthority.prototype,
    "verifyRecoveryCookie",
  );
  deriveLimitsSpy = vi.spyOn(
    authorityModule.SpendAuthority.prototype,
    "deriveLimits",
  );
});

afterEach(() => {
  const globals = globalThis as Record<string, unknown>;
  delete globals[CREATE_HOOK_KEY];
  delete globals[LIFECYCLE_HOOK_KEY];
  delete globals[RECOVERY_HOOK_KEY];
  delete globals[SNAPSHOT_HOOK_KEY];
});

describe("POST /api/sessions — creation contract", () => {
  it("returns 201 with the committed CreateSessionResponse, first capability, dollar limits and exact recovery cookie", async () => {
    const response = await postCreate();
    const body = (await readJson(response)) as unknown as CreateSessionResponse;
    const setCookie = parseSetCookie(response);

    expect(response.status).toBe(201);
    expect(response.headers.get("cache-control")).toBe("no-store");
    expect(response.headers.get("location")).toBeNull();
    expect(Object.keys(body).sort()).toEqual([...CREATE_RESPONSE_KEYS].sort());
    expect(body.schema_version).toBe("session.v1");
    expect(body.phase).toBe("admitted");
    expect(body.sessionId).toMatch(UUID_PATTERN);
    expect(body.bounds).toEqual({ durationMinutes: 10, spendCapDollars: 3 });
    expect(body.capability).toMatch(TOKEN_PATTERN);
    expect(body.capabilityExpiresAt).toBe(
      new Date(NOW_MS + DEFAULT_SESSION_TTL_MS).toISOString(),
    );

    const readiness = body.readiness as unknown as JsonObject;
    expect(Object.keys(readiness).sort()).toEqual(
      [...READINESS_DECISION_KEYS].sort(),
    );
    expect(readiness.schema_version).toBe("readiness.v1");
    expect(readiness.decisionId).toMatch(UUID_PATTERN);
    expect(readiness.state).toBe("supported");
    expect(readiness.capturePermitted).toBe(true);
    expect(readiness.reasonCodes).toEqual(["READINESS_SUPPORTED"]);
    expect(readiness.evaluatedAt).toBe(NOW_ISO);
    expect(readiness.validUntil).toBe(
      new Date(NOW_MS + 60 * 60 * 1000).toISOString(),
    );
    expect(readiness.window).toEqual({
      durationMinutes: 10,
      settlementGraceMinutes: SETTLEMENT_GRACE_MINUTES,
    });
    expect(readiness.binding).toEqual({
      org: "org_rehearsal",
      project: "project_4752",
      model: "gpt-realtime",
      transportContract: "server-owned-websocket.v1",
    });
    expect(readiness.providerPosture).toEqual({
      summary: "local readiness posture",
    });
    expect(readiness.policyVersion).toBe("provider-facts.v1");

    expect(Object.keys(body.limits as object).sort()).toEqual(
      [...LIMIT_VIEW_KEYS].sort(),
    );
    expect(body.limits).toEqual(expectedLimits(10, 3));

    expect(setCookie.name).toBe(RECOVERY_COOKIE_NAME);
    expect(setCookie.value).toMatch(TOKEN_PATTERN);
    expect(setCookie.raw).toBe(
      [
        `${RECOVERY_COOKIE_NAME}=${setCookie.value}`,
        "Secure",
        "HttpOnly",
        "SameSite=Strict",
        `Path=/api/sessions/${body.sessionId}`,
        "Max-Age=86400",
      ].join("; "),
    );
    expect(setCookie.attributes).toEqual([
      "Secure",
      "HttpOnly",
      "SameSite=Strict",
      `Path=/api/sessions/${body.sessionId}`,
      "Max-Age=86400",
    ]);

    const serialized = JSON.stringify(body);
    expect(serialized).not.toContain(TOPIC_MARKER);
    expect(serialized).not.toContain(setCookie.value);
    expect(setCookie.raw).not.toContain(body.capability);
    expect(response.url).not.toContain(body.capability);
    expect(response.url).not.toContain(setCookie.value);
    for (const [name, value] of response.headers.entries()) {
      if (name === "set-cookie") continue;
      expect(value).not.toContain(body.capability);
      expect(value).not.toContain(TOPIC_MARKER);
    }

    expect(verifierSpy).toHaveBeenCalledTimes(1);
    const [verificationInput, verifiedAt, window] = verifierSpy.mock.calls[0];
    expect(verifiedAt).toBe(NOW_ISO);
    expect(window).toEqual({
      durationMinutes: 10,
      settlementGraceMinutes: SETTLEMENT_GRACE_MINUTES,
    });
    expect(verificationInput.providerFacts).toEqual(PROVIDER_FACT_RECORD);
    expect(verificationInput.trustedKeys).toEqual([]);
    expect(verificationInput.revocation).toEqual({
      revokedAttestationIds: [],
    });

    expect(createSessionSpy).toHaveBeenCalledTimes(1);
    expect(createSessionSpy.mock.calls[0][0]).toEqual({
      bounds: { durationMinutes: 10, spendCapDollars: 3 },
    });
    expect(deriveLimitsSpy).toHaveBeenCalledTimes(1);
    expect((deriveLimitsSpy.mock.calls[0][0] as Date).getTime()).toBe(NOW_MS);
    expect(issueInitialSpy).toHaveBeenCalledTimes(1);
    expect(issueInitialSpy.mock.calls[0][0]).toBe(body.sessionId);
    expect(issueInitialSpy.mock.calls[0][1]).toEqual({
      expiresAt: new Date(NOW_MS + DEFAULT_SESSION_TTL_MS).toISOString(),
    });
    expect(issueCookieSpy).toHaveBeenCalledTimes(1);
    expect(issueCookieSpy.mock.calls[0][0]).toBe(body.sessionId);

    const record = currentSession(body.sessionId);
    expect(record.phase).toBe("admitted");
    expect(record.bounds).toEqual({ durationMinutes: 10, spendCapDollars: 3 });
    expect(record.reservationCents).toBe(300);
    expect(record.authorizationGeneration).toBe(1);
    expect(record.createdAt).toBe(NOW_ISO);
    expect(record.expiresAt).toBe(
      new Date(NOW_MS + DEFAULT_SESSION_TTL_MS).toISOString(),
    );
    const head = await readHead(body.sessionId);
    expect(head.headCapability).toBe(body.capability);
    expect(head.chainEpoch).toBe(0);
    expect(verifyCookieSpy).not.toHaveBeenCalled();
    expect(
      runtimeModule.recoveryAuthority.verifyRecoveryCookie(
        body.sessionId,
        setCookie.value,
      ),
    ).toBe(true);
  });

  it("F-04 — create enforces exact duration and spend-cap vocabularies, dollar reservation view, and terminal end revokes authority", async () => {
    for (const combo of [
      { durationMinutes: 5 as const, spendCapDollars: 1 as const },
      { durationMinutes: 10 as const, spendCapDollars: 3 as const },
      { durationMinutes: 15 as const, spendCapDollars: 5 as const },
    ]) {
      const response = await postCreate({
        body: JSON.stringify(validCreateBody(combo)),
      });
      const body = await readJson(response);
      expect(response.status).toBe(201);
      expect(body.bounds).toEqual(combo);
      expect(body.limits).toEqual(
        expectedLimits(combo.durationMinutes, combo.spendCapDollars),
      );
      const record = currentSession(
        requireString(body.sessionId, "sessionId"),
      );
      expect(record.reservationCents).toBe(combo.spendCapDollars * 100);
    }
    for (const bad of [
      { durationMinutes: 7 },
      { durationMinutes: 0 },
      { spendCapDollars: 0 },
      { spendCapDollars: 6 },
    ]) {
      const response = await postCreate({
        body: JSON.stringify(validCreateBody(bad)),
      });
      await expectTypedError(response, 400, "MALFORMED_INPUT");
    }

    const seeded = await seedSession();
    const ended = await postLifecycle(
      seeded.sessionId,
      mutationBody(seeded.capability, "end"),
    );
    expect(ended.status).toBe(200);
    expect(currentSession(seeded.sessionId)).toMatchObject({
      phase: "ending",
      relayAuthorized: false,
      captureStopped: true,
      relayStopped: true,
    });
    const snapshot = await readJson(
      await callSnapshot(seeded.sessionId, {
        cookie: cookieHeader(seeded.cookieValue),
      }),
    );
    expect(snapshot.allowedNextActions).toEqual([]);
  });

  it("F-01 — create gates authority issuance on a fresh server-verified readiness decision for the selected duration plus the 5-minute settlement grace", async () => {
    verifierDecision = (input, now, window) => {
      const actual = actualVerifier.current;
      if (actual === null) {
        throw new Error("expected the real readiness verifier");
      }
      return actual(input, now, window);
    };
    const blocked = await postCreate({
      body: JSON.stringify(validCreateBody({ durationMinutes: 5 })),
    });
    await expectTypedError(blocked, 409, "READINESS_BLOCKED");
    expect(createSessionSpy).not.toHaveBeenCalled();
    expect(issueInitialSpy).not.toHaveBeenCalled();
    expect(issueCookieSpy).not.toHaveBeenCalled();

    expect(verifierSpy).toHaveBeenCalledTimes(1);
    const [input, verifiedAt, window] = verifierSpy.mock.calls[0];
    expect(verifiedAt).toBe(NOW_ISO);
    expect(window).toEqual({
      durationMinutes: 5,
      settlementGraceMinutes: SETTLEMENT_GRACE_MINUTES,
    });
    expect(input.providerFacts).toEqual(PROVIDER_FACT_RECORD);
    expect(input.trustedKeys).toEqual([]);

    verifierDecision = (_input, now, win) => supportedDecision(now, win);
    setNow(NOW_MS + 2 * WINDOW_MS);
    const permitted = await postCreate({
      body: JSON.stringify(validCreateBody({ durationMinutes: 15 })),
    });
    expect(permitted.status).toBe(201);
    expect((await readJson(permitted)).phase).toBe("admitted");
    expect(verifierSpy.mock.calls[1][1]).toBe(
      new Date(NOW_MS + 2 * WINDOW_MS).toISOString(),
    );
    expect(verifierSpy.mock.calls[1][2]).toEqual({
      durationMinutes: 15,
      settlementGraceMinutes: SETTLEMENT_GRACE_MINUTES,
    });
  });

  it("N-02 — no session, spend, capability or recovery authority is issued before capturePermitted is true", async () => {
    verifierDecision = (_input, now, window) =>
      supportedDecision(now, window, {
        state: "blocked",
        capturePermitted: false,
        reasonCodes: ["SIG_INVALID"],
      });
    const blocked = await postCreate();
    await expectTypedError(blocked, 409, "READINESS_BLOCKED");
    expect(createSessionSpy).not.toHaveBeenCalled();
    expect(deriveLimitsSpy).not.toHaveBeenCalled();
    expect(issueInitialSpy).not.toHaveBeenCalled();
    expect(issueCookieSpy).not.toHaveBeenCalled();

    verifierDecision = (_input, now, window) => supportedDecision(now, window);
    const permitted = await postCreate();
    expect(permitted.status).toBe(201);
    expect(createSessionSpy).toHaveBeenCalledTimes(1);
    expect(deriveLimitsSpy).toHaveBeenCalledTimes(1);
    expect(issueInitialSpy).toHaveBeenCalledTimes(1);
    expect(issueCookieSpy).toHaveBeenCalledTimes(1);
  });

  const malformedCreateCases: ReadonlyArray<{
    readonly name: string;
    readonly spec: () => CreateRequestSpec;
  }> = [
    {
      name: "wrong schema_version",
      spec: () => ({
        body: JSON.stringify(validCreateBody({ schema_version: "session.v2" })),
      }),
    },
    { name: "missing topic", spec: () => ({ body: omitCreateKey("topic") }) },
    {
      name: "empty topic",
      spec: () => ({ body: JSON.stringify(validCreateBody({ topic: "   " })) }),
    },
    {
      name: "unsupported duration",
      spec: () => ({
        body: JSON.stringify(validCreateBody({ durationMinutes: 7 })),
      }),
    },
    {
      name: "unsupported spend cap",
      spec: () => ({
        body: JSON.stringify(validCreateBody({ spendCapDollars: 6 })),
      }),
    },
    {
      name: "empty preset id",
      spec: () => ({
        body: JSON.stringify(validCreateBody({ presetId: "" })),
      }),
    },
    {
      name: "missing source screen",
      spec: () => ({
        body: JSON.stringify(
          validCreateBody({ sourceSelection: { camera: true } }),
        ),
      }),
    },
    {
      name: "non-boolean source",
      spec: () => ({
        body: JSON.stringify(
          validCreateBody({
            sourceSelection: { camera: true, screen: "no" },
          }),
        ),
      }),
    },
    {
      name: "extra source key",
      spec: () => ({
        body: JSON.stringify(
          validCreateBody({
            sourceSelection: { camera: true, screen: false, mic: true },
          }),
        ),
      }),
    },
    {
      name: "unknown root key",
      spec: () => ({
        body: JSON.stringify(validCreateBody({ unexpected: true })),
      }),
    },
    { name: "invalid json", spec: () => ({ body: "{" }) },
    { name: "wrong content type", spec: () => ({ contentType: "text/plain" }) },
    { name: "missing body", spec: () => ({ body: null }) },
    {
      name: "invalid content-length",
      spec: () => ({ headers: { "content-length": "not-a-number" } }),
    },
    {
      name: "invalid utf-8",
      spec: () => ({ body: new Uint8Array([0xff, 0xfe]) }),
    },
  ];

  it.each(malformedCreateCases)(
    "rejects malformed create request ($name) with 400 MALFORMED_INPUT before any authority call",
    async ({ spec }) => {
      const response = await postCreate(spec());
      await expectTypedError(response, 400, "MALFORMED_INPUT");
      expect(verifierSpy).not.toHaveBeenCalled();
      expect(createSessionSpy).not.toHaveBeenCalled();
      expect(deriveLimitsSpy).not.toHaveBeenCalled();
      expect(issueInitialSpy).not.toHaveBeenCalled();
      expect(issueCookieSpy).not.toHaveBeenCalled();
    },
  );

  it("maps create infrastructure failures to typed 500 envelopes without leaking internal error detail", async () => {
    verifierDecision = () => {
      throw new Error(INTERNAL_DETAIL_MARKER);
    };
    let response = await postCreate();
    let result = await expectTypedError(
      response,
      500,
      "READINESS_VERIFIER_FAILED",
    );
    expect(result.text).not.toContain(INTERNAL_DETAIL_MARKER);

    verifierDecision = () => null;
    response = await postCreate();
    result = await expectTypedError(response, 500, "READINESS_VERIFIER_FAILED");
    expect(result.text).not.toContain(INTERNAL_DETAIL_MARKER);

    verifierDecision = (_input, now, window) => supportedDecision(now, window);
    createSessionSpy.mockImplementationOnce(() => {
      throw new Error(INTERNAL_DETAIL_MARKER);
    });
    response = await postCreate();
    result = await expectTypedError(response, 500, "SESSION_CREATE_FAILED");
    expect(result.text).not.toContain(INTERNAL_DETAIL_MARKER);

    deriveLimitsSpy.mockImplementationOnce(() => {
      throw new Error(INTERNAL_DETAIL_MARKER);
    });
    response = await postCreate();
    result = await expectTypedError(response, 500, "SPEND_RESERVATION_FAILED");
    expect(result.text).not.toContain(INTERNAL_DETAIL_MARKER);

    issueInitialSpy.mockImplementationOnce(() => {
      throw new Error(INTERNAL_DETAIL_MARKER);
    });
    response = await postCreate();
    result = await expectTypedError(response, 500, "CAPABILITY_ISSUE_FAILED");
    expect(result.text).not.toContain(INTERNAL_DETAIL_MARKER);

    issueCookieSpy.mockImplementationOnce(() =>
      Promise.reject(new Error(INTERNAL_DETAIL_MARKER)),
    );
    response = await postCreate();
    result = await expectTypedError(response, 500, "RECOVERY_COOKIE_FAILED");
    expect(result.text).not.toContain(INTERNAL_DETAIL_MARKER);
  });

  it("N-03 — readiness verification is in-process, deterministic against local facts, network-free, and p95 under 100 ms", async () => {
    const fetchSpy = vi.spyOn(globalThis, "fetch");
    const response = await postCreate();
    expect(response.status).toBe(201);
    expect(fetchSpy).not.toHaveBeenCalled();
    expect(verifierSpy).toHaveBeenCalledTimes(1);
    const [input, now, window] = verifierSpy.mock.calls[0];
    expect(now).toBe(NOW_ISO);
    expect(window).toEqual({
      durationMinutes: 10,
      settlementGraceMinutes: SETTLEMENT_GRACE_MINUTES,
    });
    expect(input.providerFacts).toEqual(PROVIDER_FACT_RECORD);

    const actual = actualVerifier.current;
    if (actual === null) throw new Error("expected the real readiness verifier");
    expect(actual(input, now, window).capturePermitted).toBe(false);

    const samples: number[] = [];
    for (let index = 0; index < 50; index += 1) {
      const startedAt = process.hrtime.bigint();
      actual(input, now, window);
      samples.push(Number(process.hrtime.bigint() - startedAt) / 1_000_000);
    }
    samples.sort((left, right) => left - right);
    const p95 = samples[Math.ceil(samples.length * 0.95) - 1];
    expect(p95).toBeLessThan(100);
    expect(fetchSpy).not.toHaveBeenCalled();
  });

  it("N-04 — bounded JSON POST routes accept exactly 32 KiB and reject bodies above 32 KiB", async () => {
    const createSerialized = JSON.stringify(validCreateBody());
    const exactCreate = await postCreate({
      body: padToBytes(createSerialized, BODY_LIMIT_BYTES),
    });
    expect(exactCreate.status).toBe(201);
    const overCreate = await postCreate({
      body: padToBytes(createSerialized, BODY_LIMIT_BYTES + 1),
    });
    await expectTypedError(overCreate, 400, "MALFORMED_INPUT");
    const declaredOversize = await postCreate({
      headers: { "content-length": String(BODY_LIMIT_BYTES + 1) },
    });
    await expectTypedError(declaredOversize, 400, "MALFORMED_INPUT");

    const seededExact = await seedSession();
    const exactMutation = JSON.stringify(
      mutationBody(seededExact.capability, "start"),
    );
    const exactLifecycle = await postLifecycle(
      seededExact.sessionId,
      padToBytes(exactMutation, BODY_LIMIT_BYTES),
    );
    expect(exactLifecycle.status).toBe(200);
    const seededOver = await seedSession();
    const overMutation = JSON.stringify(
      mutationBody(seededOver.capability, "start"),
    );
    const overLifecycle = await postLifecycle(
      seededOver.sessionId,
      padToBytes(overMutation, BODY_LIMIT_BYTES + 1),
    );
    await expectTypedError(overLifecycle, 400, "MALFORMED_INPUT");
    expect(currentSession(seededOver.sessionId).phase).toBe("admitted");

    const seededRecovery = await seedSession();
    const exactRecovery = await callRecovery(seededRecovery.sessionId, {
      cookie: cookieHeader(seededRecovery.cookieValue),
      body: padToBytes("{}", BODY_LIMIT_BYTES),
    });
    expect(exactRecovery.status).toBe(200);
    const overRecovery = await callRecovery(seededRecovery.sessionId, {
      cookie: cookieHeader(seededRecovery.cookieValue),
      body: padToBytes("{}", BODY_LIMIT_BYTES + 1),
    });
    await expectTypedError(overRecovery, 400, "MALFORMED_INPUT");
  });

  it("N-05 — create admits 6 requests per client per minute, rejects the 7th with 429 RATE_LIMITED, and restores admission on the next fixed window", async () => {
    setCreateResolver(() => "client-fixed");
    for (let index = 0; index < 6; index += 1) {
      expect((await postCreate()).status).toBe(201);
    }
    createSessionSpy.mockClear();
    const limited = await postCreate();
    await expectTypedError(limited, 429, "RATE_LIMITED");
    expect(createSessionSpy).not.toHaveBeenCalled();
    setNow(NOW_MS + WINDOW_MS);
    expect((await postCreate()).status).toBe(201);
  });

  it("N-05 — create honors an injected deterministic key resolver, ignores X-Forwarded-For, and falls back to the socket peer", async () => {
    setCreateResolver(
      (request) => request.headers.get("x-test-client") ?? undefined,
    );
    for (let index = 0; index < 6; index += 1) {
      const response = await postCreate({
        headers: { "x-test-client": "client-a" },
      });
      expect(response.status).toBe(201);
    }
    const limitedA = await postCreate({
      headers: { "x-test-client": "client-a" },
    });
    await expectTypedError(limitedA, 429, "RATE_LIMITED");
    expect(
      (
        await postCreate({
          headers: { "x-test-client": "client-b" },
        })
      ).status,
    ).toBe(201);

    setCreateResolver(undefined);
    for (let index = 0; index < 6; index += 1) {
      const response = await postCreate({
        peer: "198.51.100.7",
        headers: { "x-forwarded-for": `203.0.113.${index + 1}` },
      });
      expect(response.status).toBe(201);
    }
    const limitedPeer = await postCreate({
      peer: "198.51.100.7",
      headers: { "x-forwarded-for": "203.0.113.200" },
    });
    await expectTypedError(limitedPeer, 429, "RATE_LIMITED");
    expect((await postCreate({ peer: "198.51.100.8" })).status).toBe(201);

    setCreateResolver(() => "");
    await expectTypedError(
      await postCreate({ peer: "198.51.100.7" }),
      429,
      "RATE_LIMITED",
    );
    setCreateResolver(() => {
      throw new Error("resolver-failure");
    });
    await expectTypedError(
      await postCreate({ peer: "198.51.100.7" }),
      429,
      "RATE_LIMITED",
    );
    setCreateResolver(undefined);
    for (let index = 0; index < 6; index += 1) {
      expect((await postCreate({ peer: null })).status).toBe(201);
    }
    await expectTypedError(
      await postCreate({ peer: null }),
      429,
      "RATE_LIMITED",
    );
  });
});

describe("POST /api/sessions/[id]/lifecycle — atomic lifecycle mutations", () => {
  it("F-09 — the nominal accepted-end path reaches settlement, evaluation, retry and completion only through required transitions", async () => {
    const seeded = await seedSession();
    const start = await postLifecycle(
      seeded.sessionId,
      mutationBody(seeded.capability, "start", {
        sourceReport: {
          microphone: "active",
          camera: "active",
          screen: "not_requested",
        },
      }),
    );
    const startBody = await readJson(start);
    expect(start.status).toBe(200);
    expect(start.headers.get("cache-control")).toBe("no-store");
    expect(Object.keys(startBody).sort()).toEqual(
      [...LIFECYCLE_RESPONSE_KEYS].sort(),
    );
    expect(startBody.schema_version).toBe("session.v1");
    expect(startBody.phase).toBe("active");
    expect(startBody.settlementState).toBe("none");
    expect(startBody.allowedNextActions).toEqual(["end"]);
    expect(Object.keys(startBody.limits as object).sort()).toEqual(
      [...LIMIT_VIEW_KEYS].sort(),
    );
    expect(startBody.limits).toEqual(expectedLimits(10, 3));
    const startSuccessor = requireString(startBody.successor, "successor");
    expect(startSuccessor).toMatch(TOKEN_PATTERN);
    expect(startSuccessor).not.toBe(seeded.capability);
    expect(currentSession(seeded.sessionId)).toMatchObject({
      phase: "active",
      authorizationGeneration: 2,
      relayAuthorized: true,
    });
    expect(transitionSpy).toHaveBeenCalledWith(seeded.sessionId, "start");

    const end = await postLifecycle(
      seeded.sessionId,
      mutationBody(startSuccessor, "end"),
    );
    const endBody = await readJson(end);
    expect(end.status).toBe(200);
    expect(endBody.phase).toBe("ending");
    expect(endBody.allowedNextActions).toEqual([]);
    const endSuccessor = requireString(endBody.successor, "successor");
    expect(endSuccessor).not.toBe(startSuccessor);
    expect(transitionSpy).toHaveBeenCalledWith(seeded.sessionId, "end");

    requireTransition(seeded.sessionId, "provider_stop_confirmed");
    expect(currentSession(seeded.sessionId)).toMatchObject({
      phase: "settling",
      settlementState: "pending",
    });
    const premature = await postLifecycle(
      seeded.sessionId,
      mutationBody(endSuccessor, "request_evaluation"),
    );
    await expectTypedError(premature, 409, "ILLEGAL_TRANSITION");
    requireTransition(seeded.sessionId, "settle");
    expect(currentSession(seeded.sessionId)).toMatchObject({
      phase: "settled",
      settlementState: "settled",
    });

    const requestEval = await postLifecycle(
      seeded.sessionId,
      mutationBody(endSuccessor, "request_evaluation"),
    );
    const requestEvalBody = await readJson(requestEval);
    expect(requestEval.status).toBe(200);
    expect(requestEvalBody.phase).toBe("evaluating");
    expect(requestEvalBody.settlementState).toBe("settled");
    expect(requestEvalBody.allowedNextActions).toEqual([]);
    expect(currentSession(seeded.sessionId).phase).toBe("evaluating");
    const evalSuccessor = requireString(requestEvalBody.successor, "successor");
    expect(transitionSpy).toHaveBeenCalledWith(
      seeded.sessionId,
      "request_evaluation",
    );

    requireTransition(seeded.sessionId, "evaluation_failed");
    const retry = await postLifecycle(
      seeded.sessionId,
      mutationBody(evalSuccessor, "retry_evaluation"),
    );
    const retryBody = await readJson(retry);
    expect(retry.status).toBe(200);
    expect(retryBody.phase).toBe("evaluating");
    expect(retryBody.settlementState).toBe("settled");
    expect(retryBody.allowedNextActions).toEqual([]);
    expect(currentSession(seeded.sessionId)).toMatchObject({
      phase: "evaluating",
      retryCount: 1,
    });
    expect(transitionSpy).toHaveBeenCalledWith(
      seeded.sessionId,
      "retry_evaluation",
    );

    requireTransition(seeded.sessionId, "evaluation_succeeded");
    const snapshot = await readJson(
      await callSnapshot(seeded.sessionId, {
        cookie: cookieHeader(seeded.cookieValue),
      }),
    );
    expect(snapshot.phase).toBe("report_ready");
    expect(snapshot.retryCount).toBe(1);
    expect(snapshot.allowedNextActions).toEqual([]);
  });

  it("F-05 — lifecycle mutations consume the capability atomically, issue one successor and fail closed on replay", async () => {
    const seeded = await seedSession();
    const illegal = await postLifecycle(
      seeded.sessionId,
      mutationBody(seeded.capability, "request_evaluation"),
    );
    await expectTypedError(illegal, 409, "ILLEGAL_TRANSITION");
    let head = await readHead(seeded.sessionId);
    expect(head.headCapability).toBe(seeded.capability);
    expect(head.chainEpoch).toBe(0);
    expect(currentSession(seeded.sessionId).phase).toBe("admitted");

    const accepted = await postLifecycle(
      seeded.sessionId,
      mutationBody(seeded.capability, "start"),
    );
    const acceptedBody = await readJson(accepted);
    expect(accepted.status).toBe(200);
    const successor = requireString(acceptedBody.successor, "successor");
    expect(successor).toMatch(TOKEN_PATTERN);
    expect(successor).not.toBe(seeded.capability);
    head = await readHead(seeded.sessionId);
    expect(head.headCapability).toBe(successor);
    expect(head.chainEpoch).toBe(1);

    const replay = await postLifecycle(
      seeded.sessionId,
      mutationBody(seeded.capability, "end"),
    );
    const replayResult = await expectTypedError(
      replay,
      409,
      "CAPABILITY_CONSUMED",
    );
    expect(replayResult.text).not.toContain("successor");
    head = await readHead(seeded.sessionId);
    expect(head.headCapability).toBe(successor);
    expect(head.chainEpoch).toBe(1);
    expect(currentSession(seeded.sessionId).phase).toBe("active");
  });

  it("F-02 — create and lifecycle enforce strict source selection with microphone required and camera/screen independent", async () => {
    for (const badSelection of [
      { camera: true },
      { camera: "yes", screen: false },
      { camera: true, screen: false, extra: true },
      null,
    ]) {
      const response = await postCreate({
        body: JSON.stringify(
          validCreateBody({ sourceSelection: badSelection }),
        ),
      });
      await expectTypedError(response, 400, "MALFORMED_INPUT");
    }

    const seeded = await seedSession();
    for (const badReport of [
      {},
      { microphone: "unknown" },
      { microphone: "active", camera: "unknown" },
      { microphone: "active", extra: "active" },
      null,
    ]) {
      const response = await postLifecycle(
        seeded.sessionId,
        mutationBody(seeded.capability, "start", { sourceReport: badReport }),
      );
      await expectTypedError(response, 400, "MALFORMED_INPUT");
    }
    const accepted = await postLifecycle(
      seeded.sessionId,
      mutationBody(seeded.capability, "start", {
        sourceReport: { microphone: "active" },
      }),
    );
    const acceptedBody = await readJson(accepted);
    expect(accepted.status).toBe(200);
    expect(acceptedBody.phase).toBe("active");
  });

  it("rejects malformed lifecycle session ids and params with 400 MALFORMED_INPUT", async () => {
    const malformedContexts: unknown[] = [
      {},
      { params: Promise.resolve({}) },
      { params: Promise.resolve({ id: 7 }) },
      { params: Promise.resolve({ id: "" }) },
      { params: Promise.resolve({ id: ".." }) },
      { params: Promise.resolve({ id: "a/b" }) },
      { params: Promise.resolve({ id: "x".repeat(129) }) },
      { params: Promise.reject(new Error(INTERNAL_DETAIL_MARKER)) },
    ];
    for (const context of malformedContexts) {
      const request = new Request(
        "https://rehearsal.test/api/sessions/x/lifecycle",
        {
          method: "POST",
          headers: { "content-type": "application/json" },
          body: JSON.stringify(mutationBody(UNKNOWN_CAPABILITY, "start")),
        },
      );
      const response = await lifecycleRoute.POST(
        request,
        context as LifecycleContext,
      );
      const result = await expectTypedError(response, 400, "MALFORMED_INPUT");
      expect(result.text).not.toContain(INTERNAL_DETAIL_MARKER);
    }
    expect(consumeSpy).not.toHaveBeenCalled();
  });

  const malformedLifecycleBodies: ReadonlyArray<{
    readonly name: string;
    readonly payload: unknown;
    readonly spec?: LifecycleCallSpec;
  }> = [
    { name: "invalid json", payload: "{" },
    { name: "non-object json", payload: "[]" },
    { name: "missing body", payload: undefined },
    {
      name: "missing capability",
      payload: { schema_version: "session.v1", action: "start" },
    },
    {
      name: "non-string capability",
      payload: mutationBody(UNKNOWN_CAPABILITY, "start", { capability: 42 }),
    },
    {
      name: "missing action",
      payload: {
        schema_version: "session.v1",
        capability: UNKNOWN_CAPABILITY,
      },
    },
    {
      name: "unknown action",
      payload: mutationBody(UNKNOWN_CAPABILITY, "start", { action: "pause" }),
    },
    {
      name: "wrong schema_version",
      payload: mutationBody(UNKNOWN_CAPABILITY, "start", {
        schema_version: "session.v2",
      }),
    },
    {
      name: "unknown root key",
      payload: mutationBody(UNKNOWN_CAPABILITY, "start", { extra: true }),
    },
    {
      name: "source report missing microphone",
      payload: mutationBody(UNKNOWN_CAPABILITY, "start", { sourceReport: {} }),
    },
    {
      name: "source report invalid state",
      payload: mutationBody(UNKNOWN_CAPABILITY, "start", {
        sourceReport: { microphone: "on" },
      }),
    },
    {
      name: "source report extra key",
      payload: mutationBody(UNKNOWN_CAPABILITY, "start", {
        sourceReport: { microphone: "active", extra: "active" },
      }),
    },
    {
      name: "wrong content type",
      payload: mutationBody(UNKNOWN_CAPABILITY, "start"),
      spec: { contentType: "text/plain" },
    },
    {
      name: "invalid content-length",
      payload: mutationBody(UNKNOWN_CAPABILITY, "start"),
      spec: { headers: { "content-length": "nope" } },
    },
    {
      name: "invalid utf-8",
      payload: undefined,
      spec: { rawBody: new Uint8Array([0xff, 0xfe]) },
    },
  ];

  it.each(malformedLifecycleBodies)(
    "rejects malformed lifecycle request ($name) with 400 MALFORMED_INPUT before consume",
    async ({ payload, spec }) => {
      const response = await postLifecycle(
        "session-under-test",
        payload,
        spec ?? {},
      );
      await expectTypedError(response, 400, "MALFORMED_INPUT");
      expect(consumeSpy).not.toHaveBeenCalled();
      expect(transitionSpy).not.toHaveBeenCalled();
    },
  );

  it("rejects a superseded capability as 409 CAPABILITY_SUPERSEDED and leaves the rotated head intact", async () => {
    const seeded = await seedSession();
    const rotated = await runtimeModule.capabilityChain.supersedeHead(
      seeded.sessionId,
    );
    if (!rotated.ok) throw new Error(`expected rotation, got ${rotated.error}`);
    const response = await postLifecycle(
      seeded.sessionId,
      mutationBody(seeded.capability, "start"),
    );
    await expectTypedError(response, 409, "CAPABILITY_SUPERSEDED");
    const head = await readHead(seeded.sessionId);
    expect(head.headCapability).toBe(rotated.headCapability);
    expect(head.chainEpoch).toBe(1);
    expect(currentSession(seeded.sessionId).phase).toBe("admitted");
  });

  it("rejects cross-session capability use as 403 CAPABILITY_CROSS_SESSION without touching either session", async () => {
    const first = await seedSession();
    const second = await seedSession();
    const headBeforeFirst = await readHead(first.sessionId);
    const headBeforeSecond = await readHead(second.sessionId);
    const response = await postLifecycle(
      second.sessionId,
      mutationBody(first.capability, "start"),
    );
    await expectTypedError(response, 403, "CAPABILITY_CROSS_SESSION");
    expect(currentSession(first.sessionId).phase).toBe("admitted");
    expect(currentSession(second.sessionId).phase).toBe("admitted");
    const headAfterFirst = await readHead(first.sessionId);
    const headAfterSecond = await readHead(second.sessionId);
    expect(headAfterFirst.headCapability).toBe(headBeforeFirst.headCapability);
    expect(headAfterFirst.chainEpoch).toBe(headBeforeFirst.chainEpoch);
    expect(headAfterSecond.headCapability).toBe(
      headBeforeSecond.headCapability,
    );
    expect(headAfterSecond.chainEpoch).toBe(headBeforeSecond.chainEpoch);
  });

  it("rejects a revoked capability as 403 CAPABILITY_REVOKED and exposes no recovery head", async () => {
    const seeded = await seedSession();
    const revoked = await runtimeModule.capabilityChain.revokeSession(
      seeded.sessionId,
    );
    if (!revoked.ok) throw new Error(`expected revocation, got ${revoked.error}`);
    const response = await postLifecycle(
      seeded.sessionId,
      mutationBody(seeded.capability, "start"),
    );
    await expectTypedError(response, 403, "CAPABILITY_REVOKED");
    expect(currentSession(seeded.sessionId).phase).toBe("admitted");
    const head = await readHead(seeded.sessionId);
    expect(head.headCapability).toBeNull();
    const recovery = await callRecovery(seeded.sessionId, {
      cookie: cookieHeader(seeded.cookieValue),
    });
    const recoveryBody = await readJson(recovery);
    expect(recovery.status).toBe(200);
    expect(Object.keys(recoveryBody).sort()).toEqual(
      [...RECOVERY_VIEW_KEYS].sort(),
    );
    expect(recoveryBody.headCapability).toBeNull();
    const snapshot = await readJson(
      await callSnapshot(seeded.sessionId, {
        cookie: cookieHeader(seeded.cookieValue),
      }),
    );
    expect("headCapability" in snapshot).toBe(false);
  });

  it("rejects an expired capability at the exact expiry boundary as 410 CAPABILITY_EXPIRED", async () => {
    const seeded = await seedSession({
      chainExpiresAt: new Date(NOW_MS + 1_000).toISOString(),
    });
    setNow(NOW_MS + 1_000);
    const response = await postLifecycle(
      seeded.sessionId,
      mutationBody(seeded.capability, "start"),
    );
    await expectTypedError(response, 410, "CAPABILITY_EXPIRED");
    const head = await readHead(seeded.sessionId);
    expect(head.headCapability).toBeNull();
    expect(head.chainEpoch).toBe(0);
  });

  it("maps an expired session to 410 SESSION_EXPIRED without consuming the capability", async () => {
    const seeded = await seedSession({
      sessionExpiresAt: new Date(NOW_MS + 1_000).toISOString(),
      chainExpiresAt: new Date(NOW_MS + 60_000).toISOString(),
    });
    setNow(NOW_MS + 1_000);
    const response = await postLifecycle(
      seeded.sessionId,
      mutationBody(seeded.capability, "start"),
    );
    await expectTypedError(response, 410, "SESSION_EXPIRED");
    const head = await readHead(seeded.sessionId);
    expect(head.headCapability).toBe(seeded.capability);
    expect(head.chainEpoch).toBe(0);
  });

  it("maps a lost session to 410 SESSION_LOST after process loss and an unknown session to 404 SESSION_NOT_FOUND", async () => {
    const seeded = await seedSession();
    const epoch = runtimeModule.sessionRepository.simulateProcessLoss();
    expect(epoch).toBe(1);
    const lost = await postLifecycle(
      seeded.sessionId,
      mutationBody(seeded.capability, "start"),
    );
    await expectTypedError(lost, 410, "SESSION_LOST");

    const unknown = await postLifecycle(
      "unknown-session-id",
      mutationBody(UNKNOWN_CAPABILITY, "start"),
    );
    await expectTypedError(unknown, 404, "SESSION_NOT_FOUND");
  });

  const malformedCapabilityCases: ReadonlyArray<{
    readonly name: string;
    readonly capability: string;
  }> = [
    { name: "empty", capability: "" },
    { name: "short", capability: "short" },
    { name: "spaces", capability: "not a valid capability token" },
    { name: "extra character", capability: `${"A".repeat(43)}=` },
    { name: "well-formed unknown", capability: UNKNOWN_CAPABILITY },
  ];

  it.each(malformedCapabilityCases)(
    "rejects a malformed or unknown capability ($name) as 400 CAPABILITY_MALFORMED without consuming anything",
    async ({ capability }) => {
      const seeded = await seedSession();
      const response = await postLifecycle(
        seeded.sessionId,
        mutationBody(capability, "start"),
      );
      await expectTypedError(response, 400, "CAPABILITY_MALFORMED");
      expect(currentSession(seeded.sessionId).phase).toBe("admitted");
      const head = await readHead(seeded.sessionId);
      expect(head.headCapability).toBe(seeded.capability);
      expect(head.chainEpoch).toBe(0);
    },
  );

  it("rejects retry_evaluation after the two-retry ceiling as 409 EVALUATION_RETRY_EXHAUSTED", async () => {
    const seeded = await seedSession();
    const ended = await postLifecycle(
      seeded.sessionId,
      mutationBody(seeded.capability, "end"),
    );
    const endedBody = await readJson(ended);
    expect(ended.status).toBe(200);
    const capAfterEnd = requireString(endedBody.successor, "successor");
    requireTransition(seeded.sessionId, "provider_stop_confirmed");
    requireTransition(seeded.sessionId, "settle");
    const requested = await postLifecycle(
      seeded.sessionId,
      mutationBody(capAfterEnd, "request_evaluation"),
    );
    const requestedBody = await readJson(requested);
    expect(requested.status).toBe(200);
    const capAfterRequest = requireString(requestedBody.successor, "successor");
    requireTransition(seeded.sessionId, "evaluation_failed");
    const firstRetry = await postLifecycle(
      seeded.sessionId,
      mutationBody(capAfterRequest, "retry_evaluation"),
    );
    const firstRetryBody = await readJson(firstRetry);
    expect(firstRetry.status).toBe(200);
    const capAfterRetry = requireString(firstRetryBody.successor, "successor");
    requireTransition(seeded.sessionId, "evaluation_failed");
    const exhausted = await postLifecycle(
      seeded.sessionId,
      mutationBody(capAfterRetry, "retry_evaluation"),
    );
    await expectTypedError(exhausted, 409, "EVALUATION_RETRY_EXHAUSTED");
    expect(currentSession(seeded.sessionId)).toMatchObject({
      phase: "evaluation_failed",
      retryCount: 2,
    });
    const head = await readHead(seeded.sessionId);
    expect(head.headCapability).toBe(capAfterRetry);
  });

  it("F-08 — evaluation is rejected before settlement, accepted only after settlement, and unsettled usage is terminal", async () => {
    const premature = await seedSession();
    await expectTypedError(
      await postLifecycle(
        premature.sessionId,
        mutationBody(premature.capability, "request_evaluation"),
      ),
      409,
      "ILLEGAL_TRANSITION",
    );

    const settled = await seedSession();
    requireTransition(settled.sessionId, "end");
    requireTransition(settled.sessionId, "provider_stop_confirmed");
    requireTransition(settled.sessionId, "settle");
    const accepted = await postLifecycle(
      settled.sessionId,
      mutationBody(settled.capability, "request_evaluation"),
    );
    expect(accepted.status).toBe(200);
    expect((await readJson(accepted)).phase).toBe("evaluating");

    const unsettled = await seedSession();
    requireTransition(unsettled.sessionId, "end");
    requireTransition(unsettled.sessionId, "provider_stop_confirmed");
    requireTransition(unsettled.sessionId, "unsettle");
    const recovery = await readJson(
      await callRecovery(unsettled.sessionId, {
        cookie: cookieHeader(unsettled.cookieValue),
      }),
    );
    expect(recovery.phase).toBe("unsettled");
    expect(recovery.settlementState).toBe("blocked_unsettled");
    expect(recovery.allowedNextActions).toEqual([]);
    expect(recovery.headCapability).toBeNull();
    const snapshot = await readJson(
      await callSnapshot(unsettled.sessionId, {
        cookie: cookieHeader(unsettled.cookieValue),
      }),
    );
    expect(snapshot.phase).toBe("unsettled");
    expect(snapshot.settlementState).toBe("blocked_unsettled");
    expect(snapshot.allowedNextActions).toEqual([]);
    expect("headCapability" in snapshot).toBe(false);
    await expectTypedError(
      await postLifecycle(
        unsettled.sessionId,
        mutationBody(unsettled.capability, "request_evaluation"),
      ),
      409,
      "ILLEGAL_TRANSITION",
    );
  });

  it("F-11 — evaluation request only records the transition, rejects protected-dimension inputs and never fabricates a verdict or report", async () => {
    const seeded = await seedSession();
    requireTransition(seeded.sessionId, "end");
    requireTransition(seeded.sessionId, "provider_stop_confirmed");
    requireTransition(seeded.sessionId, "settle");
    const smuggled = await postLifecycle(seeded.sessionId, {
      ...mutationBody(seeded.capability, "request_evaluation"),
      protectedDimensions: ["appearance"],
      identityProxy: true,
      socioeconomicSignals: ["accent"],
    });
    await expectTypedError(smuggled, 400, "MALFORMED_INPUT");
    const response = await postLifecycle(
      seeded.sessionId,
      mutationBody(seeded.capability, "request_evaluation"),
    );
    const body = await readJson(response);
    expect(response.status).toBe(200);
    expect(Object.keys(body).sort()).toEqual(
      [...LIFECYCLE_RESPONSE_KEYS].sort(),
    );
    expect(body.phase).toBe("evaluating");
    expect(body.allowedNextActions).toEqual([]);
    expect(transitionSpy).toHaveBeenCalledWith(
      seeded.sessionId,
      "request_evaluation",
    );
    const keys = collectKeys(body);
    for (const forbidden of [
      "report",
      "reportId",
      "verdict",
      "protectedDimensions",
      "evaluation",
    ]) {
      expect(keys.has(forbidden)).toBe(false);
    }
    expect(JSON.stringify(body)).not.toContain("appearance");
  });

  it("N-05 — lifecycle admits 30 requests per session per minute, rejects the 31st with 429 RATE_LIMITED, and restores admission after the window", async () => {
    const seeded = await seedSession();
    for (let index = 0; index < 30; index += 1) {
      const response = await postLifecycle(seeded.sessionId, {}, {
        headers: { "x-forwarded-for": `198.51.100.${index + 1}` },
      });
      expect(response.status).toBe(400);
    }
    transitionSpy.mockClear();
    const limited = await postLifecycle(
      seeded.sessionId,
      mutationBody(seeded.capability, "start"),
    );
    await expectTypedError(limited, 429, "RATE_LIMITED");
    expect(transitionSpy).not.toHaveBeenCalled();
    expect(currentSession(seeded.sessionId).phase).toBe("admitted");
    setNow(NOW_MS + WINDOW_MS);
    const allowed = await postLifecycle(
      seeded.sessionId,
      mutationBody(seeded.capability, "start"),
    );
    expect(allowed.status).toBe(200);
    expect((await readJson(allowed)).phase).toBe("active");
  });

  it("N-05 — lifecycle uses an injected deterministic key resolver across sessions and falls back to the session id", async () => {
    const first = await seedSession();
    const second = await seedSession();
    setLifecycleResolver(() => "shared-lifecycle");
    for (let index = 0; index < 30; index += 1) {
      expect((await postLifecycle(first.sessionId, {})).status).toBe(400);
    }
    await expectTypedError(
      await postLifecycle(
        second.sessionId,
        mutationBody(second.capability, "start"),
      ),
      429,
      "RATE_LIMITED",
    );
    setLifecycleResolver(() => "other-lifecycle");
    expect(
      (
        await postLifecycle(
          second.sessionId,
          mutationBody(second.capability, "start"),
        )
      ).status,
    ).toBe(200);

    const third = await seedSession();
    setLifecycleResolver(() => "");
    for (let index = 0; index < 30; index += 1) {
      expect((await postLifecycle(third.sessionId, {})).status).toBe(400);
    }
    await expectTypedError(
      await postLifecycle(
        third.sessionId,
        mutationBody(third.capability, "start"),
      ),
      429,
      "RATE_LIMITED",
    );
  });
});

describe("POST /api/sessions/[id]/recovery and GET /api/sessions/[id]/snapshot — read-only surfaces", () => {
  it("F-06 — recovery is read-only, non-consuming, session-bound and returns the current head with exact cookie attributes", async () => {
    const createdResponse = await postCreate();
    const created = await readJson(createdResponse);
    const sessionId = requireString(created.sessionId, "sessionId");
    const capability = requireString(created.capability, "capability");
    const cookie = parseSetCookie(createdResponse);
    const expectedAttributes = [
      "Secure",
      "HttpOnly",
      "SameSite=Strict",
      `Path=/api/sessions/${sessionId}`,
      "Max-Age=86400",
    ];
    expect(cookie.attributes).toEqual(expectedAttributes);
    expect(cookie.raw).toBe(
      [`${RECOVERY_COOKIE_NAME}=${cookie.value}`, ...expectedAttributes].join(
        "; ",
      ),
    );

    const before = await readHead(sessionId);
    expect(before.headCapability).toBe(capability);
    expect(before.chainEpoch).toBe(0);
    readHeadSpy.mockClear();
    consumeSpy.mockClear();
    supersedeSpy.mockClear();
    revokeSpy.mockClear();

    const response = await callRecovery(sessionId, {
      cookie: `theme=dark; ${cookieHeader(cookie.value)}; locale=en`,
    });
    const body = await readJson(response);
    expect(response.status).toBe(200);
    expect(response.headers.get("cache-control")).toBe("no-store");
    expect(response.headers.get("set-cookie")).toBeNull();
    expect(Object.keys(body).sort()).toEqual([...RECOVERY_VIEW_KEYS].sort());
    expect(body.schema_version).toBe("session.v1");
    expect(body.phase).toBe("admitted");
    expect(body.headCapability).toBe(before.headCapability);
    expect(body.chainEpoch).toBe(before.chainEpoch);
    expect(body.bounds).toEqual({ durationMinutes: 10, spendCapDollars: 3 });
    expect(Object.keys(body.limits as object).sort()).toEqual(
      [...LIMIT_VIEW_KEYS].sort(),
    );
    expect(body.limits).toEqual(expectedLimits(10, 3));
    expect(body.settlementState).toBe("none");
    expect(body.readinessState).toBe("supported");
    expect(body.retryCount).toBe(0);
    expect(body.expiresAt).toBe(
      new Date(NOW_MS + DEFAULT_SESSION_TTL_MS).toISOString(),
    );
    expect(body.allowedNextActions).toEqual(["start", "end"]);
    expect(JSON.stringify(body)).not.toContain(cookie.value);
    expect(JSON.stringify(body)).not.toContain(TOPIC_MARKER);

    expect(consumeSpy).not.toHaveBeenCalled();
    expect(supersedeSpy).not.toHaveBeenCalled();
    expect(revokeSpy).not.toHaveBeenCalled();
    expect(readHeadSpy).toHaveBeenCalled();
    const after = await readHead(sessionId);
    expect(after.headCapability).toBe(before.headCapability);
    expect(after.chainEpoch).toBe(before.chainEpoch);

    const second = await readJson(
      await callRecovery(sessionId, {
        cookie: cookieHeader(cookie.value),
      }),
    );
    expect(second.headCapability).toBe(before.headCapability);
    expect(second.chainEpoch).toBe(before.chainEpoch);

    const other = await seedSession();
    const crossSession = await callRecovery(sessionId, {
      cookie: cookieHeader(other.cookieValue),
    });
    await expectTypedError(crossSession, 401, "RECOVERY_AUTH_INVALID");

    const used = await postLifecycle(
      sessionId,
      mutationBody(requireString(body.headCapability, "headCapability"), "start"),
    );
    expect(used.status).toBe(200);
    expect((await readJson(used)).phase).toBe("active");
  });

  it("N-01 — snapshot is server-clock current within the 15 s reconciliation bound and omits headCapability entirely", async () => {
    const seeded = await seedSession();
    const firstResponse = await callSnapshot(seeded.sessionId, {
      cookie: cookieHeader(seeded.cookieValue),
    });
    const first = await readJson(firstResponse);
    expect(firstResponse.status).toBe(200);
    expect(firstResponse.headers.get("cache-control")).toBe("no-store");
    expect(firstResponse.headers.get("set-cookie")).toBeNull();
    expect(Object.keys(first).sort()).toEqual([...SNAPSHOT_KEYS].sort());
    expect("headCapability" in first).toBe(false);
    expect(first.headCapability).toBeUndefined();
    expect(JSON.stringify(first)).not.toContain(seeded.capability);
    expect(first.schema_version).toBe("session.v1");
    expect(first.phase).toBe("admitted");
    expect(first.chainEpoch).toBe(0);
    expect(first.bounds).toEqual({ durationMinutes: 10, spendCapDollars: 3 });
    expect(first.limits).toEqual(expectedLimits(10, 3, 0));
    expect(first.settlementState).toBe("none");
    expect(first.readinessState).toBe("supported");
    expect(first.retryCount).toBe(0);
    expect(first.expiresAt).toBe(
      new Date(NOW_MS + DEFAULT_SESSION_TTL_MS).toISOString(),
    );
    expect(first.allowedNextActions).toEqual(["start", "end"]);

    const started = await postLifecycle(
      seeded.sessionId,
      mutationBody(seeded.capability, "start"),
    );
    const startedBody = await readJson(started);
    expect(started.status).toBe(200);
    const successor = requireString(startedBody.successor, "successor");
    setNow(NOW_MS + 15_000);
    const laterResponse = await callSnapshot(seeded.sessionId, {
      cookie: cookieHeader(seeded.cookieValue),
    });
    const later = await readJson(laterResponse);
    expect(laterResponse.status).toBe(200);
    expect(later.phase).toBe("active");
    expect(later.chainEpoch).toBe(1);
    expect(later.limits).toEqual(expectedLimits(10, 3, 15));
    expect("headCapability" in later).toBe(false);
    expect(JSON.stringify(later)).not.toContain(seeded.capability);
    expect(JSON.stringify(later)).not.toContain(successor);
  });

  const cookieAuthCases: ReadonlyArray<{
    readonly name: string;
    readonly cookie: () => string | null;
  }> = [
    { name: "a missing cookie", cookie: () => null },
    {
      name: "an empty cookie value",
      cookie: () => `${RECOVERY_COOKIE_NAME}=`,
    },
    { name: "a malformed cookie", cookie: () => cookieHeader("short") },
    {
      name: "a wrong cookie value",
      cookie: () => cookieHeader(WRONG_CAPABILITY),
    },
    {
      name: "a duplicate recovery cookie",
      cookie: () =>
        `${cookieHeader(WRONG_CAPABILITY)}; ${cookieHeader(WRONG_CAPABILITY)}`,
    },
  ];

  it.each(cookieAuthCases)(
    "rejects $name on recovery and snapshot with 401 RECOVERY_AUTH_INVALID",
    async ({ cookie }) => {
      const seeded = await seedSession();
      const value = cookie();
      const options = value === null ? {} : { cookie: value };
      await expectTypedError(
        await callRecovery(seeded.sessionId, options),
        401,
        "RECOVERY_AUTH_INVALID",
      );
      await expectTypedError(
        await callSnapshot(seeded.sessionId, options),
        401,
        "RECOVERY_AUTH_INVALID",
      );
    },
  );

  it("rejects a cross-session recovery cookie on both endpoints and keeps each session's own cookie valid", async () => {
    const first = await seedSession();
    const second = await seedSession();
    await expectTypedError(
      await callRecovery(first.sessionId, {
        cookie: cookieHeader(second.cookieValue),
      }),
      401,
      "RECOVERY_AUTH_INVALID",
    );
    await expectTypedError(
      await callSnapshot(first.sessionId, {
        cookie: cookieHeader(second.cookieValue),
      }),
      401,
      "RECOVERY_AUTH_INVALID",
    );
    expect(
      (
        await callRecovery(first.sessionId, {
          cookie: cookieHeader(first.cookieValue),
        })
      ).status,
    ).toBe(200);
    expect(
      (
        await callSnapshot(second.sessionId, {
          cookie: cookieHeader(second.cookieValue),
        })
      ).status,
    ).toBe(200);
  });

  it("rejects a revoked recovery cookie on both endpoints with 401 RECOVERY_AUTH_INVALID", async () => {
    const seeded = await seedSession();
    const revoked =
      runtimeModule.recoveryAuthority.revokeCookie(seeded.sessionId);
    expect(revoked.ok).toBe(true);
    await expectTypedError(
      await callRecovery(seeded.sessionId, {
        cookie: cookieHeader(seeded.cookieValue),
      }),
      401,
      "RECOVERY_AUTH_INVALID",
    );
    await expectTypedError(
      await callSnapshot(seeded.sessionId, {
        cookie: cookieHeader(seeded.cookieValue),
      }),
      401,
      "RECOVERY_AUTH_INVALID",
    );
  });

  it("authenticates only the session-bound recovery cookie, never a query-string or body value", async () => {
    const seeded = await seedSession();
    const query = `?recovery=${encodeURIComponent(seeded.cookieValue)}&capability=${encodeURIComponent(seeded.capability)}`;
    await expectTypedError(
      await callRecovery(seeded.sessionId, { query }),
      401,
      "RECOVERY_AUTH_INVALID",
    );
    await expectTypedError(
      await callSnapshot(seeded.sessionId, { query }),
      401,
      "RECOVERY_AUTH_INVALID",
    );
  });

  it("rejects malformed read-only session ids and params with 400 MALFORMED_INPUT on both endpoints", async () => {
    const malformedIds: unknown[] = [
      "..",
      "a/b",
      "",
      "x".repeat(129),
      7,
      null,
      undefined,
    ];
    for (const id of malformedIds) {
      const context = { params: Promise.resolve({ id }) };
      const recoveryRequest = new Request(
        "https://rehearsal.test/api/sessions/x/recovery",
        { method: "POST" },
      );
      await expectTypedError(
        await recoveryRoute.POST(recoveryRequest, context as RecoveryContext),
        400,
        "MALFORMED_INPUT",
      );
      const snapshotRequest = new Request(
        "https://rehearsal.test/api/sessions/x/snapshot",
        { method: "GET" },
      );
      await expectTypedError(
        await snapshotRoute.GET(snapshotRequest, context as SnapshotContext),
        400,
        "MALFORMED_INPUT",
      );
    }
    const rejectedRecovery = await recoveryRoute.POST(
      new Request("https://rehearsal.test/api/sessions/x/recovery", {
        method: "POST",
      }),
      {
        params: Promise.reject(new Error(INTERNAL_DETAIL_MARKER)),
      } as RecoveryContext,
    );
    const result = await expectTypedError(
      rejectedRecovery,
      400,
      "MALFORMED_INPUT",
    );
    expect(result.text).not.toContain(INTERNAL_DETAIL_MARKER);
    const rejectedSnapshot = await snapshotRoute.GET(
      new Request("https://rehearsal.test/api/sessions/x/snapshot"),
      {
        params: Promise.reject(new Error(INTERNAL_DETAIL_MARKER)),
      } as SnapshotContext,
    );
    await expectTypedError(rejectedSnapshot, 400, "MALFORMED_INPUT");
  });

  it("rejects non-empty or malformed recovery bodies with 400 MALFORMED_INPUT and accepts an empty JSON object", async () => {
    const seeded = await seedSession();
    for (const body of [
      JSON.stringify({ capability: seeded.capability, topic: TOPIC_MARKER }),
      "not-json",
      "[]",
      JSON.stringify({ schema_version: "session.v1" }),
    ]) {
      const response = await callRecovery(seeded.sessionId, {
        cookie: cookieHeader(seeded.cookieValue),
        body,
      });
      const result = await expectTypedError(response, 400, "MALFORMED_INPUT");
      expect(result.text).not.toContain(seeded.capability);
      expect(result.text).not.toContain(TOPIC_MARKER);
    }
    const accepted = await callRecovery(seeded.sessionId, {
      cookie: cookieHeader(seeded.cookieValue),
      body: "{}",
    });
    expect(accepted.status).toBe(200);
    expect((await readJson(accepted)).headCapability).toBe(seeded.capability);
  });

  it("returns 404 SESSION_NOT_FOUND for an unknown session with a valid session-bound cookie on both endpoints", async () => {
    const sessionId = "chain-only-session";
    const issued = runtimeModule.capabilityChain.issueInitial(sessionId, {
      expiresAt: new Date(NOW_MS + 60_000).toISOString(),
    });
    if (!issued.ok) throw new Error(`expected chain seed, got ${issued.error}`);
    const cookie = await runtimeModule.recoveryAuthority.issueCookie(sessionId);
    if (!cookie.ok) throw new Error(`expected cookie seed, got ${cookie.error}`);
    await expectTypedError(
      await callRecovery(sessionId, { cookie: cookieHeader(cookie.value) }),
      404,
      "SESSION_NOT_FOUND",
    );
    await expectTypedError(
      await callSnapshot(sessionId, { cookie: cookieHeader(cookie.value) }),
      404,
      "SESSION_NOT_FOUND",
    );
  });

  it("returns 410 SESSION_LOST after process loss on both endpoints", async () => {
    const seeded = await seedSession();
    const epoch = runtimeModule.sessionRepository.simulateProcessLoss();
    expect(epoch).toBe(1);
    await expectTypedError(
      await callRecovery(seeded.sessionId, {
        cookie: cookieHeader(seeded.cookieValue),
      }),
      410,
      "SESSION_LOST",
    );
    await expectTypedError(
      await callSnapshot(seeded.sessionId, {
        cookie: cookieHeader(seeded.cookieValue),
      }),
      410,
      "SESSION_LOST",
    );
  });

  it("returns 410 SESSION_EXPIRED when the session expires while the recovery cookie is still valid", async () => {
    const seeded = await seedSession({
      sessionExpiresAt: new Date(NOW_MS + 1_000).toISOString(),
      chainExpiresAt: new Date(NOW_MS + 60_000).toISOString(),
    });
    setNow(NOW_MS + 2_000);
    await expectTypedError(
      await callRecovery(seeded.sessionId, {
        cookie: cookieHeader(seeded.cookieValue),
      }),
      410,
      "SESSION_EXPIRED",
    );
    await expectTypedError(
      await callSnapshot(seeded.sessionId, {
        cookie: cookieHeader(seeded.cookieValue),
      }),
      410,
      "SESSION_EXPIRED",
    );
  });

  it("F-03 — stale capability authority is rejected and snapshot reports the authoritative generation state", async () => {
    const seeded = await seedSession();
    const started = await postLifecycle(
      seeded.sessionId,
      mutationBody(seeded.capability, "start"),
    );
    const startedBody = await readJson(started);
    expect(started.status).toBe(200);
    const successor = requireString(startedBody.successor, "successor");
    await expectTypedError(
      await postLifecycle(
        seeded.sessionId,
        mutationBody(seeded.capability, "end"),
      ),
      409,
      "CAPABILITY_CONSUMED",
    );
    expect(currentSession(seeded.sessionId).authorizationGeneration).toBe(2);
    const snapshot = await callSnapshot(seeded.sessionId, {
      cookie: cookieHeader(seeded.cookieValue),
    });
    const body = await readJson(snapshot);
    expect(snapshot.status).toBe(200);
    expect(body.phase).toBe("active");
    expect(body.chainEpoch).toBe(1);
    expect("headCapability" in body).toBe(false);
    expect(JSON.stringify(body)).not.toContain(successor);
    expect(JSON.stringify(body)).not.toContain(seeded.capability);
  });

  it("F-10 — report-ready state is surfaced only after committed evaluation success and exposes no report content", async () => {
    const seeded = await seedSession();
    requireTransition(seeded.sessionId, "end");
    requireTransition(seeded.sessionId, "provider_stop_confirmed");
    requireTransition(seeded.sessionId, "settle");
    requireTransition(seeded.sessionId, "request_evaluation");
    const before = await readJson(
      await callSnapshot(seeded.sessionId, {
        cookie: cookieHeader(seeded.cookieValue),
      }),
    );
    expect(before.phase).toBe("evaluating");
    expect(collectKeys(before).has("reportId")).toBe(false);
    requireTransition(seeded.sessionId, "evaluation_succeeded");
    const after = await readJson(
      await callSnapshot(seeded.sessionId, {
        cookie: cookieHeader(seeded.cookieValue),
      }),
    );
    expect(after.phase).toBe("report_ready");
    expect(after.settlementState).toBe("settled");
    expect(after.allowedNextActions).toEqual([]);
    const keys = collectKeys(after);
    for (const forbidden of [
      "reportId",
      "strengths",
      "opportunities",
      "nextActions",
      "limitations",
      "fairnessBoundary",
      "rehearsalDisclaimer",
    ]) {
      expect(keys.has(forbidden)).toBe(false);
    }
  });

  it("N-07 — expiry is deterministic under the injected clock and recovery or retry never extends expiresAt", async () => {
    const sessionExpiresAtMs = NOW_MS + 2 * 60 * 60 * 1000;
    const chainExpiresAtMs = NOW_MS + 3 * 60 * 60 * 1000;
    const expectedExpiresAt = new Date(sessionExpiresAtMs).toISOString();
    const seeded = await seedSession({
      sessionExpiresAt: expectedExpiresAt,
      chainExpiresAt: new Date(chainExpiresAtMs).toISOString(),
    });

    setNow(NOW_MS + 60 * 60 * 1000);
    const recovered = await readJson(
      await callRecovery(seeded.sessionId, {
        cookie: cookieHeader(seeded.cookieValue),
      }),
    );
    expect(recovered.expiresAt).toBe(expectedExpiresAt);

    requireTransition(seeded.sessionId, "end");
    requireTransition(seeded.sessionId, "provider_stop_confirmed");
    requireTransition(seeded.sessionId, "settle");
    const requested = await postLifecycle(
      seeded.sessionId,
      mutationBody(seeded.capability, "request_evaluation"),
    );
    const requestedBody = await readJson(requested);
    expect(requested.status).toBe(200);
    const evalCapability = requireString(requestedBody.successor, "successor");
    requireTransition(seeded.sessionId, "evaluation_failed");
    const retried = await postLifecycle(
      seeded.sessionId,
      mutationBody(evalCapability, "retry_evaluation"),
    );
    const retriedBody = await readJson(retried);
    expect(retried.status).toBe(200);
    expect(retriedBody.phase).toBe("evaluating");
    const snapshot = await readJson(
      await callSnapshot(seeded.sessionId, {
        cookie: cookieHeader(seeded.cookieValue),
      }),
    );
    expect(snapshot.expiresAt).toBe(expectedExpiresAt);
    expect(snapshot.retryCount).toBe(1);

    const finalCapability = requireString(retriedBody.successor, "successor");
    setNow(sessionExpiresAtMs);
    await expectTypedError(
      await callRecovery(seeded.sessionId, {
        cookie: cookieHeader(seeded.cookieValue),
      }),
      410,
      "SESSION_EXPIRED",
    );
    await expectTypedError(
      await callSnapshot(seeded.sessionId, {
        cookie: cookieHeader(seeded.cookieValue),
      }),
      410,
      "SESSION_EXPIRED",
    );
    await expectTypedError(
      await postLifecycle(
        seeded.sessionId,
        mutationBody(finalCapability, "end"),
      ),
      410,
      "SESSION_EXPIRED",
    );
  });

  it("N-05 — recovery and snapshot enforce separate 10/min and 12/min per-session limits that survive header spoofing and reset on the next window", async () => {
    const seeded = await seedSession();
    for (let index = 0; index < 10; index += 1) {
      const response = await callRecovery(seeded.sessionId, {
        headers: { "x-forwarded-for": `198.51.100.${index + 1}` },
      });
      expect(response.status).toBe(401);
    }
    await expectTypedError(
      await callRecovery(seeded.sessionId, {
        cookie: cookieHeader(seeded.cookieValue),
      }),
      429,
      "RECOVERY_RATE_LIMITED",
    );

    for (let index = 0; index < 12; index += 1) {
      const response = await callSnapshot(seeded.sessionId, {
        headers: { "x-forwarded-for": `198.51.100.${index + 1}` },
      });
      expect(response.status).toBe(401);
    }
    await expectTypedError(
      await callSnapshot(seeded.sessionId, {
        cookie: cookieHeader(seeded.cookieValue),
      }),
      429,
      "RECOVERY_RATE_LIMITED",
    );

    const other = await seedSession();
    expect(
      (
        await callRecovery(other.sessionId, {
          cookie: cookieHeader(other.cookieValue),
        })
      ).status,
    ).toBe(200);

    setNow(NOW_MS + WINDOW_MS);
    expect(
      (
        await callRecovery(seeded.sessionId, {
          cookie: cookieHeader(seeded.cookieValue),
        })
      ).status,
    ).toBe(200);
    expect(
      (
        await callSnapshot(seeded.sessionId, {
          cookie: cookieHeader(seeded.cookieValue),
        })
      ).status,
    ).toBe(200);
  });

  it("N-05 — recovery and snapshot honor an injected deterministic key resolver and fall back to the session id", async () => {
    const first = await seedSession();
    const second = await seedSession();
    setRecoveryResolver(() => "shared-recovery");
    for (let index = 0; index < 10; index += 1) {
      expect(
        (await callRecovery(first.sessionId, {})).status,
      ).toBe(401);
    }
    await expectTypedError(
      await callRecovery(second.sessionId, {
        cookie: cookieHeader(second.cookieValue),
      }),
      429,
      "RECOVERY_RATE_LIMITED",
    );
    setRecoveryResolver(() => "other-recovery");
    expect(
      (
        await callRecovery(second.sessionId, {
          cookie: cookieHeader(second.cookieValue),
        })
      ).status,
    ).toBe(200);

    const third = await seedSession();
    setRecoveryResolver(() => "");
    for (let index = 0; index < 10; index += 1) {
      expect((await callRecovery(third.sessionId, {})).status).toBe(401);
    }
    await expectTypedError(
      await callRecovery(third.sessionId, {
        cookie: cookieHeader(third.cookieValue),
      }),
      429,
      "RECOVERY_RATE_LIMITED",
    );

    setSnapshotResolver(() => "shared-snapshot");
    for (let index = 0; index < 12; index += 1) {
      expect((await callSnapshot(first.sessionId, {})).status).toBe(401);
    }
    await expectTypedError(
      await callSnapshot(second.sessionId, {
        cookie: cookieHeader(second.cookieValue),
      }),
      429,
      "RECOVERY_RATE_LIMITED",
    );
  });

  it("N-08 — offline end-to-end recovery of a usable head capability after a lost lifecycle acknowledgement", async () => {
    const fetchSpy = vi.spyOn(globalThis, "fetch");
    const consoleSpy = vi.spyOn(console, "error");
    const createdResponse = await postCreate({
      body: JSON.stringify(validCreateBody({ topic: TOPIC_MARKER })),
    });
    expect(createdResponse.status).toBe(201);
    const created = await readJson(createdResponse);
    const sessionId = requireString(created.sessionId, "sessionId");
    const firstCapability = requireString(created.capability, "capability");
    const cookie = parseSetCookie(createdResponse);

    // The lifecycle acknowledgement is discarded: its successor is never read.
    const lostAcknowledgement = await postLifecycle(
      sessionId,
      mutationBody(firstCapability, "start"),
    );
    expect(lostAcknowledgement.status).toBe(200);

    const consumeCallsBeforeRecovery = consumeSpy.mock.calls.length;
    const recoveryResponse = await callRecovery(sessionId, {
      cookie: cookieHeader(cookie.value),
    });
    const recovered = await readJson(recoveryResponse);
    expect(recoveryResponse.status).toBe(200);
    expect(recovered.phase).toBe("active");
    expect(recovered.chainEpoch).toBe(1);
    const recoveredHead = requireString(
      recovered.headCapability,
      "headCapability",
    );
    expect(recoveredHead).toMatch(TOKEN_PATTERN);
    expect(recoveredHead).not.toBe(firstCapability);
    expect(recovered.allowedNextActions).toEqual(["end"]);
    expect(consumeSpy.mock.calls.length).toBe(consumeCallsBeforeRecovery);

    const endResponse = await postLifecycle(
      sessionId,
      mutationBody(recoveredHead, "end"),
    );
    const ended = await readJson(endResponse);
    expect(endResponse.status).toBe(200);
    expect(ended.phase).toBe("ending");
    const endSuccessor = requireString(ended.successor, "successor");
    expect(endSuccessor).toMatch(TOKEN_PATTERN);
    expect(endSuccessor).not.toBe(recoveredHead);
    expect(currentSession(sessionId).phase).toBe("ending");
    expect(JSON.stringify(created)).not.toContain(TOPIC_MARKER);
    expect(fetchSpy).not.toHaveBeenCalled();
    expect(consoleSpy).not.toHaveBeenCalled();
  });

  it("N-06 — route responses, error envelopes and captured logs expose zero provider authority, capability, recovery-cookie, topic or internal-detail leakage", async () => {
    const consoleSpies = [
      vi.spyOn(console, "log"),
      vi.spyOn(console, "info"),
      vi.spyOn(console, "warn"),
      vi.spyOn(console, "error"),
      vi.spyOn(console, "debug"),
      vi.spyOn(console, "trace"),
    ];
    const stdoutSpy = vi.spyOn(process.stdout, "write");
    const stderrSpy = vi.spyOn(process.stderr, "write");
    const fetchSpy = vi.spyOn(globalThis, "fetch");

    const forbiddenValues = new Set<string>();
    const assertCleanError = async (
      response: Response,
      status: number,
      code: string,
    ): Promise<void> => {
      const result = await expectTypedError(response, status, code);
      for (const value of forbiddenValues) {
        expect(result.text).not.toContain(value);
        for (const headerValue of response.headers.values()) {
          expect(headerValue).not.toContain(value);
        }
        expect(response.url).not.toContain(value);
      }
    };

    const createResponse = await postCreate({
      body: JSON.stringify(validCreateBody({ topic: TOPIC_MARKER })),
    });
    const created = await readJson(createResponse);
    expect(createResponse.status).toBe(201);
    const sessionId = requireString(created.sessionId, "sessionId");
    const capability = requireString(created.capability, "capability");
    const cookie = parseSetCookie(createResponse);
    forbiddenValues.add(TOPIC_MARKER);
    forbiddenValues.add(INTERNAL_DETAIL_MARKER);
    forbiddenValues.add(capability);
    forbiddenValues.add(cookie.value);
    expect(JSON.stringify(created)).not.toContain(cookie.value);
    expect(cookie.raw).not.toContain(capability);

    const malformed = await postCreate({
      body: JSON.stringify(
        validCreateBody({ topic: TOPIC_MARKER, unexpected: true }),
      ),
    });
    await assertCleanError(malformed, 400, "MALFORMED_INPUT");

    verifierDecision = (_input, now, window) =>
      supportedDecision(now, window, {
        state: "blocked",
        capturePermitted: false,
        reasonCodes: ["SIG_INVALID"],
      });
    const blocked = await postCreate({
      body: JSON.stringify(validCreateBody({ topic: TOPIC_MARKER })),
    });
    await assertCleanError(blocked, 409, "READINESS_BLOCKED");
    verifierDecision = (_input, now, window) => supportedDecision(now, window);

    const malformedLifecycle = await postLifecycle(sessionId, {
      schema_version: "session.v1",
      capability,
      action: "pause",
    });
    await assertCleanError(malformedLifecycle, 400, "MALFORMED_INPUT");

    const other = await seedSession();
    const crossSession = await postLifecycle(
      other.sessionId,
      mutationBody(capability, "start"),
    );
    await assertCleanError(crossSession, 403, "CAPABILITY_CROSS_SESSION");

    const accepted = await postLifecycle(
      sessionId,
      mutationBody(capability, "start"),
    );
    const acceptedBody = await readJson(accepted);
    expect(accepted.status).toBe(200);
    const successor = requireString(acceptedBody.successor, "successor");
    forbiddenValues.add(successor);
    const replay = await postLifecycle(
      sessionId,
      mutationBody(capability, "end"),
    );
    await assertCleanError(replay, 409, "CAPABILITY_CONSUMED");

    const badRecovery = await callRecovery(sessionId, {
      cookie: cookieHeader(WRONG_CAPABILITY),
    });
    await assertCleanError(badRecovery, 401, "RECOVERY_AUTH_INVALID");
    const badSnapshot = await callSnapshot(sessionId, {
      cookie: cookieHeader(WRONG_CAPABILITY),
    });
    await assertCleanError(badSnapshot, 401, "RECOVERY_AUTH_INVALID");
    const badBody = await callRecovery(sessionId, {
      cookie: cookieHeader(cookie.value),
      body: JSON.stringify({ capability, topic: TOPIC_MARKER }),
    });
    await assertCleanError(badBody, 400, "MALFORMED_INPUT");

    verifierDecision = () => {
      throw new Error(INTERNAL_DETAIL_MARKER);
    };
    const failed = await postCreate({
      body: JSON.stringify(validCreateBody({ topic: TOPIC_MARKER })),
    });
    await assertCleanError(failed, 500, "READINESS_VERIFIER_FAILED");
    verifierDecision = (_input, now, window) => supportedDecision(now, window);

    for (const spy of consoleSpies) expect(spy).not.toHaveBeenCalled();
    expect(stdoutSpy).not.toHaveBeenCalled();
    expect(stderrSpy).not.toHaveBeenCalled();
    expect(fetchSpy).not.toHaveBeenCalled();
  });

  it("F-07 — session routes expose no provider authority, secret, or non-allowlisted response field", async () => {
    verifierDecision = (_input, now, window) =>
      ({
        ...supportedDecision(now, window),
        providerAuthority: "provider-authority-marker",
        attestationSignature: "signature-marker",
      }) as unknown as ReadinessVerificationDecision;
    const assertNoForbiddenKeys = (body: unknown): void => {
      const keys = collectKeys(body);
      for (const key of FORBIDDEN_RESPONSE_KEYS) {
        expect(keys.has(key)).toBe(false);
      }
    };

    const createdResponse = await postCreate({
      body: JSON.stringify(validCreateBody({ topic: TOPIC_MARKER })),
    });
    const created = await readJson(createdResponse);
    expect(createdResponse.status).toBe(201);
    expect(Object.keys(created).sort()).toEqual(
      [...CREATE_RESPONSE_KEYS].sort(),
    );
    assertNoForbiddenKeys(created);
    expect(JSON.stringify(created)).not.toContain("provider-authority-marker");
    expect(JSON.stringify(created)).not.toContain("signature-marker");
    const sessionId = requireString(created.sessionId, "sessionId");
    const capability = requireString(created.capability, "capability");
    const cookie = parseSetCookie(createdResponse);

    const started = await postLifecycle(
      sessionId,
      mutationBody(capability, "start"),
    );
    const startedBody = await readJson(started);
    expect(started.status).toBe(200);
    expect(Object.keys(startedBody).sort()).toEqual(
      [...LIFECYCLE_RESPONSE_KEYS].sort(),
    );
    assertNoForbiddenKeys(startedBody);

    const recovery = await callRecovery(sessionId, {
      cookie: cookieHeader(cookie.value),
    });
    const recoveryBody = await readJson(recovery);
    expect(recovery.status).toBe(200);
    expect(Object.keys(recoveryBody).sort()).toEqual(
      [...RECOVERY_VIEW_KEYS].sort(),
    );
    assertNoForbiddenKeys(recoveryBody);

    const snapshot = await callSnapshot(sessionId, {
      cookie: cookieHeader(cookie.value),
    });
    const snapshotBody = await readJson(snapshot);
    expect(snapshot.status).toBe(200);
    expect(Object.keys(snapshotBody).sort()).toEqual(
      [...SNAPSHOT_KEYS].sort(),
    );
    assertNoForbiddenKeys(snapshotBody);

    expect(JSON.stringify(recoveryBody)).not.toContain(cookie.value);
    expect(JSON.stringify(snapshotBody)).not.toContain(capability);
    expect(JSON.stringify(snapshotBody)).not.toContain(cookie.value);
    for (const response of [started, recovery, snapshot]) {
      for (const [name, value] of response.headers.entries()) {
        if (name === "set-cookie") continue;
        expect(value).not.toContain(cookie.value);
        expect(value).not.toContain(capability);
      }
      expect(response.url).not.toContain(cookie.value);
      expect(response.url).not.toContain(capability);
    }
  });
});
