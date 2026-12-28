/**
 * Rehearsal v5 — participant orchestration controller
 * (MAMBO-57569-05-INTEGRATION).
 *
 * Framework-agnostic state machine and async command coordinator for the
 * wired participant application. It maps the existing route contracts to the
 * existing presentational view props without duplicating provider, media,
 * evaluation, spend, or retention business logic:
 *
 * - setup: server readiness check (`POST /api/readiness`) and session start
 *   (`POST /api/sessions`);
 * - interview: authoritative snapshots (`GET /api/sessions/{id}/snapshot`) and
 *   capability commands (`POST /api/sessions/{id}/commands`);
 * - recovery: non-consuming reconciliation (`GET /api/sessions/{id}/recovery`)
 *   after an ambiguous command outcome, never replaying a consumed request;
 * - report: report retrieval (`GET /api/sessions/{id}/report`) with explicit
 *   pending, not-ready, error, and expired states.
 *
 * Every asynchronous result is guarded by a request token and session epoch,
 * so a delayed or stale response can neither override a newer state nor be
 * rendered as optimistic success.
 */

import {
  DEFAULT_DURATION_MINUTES,
  DEFAULT_SPEND_CAP_DOLLARS,
  SNAPSHOT_RECONCILIATION_INTERVAL_SECONDS,
} from "../contracts";
import type {
  ApiFailure,
  CapabilityValue,
  DurationMinutes,
  EvidenceRecord,
  NextAction,
  Phase,
  ReadinessDecision,
  ReadinessReason,
  ReportRecord,
  SessionBounds,
  SessionId,
  SnapshotResponse,
  SourceKind,
  SourceSelections,
  SourceState,
  SpendCapDollars,
} from "../contracts";
import type { StateSurface } from "../../components/states";
import {
  buildSessionCreationRequest,
  createHttpRehearsalTransport,
  isRehearsalTransportError,
  type RehearsalTransport,
} from "./rehearsal-transport";

const EPOCH_ISO = "1970-01-01T00:00:00.000Z";

/** Re-exported so the hook can drive reconciliation at the contract interval. */
export const REHEARSAL_RECONCILIATION_INTERVAL_MS =
  SNAPSHOT_RECONCILIATION_INTERVAL_SECONDS * 1000;

/** Fail-closed readiness before the server grants an operating window. */
export function createUnverifiedReadiness(
  reason: ReadinessReason = "unverifiable_configuration",
): ReadinessDecision {
  return {
    capturePermitted: false,
    reason,
    checkedAtServer: EPOCH_ISO,
    validUntilServer: EPOCH_ISO,
    operatingWindowSeconds: 0,
  };
}

export interface RehearsalSurfaceNotice {
  readonly surface: StateSurface;
  readonly title?: string;
  readonly message?: string;
  readonly nextActions?: readonly NextAction[];
}

export interface RehearsalSession {
  readonly sessionId: SessionId;
  readonly capability: CapabilityValue | null;
  readonly authorizationGeneration: number;
  readonly bounds: SessionBounds;
  readonly spendCapDollars: SpendCapDollars;
  readonly sourceSelections: SourceSelections;
  readonly phase: Phase;
  readonly snapshot: SnapshotResponse | null;
}

export type RehearsalScreen = "setup" | "interview" | "state" | "report";
export type RehearsalReportStatus =
  | "idle"
  | "pending"
  | "ready"
  | "not_ready"
  | "expired"
  | "error";

export interface RehearsalControllerState {
  readonly screen: RehearsalScreen;
  readonly topic: string;
  readonly preset: string;
  readonly durationMinutes: DurationMinutes;
  readonly spendCapDollars: SpendCapDollars;
  readonly sourceSelections: SourceSelections;
  readonly sourceStates: Record<SourceKind, SourceState>;
  readonly readiness: ReadinessDecision;
  readonly readinessPending: boolean;
  readonly startPending: boolean;
  readonly commandPending: boolean;
  readonly snapshotPending: boolean;
  readonly reportPending: boolean;
  readonly recoveryPending: boolean;
  readonly session: RehearsalSession | null;
  readonly surface: RehearsalSurfaceNotice | null;
  readonly report: ReportRecord | null;
  readonly evidence: readonly EvidenceRecord[];
  readonly reportStatus: RehearsalReportStatus;
  readonly pendingMessage: string | null;
  readonly errorMessage: string | null;
}

export interface RehearsalControllerOptions {
  readonly transport?: RehearsalTransport;
}

function createInitialSourceStates(): Record<SourceKind, SourceState> {
  return {
    microphone: "not_requested",
    camera: "not_requested",
    screen: "not_requested",
  };
}

function createInitialSourceSelections(): SourceSelections {
  return { microphone: true, camera: false, screen: false };
}

function withDerivedScreen(
  state: Omit<RehearsalControllerState, "screen">,
): RehearsalControllerState {
  let screen: RehearsalScreen;
  if (state.session !== null && state.surface !== null) {
    screen = "state";
  } else if (state.report !== null) {
    screen = "report";
  } else if (state.session !== null) {
    screen = "interview";
  } else {
    screen = "setup";
  }
  return { ...state, screen };
}

function createInitialState(): RehearsalControllerState {
  return withDerivedScreen({
    topic: "",
    preset: "",
    durationMinutes: DEFAULT_DURATION_MINUTES,
    spendCapDollars: DEFAULT_SPEND_CAP_DOLLARS,
    sourceSelections: createInitialSourceSelections(),
    sourceStates: createInitialSourceStates(),
    readiness: createUnverifiedReadiness(),
    readinessPending: false,
    startPending: false,
    commandPending: false,
    snapshotPending: false,
    reportPending: false,
    recoveryPending: false,
    session: null,
    surface: null,
    report: null,
    evidence: [],
    reportStatus: "idle",
    pendingMessage: null,
    errorMessage: null,
  });
}

function failureFromUnknown(error: unknown): ApiFailure {
  if (isRehearsalTransportError(error)) {
    return error.failure;
  }
  return {
    ok: false,
    error: {
      code: "internal_error",
      retryable: true,
      nextActions: ["none"],
      message: "An unexpected client error occurred. No success is implied.",
    },
  };
}

function notice(
  surface: StateSurface,
  title: string,
  message: string,
  nextActions: readonly NextAction[],
): RehearsalSurfaceNotice {
  return { surface, title, message, nextActions };
}

function failureNotice(failure: ApiFailure): RehearsalSurfaceNotice {
  const message = failure.error.message;
  const nextActions = failure.error.nextActions;
  switch (failure.error.code) {
    case "session_expired":
    case "process_loss":
      return notice("expired", "Session expired", message, nextActions);
    case "session_not_found":
      return notice("expired", "Session not found", message, nextActions);
    case "report_expired":
      return notice("expired", "Report expired", message, nextActions);
    case "invalid_capability":
      return notice("revoked", "Authorization revoked", message, nextActions);
    case "evaluation_not_authorized":
    case "retry_limit_reached":
    case "session_exists":
    case "relay_rejected":
      return notice("blocked", "Session blocked", message, nextActions);
    default:
      return notice("failed", "Operation failed", message, nextActions);
  }
}

function isTerminalSessionCode(code: ApiFailure["error"]["code"]): boolean {
  return (
    code === "session_expired" ||
    code === "process_loss" ||
    code === "session_not_found" ||
    code === "report_expired" ||
    code === "invalid_capability"
  );
}

/**
 * Orchestrates the wired participant application over one injected transport.
 * Construction performs no I/O; `start()` begins the first readiness check.
 */
export class RehearsalController {
  readonly #transport: RehearsalTransport;
  #state: RehearsalControllerState = createInitialState();
  readonly #listeners = new Set<() => void>();
  #started = false;
  #epoch = 0;
  #readinessToken = 0;
  #startToken = 0;
  #snapshotToken = 0;
  #commandToken = 0;
  #reportToken = 0;
  #recoveryToken = 0;

  constructor(options: RehearsalControllerOptions = {}) {
    this.#transport =
      options.transport ?? createHttpRehearsalTransport();
  }

  readonly subscribe = (listener: () => void): (() => void) => {
    this.#listeners.add(listener);
    return () => {
      this.#listeners.delete(listener);
    };
  };

  readonly getState = (): RehearsalControllerState => this.#state;

  /** Begins the initial server readiness check once after mount. */
  start = (): void => {
    if (this.#started) {
      return;
    }
    this.#started = true;
    void this.checkReadiness();
  };

  setTopic = (topic: string): void => {
    this.#commit({ topic });
  };

  setPreset = (preset: string): void => {
    this.#commit({ preset });
  };

  setDuration = (durationMinutes: DurationMinutes): void => {
    if (durationMinutes === this.#state.durationMinutes) {
      return;
    }
    // The previous readiness decision was for another duration; fail closed
    // immediately until the server re-evaluates.
    this.#commit({
      durationMinutes,
      readiness: createUnverifiedReadiness(),
      errorMessage: null,
    });
    void this.checkReadiness();
  };

  setSpendCap = (spendCapDollars: SpendCapDollars): void => {
    this.#commit({ spendCapDollars });
  };

  setSourceSelection = (source: SourceKind, selected: boolean): void => {
    if (source === "microphone" && !selected) {
      return;
    }
    if (this.#state.sourceSelections[source] === selected) {
      return;
    }
    this.#commit({
      sourceSelections: { ...this.#state.sourceSelections, [source]: selected },
    });
  };

  /** Re-verifies server readiness for the currently selected duration. */
  recheckReadiness = (): void => {
    void this.checkReadiness();
  };

  /** Runs one guarded readiness request, ignoring stale responses. */
  checkReadiness = async (): Promise<void> => {
    const requestId = ++this.#readinessToken;
    const durationMinutes = this.#state.durationMinutes;
    this.#commit({
      readinessPending: true,
      pendingMessage: "Checking server readiness…",
      errorMessage: null,
    });

    try {
      const decision =
        await this.#transport.requestReadiness(durationMinutes);
      if (requestId !== this.#readinessToken) {
        return;
      }
      this.#commit({
        readiness: decision,
        readinessPending: false,
        pendingMessage: null,
        errorMessage: null,
      });
    } catch (error) {
      if (requestId !== this.#readinessToken) {
        return;
      }
      const failure = failureFromUnknown(error);
      this.#commit({
        readiness: createUnverifiedReadiness(),
        readinessPending: false,
        pendingMessage: null,
        errorMessage: failure.error.message,
      });
    }
  };

  /** Creates the session only after a fresh server readiness decision. */
  startSession = async (): Promise<void> => {
    if (this.#state.startPending || this.#state.session !== null) {
      return;
    }
    if (!this.#state.readiness.capturePermitted) {
      this.#commit({
        errorMessage:
          "Readiness does not permit capture; recheck readiness before starting.",
      });
      return;
    }
    if (this.#state.topic.trim().length === 0) {
      this.#commit({ errorMessage: "Enter a topic before starting." });
      return;
    }

    const request = buildSessionCreationRequest({
      topic: this.#state.topic,
      preset: this.#state.preset,
      durationMinutes: this.#state.durationMinutes,
      spendCapDollars: this.#state.spendCapDollars,
      sourceSelections: this.#state.sourceSelections,
    });
    const token = ++this.#startToken;
    const epoch = this.#epoch;
    this.#commit({
      startPending: true,
      pendingMessage: "Creating rehearsal session…",
      errorMessage: null,
      surface: null,
    });

    try {
      const response = await this.#transport.createSession(request);
      if (token !== this.#startToken || epoch !== this.#epoch) {
        return;
      }
      this.#commit({
        startPending: false,
        pendingMessage: null,
        errorMessage: null,
        surface: null,
        report: null,
        evidence: [],
        reportStatus: "idle",
        sourceSelections: response.sourceSelections,
        session: {
          sessionId: response.sessionId,
          capability: response.capability,
          authorizationGeneration: response.authorizationGeneration,
          bounds: response.bounds,
          spendCapDollars: response.spendCapDollars,
          sourceSelections: response.sourceSelections,
          phase: response.phase,
          snapshot: null,
        },
      });
      await this.refreshSnapshot();
    } catch (error) {
      if (token !== this.#startToken || epoch !== this.#epoch) {
        return;
      }
      const failure = failureFromUnknown(error);
      this.#commit({
        startPending: false,
        pendingMessage: null,
        errorMessage: failure.error.message,
        ...(failure.error.code === "readiness_blocked"
          ? { readiness: createUnverifiedReadiness() }
          : {}),
      });
    }
  };

  /** Fetches authoritative snapshot state; a failure never implies success. */
  refreshSnapshot = async (): Promise<void> => {
    const session = this.#state.session;
    if (session === null || this.#state.snapshotPending) {
      return;
    }
    const token = ++this.#snapshotToken;
    const epoch = this.#epoch;
    const sessionId = session.sessionId;
    this.#commit({ snapshotPending: true });

    try {
      const snapshot = await this.#transport.getSnapshot(sessionId);
      if (
        token !== this.#snapshotToken ||
        epoch !== this.#epoch ||
        this.#state.session?.sessionId !== sessionId
      ) {
        return;
      }
      this.#applySnapshot(sessionId, snapshot);
      return;
    } catch (error) {
      if (
        token !== this.#snapshotToken ||
        epoch !== this.#epoch ||
        this.#state.session?.sessionId !== sessionId
      ) {
        return;
      }
      const failure = failureFromUnknown(error);
      this.#commit({ snapshotPending: false });
      if (
        failure.error.code === "internal_error" ||
        failure.error.code === "snapshot_rate_limited" ||
        failure.error.code === "recovery_rate_limited"
      ) {
        this.#commit({
          errorMessage: failure.error.message,
        });
        return;
      }
      this.#applyFailure(sessionId, failure);
    }
  };

  /** Ends the active session through the capability command route. */
  endSession = async (): Promise<void> => {
    await this.#performCommand("end_session", {
      pendingMessage: "Ending session…",
      next: "snapshot",
    });
  };

  /** Requests evaluation authorization, then retrieves the report. */
  requestEvaluation = async (): Promise<void> => {
    await this.#performCommand("request_evaluation", {
      pendingMessage: "Requesting evaluation…",
      next: "report",
    });
  };

  /** Requests one of the two permitted evaluation retries. */
  retryEvaluation = async (): Promise<void> => {
    await this.#performCommand("retry_evaluation", {
      pendingMessage: "Retrying evaluation…",
      next: "report",
    });
  };

  /** Retrieves the completed report or renders the factual failure state. */
  loadReport = async (): Promise<void> => {
    const session = this.#state.session;
    if (session === null || this.#state.reportPending) {
      return;
    }
    const token = ++this.#reportToken;
    const epoch = this.#epoch;
    const sessionId = session.sessionId;
    this.#commit({
      reportPending: true,
      reportStatus: "pending",
      pendingMessage: "Retrieving report…",
      errorMessage: null,
    });

    try {
      const report = await this.#transport.getReport(sessionId);
      if (
        token !== this.#reportToken ||
        epoch !== this.#epoch ||
        this.#state.session?.sessionId !== sessionId
      ) {
        return;
      }
      this.#commit({
        reportPending: false,
        pendingMessage: null,
        report,
        evidence: [],
        reportStatus: "ready",
        surface: null,
        errorMessage: null,
      });
    } catch (error) {
      if (
        token !== this.#reportToken ||
        epoch !== this.#epoch ||
        this.#state.session?.sessionId !== sessionId
      ) {
        return;
      }
      const failure = failureFromUnknown(error);
      this.#commit({
        reportPending: false,
        pendingMessage: null,
        reportStatus:
          failure.error.code === "report_not_ready"
            ? "not_ready"
            : failure.error.code === "report_expired"
              ? "expired"
              : isTerminalSessionCode(failure.error.code)
                ? "expired"
                : "error",
        surface:
          failure.error.code === "report_not_ready"
            ? notice(
                "failed",
                "Report not ready",
                failure.error.message,
                failure.error.nextActions,
              )
            : failureNotice(failure),
        errorMessage: null,
      });
    }
  };

  /**
   * Non-consuming recovery after an ambiguous acknowledgement. It never
   * replays the consumed command capability and never invents lifecycle state.
   */
  recoverSession = async (): Promise<void> => {
    const session = this.#state.session;
    if (session === null || this.#state.recoveryPending) {
      return;
    }
    const token = ++this.#recoveryToken;
    const epoch = this.#epoch;
    const sessionId = session.sessionId;
    this.#commit({
      recoveryPending: true,
      commandPending: false,
      pendingMessage: "Reconciling session state…",
      errorMessage: null,
    });

    try {
      const recovery = await this.#transport.getRecovery(sessionId);
      if (
        token !== this.#recoveryToken ||
        epoch !== this.#epoch ||
        this.#state.session?.sessionId !== sessionId
      ) {
        return;
      }
      const current = this.#state.session;
      if (current === null) {
        return;
      }
      const expired = recovery.phase === "expired";
      this.#commit({
        recoveryPending: false,
        commandPending: false,
        pendingMessage: null,
        session: {
          ...current,
          capability: null,
          phase: recovery.phase,
        },
        surface: expired
          ? notice(
              "expired",
              "Session expired",
              "The session has expired and cannot be recovered.",
              ["return_to_setup"],
            )
          : notice(
              "blocked",
              "Session recovered",
              `Authoritative phase: ${recovery.phase}. The prior request was not replayed; return to setup to start a new rehearsal.`,
              ["return_to_setup"],
            ),
      });
    } catch (error) {
      if (
        token !== this.#recoveryToken ||
        epoch !== this.#epoch ||
        this.#state.session?.sessionId !== sessionId
      ) {
        return;
      }
      const failure = failureFromUnknown(error);
      this.#commit({
        recoveryPending: false,
        commandPending: false,
        pendingMessage: null,
      });
      this.#applyFailure(sessionId, failure);
    }
  };

  /** Routes a StateView next action to the matching guarded operation. */
  handleNextAction = (action: NextAction): void => {
    switch (action) {
      case "recheck_readiness":
        if (this.#state.session === null) {
          void this.checkReadiness();
        }
        return;
      case "return_to_setup":
        this.resetToSetup();
        return;
      case "retry_evaluation":
        void this.retryEvaluation();
        return;
      case "view_report":
        void this.loadReport();
        return;
      case "recover_session":
        void this.recoverSession();
        return;
      case "end_session":
        void this.endSession();
        return;
      default:
        return;
    }
  };

  /** Returns to setup and invalidates every in-flight response. */
  resetToSetup = (): void => {
    this.#epoch += 1;
    this.#readinessToken += 1;
    const initial = createInitialState();
    this.#commit({
      topic: initial.topic,
      preset: initial.preset,
      durationMinutes: this.#state.durationMinutes,
      spendCapDollars: this.#state.spendCapDollars,
      sourceSelections: createInitialSourceSelections(),
      sourceStates: createInitialSourceStates(),
      readiness: createUnverifiedReadiness(),
      readinessPending: false,
      startPending: false,
      commandPending: false,
      snapshotPending: false,
      reportPending: false,
      recoveryPending: false,
      session: null,
      surface: null,
      report: null,
      evidence: [],
      reportStatus: "idle",
      pendingMessage: null,
      errorMessage: null,
    });
    void this.checkReadiness();
  };

  async #performCommand(
    action: "end_session" | "request_evaluation" | "retry_evaluation",
    options: {
      readonly pendingMessage: string;
      readonly next: "snapshot" | "report";
    },
  ): Promise<void> {
    const session = this.#state.session;
    if (
      session === null ||
      session.capability === null ||
      this.#state.commandPending ||
      this.#state.recoveryPending
    ) {
      return;
    }
    const token = ++this.#commandToken;
    const epoch = this.#epoch;
    const sessionId = session.sessionId;
    const request = { capability: session.capability, action };
    this.#commit({
      commandPending: true,
      pendingMessage: options.pendingMessage,
      errorMessage: null,
    });

    try {
      const response = await this.#transport.sendCommand(sessionId, request);
      if (
        token !== this.#commandToken ||
        epoch !== this.#epoch ||
        this.#state.session?.sessionId !== sessionId
      ) {
        return;
      }
      const current = this.#state.session;
      if (current === null) {
        return;
      }
      this.#commit({
        commandPending: false,
        pendingMessage:
          options.next === "report" ? "Retrieving report…" : null,
        errorMessage: null,
        surface: null,
        session: {
          ...current,
          capability: response.successorCapability,
          authorizationGeneration: response.authorizationGeneration,
          bounds: response.state.bounds,
          sourceSelections: response.state.sourceSelections,
          phase: response.phase,
        },
      });
      if (options.next === "report") {
        await this.loadReport();
      } else {
        await this.refreshSnapshot();
      }
    } catch (error) {
      if (
        token !== this.#commandToken ||
        epoch !== this.#epoch ||
        this.#state.session?.sessionId !== sessionId
      ) {
        return;
      }
      const failure = failureFromUnknown(error);
      if (
        isRehearsalTransportError(error) &&
        error.kind === "network"
      ) {
        // Outcome is ambiguous: never replay the consumed command; reconcile
        // through the non-consuming recovery route instead.
        this.#commit({ commandPending: false });
        await this.recoverSession();
        return;
      }
      this.#commit({ commandPending: false, pendingMessage: null });
      this.#applyFailure(sessionId, failure);
    }
  }

  #applySnapshot(sessionId: SessionId, snapshot: SnapshotResponse): void {
    const current = this.#state.session;
    if (current === null || current.sessionId !== sessionId) {
      return;
    }
    const session: RehearsalSession = {
      ...current,
      phase: snapshot.phase,
      bounds: snapshot.bounds,
      sourceSelections: snapshot.sourceSelections,
      authorizationGeneration: snapshot.authorizationGeneration,
      snapshot,
    };

    let surface: RehearsalSurfaceNotice | null = null;
    let pendingMessage: string | null = null;
    let reportStatus = this.#state.reportStatus;
    switch (snapshot.phase) {
      case "report_ready":
        pendingMessage =
          this.#state.report === null ? "Preparing report…" : null;
        break;
      case "evaluation_authorized":
        pendingMessage = "Retrieving report…";
        break;
      case "evaluating":
        pendingMessage = "Evaluation in progress…";
        break;
      case "evaluation_failed":
        surface = notice(
          "failed",
          "Evaluation failed",
          "The evaluation did not complete. No success is implied.",
          ["retry_evaluation"],
        );
        reportStatus = this.#state.reportStatus === "ready"
          ? "ready"
          : "error";
        break;
      case "expired":
        surface = notice(
          "expired",
          "Session expired",
          "The session has expired and cannot be recovered.",
          ["return_to_setup"],
        );
        reportStatus = "expired";
        break;
      case "blocked":
        surface = notice(
          "blocked",
          "Session blocked",
          "The session is blocked and cannot continue.",
          ["return_to_setup"],
        );
        break;
      default:
        break;
    }

    this.#commit({
      session,
      snapshotPending: false,
      surface,
      pendingMessage,
      reportStatus,
      errorMessage: null,
    });

    if (
      this.#state.report === null &&
      !this.#state.reportPending &&
      (snapshot.phase === "report_ready" ||
        snapshot.phase === "evaluation_authorized")
    ) {
      void this.loadReport();
    }
  }

  #applyFailure(sessionId: SessionId, failure: ApiFailure): void {
    const current = this.#state.session;
    if (current === null || current.sessionId !== sessionId) {
      return;
    }
    const terminal = isTerminalSessionCode(failure.error.code);
    this.#commit({
      pendingMessage: null,
      snapshotPending: false,
      reportPending: false,
      surface: failureNotice(failure),
      ...(terminal
        ? {
            session: {
              ...current,
              capability: null,
            },
          }
        : {}),
      ...(failure.error.code === "readiness_blocked"
        ? { readiness: createUnverifiedReadiness() }
        : {}),
    });
  }

  #commit(patch: Partial<Omit<RehearsalControllerState, "screen">>): void {
    const merged = { ...this.#state, ...patch };
    const { screen: _previousScreen, ...withoutScreen } = merged;
    void _previousScreen;
    this.#state = withDerivedScreen(withoutScreen);
    for (const listener of [...this.#listeners]) {
      try {
        listener();
      } catch {
        // One subscriber failure must not block other state listeners.
      }
    }
  }
}

/** Constructs one participant orchestration controller. */
export function createRehearsalController(
  options: RehearsalControllerOptions = {},
): RehearsalController {
  return new RehearsalController(options);
}
