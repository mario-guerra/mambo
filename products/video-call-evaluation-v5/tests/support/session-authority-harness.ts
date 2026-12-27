import {
  CENTS_PER_DOLLAR,
  SETTLEMENT_GRACE_SECONDS,
} from "../../lib/contracts";
import type {
  Clock,
  Evaluator,
  EvidenceRecord,
  ProviderUsageEvent,
  ReadinessDecision,
  ReadinessVerifyInput,
  SessionCreationRequest,
  SessionRecord,
} from "../../lib/contracts";
import { InMemoryMetrics } from "../../lib/observability/metrics";
import { InMemoryLogSink, createAllowlistLogger } from "../../lib/observability/logger";
import { SessionAuthorityService } from "../../lib/session/authority";
import { CookieAuthority } from "../../lib/session/cookies";
import { ManualScheduler } from "../../lib/session/scheduler";
import { SessionRepository } from "../../lib/session/repository";
import { InMemoryTariffRegistry } from "../../lib/spend/tariff";
import type { TariffRecord } from "../../lib/spend/tariff";

export const NOW = new Date("2026-03-02T09:00:00.000Z");
export const PROCESS_EPOCH = "epoch-fixture-f2";
export const TARIFF_ID = "realtime-tariff-2026-03-01";
export const TARIFF_EFFECTIVE_DATE = "2026-03-01";

export const DEFAULT_TARIFFS: readonly TariffRecord[] = [
  {
    tariffId: TARIFF_ID,
    effectiveDate: TARIFF_EFFECTIVE_DATE,
    supersededOn: null,
    modalities: ["audio", "visual"],
  },
];

export function createClock(initial: Date): {
  clock: Clock;
  advance(ms: number): void;
  set(date: Date): void;
} {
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

export interface HarnessOptions {
  now?: Date;
  readiness?: (input: ReadinessVerifyInput) => ReadinessDecision;
  tariffRecords?: readonly TariffRecord[];
  evaluator?: Evaluator;
  evidenceReader?: { list(sessionId: string): EvidenceRecord[] };
  processEpoch?: string;
  generateSessionId?: () => string;
}

export function createHarness(options: HarnessOptions = {}) {
  const time = createClock(options.now ?? NOW);
  const repository = new SessionRepository({
    clock: time.clock,
    processEpoch: options.processEpoch ?? PROCESS_EPOCH,
  });
  const cookieAuthority = new CookieAuthority({
    processEpoch: repository.processEpoch,
  });
  const scheduler = new ManualScheduler(time.clock);
  const metrics = new InMemoryMetrics();
  const logSink = new InMemoryLogSink();
  const logger = createAllowlistLogger({
    sink: logSink,
    metrics,
    clock: time.clock,
  });
  const tariffRegistry = new InMemoryTariffRegistry(
    options.tariffRecords ?? DEFAULT_TARIFFS,
  );
  const readiness =
    options.readiness ??
    ((input: ReadinessVerifyInput) =>
      makeReadinessDecision(input.durationMinutes, input.serverNow));
  const authority = new SessionAuthorityService({
    repository,
    cookieAuthority,
    readinessVerifier: { verify: readiness },
    clock: time.clock,
    scheduler,
    tariffRegistry,
    evaluator: options.evaluator,
    evidenceReader: options.evidenceReader,
    logger,
    metrics,
    generateSessionId: options.generateSessionId,
  });

  return {
    time,
    repository,
    cookieAuthority,
    scheduler,
    metrics,
    logSink,
    logger,
    tariffRegistry,
    readiness,
    authority,
  };
}

export type Harness = ReturnType<typeof createHarness>;

export const DEFAULT_CREATE_REQUEST: SessionCreationRequest = {
  topic: "placeholder-topic",
  durationMinutes: 10,
  spendCapDollars: 3,
  cameraSelected: true,
  screenSelected: false,
};

export async function createSession(
  harness: Harness,
  overrides: Partial<SessionCreationRequest> = {},
) {
  const outcome = await harness.authority.createSession({
    ...DEFAULT_CREATE_REQUEST,
    ...overrides,
  });
  return {
    sessionId: outcome.response.sessionId,
    capability: outcome.response.capability,
    sessionCookie: outcome.sessionCookie.value,
    recoveryCookie: outcome.recoveryCookie.value,
    response: outcome.response,
    record: harness.repository.getSession(outcome.response.sessionId) as SessionRecord,
  };
}

let eventCounter = 0;

export function makeUsageEvent(
  sessionId: string,
  overrides: Partial<ProviderUsageEvent> = {},
): ProviderUsageEvent {
  eventCounter += 1;
  return {
    providerEventId: `provider-event-${eventCounter}`,
    sessionId,
    modality: "audio",
    tariffId: TARIFF_ID,
    tariffEffectiveDate: TARIFF_EFFECTIVE_DATE,
    occurredAtServer: NOW.toISOString(),
    chargeUsd: 0.01,
    ...overrides,
  };
}

/** Capability value for a given spend cap in dollars, in integer cents. */
export function capCents(dollars: number): number {
  return dollars * CENTS_PER_DOLLAR;
}
