/**
 * Rehearsal v5 — session route runtime dependency composition (MAMBO-57569-03-F4).
 *
 * `createSessionRuntime` composes the server-side session stack from the five
 * injected ports named by the B1 contract — `ReadinessVerifier`, `Evaluator`,
 * `ProviderAdapter`, `Logger`, and `Metrics` — plus the injected server clock,
 * scheduler, tariff registry, and session repository. It fails closed with a
 * typed `RuntimeDependencyError` whenever any required port is unbound or
 * malformed; no permissive fallback or deterministic test adapter is ever
 * selected implicitly.
 *
 * The runtime is server-only: construction is guarded against a browser
 * runtime, and the process-scoped global singleton in `global-runtime.ts`
 * anchors one repository on `globalThis` so every route bundle in one process
 * shares authority. Tests inject isolated runtimes through the handler
 * factories instead of the global singleton.
 */

import { AsyncLocalStorage } from "node:async_hooks";

import { RUNTIME_PROFILES } from "../../../../lib/contracts";
import type {
  Clock,
  Evaluator,
  Logger,
  Metrics,
  ProviderAdapter,
  ReadinessVerifier,
  ReportRecord,
  SessionId,
} from "../../../../lib/contracts";
import type {
  CapabilityKernel,
} from "../../../../lib/capability";
import {
  RelayGatewayService,
  RelaySourceRegistry,
} from "../../../../lib/relay";
import type { RelayGate } from "../../../../lib/relay";
import {
  RateBuckets,
  SessionAuthorityService,
  TimerScheduler,
} from "../../../../lib/session";
import type {
  EvidenceReader,
  Scheduler,
} from "../../../../lib/session";
import { CookieAuthority } from "../../../../lib/session/cookies";
import { SessionRepository } from "../../../../lib/session/repository";
import {
  InMemoryTariffRegistry,
  SpendLedger,
} from "../../../../lib/spend";
import type { TariffRegistry } from "../../../../lib/spend";

/** The five server ports every session route runtime must be bound with. */
export interface SessionRuntimePorts {
  readonly readinessVerifier: ReadinessVerifier;
  readonly evaluator: Evaluator;
  readonly providerAdapter: ProviderAdapter;
  readonly logger: Logger;
  readonly metrics: Metrics;
}

/** Optional deterministic composition inputs used by integration and tests. */
export interface SessionRuntimeOptions {
  readonly clock?: Clock;
  readonly scheduler?: Scheduler;
  readonly tariffRegistry?: TariffRegistry;
  readonly evidenceReader?: EvidenceReader;
  readonly ledger?: SpendLedger;
  readonly rateBuckets?: RateBuckets;
  readonly capabilityKernel?: CapabilityKernel;
  readonly generateSessionId?: () => SessionId;
  readonly processEpoch?: string;
  readonly maxSessionTtlMs?: number;
  readonly sourceStates?: RelaySourceRegistry;
  readonly relayGate?: RelayGate;
}

/**
 * Read-only report records produced by the runtime evaluator seam. Retrieval
 * never extends the report's immutable creation or expiry timestamps.
 */
export interface SessionReportReader {
  retrieve(sessionId: SessionId): ReportRecord | null;
}

/** Composed server runtime shared by the five session route handlers. */
export interface SessionRuntime {
  readonly repository: SessionRepository;
  readonly cookieAuthority: CookieAuthority;
  readonly authority: SessionAuthorityService;
  readonly relayGateway: RelayGatewayService;
  readonly sourceStates: RelaySourceRegistry;
  readonly clock: Clock;
  readonly readinessVerifier: ReadinessVerifier;
  readonly evaluator: Evaluator;
  readonly providerAdapter: ProviderAdapter;
  readonly logger: Logger;
  readonly metrics: Metrics;
  /**
   * Reports recorded from the injected evaluator, keyed by session. The report
   * route reads this cache without re-running evaluation or changing expiry.
   */
  readonly reports: SessionReportReader;
  /**
   * Runs one authenticated relay operation with the route-verified session
   * bound in async context, so the shared relay gateway authenticates exactly
   * that session without cross-request mutable state.
   */
  withSessionAuthentication<T>(
    sessionId: SessionId,
    operation: () => Promise<T>,
  ): Promise<T>;
}

/** Typed fail-closed composition error; message never carries a secret. */
export class RuntimeDependencyError extends Error {
  readonly dependency: string;

  constructor(dependency: string, message: string) {
    super(message);
    this.name = "RuntimeDependencyError";
    this.dependency = dependency;
  }
}

const RUNTIME_PROFILE_SET: ReadonlySet<string> = new Set<string>(
  RUNTIME_PROFILES,
);

/** Rejects browser-runtime composition or access. */
export function assertServerRuntime(): void {
  const scope = globalThis as { window?: unknown; document?: unknown };
  if (
    typeof scope.window !== "undefined" ||
    typeof scope.document !== "undefined"
  ) {
    throw new RuntimeDependencyError(
      "runtime",
      "Session routes are server-only.",
    );
  }
}

function isRecordableReport(
  value: unknown,
  sessionId: SessionId,
): value is ReportRecord {
  if (typeof value !== "object" || value === null || Array.isArray(value)) {
    return false;
  }
  const candidate = value as { reportId?: unknown; sessionId?: unknown };
  return (
    candidate.sessionId === sessionId &&
    typeof candidate.reportId === "string" &&
    candidate.reportId.length > 0
  );
}

function requirePortObject(
  value: unknown,
  dependency: string,
): Record<string, unknown> {
  if (typeof value !== "object" || value === null) {
    throw new RuntimeDependencyError(
      dependency,
      `${dependency} is not bound.`,
    );
  }
  return value as Record<string, unknown>;
}

function requirePortMethods(
  value: unknown,
  dependency: string,
  methods: readonly string[],
): Record<string, unknown> {
  const record = requirePortObject(value, dependency);
  for (const method of methods) {
    if (typeof record[method] !== "function") {
      throw new RuntimeDependencyError(
        dependency,
        `${dependency} is not bound with a valid ${method} port method.`,
      );
    }
  }
  return record;
}

function assertRuntimePorts(ports: unknown): SessionRuntimePorts {
  const raw = requirePortObject(ports, "ports");
  requirePortMethods(raw.readinessVerifier, "readinessVerifier", ["verify"]);
  requirePortMethods(raw.evaluator, "evaluator", ["evaluate"]);
  const providerAdapter = requirePortMethods(
    raw.providerAdapter,
    "providerAdapter",
    ["verifyReadiness", "open", "relay", "close", "observeUsage"],
  );
  if (
    typeof providerAdapter.profile !== "string" ||
    !RUNTIME_PROFILE_SET.has(providerAdapter.profile)
  ) {
    throw new RuntimeDependencyError(
      "providerAdapter",
      "providerAdapter profile is not a supported RuntimeProfile.",
    );
  }
  requirePortMethods(raw.logger, "logger", ["log"]);
  requirePortMethods(raw.metrics, "metrics", ["record"]);
  return ports as SessionRuntimePorts;
}

/**
 * Composes one isolated session runtime. Missing or malformed required ports
 * throw `RuntimeDependencyError`; nothing is defaulted permissively.
 */
export function createSessionRuntime(
  ports: SessionRuntimePorts,
  options: SessionRuntimeOptions = {},
): SessionRuntime {
  assertServerRuntime();
  if (typeof options !== "object" || options === null) {
    throw new RuntimeDependencyError(
      "runtime",
      "Session runtime options must be an object.",
    );
  }
  const boundPorts = assertRuntimePorts(ports);

  const clock: Clock = options.clock ?? { nowServer: () => new Date() };
  if (
    typeof clock !== "object" ||
    clock === null ||
    typeof clock.nowServer !== "function"
  ) {
    throw new RuntimeDependencyError("clock", "clock is not bound.");
  }
  const scheduler: Scheduler = options.scheduler ?? new TimerScheduler();
  const tariffRegistry: TariffRegistry =
    options.tariffRegistry ?? new InMemoryTariffRegistry([]);

  const repository = new SessionRepository({
    clock,
    processEpoch: options.processEpoch,
    maxSessionTtlMs: options.maxSessionTtlMs,
    capabilityKernel: options.capabilityKernel,
  });
  const cookieAuthority = new CookieAuthority({
    processEpoch: repository.processEpoch,
  });
  const rateBuckets =
    options.rateBuckets ?? new RateBuckets({ clock });
  const recordedReports = new Map<SessionId, ReportRecord>();
  const reportingEvaluator: Evaluator = {
    async evaluate(session, evidence): Promise<ReportRecord> {
      const report = await boundPorts.evaluator.evaluate(session, evidence);
      if (isRecordableReport(report, session.sessionId)) {
        recordedReports.set(session.sessionId, report);
      }
      return report;
    },
  };
  const reports: SessionReportReader = {
    retrieve(sessionId: SessionId): ReportRecord | null {
      return recordedReports.get(sessionId) ?? null;
    },
  };
  const authority = new SessionAuthorityService({
    repository,
    cookieAuthority,
    readinessVerifier: boundPorts.readinessVerifier,
    clock,
    scheduler,
    tariffRegistry,
    ledger: options.ledger,
    evaluator: reportingEvaluator,
    evidenceReader: options.evidenceReader,
    logger: boundPorts.logger,
    metrics: boundPorts.metrics,
    rateBuckets,
    generateSessionId: options.generateSessionId,
  });

  const sourceStates = options.sourceStates ?? new RelaySourceRegistry();
  const authenticationStore = new AsyncLocalStorage<SessionId>();
  const relayGateway = new RelayGatewayService({
    authority,
    provider: boundPorts.providerAdapter,
    sourceStates,
    sessionAuthenticated: (sessionId) =>
      authenticationStore.getStore() === sessionId,
    clock,
    logger: boundPorts.logger,
    metrics: boundPorts.metrics,
    relayGate: options.relayGate,
  });

  function withSessionAuthentication<T>(
    sessionId: SessionId,
    operation: () => Promise<T>,
  ): Promise<T> {
    return authenticationStore.run(sessionId, operation);
  }

  return {
    repository,
    cookieAuthority,
    authority,
    relayGateway,
    sourceStates,
    clock,
    readinessVerifier: boundPorts.readinessVerifier,
    evaluator: boundPorts.evaluator,
    providerAdapter: boundPorts.providerAdapter,
    logger: boundPorts.logger,
    metrics: boundPorts.metrics,
    reports,
    withSessionAuthentication,
  };
}
