/**
 * Rehearsal v5 — deterministic route test harness (MAMBO-57569-03-F4).
 *
 * Builds isolated session runtimes with injected deterministic readiness,
 * evaluator, clock, scheduler, tariff registry, and provider-transport stubs.
 * No network, credential, browser API, or process-global singleton is used.
 */

import {
  NO_STORE_CACHE_CONTROL,
  SETTLEMENT_GRACE_SECONDS,
} from "../../../../lib/contracts";
import type {
  AllowedLogEvent,
  ApiResponse,
  Clock,
  Evaluator,
  EvidenceRecord,
  Logger,
  MetricName,
  Metrics,
  ProviderAdapter,
  ProviderOpenRequest,
  ProviderTransport,
  ProviderTransportRelayResult,
  ProviderTransportSession,
  ProviderUsageEvent,
  ReadinessDecision,
  ReadinessVerifier,
  ReadinessVerifyInput,
  RelayAcceptedResponse,
  RelayEnvelope,
  RecoveryResponse,
  ReportRecord,
  SessionCommandResponse,
  SessionCreationResponse,
  SessionId,
  SettledOrReleasedSession,
  SnapshotResponse,
} from "../../../../lib/contracts";
import { createProviderAdapter } from "../../../../lib/relay";
import {
  RECOVERY_COOKIE_NAME,
  SESSION_COOKIE_NAME,
} from "../../../../lib/session/cookies";
import { ManualScheduler } from "../../../../lib/session/scheduler";
import type { Scheduler } from "../../../../lib/session/scheduler";
import { InMemoryTariffRegistry } from "../../../../lib/spend";
import type { TariffRecord } from "../../../../lib/spend";
import { createSessionRouteHandlers } from "../_lib/handler";
import type { SessionRouteHandlers } from "../_lib/handler";
import { createSessionRuntime } from "../_lib/runtime";
import type {
  SessionRuntime,
  SessionRuntimeOptions,
  SessionRuntimePorts,
} from "../_lib/runtime";

export const NOW = new Date("2026-03-02T09:00:00.000Z");
export const TARIFF_ID = "rehearsal-tariff-2026-03-01";
export const TARIFF_EFFECTIVE_DATE = "2026-03-01";
export const TEST_SESSION_ORIGIN = "https://rehearsal.test";

export const DEFAULT_TARIFFS: readonly TariffRecord[] = [
  {
    tariffId: TARIFF_ID,
    effectiveDate: TARIFF_EFFECTIVE_DATE,
    supersededOn: null,
    modalities: ["audio", "visual"],
  },
];

export interface MutableClock {
  readonly clock: Clock;
  advance(ms: number): void;
  set(date: Date): void;
}

export function createMutableClock(initial: Date = NOW): MutableClock {
  let current = initial;
  return {
    clock: { nowServer: () => new Date(current) },
    advance(ms: number) {
      current = new Date(current.getTime() + ms);
    },
    set(date: Date) {
      current = new Date(date.getTime());
    },
  };
}

export function requiredWindowSeconds(durationMinutes: number): number {
  return durationMinutes * 60 + SETTLEMENT_GRACE_SECONDS;
}

export function makeReadinessDecision(
  durationMinutes: number,
  now: Date,
  overrides: Partial<ReadinessDecision> = {},
): ReadinessDecision {
  const windowSeconds = requiredWindowSeconds(durationMinutes);
  return {
    capturePermitted: true,
    reason: "supported",
    checkedAtServer: now.toISOString(),
    validUntilServer: new Date(now.getTime() + windowSeconds * 1000).toISOString(),
    operatingWindowSeconds: windowSeconds,
    ...overrides,
  };
}

export function makeBlockedReadinessDecision(
  now: Date,
  reason: ReadinessDecision["reason"] = "attestation_too_old",
): ReadinessDecision {
  return {
    capturePermitted: false,
    reason,
    checkedAtServer: now.toISOString(),
    validUntilServer: now.toISOString(),
    operatingWindowSeconds: 0,
  };
}

export type ReadinessBehavior = (input: ReadinessVerifyInput) => ReadinessDecision;

export interface StubReadiness {
  readonly verifier: ReadinessVerifier;
  readonly calls: ReadinessVerifyInput[];
}

export function createStubReadinessVerifier(
  behavior?: ReadinessBehavior,
): StubReadiness {
  const calls: ReadinessVerifyInput[] = [];
  const verifier: ReadinessVerifier = {
    verify(input: ReadinessVerifyInput): ReadinessDecision {
      calls.push(input);
      return behavior === undefined
        ? makeReadinessDecision(input.durationMinutes, input.serverNow)
        : behavior(input);
    },
  };
  return { verifier, calls };
}

export interface ProviderTransportCallLog {
  readonly open: ProviderOpenRequest[];
  readonly relay: Array<{
    readonly session: ProviderTransportSession;
    readonly envelope: RelayEnvelope;
  }>;
  readonly close: ProviderTransportSession[];
  readonly observeUsage: ProviderTransportSession[];
}

export interface FakeProviderTransportOptions {
  readonly open?: (
    request: ProviderOpenRequest,
  ) => Promise<ProviderTransportSession>;
  readonly relay?: (
    session: ProviderTransportSession,
    envelope: RelayEnvelope,
  ) => Promise<ProviderTransportRelayResult>;
  readonly close?: (session: ProviderTransportSession) => Promise<void>;
  readonly observeUsage?: (
    session: ProviderTransportSession,
  ) => Promise<ProviderUsageEvent[]>;
}

function cloneEnvelope(envelope: RelayEnvelope): RelayEnvelope {
  return {
    kind: envelope.kind,
    sourceKind: envelope.sourceKind,
    authorizationGeneration: envelope.authorizationGeneration,
    sequence: envelope.sequence,
    payload: {
      mimeType: envelope.payload.mimeType,
      data: envelope.payload.data,
    },
  };
}

export function createFakeProviderTransport(
  options: FakeProviderTransportOptions = {},
): {
  readonly transport: ProviderTransport;
  readonly calls: ProviderTransportCallLog;
} {
  const calls: ProviderTransportCallLog = {
    open: [],
    relay: [],
    close: [],
    observeUsage: [],
  };
  const transport: ProviderTransport = {
    async open(
      request: ProviderOpenRequest,
    ): Promise<ProviderTransportSession> {
      calls.open.push({
        sessionId: request.sessionId,
        modalities: [...request.modalities],
      });
      if (options.open !== undefined) {
        return options.open(request);
      }
      return {
        providerSessionId: `provider-session-fixture-${calls.open.length}`,
        connectionState: "connected",
      };
    },
    async relay(
      session: ProviderTransportSession,
      envelope: RelayEnvelope,
    ): Promise<ProviderTransportRelayResult> {
      calls.relay.push({
        session: { ...session },
        envelope: cloneEnvelope(envelope),
      });
      if (options.relay !== undefined) {
        return options.relay(session, envelope);
      }
      return { accepted: true, connectionState: "connected" };
    },
    async close(session: ProviderTransportSession): Promise<void> {
      calls.close.push({ ...session });
      if (options.close !== undefined) {
        await options.close(session);
      }
    },
    async observeUsage(
      session: ProviderTransportSession,
    ): Promise<ProviderUsageEvent[]> {
      calls.observeUsage.push({ ...session });
      if (options.observeUsage !== undefined) {
        return options.observeUsage(session);
      }
      return [];
    },
  };
  return { transport, calls };
}

export interface RecordingLogger {
  readonly logger: Logger;
  readonly events: AllowedLogEvent[];
  serialized(): string;
}

export function createRecordingLogger(): RecordingLogger {
  const events: AllowedLogEvent[] = [];
  const logger: Logger = {
    log(event: AllowedLogEvent): void {
      events.push(structuredClone(event));
    },
  };
  return {
    logger,
    events,
    serialized: () => JSON.stringify(events),
  };
}

export interface RecordingMetrics {
  readonly metrics: Metrics;
  readonly samples: Array<{ readonly name: MetricName; readonly value: number }>;
  serialized(): string;
}

export function createRecordingMetrics(): RecordingMetrics {
  const samples: Array<{ name: MetricName; value: number }> = [];
  const metrics: Metrics = {
    record(name: MetricName, value: number): void {
      samples.push({ name, value });
    },
  };
  return {
    metrics,
    samples,
    serialized: () => JSON.stringify(samples),
  };
}

export interface StubEvaluator {
  readonly evaluator: Evaluator;
  readonly calls: Array<{
    readonly session: SettledOrReleasedSession;
    readonly evidence: EvidenceRecord[];
  }>;
}

export function createStubEvaluator(
  behavior: "report" | "throw" = "report",
): StubEvaluator {
  const calls: Array<{
    session: SettledOrReleasedSession;
    evidence: EvidenceRecord[];
  }> = [];
  const evaluator: Evaluator = {
    async evaluate(session, evidence): Promise<ReportRecord> {
      calls.push({ session, evidence: [...evidence] });
      if (behavior === "throw") {
        throw new Error("evaluator fixture failure");
      }
      return {
        reportId: `report-fixture-${calls.length}`,
        sessionId: session.sessionId,
        createdAtServer: NOW.toISOString(),
        expiresAtServer: new Date(
          NOW.getTime() + 24 * 60 * 60 * 1000,
        ).toISOString(),
        strengths: [],
        opportunities: [],
        nextActions: [],
        limitations: ["No optional visual context was available."],
        fairnessBoundary: "Rehearsal feedback only.",
        rehearsalOnlyDisclaimer: "This is a rehearsal, not a hiring decision.",
      };
    },
  };
  return { evaluator, calls };
}

export function createStubEvidenceReader(): {
  readonly reader: { list(sessionId: SessionId): EvidenceRecord[] };
} {
  const expiresAtServer = new Date(
    NOW.getTime() + 24 * 60 * 60 * 1000,
  ).toISOString();
  return {
    reader: {
      list(sessionId: SessionId): EvidenceRecord[] {
        return [
          {
            evidenceId: `evidence-fixture-${sessionId}`,
            sessionId,
            kind: "lifecycle_event",
            event: "session_started",
            recordedAtServer: NOW.toISOString(),
            expiresAtServer,
          },
        ];
      },
    },
  };
}

export interface RouteTestRuntimeOptions {
  readonly now?: Date;
  readonly readiness?: ReadinessBehavior;
  readonly readinessVerifier?: ReadinessVerifier;
  readonly evaluator?: Evaluator;
  readonly evidenceReader?: { list(sessionId: SessionId): EvidenceRecord[] };
  readonly tariffRecords?: readonly TariffRecord[];
  readonly processEpoch?: string;
  readonly generateSessionId?: () => SessionId;
  readonly maxSessionTtlMs?: number;
  readonly providerTransportOptions?: FakeProviderTransportOptions;
  readonly logger?: Logger;
  readonly metrics?: Metrics;
}

export interface RouteTestHarness {
  readonly runtime: SessionRuntime;
  readonly ports: SessionRuntimePorts;
  readonly time: MutableClock;
  readonly scheduler: Scheduler;
  readonly readiness: StubReadiness;
  readonly evaluator: StubEvaluator;
  readonly providerAdapter: ProviderAdapter;
  readonly providerTransport: ProviderTransport;
  readonly transportCalls: ProviderTransportCallLog;
  readonly logger: RecordingLogger;
  readonly metrics: RecordingMetrics;
  readonly tariffRegistry: InMemoryTariffRegistry;
  readonly handlers: SessionRouteHandlers;
}

/**
 * Creates one isolated composed runtime and all five route handlers over it.
 */
export function createRouteTestRuntime(
  options: RouteTestRuntimeOptions = {},
): RouteTestHarness {
  const time = createMutableClock(options.now ?? NOW);
  const scheduler = new ManualScheduler(time.clock);
  const readiness =
    options.readinessVerifier === undefined
      ? createStubReadinessVerifier(options.readiness)
      : { verifier: options.readinessVerifier, calls: [] as ReadinessVerifyInput[] };
  const evaluatorBundle =
    options.evaluator === undefined
      ? createStubEvaluator()
      : { evaluator: options.evaluator, calls: [] as StubEvaluator["calls"] };
  const logger = createRecordingLogger();
  const metrics = createRecordingMetrics();
  const transportBundle = createFakeProviderTransport(
    options.providerTransportOptions,
  );
  const providerAdapter = createProviderAdapter(
    "deterministic_test",
    transportBundle.transport,
    {
      readinessVerifier: readiness.verifier,
      bindingContext: {
        organizationId: "org-fixture",
        projectId: "project-fixture",
        modelId: "gpt-realtime",
        transport: "server-owned-websocket.v1",
      },
      supportedModalities: ["audio", "visual"],
    },
  );
  const tariffRegistry = new InMemoryTariffRegistry(
    options.tariffRecords ?? DEFAULT_TARIFFS,
  );

  const ports: SessionRuntimePorts = {
    readinessVerifier: readiness.verifier,
    evaluator: evaluatorBundle.evaluator,
    providerAdapter,
    logger: options.logger ?? logger.logger,
    metrics: options.metrics ?? metrics.metrics,
  };
  const runtimeOptions: SessionRuntimeOptions = {
    clock: time.clock,
    scheduler,
    tariffRegistry,
    evidenceReader: options.evidenceReader,
    processEpoch: options.processEpoch,
    generateSessionId: options.generateSessionId,
    maxSessionTtlMs: options.maxSessionTtlMs,
  };
  const runtime = createSessionRuntime(ports, runtimeOptions);
  const handlers = createSessionRouteHandlers({
    resolveRuntime: () => runtime,
  });

  return {
    runtime,
    ports,
    time,
    scheduler,
    readiness,
    evaluator: evaluatorBundle,
    providerAdapter,
    providerTransport: transportBundle.transport,
    transportCalls: transportBundle.calls,
    logger,
    metrics,
    tariffRegistry,
    handlers,
  };
}

export interface RequestOptions {
  readonly path: string;
  readonly method?: string;
  readonly body?: unknown;
  readonly cookie?: string;
  readonly headers?: Record<string, string>;
}

export function buildRequest(options: RequestOptions): Request {
  const headers: Record<string, string> = { ...options.headers };
  if (options.cookie !== undefined) {
    headers.cookie = options.cookie;
  }
  const init: RequestInit = {
    method: options.method ?? "GET",
    headers,
  };
  if (Object.prototype.hasOwnProperty.call(options, "body")) {
    const rawBody = options.body;
    init.body =
      typeof rawBody === "string" ? rawBody : JSON.stringify(rawBody);
  }
  return new Request(`${TEST_SESSION_ORIGIN}${options.path}`, init);
}

export function setCookieHeaders(response: Response): string[] {
  const headers = response.headers as Headers & {
    getSetCookie?: () => string[];
  };
  if (typeof headers.getSetCookie === "function") {
    return headers.getSetCookie();
  }
  const raw = response.headers.get("set-cookie");
  return raw === null ? [] : [raw];
}

function cookieValueFromSetCookies(
  setCookies: readonly string[],
  name: string,
): string {
  const header = setCookies.find((candidate) =>
    candidate.startsWith(`${name}=`),
  );
  if (header === undefined) {
    throw new Error(`Missing ${name} Set-Cookie header in test response`);
  }
  const pair = header.split(";")[0];
  return pair.slice(name.length + 1);
}

export function extractSessionCookies(response: Response): {
  readonly session: string;
  readonly recovery: string;
} {
  const setCookies = setCookieHeaders(response);
  return {
    session: cookieValueFromSetCookies(setCookies, SESSION_COOKIE_NAME),
    recovery: cookieValueFromSetCookies(setCookies, RECOVERY_COOKIE_NAME),
  };
}

export function buildCookieHeader(
  sessionValue?: string,
  recoveryValue?: string,
): string {
  const parts: string[] = [];
  if (sessionValue !== undefined) {
    parts.push(`${SESSION_COOKIE_NAME}=${sessionValue}`);
  }
  if (recoveryValue !== undefined) {
    parts.push(`${RECOVERY_COOKIE_NAME}=${recoveryValue}`);
  }
  return parts.join("; ");
}

export async function readEnvelope<T>(
  response: Response,
): Promise<ApiResponse<T>> {
  return (await response.json()) as ApiResponse<T>;
}

export function expectNoStore(response: Response): void {
  if (response.headers.get("Cache-Control") !== NO_STORE_CACHE_CONTROL) {
    throw new Error(
      `Expected Cache-Control ${NO_STORE_CACHE_CONTROL}, got ${response.headers.get("Cache-Control")}`,
    );
  }
}

export const DEFAULT_CREATION_REQUEST = {
  topic: "placeholder-topic",
  preset: "placeholder-preset",
  durationMinutes: 10,
  spendCapDollars: 3,
  cameraSelected: true,
  screenSelected: false,
} as const;

export interface CreatedSessionFacts {
  readonly sessionId: SessionId;
  readonly capability: string;
  readonly sessionCookie: string;
  readonly recoveryCookie: string;
  readonly response: SessionCreationResponse;
  readonly setCookies: string[];
}

export async function createSessionThroughRoute(
  harness: RouteTestHarness,
  overrides: Record<string, unknown> = {},
): Promise<CreatedSessionFacts> {
  const request = buildRequest({
    path: "/api/sessions",
    method: "POST",
    body: { ...DEFAULT_CREATION_REQUEST, ...overrides },
  });
  const response = await harness.handlers.createSession(request);
  if (response.status !== 200) {
    throw new Error(
      `Expected session creation 200, got ${response.status}: ${await response.text()}`,
    );
  }
  const envelope = await readEnvelope<SessionCreationResponse>(response);
  if (!envelope.ok) {
    throw new Error(`Expected success envelope, got ${envelope.error.code}`);
  }
  const cookies = extractSessionCookies(response);
  return {
    sessionId: envelope.data.sessionId,
    capability: envelope.data.capability,
    sessionCookie: cookies.session,
    recoveryCookie: cookies.recovery,
    response: envelope.data,
    setCookies: setCookieHeaders(response),
  };
}

export interface UsageEventOverrides {
  readonly providerEventId?: string;
  readonly modality?: ProviderUsageEvent["modality"];
  readonly chargeUsd?: number;
  readonly occurredAtServer?: string;
}

let usageSequence = 0;

export function makeUsageEvent(
  sessionId: SessionId,
  overrides: UsageEventOverrides = {},
): ProviderUsageEvent {
  usageSequence += 1;
  return {
    providerEventId:
      overrides.providerEventId ?? `provider-event-fixture-${usageSequence}`,
    sessionId,
    modality: overrides.modality ?? "audio",
    tariffId: TARIFF_ID,
    tariffEffectiveDate: TARIFF_EFFECTIVE_DATE,
    occurredAtServer: overrides.occurredAtServer ?? NOW.toISOString(),
    chargeUsd: overrides.chargeUsd ?? 0.01,
  };
}

export type ValidatedSessionCommand = SessionCommandResponse;
export type ValidatedRelayAccepted = RelayAcceptedResponse;
export type ValidatedRecovery = RecoveryResponse;
export type ValidatedSnapshot = SnapshotResponse;
