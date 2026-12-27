/**
 * Rehearsal v5 — server-authoritative session authority (MAMBO-57569-03-F2).
 *
 * Implements the frozen `SessionAuthority` seam from `lib/contracts/index.ts`:
 * `create`, `command`, `recover`, `snapshot`, `systemTransition`, and
 * `authorizeEvaluation`. Every accepted mutation runs its
 * verify -> consume -> issue -> mutate sequence inside one synchronous section
 * with no `await`, so competing mutations produce exactly one winner and one
 * `invalid_capability`, and a rejected precondition consumes no capability and
 * issues no successor.
 *
 * The authority owns lifecycle phases, spend limits (via the pure
 * `evaluateLimits`), settlement and explicit release, recovery/snapshot rate
 * admission, and the `created -> active` transition. The absolute 24-hour
 * session expiry is never extended by capability rotation or by recovery or
 * snapshot retrieval.
 */

import {
  CONNECTION_STATES,
  EVALUATION_RETRY_MAXIMUM,
  SESSION_COMMAND_ACTIONS,
} from "../contracts";
import type {
  AllowedLogEvent,
  CapabilityValue,
  Clock,
  ConnectionState,
  DurationMinutes,
  ErrorCode,
  EvaluationRetryCount,
  Evaluator,
  EvidenceRecord,
  Logger,
  MetricName,
  Metrics,
  NextAction,
  Phase,
  ProviderUsageEvent,
  ReadinessVerifier,
  RecoveryResponse,
  RelayEnvelope,
  ReportRecord,
  SessionAuthority as SessionAuthoritySeam,
  SessionCommandRequest,
  SessionCommandResponse,
  SessionCreationRequest,
  SessionCreationResponse,
  SessionId,
  SessionRecord,
  SessionState,
  SnapshotResponse,
  SourceSelections,
  SystemTransitionRequest,
} from "../contracts";
import type {
  CapabilityKernel,
  CapabilityRejectionReason,
  IssuedCapability,
} from "../capability";
import {
  SpendLedger,
  SpendUsageSink,
  evaluateLimits,
  isSpendLedgerError,
} from "../spend";
import type { TariffRegistry } from "../spend";
import { SessionCreate } from "./authority.create";
import type { CookieAuthority, CookieKind, MintedCookie } from "./cookies";
import type { SessionRepository } from "./repository";
import { RateBuckets } from "./rate-buckets";
import type { ScheduledTask, Scheduler } from "./scheduler";
import { SessionAuthorityError, apiFailure } from "./errors";
import {
  SETTLEMENT_DEADLINE_MS,
  decideSettlement,
  evaluateReleaseEligibility,
} from "./settlement";
import type { ReleaseRejectionReason } from "./settlement";
import { evaluateRelayEnvelope } from "./active-transition";
import type { RelayEnvelopeRejectionReason } from "./active-transition";
import { isCurrentReadinessDecision } from "./readiness-gate";

/** Read-only evidence source consumed for evaluation; C1's store satisfies it. */
export interface EvidenceReader {
  list(sessionId: SessionId): EvidenceRecord[];
}

export interface SessionAuthorityOptions {
  readonly repository: SessionRepository;
  readonly cookieAuthority: CookieAuthority;
  readonly readinessVerifier: ReadinessVerifier;
  readonly clock: Clock;
  readonly scheduler: Scheduler;
  readonly tariffRegistry: TariffRegistry;
  readonly ledger?: SpendLedger;
  readonly evaluator?: Evaluator;
  readonly evidenceReader?: EvidenceReader;
  readonly logger?: Logger;
  readonly metrics?: Metrics;
  readonly rateBuckets?: RateBuckets;
  readonly capabilityKernel?: CapabilityKernel;
  readonly generateSessionId?: () => SessionId;
}

/** Session creation outcome including the plaintext cookies for the HTTP lane. */
export interface SessionCreationOutcome {
  readonly response: SessionCreationResponse;
  readonly sessionCookie: MintedCookie;
  readonly recoveryCookie: MintedCookie;
}

/** Outcome of one relay-envelope authorization check. */
export type RelayEnvelopeDecision =
  | {
      readonly ok: true;
      readonly activated: boolean;
      readonly relayEnvelopeCount: number;
      readonly state: SessionState;
    }
  | {
      readonly ok: false;
      readonly code: "relay_rejected";
      readonly reason: RelayEnvelopeRejectionReason | "session_not_found" | "session_expired";
    };

/** Outcome of settling one session after its settlement window. */
export interface SettlementFinalizationResult {
  readonly settlementState: SessionState["settlementState"];
  readonly state: SessionState;
}

/** Outcome of an explicit release request. */
export type SessionReleaseResult =
  | { readonly ok: true; readonly state: SessionState }
  | {
      readonly ok: false;
      readonly reason: ReleaseRejectionReason | "session_not_found" | "session_expired";
    };

/** Outcome of running the evaluation for an authorized session. */
export type SessionEvaluationResult =
  | { readonly ok: true; readonly state: SessionState; readonly report: ReportRecord }
  | { readonly ok: false; readonly state: SessionState; readonly failure: ReturnType<typeof apiFailure> };

interface SessionRuntime {
  record: SessionRecord;
  relayEnvelopeCount: number;
  connectionStateHint: ConnectionState;
  settlementDeadline: ScheduledTask | null;
  settlementStartedAtMs: number | null;
}

const ALLOWED_COMMAND_KEYS = new Set(["capability", "action", "payload"]);
const SOURCE_SELECTION_KEYS = ["microphone", "camera", "screen"] as const;

interface ValidatedCommand {
  readonly action: (typeof SESSION_COMMAND_ACTIONS)[number];
  readonly capability: unknown;
  readonly sourceSelections: SourceSelections | null;
}

function isPlainRecord(value: unknown): value is Record<string, unknown> {
  if (typeof value !== "object" || value === null || Array.isArray(value)) {
    return false;
  }
  const prototype = Object.getPrototypeOf(value);
  return prototype === Object.prototype || prototype === null;
}

function reject(
  code: ErrorCode,
  retryable: boolean,
  nextActions: readonly NextAction[],
  message: string,
): SessionAuthorityError {
  return new SessionAuthorityError(
    apiFailure(code, retryable, nextActions, message),
  );
}

function invalidCapability(
  reason: CapabilityRejectionReason | "malformed",
): SessionAuthorityError {
  return reject(
    "invalid_capability",
    false,
    ["recover_session"],
    `Capability was rejected (${reason}).`,
  );
}

function malformedRequest(message: string): SessionAuthorityError {
  return reject("malformed_request", false, ["return_to_setup"], message);
}

/**
 * Server-authoritative session authority. All lifecycle state lives in the
 * injected `SessionRepository`; the authority holds only per-session runtime
 * bookkeeping (relay count, connection hint, settlement deadline handle).
 */
export class SessionAuthorityService implements SessionAuthoritySeam {
  readonly #repository: SessionRepository;
  readonly #cookieAuthority: CookieAuthority;
  readonly #readinessVerifier: ReadinessVerifier;
  readonly #clock: Clock;
  readonly #scheduler: Scheduler;
  readonly #capabilityKernel: CapabilityKernel;
  readonly #sessionCreate: SessionCreate;
  readonly #ledger: SpendLedger;
  readonly #usageSink: SpendUsageSink;
  readonly #rateBuckets: RateBuckets;
  readonly #evaluator: Evaluator | null;
  readonly #evidenceReader: EvidenceReader | null;
  readonly #logger: Logger | null;
  readonly #metrics: Metrics | null;
  readonly #runtimes = new Map<SessionId, SessionRuntime>();

  constructor(options: SessionAuthorityOptions) {
    if (typeof options !== "object" || options === null) {
      throw new TypeError("SessionAuthority options must be an object");
    }
    if (
      typeof options.repository !== "object" ||
      options.repository === null ||
      typeof options.repository.consumeCapability !== "function"
    ) {
      throw new TypeError("SessionAuthority requires a SessionRepository");
    }
    if (
      typeof options.cookieAuthority !== "object" ||
      options.cookieAuthority === null ||
      typeof options.cookieAuthority.parse !== "function"
    ) {
      throw new TypeError("SessionAuthority requires a CookieAuthority");
    }
    if (
      typeof options.readinessVerifier !== "object" ||
      options.readinessVerifier === null ||
      typeof options.readinessVerifier.verify !== "function"
    ) {
      throw new TypeError("SessionAuthority requires a ReadinessVerifier");
    }
    if (
      typeof options.clock !== "object" ||
      options.clock === null ||
      typeof options.clock.nowServer !== "function"
    ) {
      throw new TypeError("SessionAuthority requires a Clock");
    }
    if (
      typeof options.scheduler !== "object" ||
      options.scheduler === null ||
      typeof options.scheduler.schedule !== "function"
    ) {
      throw new TypeError("SessionAuthority requires a Scheduler");
    }
    if (
      typeof options.tariffRegistry !== "object" ||
      options.tariffRegistry === null ||
      typeof options.tariffRegistry.resolve !== "function"
    ) {
      throw new TypeError("SessionAuthority requires a TariffRegistry");
    }
    if (
      options.cookieAuthority.processEpoch !== options.repository.processEpoch
    ) {
      throw new RangeError(
        "CookieAuthority process epoch must match the session repository",
      );
    }

    this.#repository = options.repository;
    this.#cookieAuthority = options.cookieAuthority;
    this.#readinessVerifier = options.readinessVerifier;
    this.#clock = options.clock;
    this.#scheduler = options.scheduler;
    this.#capabilityKernel =
      options.capabilityKernel ?? options.repository.capabilityKernel;
    this.#ledger =
      options.ledger ??
      new SpendLedger({
        tariffRegistry: options.tariffRegistry,
        clock: options.clock,
      });
    this.#usageSink = new SpendUsageSink(this.#ledger);
    this.#rateBuckets =
      options.rateBuckets ?? new RateBuckets({ clock: options.clock });
    this.#evaluator = options.evaluator ?? null;
    this.#evidenceReader = options.evidenceReader ?? null;
    this.#logger = options.logger ?? null;
    this.#metrics = options.metrics ?? null;
    this.#sessionCreate = new SessionCreate({
      repository: options.repository,
      cookieAuthority: options.cookieAuthority,
      readinessVerifier: options.readinessVerifier,
      clock: options.clock,
      capabilityKernel: this.#capabilityKernel,
      generateSessionId: options.generateSessionId,
    });
  }

  /** Authoritative tariff-dated spend ledger backing this authority. */
  get ledger(): SpendLedger {
    return this.#ledger;
  }

  /** Server-internal usage sink accepting only server-observed provider events. */
  get usageSink(): SpendUsageSink {
    return this.#usageSink;
  }

  /** Per-session recovery and snapshot rate admission. */
  get rateBuckets(): RateBuckets {
    return this.#rateBuckets;
  }

  get repository(): SessionRepository {
    return this.#repository;
  }

  /* --------------------------------------------------------------------- */
  /* SessionAuthority seam                                                 */
  /* --------------------------------------------------------------------- */

  /**
   * Creates a session in `created` phase. Readiness is re-verified server-side
   * for the selected duration plus the settlement grace (F1 `SessionCreate`),
   * and the exact reservation is established. `created -> active` requires an
   * authorized microphone relay envelope under current readiness.
   */
  async create(request: SessionCreationRequest): Promise<SessionCreationResponse> {
    const outcome = await this.createSession(request);
    return outcome.response;
  }

  /**
   * Creates a session and returns the plaintext session and recovery cookie
   * values alongside the response, for the HTTP lane that must emit the
   * `Set-Cookie` headers. Cookie plaintext never enters server state or logs.
   */
  async createSession(
    request: SessionCreationRequest,
  ): Promise<SessionCreationOutcome> {
    const result = await this.#sessionCreate.create(request);
    if (!result.ok) {
      throw new SessionAuthorityError(result);
    }
    const { response, record, sessionCookie, recoveryCookie } = result.data;
    record.phase = "created";
    response.phase = "created";
    this.#runtimeFor(record);
    this.#log({
      event: "session_created",
      sessionCorrelationId: record.sessionId,
      serverTimestamp: record.createdAtServer,
      phase: "created",
      reservationState: record.reservationState,
      settlementState: record.settlementState,
      outcome: "success",
    });
    return { response, sessionCookie, recoveryCookie };
  }

  /**
   * Applies one client-originated mutation atomically. The capability is
   * verified before any precondition so duplicates and stale values always
   * fail closed with `invalid_capability`; a rejected precondition consumes no
   * capability and issues no successor.
   */
  async command(
    sessionId: SessionId,
    request: SessionCommandRequest,
  ): Promise<SessionCommandResponse> {
    const serverNow = this.#serverNow();
    const validated = this.#validateCommandRequest(request);
    const record = this.#requireSession(sessionId);
    const runtime = this.#runtimeFor(record);

    this.#verifyCapability(record, validated.capability, serverNow);

    switch (validated.action) {
      case "end_session": {
        this.#requirePhase(record, ["created", "active"], "end_session");
        const consumed = this.#consumeCapability(record, validated.capability, serverNow);
        this.#beginEnding(record, runtime, serverNow);
        this.#log({
          event: "session_ended",
          sessionCorrelationId: record.sessionId,
          serverTimestamp: serverNow.toISOString(),
          phase: record.phase,
          settlementState: record.settlementState,
          reservationState: record.reservationState,
          outcome: "success",
        });
        return this.#commandResponse(record, consumed.successor.capability, serverNow);
      }
      case "select_sources": {
        this.#requirePhase(record, ["created", "active"], "select_sources");
        const selections = validated.sourceSelections;
        if (selections === null) {
          throw malformedRequest("select_sources requires source selections.");
        }
        const consumed = this.#consumeCapability(record, validated.capability, serverNow);
        record.sourceSelections = { ...selections };
        record.authorizationGeneration += 1;
        return this.#commandResponse(record, consumed.successor.capability, serverNow);
      }
      case "request_evaluation": {
        const consumed = this.#authorizeEvaluationAtomic(
          record,
          validated.capability,
          serverNow,
          false,
        );
        return this.#commandResponse(record, consumed.successor.capability, serverNow);
      }
      case "retry_evaluation": {
        const consumed = this.#authorizeEvaluationAtomic(
          record,
          validated.capability,
          serverNow,
          true,
        );
        return this.#commandResponse(record, consumed.successor.capability, serverNow);
      }
    }
  }

  /**
   * Read-only, non-consuming recovery authenticated by the recovery cookie
   * only. It is session-bound, rate-limited (10 requests/60 s), never
   * authenticates with a capability, and never extends expiry.
   */
  async recover(
    sessionId: SessionId,
    recoveryCookie: string,
  ): Promise<RecoveryResponse> {
    const serverNow = this.#serverNow();
    const record = this.#resolveCookieSession(
      "recovery",
      sessionId,
      recoveryCookie,
    );
    if (!this.#rateBuckets.tryConsumeRecovery(record.sessionId, serverNow)) {
      this.#metric("recovery_outcomes", 1);
      this.#log({
        event: "recovery_rate_limited",
        sessionCorrelationId: record.sessionId,
        serverTimestamp: serverNow.toISOString(),
        outcome: "rejected",
        failureClass: "recovery_rate_limited",
      });
      throw reject(
        "recovery_rate_limited",
        true,
        ["recover_session"],
        "Recovery rate limit exceeded for this session.",
      );
    }
    this.#metric("recovery_outcomes", 1);
    this.#log({
      event: "recovery_served",
      sessionCorrelationId: record.sessionId,
      serverTimestamp: serverNow.toISOString(),
      phase: record.phase,
      outcome: "success",
    });
    return {
      phase: record.phase,
      capabilityChainHead: record.capabilityChainHeadHash,
    };
  }

  /**
   * Read-only reconciliation authenticated by the session cookie. Triggers lazy
   * server-time limit evaluation (applying a server-authoritative cutoff when
   * a limit is reached), is rate-limited at 12 requests/60 s, reports the
   * authoritative capability-chain head without consuming it, and never
   * extends expiry.
   */
  async snapshot(
    sessionId: SessionId,
    sessionCookie: string,
  ): Promise<SnapshotResponse> {
    const serverNow = this.#serverNow();
    const record = this.#resolveCookieSession("session", sessionId, sessionCookie);
    const runtime = this.#runtimeFor(record);
    if (!this.#rateBuckets.tryConsumeSnapshot(record.sessionId, serverNow)) {
      this.#log({
        event: "snapshot_rate_limited",
        sessionCorrelationId: record.sessionId,
        serverTimestamp: serverNow.toISOString(),
        outcome: "rejected",
        failureClass: "snapshot_rate_limited",
      });
      throw reject(
        "snapshot_rate_limited",
        true,
        ["none"],
        "Snapshot rate limit exceeded for this session.",
      );
    }
    this.#refreshLimits(record, runtime, serverNow);
    return this.#snapshotResponse(record, runtime, serverNow);
  }

  /**
   * Applies one server-authoritative transition. `cutoff` revokes relay
   * authority and enters safe end, `revocation` invalidates stale authority,
   * `usage` ingests one server-observed provider usage event and re-evaluates
   * limits, and `expiry` enforces the absolute 24-hour expiry.
   */
  async systemTransition(
    sessionId: SessionId,
    transition: SystemTransitionRequest,
  ): Promise<SessionState> {
    const { type, serverNow, usageEvent } = this.#validateTransition(transition);
    switch (type) {
      case "cutoff": {
        const record = this.#requireSession(sessionId);
        const runtime = this.#runtimeFor(record);
        this.#refreshLimits(record, runtime, serverNow);
        if (record.phase === "created" || record.phase === "active") {
          this.#applyCutoff(record, runtime, serverNow);
        }
        return this.#projectState(record, serverNow);
      }
      case "revocation": {
        const record = this.#requireSession(sessionId);
        const runtime = this.#runtimeFor(record);
        this.#repository.revokeCapability(record.capabilityChainHeadHash);
        record.authorizationGeneration += 1;
        record.phase = "blocked";
        if (record.settlementState === "not_started") {
          record.settlementState = "settling";
          runtime.settlementStartedAtMs = serverNow.getTime();
          this.#scheduleSettlementDeadline(record, runtime);
        }
        this.#log({
          event: "session_revoked",
          sessionCorrelationId: record.sessionId,
          serverTimestamp: serverNow.toISOString(),
          phase: record.phase,
          settlementState: record.settlementState,
          reservationState: record.reservationState,
          outcome: "blocked",
          failureClass: "authority_revoked",
        });
        return this.#projectState(record, serverNow);
      }
      case "usage": {
        return this.#applyUsageTransition(sessionId, usageEvent, serverNow);
      }
      case "expiry": {
        return this.#applyExpiryTransition(sessionId, serverNow);
      }
    }
  }

  /**
   * Atomically authorizes evaluation: requires `settled` or `released` plus a
   * current (unconsumed, unexpired, unrevoked, session-bound) successor
   * capability. Consumes that capability and issues exactly one successor in
   * the same synchronous section.
   */
  async authorizeEvaluation(
    sessionId: SessionId,
    capability: CapabilityValue,
  ): Promise<SessionState> {
    const serverNow = this.#serverNow();
    const record = this.#requireSession(sessionId);
    this.#authorizeEvaluationAtomic(record, capability, serverNow, false);
    return this.#projectState(record, serverNow);
  }

  /* --------------------------------------------------------------------- */
  /* Server-owned extensions consumed by the relay, operator, and API lanes */
  /* --------------------------------------------------------------------- */

  /**
   * Authorizes one relay envelope and performs the `created -> active`
   * transition when the envelope is an authorized microphone envelope under
   * current generation, selection, and readiness. No capability is consumed
   * per envelope, and a rejected envelope mutates nothing.
   */
  acceptRelayEnvelope(
    sessionId: SessionId,
    authorizationGeneration: number,
    envelope: RelayEnvelope,
  ): RelayEnvelopeDecision {
    const serverNow = this.#serverNow();
    const resolution = this.#repository.resolveSession(sessionId);
    if (!resolution.ok) {
      return {
        ok: false,
        code: "relay_rejected",
        reason:
          resolution.code === "session_expired"
            ? "session_expired"
            : "session_not_found",
      };
    }
    const record = resolution.record;
    const runtime = this.#runtimeFor(record);
    const readinessCurrent =
      record.phase === "created"
        ? this.#isReadinessCurrent(record.bounds.durationMinutes, serverNow)
        : false;
    const gate = evaluateRelayEnvelope({
      phase: record.phase,
      sourceSelections: record.sourceSelections,
      authorizationGeneration: record.authorizationGeneration,
      submittedGeneration: authorizationGeneration,
      envelope,
      readinessCurrent,
    });
    if (!gate.accepted) {
      return { ok: false, code: "relay_rejected", reason: gate.reason };
    }
    if (gate.activates) {
      record.phase = "active";
      this.#metric("active_sessions", 1);
      this.#log({
        event: "session_activated",
        sessionCorrelationId: record.sessionId,
        serverTimestamp: serverNow.toISOString(),
        phase: "active",
        outcome: "success",
      });
    }
    runtime.relayEnvelopeCount += 1;
    return {
      ok: true,
      activated: gate.activates,
      relayEnvelopeCount: runtime.relayEnvelopeCount,
      state: this.#projectState(record, serverNow),
    };
  }

  /**
   * Records the server-owned provider transport's authoritative connection
   * state so snapshot serves it as `connectionStateHint`. Returns false when
   * the session is unknown.
   */
  reportConnectionState(
    sessionId: SessionId,
    connectionState: ConnectionState,
  ): boolean {
    if (!(CONNECTION_STATES as readonly string[]).includes(connectionState)) {
      throw new RangeError(
        "Connection state must be a closed connection state value",
      );
    }
    const record = this.#lookupRecord(sessionId);
    if (record === null) {
      return false;
    }
    this.#runtimeFor(record).connectionStateHint = connectionState;
    return true;
  }

  /**
   * Finalizes settlement after ending: `settled` only when final supported
   * provider accounting is present; otherwise the reservation stays unsettled
   * as `blocked_unsettled`. Idempotent once settlement is terminal.
   */
  finalizeSettlement(sessionId: SessionId): SettlementFinalizationResult {
    const serverNow = this.#serverNow();
    const record = this.#requireSession(sessionId);
    const runtime = this.#runtimeFor(record);
    if (
      record.settlementState === "settled" ||
      record.settlementState === "released" ||
      record.settlementState === "blocked_unsettled"
    ) {
      return {
        settlementState: record.settlementState,
        state: this.#projectState(record, serverNow),
      };
    }
    if (record.settlementState === "not_started") {
      throw malformedRequest("Session has not entered settlement.");
    }
    const decision = decideSettlement({
      acceptedUsageEntries: this.#ledger.usageEntryCount(record.sessionId),
      unsupportedUsageObserved: this.#ledger.hasUnsupportedUsage(record.sessionId),
    });
    if (decision.outcome === "settled") {
      this.#ledger.markAccrued(record.sessionId);
      this.#ledger.markSettled(record.sessionId);
      record.phase = "settled";
      record.settlementState = "settled";
      record.reservationState = "settled";
      runtime.settlementDeadline?.cancel();
      runtime.settlementDeadline = null;
      const latencyMs =
        runtime.settlementStartedAtMs === null
          ? 0
          : Math.max(0, serverNow.getTime() - runtime.settlementStartedAtMs);
      this.#metric("settlement_latency", latencyMs);
      this.#log({
        event: "session_settled",
        sessionCorrelationId: record.sessionId,
        serverTimestamp: serverNow.toISOString(),
        phase: record.phase,
        settlementState: record.settlementState,
        reservationState: record.reservationState,
        outcome: "success",
      });
    } else {
      this.#blockSettlement(record, runtime, decision.reason, serverNow);
    }
    return {
      settlementState: record.settlementState,
      state: this.#projectState(record, serverNow),
    };
  }

  /**
   * Explicitly releases a reservation. Only a settling session with zero
   * relay envelopes and zero observed provider usage may be released;
   * `blocked_unsettled` is never released.
   */
  releaseSession(sessionId: SessionId): SessionReleaseResult {
    const serverNow = this.#serverNow();
    const resolution = this.#repository.resolveSession(sessionId);
    if (!resolution.ok) {
      return {
        ok: false,
        reason:
          resolution.code === "session_expired"
            ? "session_expired"
            : "session_not_found",
      };
    }
    const record = resolution.record;
    const runtime = this.#runtimeFor(record);
    const eligibility = evaluateReleaseEligibility({
      settlementState: record.settlementState,
      relayEnvelopeCount: runtime.relayEnvelopeCount,
      providerUsageObserved: this.#ledger.hasObservedUsage(record.sessionId),
    });
    if (!eligibility.ok) {
      return { ok: false, reason: eligibility.reason };
    }
    record.phase = "released";
    record.settlementState = "released";
    record.reservationState = "released";
    runtime.settlementDeadline?.cancel();
    runtime.settlementDeadline = null;
    this.#log({
      event: "session_released",
      sessionCorrelationId: record.sessionId,
      serverTimestamp: serverNow.toISOString(),
      phase: record.phase,
      settlementState: record.settlementState,
      reservationState: record.reservationState,
      outcome: "success",
    });
    return { ok: true, state: this.#projectState(record, serverNow) };
  }

  /**
   * Runs the injected `Evaluator` for a session authorized for evaluation.
   * Success records the report id and `report_ready`; any evaluator failure
   * transitions truthfully to `evaluation_failed` with no fabricated success.
   */
  async runAuthorizedEvaluation(
    sessionId: SessionId,
  ): Promise<SessionEvaluationResult> {
    const record = this.#requireSession(sessionId);
    if (record.phase !== "evaluation_authorized") {
      throw malformedRequest(
        "Session is not authorized for evaluation in its current phase.",
      );
    }
    record.phase = "evaluating";
    const failure = (message: string): SessionEvaluationResult => {
      record.phase = "evaluation_failed";
      record.reportId = null;
      this.#log({
        event: "evaluation_failed",
        sessionCorrelationId: record.sessionId,
        serverTimestamp: this.#serverNow().toISOString(),
        phase: record.phase,
        outcome: "failure",
        failureClass: "evaluator_failure",
        retryCount: record.retryCount,
      });
      return {
        ok: false,
        state: this.#projectState(record, this.#serverNow()),
        failure: apiFailure("internal_error", false, ["retry_evaluation"], message),
      };
    };

    const evaluator = this.#evaluator;
    if (evaluator === null) {
      return failure("Evaluation failed: no evaluator is configured.");
    }
    const evidence = this.#evidenceReader?.list(record.sessionId) ?? [];
    let report: ReportRecord;
    try {
      report = await evaluator.evaluate(this.#settledProjection(record), evidence);
    } catch {
      // The evaluator failure is surfaced truthfully; no success is fabricated
      // and no partial report is recorded.
      return failure("Evaluation failed.");
    }
    if (
      !isPlainRecord(report) ||
      typeof report.reportId !== "string" ||
      report.reportId.length === 0 ||
      report.sessionId !== record.sessionId
    ) {
      return failure("Evaluation failed: report did not match the session.");
    }
    record.phase = "report_ready";
    record.reportId = report.reportId;
    const settledNow = this.#serverNow();
    this.#log({
      event: "evaluation_completed",
      sessionCorrelationId: record.sessionId,
      serverTimestamp: settledNow.toISOString(),
      phase: record.phase,
      outcome: "success",
      retryCount: record.retryCount,
    });
    return {
      ok: true,
      state: this.#projectState(record, settledNow),
      report,
    };
  }

  /**
   * Read-only projection of one live session, matching the contract
   * `SessionState` shape. Returns null when the session is missing or expired.
   */
  readSessionProjection(sessionId: SessionId): SessionState | null {
    const resolution = this.#repository.resolveSession(sessionId);
    if (!resolution.ok) {
      return null;
    }
    const record = resolution.record;
    this.#runtimeFor(record);
    return this.#projectState(record, this.#serverNow());
  }

  /* --------------------------------------------------------------------- */
  /* Internal atomic helpers                                               */
  /* --------------------------------------------------------------------- */

  #authorizeEvaluationAtomic(
    record: SessionRecord,
    capability: unknown,
    serverNow: Date,
    isRetry: boolean,
  ): { successor: IssuedCapability } {
    this.#verifyCapability(record, capability, serverNow);
    const settlementState = record.settlementState;
    if (settlementState !== "settled" && settlementState !== "released") {
      throw reject(
        "evaluation_not_authorized",
        false,
        ["none"],
        "Evaluation requires a settled or released session.",
      );
    }
    if (isRetry) {
      if (record.phase !== "evaluation_failed") {
        throw reject(
          "evaluation_not_authorized",
          false,
          ["none"],
          "Retry requires a prior evaluation failure.",
        );
      }
      if (record.retryCount >= EVALUATION_RETRY_MAXIMUM) {
        throw reject(
          "retry_limit_reached",
          false,
          ["none"],
          "Evaluation retry limit reached.",
        );
      }
    } else if (record.phase !== "settled" && record.phase !== "released") {
      throw reject(
        "evaluation_not_authorized",
        false,
        ["none"],
        "Evaluation requires a settled or released session.",
      );
    }

    const consumed = this.#consumeCapability(record, capability, serverNow);
    record.phase = "evaluation_authorized";
    if (isRetry) {
      record.retryCount = (record.retryCount + 1) as EvaluationRetryCount;
      this.#metric("evaluation_retries", 1);
    }
    this.#log({
      event: "evaluation_authorized",
      sessionCorrelationId: record.sessionId,
      serverTimestamp: serverNow.toISOString(),
      phase: record.phase,
      outcome: "success",
      retryCount: record.retryCount,
    });
    return consumed;
  }

  #verifyCapability(
    record: SessionRecord,
    capability: unknown,
    serverNow: Date,
  ): void {
    if (
      typeof capability !== "string" ||
      !this.#capabilityKernel.isWellFormedValue(capability)
    ) {
      throw invalidCapability("malformed");
    }
    const capabilityHash = this.#capabilityKernel.hash(capability);
    const storedRecord = this.#repository.getCapability(capabilityHash);
    const verification = this.#capabilityKernel.verifySubmission({
      capability,
      sessionId: record.sessionId,
      record: storedRecord,
      serverNow,
    });
    if (!verification.ok) {
      throw invalidCapability(verification.reason);
    }
  }

  #consumeCapability(
    record: SessionRecord,
    capability: unknown,
    serverNow: Date,
  ): { successor: IssuedCapability } {
    if (typeof capability !== "string") {
      throw invalidCapability("malformed");
    }
    const consumed = this.#repository.consumeCapability({
      sessionId: record.sessionId,
      capability,
      serverNow,
    });
    if (!consumed.ok) {
      throw invalidCapability(consumed.reason);
    }
    return consumed;
  }

  #requirePhase(
    record: SessionRecord,
    allowed: readonly Phase[],
    action: string,
  ): void {
    if (!allowed.includes(record.phase)) {
      throw malformedRequest(
        `${action} is not accepted in phase ${record.phase}.`,
      );
    }
  }

  #validateCommandRequest(request: unknown): ValidatedCommand {
    if (!isPlainRecord(request)) {
      throw malformedRequest("Session command must be an object.");
    }
    for (const key of Object.keys(request)) {
      if (!ALLOWED_COMMAND_KEYS.has(key)) {
        throw malformedRequest(
          `Session command has an unexpected field: ${key}.`,
        );
      }
    }
    const action = request.action;
    if (
      typeof action !== "string" ||
      !(SESSION_COMMAND_ACTIONS as readonly string[]).includes(action)
    ) {
      throw malformedRequest("Session command action is not supported.");
    }
    const resolvedAction = action as ValidatedCommand["action"];
    const capability = request.capability;
    const payload = request.payload;

    if (resolvedAction === "select_sources") {
      if (!isPlainRecord(payload)) {
        throw malformedRequest(
          "select_sources requires a source selections payload.",
        );
      }
      for (const key of Object.keys(payload)) {
        if (key !== "sourceSelections") {
          throw malformedRequest(
            `select_sources payload has an unexpected field: ${key}.`,
          );
        }
      }
      const rawSelections = payload.sourceSelections;
      if (!isPlainRecord(rawSelections)) {
        throw malformedRequest(
          "select_sources requires a source selections object.",
        );
      }
      for (const key of Object.keys(rawSelections)) {
        if (!(SOURCE_SELECTION_KEYS as readonly string[]).includes(key)) {
          throw malformedRequest(
            `sourceSelections has an unexpected field: ${key}.`,
          );
        }
      }
      for (const key of SOURCE_SELECTION_KEYS) {
        if (typeof rawSelections[key] !== "boolean") {
          throw malformedRequest(
            `sourceSelections.${key} must be a boolean.`,
          );
        }
      }
      if (rawSelections.microphone !== true) {
        throw malformedRequest(
          "sourceSelections.microphone must remain selected.",
        );
      }
      return {
        action: resolvedAction,
        capability,
        sourceSelections: {
          microphone: true,
          camera: rawSelections.camera as boolean,
          screen: rawSelections.screen as boolean,
        },
      };
    }

    if (payload !== undefined) {
      if (!isPlainRecord(payload) || Object.keys(payload).length > 0) {
        throw malformedRequest(
          `${resolvedAction} accepts no command payload.`,
        );
      }
    }
    return { action: resolvedAction, capability, sourceSelections: null };
  }

  #validateTransition(transition: unknown): {
    type: SystemTransitionRequest["type"];
    serverNow: Date;
    usageEvent: unknown;
  } {
    if (!isPlainRecord(transition)) {
      throw malformedRequest("System transition must be an object.");
    }
    const type = transition.type;
    if (
      type !== "cutoff" &&
      type !== "revocation" &&
      type !== "usage" &&
      type !== "expiry"
    ) {
      throw malformedRequest("System transition type is not supported.");
    }
    const allowedKeys =
      type === "revocation"
        ? new Set(["type", "serverNow", "reason"])
        : type === "usage"
          ? new Set(["type", "serverNow", "usageEvent"])
          : new Set(["type", "serverNow"]);
    for (const key of Object.keys(transition)) {
      if (!allowedKeys.has(key)) {
        throw malformedRequest(
          `System transition ${type} has an unexpected field: ${key}.`,
        );
      }
    }
    const serverNow = transition.serverNow;
    if (!(serverNow instanceof Date) || Number.isNaN(serverNow.getTime())) {
      throw malformedRequest("System transition serverNow must be a valid Date.");
    }
    if (
      type === "revocation" &&
      (typeof transition.reason !== "string" ||
        transition.reason.trim().length === 0)
    ) {
      throw malformedRequest(
        "Revocation transition requires a non-empty reason.",
      );
    }
    return { type, serverNow, usageEvent: transition.usageEvent };
  }

  #applyUsageTransition(
    sessionId: SessionId,
    usageEvent: unknown,
    serverNow: Date,
  ): SessionState {
    const record = this.#requireSession(sessionId);
    const runtime = this.#runtimeFor(record);

    if (!isPlainRecord(usageEvent)) {
      this.#blockSettlement(record, runtime, "malformed_usage_event", serverNow);
      throw reject(
        "internal_error",
        false,
        ["none"],
        "Provider usage event is malformed; settlement is blocked.",
      );
    }
    if (usageEvent.sessionId !== sessionId) {
      this.#blockSettlement(record, runtime, "unattributable_usage", serverNow);
      throw reject(
        "internal_error",
        false,
        ["none"],
        "Provider usage cannot be attributed to this session; settlement is blocked.",
      );
    }

    let entry;
    try {
      // Ingests through the same ledger `accept` that backs the `UsageSink`
      // seam, synchronously so the transition stays one atomic section.
      entry = this.#ledger.accept(usageEvent as unknown as ProviderUsageEvent);
    } catch (error) {
      const reason = isSpendLedgerError(error)
        ? error.reason
        : "usage_ingestion_failed";
      this.#blockSettlement(record, runtime, reason, serverNow);
      throw reject(
        "internal_error",
        false,
        ["none"],
        "Provider usage is unsupported or unattributable; settlement is blocked.",
      );
    }

    if (!record.ledgerEntryIds.includes(entry.ledgerEntryId)) {
      record.ledgerEntryIds.push(entry.ledgerEntryId);
    }

    if (
      record.settlementState === "settled" ||
      record.settlementState === "released" ||
      record.settlementState === "blocked_unsettled"
    ) {
      // Late provider usage supersedes completed settlement; the reservation
      // is no longer truthfully settled and is blocked rather than released.
      if (
        record.reservationState === "settled" ||
        record.reservationState === "released"
      ) {
        record.reservationState = "partially_settled";
      }
      this.#blockSettlement(
        record,
        runtime,
        "late_usage_after_settlement",
        serverNow,
      );
      throw reject(
        "internal_error",
        false,
        ["none"],
        "Provider usage arrived after settlement; settlement is blocked.",
      );
    }

    if (record.phase === "ending") {
      record.phase = "settling";
    }
    if (record.phase === "created" || record.phase === "active") {
      this.#refreshLimits(record, runtime, serverNow);
    }
    return this.#projectState(record, serverNow);
  }

  #applyExpiryTransition(sessionId: SessionId, serverNow: Date): SessionState {
    const record = this.#lookupRecord(sessionId);
    if (record === null) {
      throw reject(
        "session_not_found",
        false,
        ["return_to_setup"],
        "Session was not found.",
      );
    }
    const runtime = this.#runtimeFor(record);
    const expiresAtMs = Date.parse(record.expiresAtServer);
    if (!Number.isFinite(expiresAtMs)) {
      throw reject(
        "internal_error",
        false,
        ["return_to_setup"],
        "Session expiry is unreadable.",
      );
    }
    if (serverNow.getTime() < expiresAtMs) {
      throw malformedRequest("Session has not reached its absolute expiry.");
    }
    if (record.phase === "expired") {
      return this.#projectState(record, serverNow);
    }
    this.#repository.revokeCapability(record.capabilityChainHeadHash);
    record.phase = "expired";
    if (
      record.settlementState === "not_started" ||
      record.settlementState === "settling"
    ) {
      // An unsettled reservation at absolute expiry is blocked, never released.
      record.settlementState = "blocked_unsettled";
    }
    runtime.settlementDeadline?.cancel();
    runtime.settlementDeadline = null;
    const blocked = record.settlementState === "blocked_unsettled";
    if (blocked) {
      this.#metric("stuck_reservations", 1);
    }
    this.#log({
      event: "session_expired",
      sessionCorrelationId: record.sessionId,
      serverTimestamp: serverNow.toISOString(),
      phase: record.phase,
      settlementState: record.settlementState,
      reservationState: record.reservationState,
      outcome: blocked ? "blocked" : "success",
      failureClass: blocked ? "expired_unsettled" : undefined,
    });
    return this.#projectState(record, serverNow);
  }

  /* --------------------------------------------------------------------- */
  /* Lifecycle, settlement, and limit helpers                              */
  /* --------------------------------------------------------------------- */

  #beginEnding(
    record: SessionRecord,
    runtime: SessionRuntime,
    serverNow: Date,
  ): void {
    record.phase = "ending";
    if (record.settlementState === "not_started") {
      record.settlementState = "settling";
      runtime.settlementStartedAtMs = serverNow.getTime();
      this.#scheduleSettlementDeadline(record, runtime);
    }
  }

  #applyCutoff(
    record: SessionRecord,
    runtime: SessionRuntime,
    serverNow: Date,
  ): void {
    record.phase = "ending";
    record.limitState = "cutoff";
    // Incrementing the generation revokes relay authority for every envelope
    // bound to the previous generation.
    record.authorizationGeneration += 1;
    if (record.settlementState === "not_started") {
      record.settlementState = "settling";
      runtime.settlementStartedAtMs = serverNow.getTime();
      this.#scheduleSettlementDeadline(record, runtime);
    }
    this.#metric("cutoffs", 1);
    this.#log({
      event: "session_cutoff",
      sessionCorrelationId: record.sessionId,
      serverTimestamp: serverNow.toISOString(),
      phase: record.phase,
      limitState: record.limitState,
      settlementState: record.settlementState,
      reservationState: record.reservationState,
      outcome: "success",
    });
  }

  #scheduleSettlementDeadline(
    record: SessionRecord,
    runtime: SessionRuntime,
  ): void {
    runtime.settlementDeadline?.cancel();
    const sessionId = record.sessionId;
    runtime.settlementDeadline = this.#scheduler.schedule(
      SETTLEMENT_DEADLINE_MS,
      () => {
        this.#handleSettlementDeadline(sessionId);
      },
    );
  }

  #handleSettlementDeadline(sessionId: SessionId): void {
    const runtime = this.#runtimes.get(sessionId);
    if (runtime === undefined) {
      return;
    }
    runtime.settlementDeadline = null;
    const record = runtime.record;
    if (record.settlementState !== "settling") {
      return;
    }
    this.#blockSettlement(
      record,
      runtime,
      "settlement_deadline_exceeded",
      this.#serverNow(),
    );
  }

  #blockSettlement(
    record: SessionRecord,
    runtime: SessionRuntime,
    failureClass: string,
    serverNow: Date,
  ): void {
    record.phase = "blocked";
    record.settlementState = "blocked_unsettled";
    runtime.settlementDeadline?.cancel();
    runtime.settlementDeadline = null;
    // The reservation stays `reserved`: blocked_unsettled is never released.
    this.#metric("stuck_reservations", 1);
    this.#log({
      event: "settlement_blocked",
      sessionCorrelationId: record.sessionId,
      serverTimestamp: serverNow.toISOString(),
      phase: record.phase,
      settlementState: record.settlementState,
      reservationState: record.reservationState,
      outcome: "blocked",
      failureClass,
    });
  }

  #refreshLimits(
    record: SessionRecord,
    runtime: SessionRuntime,
    serverNow: Date,
  ): void {
    const totals = this.#ledger.totals(record.sessionId);
    const evaluation = evaluateLimits({
      elapsedSecondsServer: this.#elapsedSeconds(record, serverNow),
      durationSeconds: record.bounds.durationMinutes * 60,
      trustedAccruedCents: totals.trustedAccruedCents,
      attributableInFlightCents: totals.attributableInFlightCents,
      spendCapCents: record.bounds.spendCapCents,
    });
    record.warningReason = evaluation.warningReason;
    record.limitState = evaluation.limitState;
    if (
      evaluation.limitState === "cutoff" &&
      (record.phase === "created" || record.phase === "active")
    ) {
      this.#applyCutoff(record, runtime, serverNow);
    }
  }

  #isReadinessCurrent(
    durationMinutes: DurationMinutes,
    serverNow: Date,
  ): boolean {
    try {
      const decision = this.#readinessVerifier.verify({
        durationMinutes,
        serverNow,
      });
      return isCurrentReadinessDecision(decision, durationMinutes, serverNow);
    } catch {
      return false;
    }
  }

  /* --------------------------------------------------------------------- */
  /* Session, cookie, and projection helpers                               */
  /* --------------------------------------------------------------------- */

  #requireSession(sessionId: SessionId): SessionRecord {
    if (typeof sessionId !== "string" || sessionId.length === 0) {
      throw reject(
        "session_not_found",
        false,
        ["return_to_setup"],
        "Session was not found.",
      );
    }
    const resolution = this.#repository.resolveSession(sessionId);
    if (!resolution.ok) {
      if (resolution.code === "session_expired") {
        throw reject(
          "session_expired",
          false,
          ["return_to_setup"],
          "Session has reached its absolute expiry.",
        );
      }
      throw reject(
        "session_not_found",
        false,
        ["return_to_setup"],
        "Session was not found.",
      );
    }
    this.#runtimeFor(resolution.record);
    return resolution.record;
  }

  #resolveCookieSession(
    kind: CookieKind,
    sessionId: SessionId,
    rawCookie: string,
  ): SessionRecord {
    const parsed = this.#cookieAuthority.parse(kind, rawCookie);
    if (parsed === null) {
      throw reject(
        "session_not_found",
        false,
        ["return_to_setup"],
        "Session was not found.",
      );
    }
    const resolution = this.#repository.resolveCookie(parsed);
    if (!resolution.ok) {
      if (resolution.code === "process_loss") {
        throw reject(
          "process_loss",
          false,
          ["return_to_setup"],
          "Session is not recoverable after process loss.",
        );
      }
      if (resolution.code === "session_expired") {
        throw reject(
          "session_expired",
          false,
          ["return_to_setup"],
          "Session has reached its absolute expiry.",
        );
      }
      throw reject(
        "session_not_found",
        false,
        ["return_to_setup"],
        "Session was not found.",
      );
    }
    if (resolution.record.sessionId !== sessionId) {
      throw reject(
        "session_not_found",
        false,
        ["return_to_setup"],
        "Session was not found.",
      );
    }
    this.#runtimeFor(resolution.record);
    return resolution.record;
  }

  #lookupRecord(sessionId: SessionId): SessionRecord | null {
    if (typeof sessionId !== "string" || sessionId.length === 0) {
      return null;
    }
    const runtime = this.#runtimes.get(sessionId);
    if (runtime !== undefined) {
      return runtime.record;
    }
    const resolution = this.#repository.resolveSession(sessionId);
    return resolution.ok ? resolution.record : null;
  }

  #runtimeFor(record: SessionRecord): SessionRuntime {
    let runtime = this.#runtimes.get(record.sessionId);
    if (runtime === undefined) {
      runtime = {
        record,
        relayEnvelopeCount: 0,
        connectionStateHint: "closed",
        settlementDeadline: null,
        settlementStartedAtMs: null,
      };
      this.#runtimes.set(record.sessionId, runtime);
    } else {
      runtime.record = record;
    }
    return runtime;
  }

  #elapsedSeconds(record: SessionRecord, serverNow: Date): number {
    const createdAtMs = Date.parse(record.createdAtServer);
    if (!Number.isFinite(createdAtMs)) {
      return 0;
    }
    const elapsedMs = serverNow.getTime() - createdAtMs;
    if (elapsedMs <= 0) {
      return 0;
    }
    return Math.floor(elapsedMs / 1000);
  }

  #projectState(record: SessionRecord, serverNow: Date): SessionState {
    const totals = this.#ledger.totals(record.sessionId);
    return {
      phase: record.phase,
      bounds: { ...record.bounds },
      elapsedSecondsServer: this.#elapsedSeconds(record, serverNow),
      trustedAccruedCents: totals.trustedAccruedCents,
      attributableInFlightCents: totals.attributableInFlightCents,
      spendCapCents: record.bounds.spendCapCents,
      warningReason: record.warningReason,
      limitState: record.limitState,
      sourceSelections: { ...record.sourceSelections },
      authorizationGeneration: record.authorizationGeneration,
      reservationState: record.reservationState,
      settlementState: record.settlementState,
      retryCount: record.retryCount,
    };
  }

  #snapshotResponse(
    record: SessionRecord,
    runtime: SessionRuntime,
    serverNow: Date,
  ): SnapshotResponse {
    const totals = this.#ledger.totals(record.sessionId);
    return {
      phase: record.phase,
      connectionStateHint: runtime.connectionStateHint,
      bounds: { ...record.bounds },
      elapsedSecondsServer: this.#elapsedSeconds(record, serverNow),
      trustedAccruedCents: totals.trustedAccruedCents,
      attributableInFlightCents: totals.attributableInFlightCents,
      spendCapCents: record.bounds.spendCapCents,
      warningReason: record.warningReason,
      limitState: record.limitState,
      sourceSelections: { ...record.sourceSelections },
      authorizationGeneration: record.authorizationGeneration,
      capabilityChainHead: record.capabilityChainHeadHash,
      settlementState: record.settlementState,
    };
  }

  #commandResponse(
    record: SessionRecord,
    successorCapability: CapabilityValue,
    serverNow: Date,
  ): SessionCommandResponse {
    return {
      successorCapability,
      phase: record.phase,
      state: this.#projectState(record, serverNow),
      authorizationGeneration: record.authorizationGeneration,
    };
  }

  /**
   * Immutable projection handed to the `Evaluator`: a copy carrying the
   * truthful settled or released settlement state, so evaluation can never
   * mutate authoritative session state.
   */
  #settledProjection(record: SessionRecord): SessionRecord & {
    settlementState: "settled" | "released";
  } {
    if (
      record.settlementState !== "settled" &&
      record.settlementState !== "released"
    ) {
      throw reject(
        "evaluation_not_authorized",
        false,
        ["none"],
        "Evaluation requires a settled or released session.",
      );
    }
    return {
      ...record,
      bounds: { ...record.bounds },
      sourceSelections: { ...record.sourceSelections },
      ledgerEntryIds: [...record.ledgerEntryIds],
      settlementState: record.settlementState,
    };
  }

  #serverNow(): Date {
    const now = this.#clock.nowServer();
    if (!(now instanceof Date) || Number.isNaN(now.getTime())) {
      throw reject(
        "internal_error",
        true,
        ["none"],
        "Server clock is unavailable.",
      );
    }
    return now;
  }

  #log(event: AllowedLogEvent): void {
    const logger = this.#logger;
    if (logger === null) {
      return;
    }
    try {
      logger.log(event);
    } catch {
      // Observability is best-effort and never alters authoritative state.
    }
  }

  #metric(name: MetricName, value: number): void {
    const metrics = this.#metrics;
    if (metrics === null) {
      return;
    }
    try {
      metrics.record(name, value);
    } catch {
      // Observability is best-effort and never alters authoritative state.
    }
  }
}

/** Constructs a server-authoritative session authority. */
export function createSessionAuthority(
  options: SessionAuthorityOptions,
): SessionAuthorityService {
  return new SessionAuthorityService(options);
}
