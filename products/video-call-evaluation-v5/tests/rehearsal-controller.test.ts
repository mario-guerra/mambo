import { describe, expect, it } from "vitest";

import {
  COMPLETED_REPORT_FIXTURE,
  READINESS_BLOCKED_FIXTURE,
  READINESS_SUPPORTED_FIXTURE,
  RECOVERY_RESPONSE_FIXTURE,
  SESSION_COMMAND_RESPONSE_FIXTURE,
  SESSION_CREATION_RESPONSE_FIXTURE,
  SNAPSHOT_RESPONSE_FIXTURE,
} from "../lib/contracts/fixtures";
import type {
  ApiFailure,
  DurationMinutes,
  ReadinessDecision,
  RecoveryResponse,
  RelayAcceptedResponse,
  RelayEnvelope,
  ReportRecord,
  SessionCommandRequest,
  SessionCommandResponse,
  SessionCreationRequest,
  SessionCreationResponse,
  SessionId,
  SnapshotResponse,
} from "../lib/contracts";
import {
  createRehearsalController,
  type RehearsalController,
} from "../lib/integration/rehearsal-controller";
import {
  RehearsalTransportError,
  type RehearsalTransport,
} from "../lib/integration/rehearsal-transport";

interface Deferred<T> {
  readonly promise: Promise<T>;
  resolve(value: T): void;
  reject(reason?: unknown): void;
}

function deferred<T>(): Deferred<T> {
  let resolve!: (value: T) => void;
  let reject!: (reason?: unknown) => void;
  const promise = new Promise<T>((res, rej) => {
    resolve = res;
    reject = rej;
  });
  return { promise, resolve, reject };
}

interface ReadinessCall extends Deferred<ReadinessDecision> {
  readonly durationMinutes: DurationMinutes;
}
interface CreateCall extends Deferred<SessionCreationResponse> {
  readonly request: SessionCreationRequest;
}
interface CommandCall extends Deferred<SessionCommandResponse> {
  readonly sessionId: SessionId;
  readonly request: SessionCommandRequest;
}
interface SnapshotCall extends Deferred<SnapshotResponse> {
  readonly sessionId: SessionId;
}
interface ReportCall extends Deferred<ReportRecord> {
  readonly sessionId: SessionId;
}
interface RecoveryCall extends Deferred<RecoveryResponse> {
  readonly sessionId: SessionId;
}
interface RelayCall extends Deferred<RelayAcceptedResponse> {
  readonly sessionId: SessionId;
  readonly envelope: RelayEnvelope;
}

class ManualTransport implements RehearsalTransport {
  readonly readiness: ReadinessCall[] = [];
  readonly create: CreateCall[] = [];
  readonly commands: CommandCall[] = [];
  readonly snapshots: SnapshotCall[] = [];
  readonly reports: ReportCall[] = [];
  readonly recoveries: RecoveryCall[] = [];
  readonly relays: RelayCall[] = [];

  requestReadiness(
    durationMinutes: DurationMinutes,
  ): Promise<ReadinessDecision> {
    const call = { ...deferred<ReadinessDecision>(), durationMinutes };
    this.readiness.push(call);
    return call.promise;
  }

  createSession(
    request: SessionCreationRequest,
  ): Promise<SessionCreationResponse> {
    const call = { ...deferred<SessionCreationResponse>(), request };
    this.create.push(call);
    return call.promise;
  }

  sendCommand(
    sessionId: SessionId,
    request: SessionCommandRequest,
  ): Promise<SessionCommandResponse> {
    const call = { ...deferred<SessionCommandResponse>(), sessionId, request };
    this.commands.push(call);
    return call.promise;
  }

  getRecovery(sessionId: SessionId): Promise<RecoveryResponse> {
    const call = { ...deferred<RecoveryResponse>(), sessionId };
    this.recoveries.push(call);
    return call.promise;
  }

  getSnapshot(sessionId: SessionId): Promise<SnapshotResponse> {
    const call = { ...deferred<SnapshotResponse>(), sessionId };
    this.snapshots.push(call);
    return call.promise;
  }

  sendRelay(
    sessionId: SessionId,
    envelope: RelayEnvelope,
  ): Promise<RelayAcceptedResponse> {
    const call = { ...deferred<RelayAcceptedResponse>(), sessionId, envelope };
    this.relays.push(call);
    return call.promise;
  }

  getReport(sessionId: SessionId): Promise<ReportRecord> {
    const call = { ...deferred<ReportRecord>(), sessionId };
    this.reports.push(call);
    return call.promise;
  }
}

async function flush(rounds = 4): Promise<void> {
  for (let index = 0; index < rounds; index += 1) {
    await Promise.resolve();
  }
}

function apiError(
  code: ApiFailure["error"]["code"],
  nextActions: ApiFailure["error"]["nextActions"] = ["return_to_setup"],
): RehearsalTransportError {
  return new RehearsalTransportError("api", {
    ok: false,
    error: {
      code,
      retryable: false,
      nextActions,
      message: `fixture ${code}`,
    },
  });
}

async function primeReadiness(
  controller: RehearsalController,
  transport: ManualTransport,
  decision: ReadinessDecision = READINESS_SUPPORTED_FIXTURE,
): Promise<void> {
  const promise = controller.checkReadiness();
  const call = transport.readiness.at(-1);
  if (call === undefined) {
    throw new Error("expected readiness request");
  }
  call.resolve(decision);
  await promise;
}

async function bootSession(
  controller: RehearsalController,
  transport: ManualTransport,
  snapshot: SnapshotResponse = SNAPSHOT_RESPONSE_FIXTURE,
): Promise<void> {
  const promise = controller.startSession();
  const createCall = transport.create.at(-1);
  if (createCall === undefined) {
    throw new Error("expected session creation request");
  }
  expect(controller.getState().startPending).toBe(true);
  expect(controller.getState().session).toBeNull();
  createCall.resolve(SESSION_CREATION_RESPONSE_FIXTURE);
  await flush();
  const snapshotCall = transport.snapshots.at(-1);
  if (snapshotCall === undefined) {
    throw new Error("expected snapshot request");
  }
  snapshotCall.resolve(snapshot);
  await promise;
}

describe("participant orchestration controller", () => {
  it("starts fail-closed and only becomes permitted after a resolved server readiness decision", async () => {
    const transport = new ManualTransport();
    const controller = createRehearsalController({ transport });
    const initial = controller.getState();

    expect(initial.screen).toBe("setup");
    expect(initial.readiness.capturePermitted).toBe(false);
    expect(initial.readiness.reason).toBe("unverifiable_configuration");
    expect(initial.sourceSelections).toEqual({
      microphone: true,
      camera: false,
      screen: false,
    });
    expect(initial.sourceStates).toEqual({
      microphone: "not_requested",
      camera: "not_requested",
      screen: "not_requested",
    });
    expect(transport.readiness).toHaveLength(0);

    const { setTopic, setSpendCap, setSourceSelection } = controller;
    setTopic("Detached callback topic");
    setSpendCap(5);
    setSourceSelection("camera", true);
    expect(controller.getState().topic).toBe("Detached callback topic");
    expect(controller.getState().spendCapDollars).toBe(5);
    expect(controller.getState().sourceSelections).toEqual({
      microphone: true,
      camera: true,
      screen: false,
    });

    const pending = controller.checkReadiness();
    expect(transport.readiness).toHaveLength(1);
    expect(transport.readiness[0].durationMinutes).toBe(10);
    expect(controller.getState().readinessPending).toBe(true);
    expect(controller.getState().readiness.capturePermitted).toBe(false);
    expect(controller.getState().pendingMessage).not.toBeNull();

    transport.readiness[0].resolve(READINESS_SUPPORTED_FIXTURE);
    await pending;
    expect(controller.getState().readiness).toEqual(
      READINESS_SUPPORTED_FIXTURE,
    );
    expect(controller.getState().readinessPending).toBe(false);
    expect(controller.getState().pendingMessage).toBeNull();
  });

  it("ignores a delayed readiness response after the duration changes", async () => {
    const transport = new ManualTransport();
    const controller = createRehearsalController({ transport });

    const stale = controller.checkReadiness();
    controller.setDuration(15);
    expect(transport.readiness.map((call) => call.durationMinutes)).toEqual([
      10, 15,
    ]);
    expect(controller.getState().durationMinutes).toBe(15);
    expect(controller.getState().readiness.capturePermitted).toBe(false);

    transport.readiness[1].resolve(READINESS_BLOCKED_FIXTURE);
    await flush();
    expect(controller.getState().readiness).toEqual(
      READINESS_BLOCKED_FIXTURE,
    );

    transport.readiness[0].resolve(READINESS_SUPPORTED_FIXTURE);
    await stale;
    await flush();
    expect(controller.getState().readiness).toEqual(
      READINESS_BLOCKED_FIXTURE,
    );
    expect(controller.getState().readiness.capturePermitted).toBe(false);
  });

  it("renders readiness failure as blocked with a truthful error, never optimistic", async () => {
    const transport = new ManualTransport();
    const controller = createRehearsalController({ transport });
    const pending = controller.checkReadiness();
    transport.readiness[0].reject(
      new RehearsalTransportError("network", {
        ok: false,
        error: {
          code: "internal_error",
          retryable: true,
          nextActions: ["none"],
          message: "The server could not be reached. No success is implied.",
        },
      }),
    );
    await pending;

    const state = controller.getState();
    expect(state.readiness.capturePermitted).toBe(false);
    expect(state.readiness.reason).toBe("unverifiable_configuration");
    expect(state.readinessPending).toBe(false);
    expect(state.errorMessage).toBe(
      "The server could not be reached. No success is implied.",
    );
    expect(state.screen).toBe("setup");
  });

  it("requires readiness and a non-empty topic before creating a session", async () => {
    const transport = new ManualTransport();
    const controller = createRehearsalController({ transport });
    await controller.startSession();
    expect(transport.create).toHaveLength(0);
    expect(controller.getState().errorMessage).not.toBeNull();

    await primeReadiness(controller, transport);
    controller.setTopic("   ");
    await controller.startSession();
    expect(transport.create).toHaveLength(0);
    expect(controller.getState().errorMessage).toBe(
      "Enter a topic before starting.",
    );

    controller.setTopic("  A rehearsal topic  ");
    controller.setPreset("  interviewer  ");
    controller.setSpendCap(5);
    controller.setSourceSelection("camera", true);
    const promise = controller.startSession();
    expect(transport.create).toHaveLength(1);
    expect(transport.create[0].request).toEqual({
      topic: "A rehearsal topic",
      preset: "interviewer",
      durationMinutes: 10,
      spendCapDollars: 5,
      cameraSelected: true,
      screenSelected: false,
    });
    expect(controller.getState().session).toBeNull();
    expect(controller.getState().screen).toBe("setup");
    transport.create[0].resolve(SESSION_CREATION_RESPONSE_FIXTURE);
    await flush();
    transport.snapshots[0].resolve(SNAPSHOT_RESPONSE_FIXTURE);
    await promise;
  });

  it("ignores a delayed session-creation response after returning to setup", async () => {
    const transport = new ManualTransport();
    const controller = createRehearsalController({ transport });
    await primeReadiness(controller, transport);
    controller.setTopic("A rehearsal topic");
    const startPromise = controller.startSession();
    expect(transport.create).toHaveLength(1);

    controller.resetToSetup();
    const readinessAfterReset = transport.readiness.at(-1);
    expect(readinessAfterReset).toBeDefined();
    readinessAfterReset?.resolve(READINESS_SUPPORTED_FIXTURE);
    await flush();

    transport.create[0].resolve(SESSION_CREATION_RESPONSE_FIXTURE);
    await startPromise;
    await flush();

    expect(controller.getState().session).toBeNull();
    expect(controller.getState().screen).toBe("setup");
    expect(controller.getState().startPending).toBe(false);
    expect(transport.snapshots).toHaveLength(0);
  });

  it("boots an interview from authoritative snapshot state after session creation", async () => {
    const transport = new ManualTransport();
    const controller = createRehearsalController({ transport });
    await primeReadiness(controller, transport);
    controller.setTopic("A rehearsal topic");
    await bootSession(controller, transport, {
      ...SNAPSHOT_RESPONSE_FIXTURE,
      phase: "active",
      elapsedSecondsServer: 42,
      trustedAccruedCents: 15,
      attributableInFlightCents: 7,
      warningReason: "time_80",
      limitState: "warning",
      connectionStateHint: "connected",
    });

    const state = controller.getState();
    expect(state.screen).toBe("interview");
    expect(state.session?.sessionId).toBe("session-fixture-1");
    expect(state.session?.capability).toBe("capability-fixture-1");
    expect(state.session?.phase).toBe("active");
    expect(state.session?.snapshot?.elapsedSecondsServer).toBe(42);
    expect(state.session?.snapshot?.trustedAccruedCents).toBe(15);
    expect(state.session?.snapshot?.warningReason).toBe("time_80");
    expect(state.startPending).toBe(false);
    expect(state.pendingMessage).toBeNull();
  });

  it("sends end-session and evaluation commands with successor capabilities and loads the report", async () => {
    const transport = new ManualTransport();
    const controller = createRehearsalController({ transport });
    await primeReadiness(controller, transport);
    controller.setTopic("A rehearsal topic");
    await bootSession(controller, transport);

    const ending = controller.endSession();
    expect(transport.commands).toHaveLength(1);
    expect(transport.commands[0].sessionId).toBe("session-fixture-1");
    expect(transport.commands[0].request).toEqual({
      capability: "capability-fixture-1",
      action: "end_session",
    });
    expect(controller.getState().commandPending).toBe(true);
    expect(controller.getState().session?.phase).toBe("active");

    transport.commands[0].resolve({
      ...SESSION_COMMAND_RESPONSE_FIXTURE,
      phase: "ending",
      state: { ...SESSION_COMMAND_RESPONSE_FIXTURE.state, phase: "ending" },
    });
    await flush();
    expect(controller.getState().commandPending).toBe(false);
    expect(controller.getState().session?.capability).toBe(
      "capability-fixture-2",
    );
    expect(controller.getState().session?.phase).toBe("ending");
    const endingSnapshot = transport.snapshots.at(-1);
    expect(endingSnapshot).toBeDefined();
    endingSnapshot?.resolve({ ...SNAPSHOT_RESPONSE_FIXTURE, phase: "ending" });
    await ending;

    const snapshotPromise = controller.refreshSnapshot();
    transport.snapshots.at(-1)?.resolve({
      ...SNAPSHOT_RESPONSE_FIXTURE,
      phase: "settled",
      settlementState: "settled",
    });
    await snapshotPromise;
    expect(controller.getState().session?.phase).toBe("settled");

    const evaluation = controller.requestEvaluation();
    expect(transport.commands).toHaveLength(2);
    expect(transport.commands[1].request).toEqual({
      capability: "capability-fixture-2",
      action: "request_evaluation",
    });
    transport.commands[1].resolve({
      ...SESSION_COMMAND_RESPONSE_FIXTURE,
      successorCapability: "capability-fixture-3",
      phase: "evaluation_authorized",
      state: {
        ...SESSION_COMMAND_RESPONSE_FIXTURE.state,
        phase: "evaluation_authorized",
        settlementState: "settled",
      },
    });
    await flush();
    expect(transport.reports).toHaveLength(1);
    expect(transport.reports[0].sessionId).toBe("session-fixture-1");
    expect(controller.getState().reportPending).toBe(true);
    expect(controller.getState().reportStatus).toBe("pending");
    expect(controller.getState().report).toBeNull();

    transport.reports[0].resolve(COMPLETED_REPORT_FIXTURE);
    await evaluation;
    const state = controller.getState();
    expect(state.report).toEqual(COMPLETED_REPORT_FIXTURE);
    expect(state.evidence).toEqual([]);
    expect(state.reportStatus).toBe("ready");
    expect(state.screen).toBe("report");
    expect(state.session?.capability).toBe("capability-fixture-3");
  });

  it("auto-loads a report on report_ready snapshots and renders factual not-ready/expired states", async () => {
    const transport = new ManualTransport();
    const controller = createRehearsalController({ transport });
    await primeReadiness(controller, transport);
    controller.setTopic("A rehearsal topic");
    await bootSession(controller, transport);

    const readySnapshot = controller.refreshSnapshot();
    transport.snapshots.at(-1)?.resolve({
      ...SNAPSHOT_RESPONSE_FIXTURE,
      phase: "report_ready",
      settlementState: "settled",
    });
    await readySnapshot;
    expect(transport.reports).toHaveLength(1);

    transport.reports[0].reject(
      apiError("report_not_ready", ["none"]),
    );
    await flush();
    let state = controller.getState();
    expect(state.report).toBeNull();
    expect(state.reportStatus).toBe("not_ready");
    expect(state.screen).toBe("state");
    expect(state.surface?.surface).toBe("failed");
    expect(state.surface?.title).toBe("Report not ready");
    expect(state.surface?.nextActions).toEqual(["none"]);

    controller.handleNextAction("view_report");
    expect(transport.reports).toHaveLength(2);
    transport.reports[1].reject(
      apiError("report_expired", ["return_to_setup"]),
    );
    await flush();
    state = controller.getState();
    expect(state.report).toBeNull();
    expect(state.reportStatus).toBe("expired");
    expect(state.screen).toBe("state");
    expect(state.surface?.surface).toBe("expired");
    expect(state.surface?.nextActions).toEqual(["return_to_setup"]);
  });

  it("renders evaluation_failed as a truthful surface and retries with the current capability", async () => {
    const transport = new ManualTransport();
    const controller = createRehearsalController({ transport });
    await primeReadiness(controller, transport);
    controller.setTopic("A rehearsal topic");
    await bootSession(controller, transport);

    const snapshotPromise = controller.refreshSnapshot();
    transport.snapshots.at(-1)?.resolve({
      ...SNAPSHOT_RESPONSE_FIXTURE,
      phase: "evaluation_failed",
      settlementState: "settled",
    });
    await snapshotPromise;
    let state = controller.getState();
    expect(state.screen).toBe("state");
    expect(state.surface?.surface).toBe("failed");
    expect(state.surface?.title).toBe("Evaluation failed");
    expect(state.surface?.nextActions).toEqual(["retry_evaluation"]);

    controller.handleNextAction("retry_evaluation");
    expect(transport.commands).toHaveLength(1);
    expect(transport.commands[0].request).toEqual({
      capability: "capability-fixture-1",
      action: "retry_evaluation",
    });
    transport.commands[0].resolve({
      ...SESSION_COMMAND_RESPONSE_FIXTURE,
      phase: "evaluation_authorized",
      state: {
        ...SESSION_COMMAND_RESPONSE_FIXTURE.state,
        phase: "evaluation_authorized",
        settlementState: "settled",
      },
    });
    await flush();
    expect(transport.reports).toHaveLength(1);
    transport.reports[0].resolve(COMPLETED_REPORT_FIXTURE);
    await flush();
    state = controller.getState();
    expect(state.screen).toBe("report");
    expect(state.report?.reportId).toBe(COMPLETED_REPORT_FIXTURE.reportId);
  });

  it("reconciles an ambiguous command over recovery without replaying the command", async () => {
    const transport = new ManualTransport();
    const controller = createRehearsalController({ transport });
    await primeReadiness(controller, transport);
    controller.setTopic("A rehearsal topic");
    await bootSession(controller, transport);

    const ending = controller.endSession();
    transport.commands[0].reject(
      new RehearsalTransportError("network", {
        ok: false,
        error: {
          code: "internal_error",
          retryable: true,
          nextActions: ["none"],
          message: "The server could not be reached. No success is implied.",
        },
      }),
    );
    await flush();
    expect(transport.commands).toHaveLength(1);
    expect(transport.recoveries).toHaveLength(1);
    expect(transport.recoveries[0].sessionId).toBe("session-fixture-1");
    expect(controller.getState().recoveryPending).toBe(true);
    expect(controller.getState().commandPending).toBe(false);

    transport.recoveries[0].resolve(RECOVERY_RESPONSE_FIXTURE);
    await ending;
    const state = controller.getState();
    expect(state.session?.capability).toBeNull();
    expect(state.session?.phase).toBe(RECOVERY_RESPONSE_FIXTURE.phase);
    expect(state.surface?.surface).toBe("blocked");
    expect(state.surface?.title).toBe("Session recovered");
    expect(state.surface?.nextActions).toEqual(["return_to_setup"]);
    expect(state.recoveryPending).toBe(false);
  });

  it("ignores delayed snapshot and report responses after returning to setup", async () => {
    const transport = new ManualTransport();
    const controller = createRehearsalController({ transport });
    await primeReadiness(controller, transport);
    controller.setTopic("A rehearsal topic");
    await bootSession(controller, transport);

    const snapshotPromise = controller.refreshSnapshot();
    const pendingSnapshot = transport.snapshots.at(-1);
    controller.resetToSetup();
    transport.readiness.at(-1)?.resolve(READINESS_SUPPORTED_FIXTURE);
    await flush();
    pendingSnapshot?.resolve({ ...SNAPSHOT_RESPONSE_FIXTURE, phase: "expired" });
    await snapshotPromise;
    expect(controller.getState().session).toBeNull();
    expect(controller.getState().screen).toBe("setup");
    expect(controller.getState().surface).toBeNull();

    await primeReadiness(controller, transport);
    controller.setTopic("Another rehearsal topic");
    await bootSession(controller, transport);
    const readySnapshot = controller.refreshSnapshot();
    transport.snapshots.at(-1)?.resolve({
      ...SNAPSHOT_RESPONSE_FIXTURE,
      phase: "report_ready",
      settlementState: "settled",
    });
    await readySnapshot;
    const pendingReport = transport.reports.at(-1);
    expect(pendingReport).toBeDefined();

    controller.resetToSetup();
    transport.readiness.at(-1)?.resolve(READINESS_SUPPORTED_FIXTURE);
    await flush();
    pendingReport?.resolve(COMPLETED_REPORT_FIXTURE);
    await flush();

    expect(controller.getState().report).toBeNull();
    expect(controller.getState().screen).toBe("setup");
    expect(controller.getState().session).toBeNull();
  });
});
