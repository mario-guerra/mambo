import { expect, test, type Page, type Route } from "@playwright/test";

import { POST as commandPost } from "../../app/api/sessions/[id]/commands/route";
import { GET as reportGet } from "../../app/api/sessions/[id]/report/route";
import {
  SESSION_RUNTIME_BINDING_GLOBAL_KEY,
  SESSION_RUNTIME_GLOBAL_KEY,
  bindSessionRuntime,
} from "../../app/api/sessions/_lib/global-runtime";
import type { SessionRuntime } from "../../app/api/sessions/_lib/runtime";
import { POST as createSessionPost } from "../../app/api/sessions/route";
import {
  NOW,
  buildCookieHeader,
  buildRequest,
  createRouteTestRuntime,
  createStubEvidenceReader,
  extractSessionCookies,
  readEnvelope,
} from "../../app/api/sessions/_support/harness";
import type {
  Evaluator,
  ReadinessDecision,
  ReportRecord,
  SessionCommandResponse,
  SessionCreationResponse,
} from "../../lib/contracts";
import { createRehearsalController } from "../../lib/integration/rehearsal-controller";
import type { RehearsalTransport } from "../../lib/integration/rehearsal-transport";

/**
 * MAMBO-57569-05-E2E — vertical-integration E2E suite.
 *
 * Browser scenarios drive the real application entry point `/` served by the
 * production `webServer` (see `playwright.config.ts`). The readiness scenarios
 * hit the real `POST /api/readiness` route with the ephemeral Ed25519 keypair
 * wired into the server environment. Session route transitions that need an
 * in-process session runtime (the production server has no bound runtime
 * singleton) are supplied at the browser network boundary with contract-shaped
 * payloads only for the delayed-invalidation scenarios, while the report route
 * scenarios execute the actual Next.js route handlers against a bound runtime.
 *
 * Every literal is a short, low-entropy synthetic placeholder. No live
 * credential, signing key, provider project, hardware, or operator
 * participation is required.
 */

const PLACEHOLDER_SESSION_ID = "session-placeholder-1";
const PLACEHOLDER_TOPIC = "placeholder-topic";
const PLACEHOLDER_BOUNDS = {
  durationMinutes: 10,
  spendCapCents: 300,
  reservationCents: 300,
} as const;
const PLACEHOLDER_SELECTIONS = {
  microphone: true,
  camera: true,
  screen: false,
} as const;

type ReadinessPayload = ReadinessDecision;

function sessionCreationData(): SessionCreationResponse {
  return {
    sessionId: PLACEHOLDER_SESSION_ID,
    bounds: PLACEHOLDER_BOUNDS,
    phase: "active",
    spendCapDollars: 3,
    sourceSelections: PLACEHOLDER_SELECTIONS,
    capability: "placeholder-capability-1",
    authorizationGeneration: 1,
  };
}

function snapshotData(
  overrides: Record<string, unknown> = {},
): Record<string, unknown> {
  return {
    phase: "active",
    connectionStateHint: "connected",
    bounds: PLACEHOLDER_BOUNDS,
    elapsedSecondsServer: 30,
    trustedAccruedCents: 20,
    attributableInFlightCents: 10,
    spendCapCents: 300,
    warningReason: "none",
    limitState: "none",
    sourceSelections: PLACEHOLDER_SELECTIONS,
    authorizationGeneration: 1,
    capabilityChainHead: "placeholder-chain-head",
    settlementState: "not_started",
    ...overrides,
  };
}

function commandData(
  overrides: Record<string, unknown> = {},
): Record<string, unknown> {
  return {
    successorCapability: "placeholder-capability-2",
    phase: "settled",
    state: {
      phase: "settled",
      bounds: PLACEHOLDER_BOUNDS,
      elapsedSecondsServer: 30,
      trustedAccruedCents: 20,
      attributableInFlightCents: 10,
      spendCapCents: 300,
      warningReason: "none",
      limitState: "none",
      sourceSelections: PLACEHOLDER_SELECTIONS,
      authorizationGeneration: 2,
      reservationState: "released",
      settlementState: "released",
      retryCount: 0,
    },
    authorizationGeneration: 2,
    ...overrides,
  };
}

function completedReportData(sessionId: string): Record<string, unknown> {
  const evidenceId = `evidence-placeholder-${sessionId}`;
  return {
    reportId: `report-placeholder-${sessionId}`,
    sessionId,
    createdAtServer: "2026-01-01T00:00:00.000Z",
    expiresAtServer: "2026-01-02T00:00:00.000Z",
    strengths: [
      {
        itemId: "item-placeholder-1",
        kind: "observation",
        text: "placeholder-strength",
        evidenceIds: [evidenceId],
      },
    ],
    opportunities: [],
    nextActions: [],
    limitations: ["placeholder-limitation"],
    fairnessBoundary: "placeholder-fairness-boundary",
    rehearsalOnlyDisclaimer: "placeholder-disclaimer",
  };
}

function blockedReadinessPayload(): ReadinessPayload {
  const now = new Date().toISOString();
  return {
    capturePermitted: false,
    reason: "revoked",
    checkedAtServer: now,
    validUntilServer: now,
    operatingWindowSeconds: 0,
  };
}

function failureEnvelope(
  code: string,
  retryable: boolean,
  nextActions: readonly string[],
  message: string,
): Record<string, unknown> {
  return {
    ok: false,
    error: { code, retryable, nextActions: [...nextActions], message },
  };
}

async function fulfillJson(
  route: Route,
  status: number,
  body: unknown,
): Promise<void> {
  await route.fulfill({
    status,
    contentType: "application/json",
    headers: { "cache-control": "no-store" },
    body: JSON.stringify(body),
  });
}

interface DeferredSignal {
  readonly promise: Promise<void>;
  release(): void;
}

function deferredSignal(): DeferredSignal {
  let release: () => void = () => {};
  const promise = new Promise<void>((resolve) => {
    release = resolve;
  });
  return { promise, release };
}

/** Passes a request through to the real server while keeping its response. */
async function fetchThrough(route: Route): Promise<{
  status: number;
  headers: Record<string, string>;
  text: string;
}> {
  const upstream = await route.fetch();
  const text = await upstream.text();
  const headers: Record<string, string> = {};
  const cacheControl = upstream.headers()["cache-control"];
  if (cacheControl !== undefined) {
    headers["cache-control"] = cacheControl;
  }
  return { status: upstream.status(), headers, text };
}

async function fillPlaceholderSetup(page: Page): Promise<void> {
  await expect(page.locator('[data-readiness="permitted"]')).toBeVisible();
  await page.locator("#setup-topic").fill(PLACEHOLDER_TOPIC);
  await expect(page.locator('[data-action="start-rehearsal"]')).toBeEnabled();
}

/* -------------------------------------------------------------------------- */
/* Genuine readiness activation through the real route                         */
/* -------------------------------------------------------------------------- */

test.describe("genuine and blocked activation", () => {
  test("genuine activation: the real readiness route verifies the runtime Ed25519 attestation and gates setup", async ({
    page,
  }) => {
    const gate = deferredSignal();
    const upstreamReady = deferredSignal();
    const upstream: { body: ReadinessPayload | null } = { body: null };

    await page.route("**/api/readiness", async (route) => {
      const response = await fetchThrough(route);
      upstream.body = JSON.parse(response.text) as ReadinessPayload;
      upstreamReady.release();
      await gate.promise;
      await route.fulfill({
        status: response.status,
        headers: response.headers,
        body: response.text,
      });
    });

    await page.goto("/");

    // Until the server answers, the wired UI fails closed: one blocked-provider
    // notice from SetupView and no enabled capture/start controls.
    await expect(page.locator('[data-pending="true"]')).toContainText(
      "Checking server readiness",
    );
    await expect(page.locator('[data-state="provider_blocked"]')).toHaveCount(1);
    await expect(page.locator('[data-state="provider_blocked"]')).toContainText(
      "unverifiable_configuration",
    );
    await expect(
      page.locator('[data-action="start-rehearsal"]'),
    ).toBeDisabled();

    await upstreamReady.promise;
    expect(upstream.body).not.toBeNull();
    const decision = upstream.body;
    if (decision === null) {
      throw new Error("readiness response was not captured");
    }
    expect(decision.capturePermitted).toBe(true);
    expect(decision.reason).toBe("supported");
    expect(decision.operatingWindowSeconds).toBe(900);
    expect(Date.parse(decision.validUntilServer)).toBeGreaterThan(
      Date.parse(decision.checkedAtServer),
    );

    gate.release();
    await expect(page.locator('[data-readiness="permitted"]')).toBeVisible();
    await expect(page.locator('[data-state="provider_blocked"]')).toHaveCount(0);
    await expect(
      page.locator('[data-action="start-rehearsal"]'),
    ).toBeEnabled();

    // Permitted readiness enables every source control while microphone stays
    // required and selected.
    for (const source of ["microphone", "camera", "screen"] as const) {
      await expect(
        page.locator(`[data-enable-source="${source}"]`),
      ).toBeEnabled();
    }
    await expect(page.locator('input[name="source-microphone"]')).toBeChecked();
    await expect(page.locator('input[name="source-microphone"]')).toBeDisabled();
    await expect(page.locator('input[name="source-camera"]')).toBeEnabled();
    await expect(page.locator('input[name="source-screen"]')).toBeEnabled();
  });

  test("the real readiness route rejects unsupported durations with malformed_input", async ({
    page,
  }) => {
    const response = await page.request.post("/api/readiness", {
      data: { durationMinutes: 7 },
    });
    expect(response.status()).toBe(200);
    const payload = (await response.json()) as ReadinessPayload;
    expect(payload.capturePermitted).toBe(false);
    expect(payload.reason).toBe("malformed_input");
    expect(payload.operatingWindowSeconds).toBe(0);
  });

  test("synthetic blocked activation renders exactly one provider_blocked notice from SetupView", async ({
    page,
  }) => {
    await page.route("**/api/readiness", async (route) => {
      await fulfillJson(route, 200, blockedReadinessPayload());
    });

    await page.goto("/");

    const notice = page.locator('[data-state="provider_blocked"]');
    await expect(notice).toHaveCount(1);
    await expect(notice).toContainText("revoked");
    await expect(page.getByText("Provider blocked", { exact: true })).toHaveCount(
      1,
    );
    // The single notice lives inside the setup section rendered by SetupView;
    // the orchestration shell renders none of its own.
    await expect(
      page.locator(
        'section[aria-labelledby="setup-heading"] [data-state="provider_blocked"]',
      ),
    ).toHaveCount(1);
    await expect(
      page.locator('[data-rehearsal-app] > [data-state="provider_blocked"]'),
    ).toHaveCount(0);
    await expect(page.locator('[data-readiness="permitted"]')).toHaveCount(0);
    await expect(
      page.locator('[data-action="start-rehearsal"]'),
    ).toBeDisabled();
    for (const source of ["microphone", "camera", "screen"] as const) {
      await expect(
        page.locator(`[data-enable-source="${source}"]`),
      ).toBeDisabled();
    }
  });
});

/* -------------------------------------------------------------------------- */
/* Delayed asynchronous invalidation classes                                   */
/* -------------------------------------------------------------------------- */

test.describe("delayed asynchronous invalidation", () => {
  test("a delayed permitted readiness response after a duration change never replaces the newer blocked decision", async ({
    page,
  }) => {
    const firstRequestFetched = deferredSignal();
    const gate = deferredSignal();
    const firstResponse: { body: ReadinessPayload | null } = { body: null };

    await page.route("**/api/readiness", async (route) => {
      const posted = route.request().postDataJSON() as {
        durationMinutes?: number;
      };
      const response = await fetchThrough(route);
      if (posted.durationMinutes === 10) {
        firstResponse.body = JSON.parse(response.text) as ReadinessPayload;
        firstRequestFetched.release();
        await gate.promise;
      }
      await route.fulfill({
        status: response.status,
        headers: response.headers,
        body: response.text,
      });
    });

    await page.goto("/");
    await expect(page.locator('[data-pending="true"]')).toBeVisible();
    await firstRequestFetched.promise;

    // Changing duration supersedes the first (10-minute) readiness request with
    // a fresh 15-minute request. The ephemeral attestation covers only the
    // 10-minute operating window, so the real route truthfully blocks 15.
    await page.locator('input[name="duration-minutes"][value="15"]').check();
    await expect(page.locator('[data-state="provider_blocked"]')).toContainText(
      "insufficient_remaining_freshness",
    );
    await expect(
      page.locator('[data-action="start-rehearsal"]'),
    ).toBeDisabled();

    expect(firstResponse.body).not.toBeNull();
    const staleDecision = firstResponse.body;
    if (staleDecision === null) {
      throw new Error("first readiness response was not captured");
    }
    expect(staleDecision.capturePermitted).toBe(true);

    // Releasing the stale permitted response must be discarded by the
    // controller; no optimistic permitted state may appear.
    gate.release();
    await page.waitForTimeout(150);
    await expect(page.locator('[data-state="provider_blocked"]')).toHaveCount(1);
    await expect(page.locator('[data-state="provider_blocked"]')).toContainText(
      "insufficient_remaining_freshness",
    );
    await expect(page.locator('[data-readiness="permitted"]')).toHaveCount(0);
    await expect(
      page.locator('[data-action="start-rehearsal"]'),
    ).toBeDisabled();
  });

  test("a delayed snapshot response after returning to setup is discarded", async ({
    page,
  }) => {
    let snapshotCalls = 0;
    let commandCalls = 0;
    const secondSnapshotRequested = deferredSignal();
    const snapshotGate = deferredSignal();
    const snapshotFulfilled = deferredSignal();

    await page.route(/\/api\/sessions$/, async (route) => {
      await fulfillJson(route, 200, {
        ok: true,
        data: sessionCreationData(),
      });
    });
    await page.route(/\/api\/sessions\/[^/]+\/snapshot$/, async (route) => {
      snapshotCalls += 1;
      if (snapshotCalls === 1) {
        await fulfillJson(route, 200, { ok: true, data: snapshotData() });
        return;
      }
      secondSnapshotRequested.release();
      await snapshotGate.promise;
      await fulfillJson(route, 200, {
        ok: true,
        data: snapshotData({
          phase: "expired",
          settlementState: "settled",
        }),
      });
      snapshotFulfilled.release();
    });
    await page.route(/\/api\/sessions\/[^/]+\/commands$/, async (route) => {
      commandCalls += 1;
      if (commandCalls === 1) {
        await fulfillJson(route, 200, { ok: true, data: commandData() });
        return;
      }
      await fulfillJson(
        route,
        410,
        failureEnvelope(
          "session_expired",
          false,
          ["return_to_setup"],
          "The session has expired.",
        ),
      );
    });

    await page.goto("/");
    await fillPlaceholderSetup(page);
    await page.locator('[data-action="start-rehearsal"]').click();
    await expect(page.locator("#interview-heading")).toBeVisible();

    await page.locator('[data-action="end-session"]').click();
    await secondSnapshotRequested.promise;
    await expect(
      page.locator('[data-action="request-evaluation"]'),
    ).toBeVisible();

    await page.locator('[data-action="request-evaluation"]').click();
    await expect(page.locator('[data-state="expired"]')).toBeVisible();

    await page
      .locator('[data-state="expired"] [data-next-action="return_to_setup"]')
      .click();
    await expect(page.locator("#setup-heading")).toBeVisible();

    // The old-epoch snapshot resolves after returning to setup and must never
    // resurrect the expired session or show optimistic state.
    snapshotGate.release();
    await snapshotFulfilled.promise;
    await page.waitForTimeout(150);

    await expect(page.locator("#setup-heading")).toBeVisible();
    await expect(page.locator("#interview-heading")).toHaveCount(0);
    await expect(page.locator('[data-state="expired"]')).toHaveCount(0);
    await expect(page.locator('[data-report-item]')).toHaveCount(0);
    await expect(page.locator('[data-readiness="permitted"]')).toBeVisible();
  });

  test("a delayed report response after returning to setup is discarded", async ({
    page,
  }) => {
    let commandCalls = 0;
    const reportRequested = deferredSignal();
    const reportGate = deferredSignal();
    const reportFulfilled = deferredSignal();

    await page.route(/\/api\/sessions$/, async (route) => {
      await fulfillJson(route, 200, {
        ok: true,
        data: sessionCreationData(),
      });
    });
    await page.route(/\/api\/sessions\/[^/]+\/snapshot$/, async (route) => {
      await fulfillJson(route, 200, {
        ok: true,
        data: snapshotData({
          phase: "settled",
          settlementState: "settled",
        }),
      });
    });
    await page.route(/\/api\/sessions\/[^/]+\/commands$/, async (route) => {
      commandCalls += 1;
      if (commandCalls === 1) {
        await fulfillJson(route, 200, { ok: true, data: commandData() });
        return;
      }
      await fulfillJson(
        route,
        410,
        failureEnvelope(
          "session_expired",
          false,
          ["return_to_setup"],
          "The session has expired.",
        ),
      );
    });
    await page.route(/\/api\/sessions\/[^/]+\/report$/, async (route) => {
      reportRequested.release();
      await reportGate.promise;
      await fulfillJson(route, 200, {
        ok: true,
        data: completedReportData(PLACEHOLDER_SESSION_ID),
      });
      reportFulfilled.release();
    });

    await page.goto("/");
    await fillPlaceholderSetup(page);
    await page.locator('[data-action="start-rehearsal"]').click();
    await expect(page.locator("#interview-heading")).toBeVisible();
    await expect(
      page.locator('[data-action="request-evaluation"]'),
    ).toBeVisible();

    // The command response keeps the session in a settled state so the
    // controller follows it with a report request that remains in flight.
    await page.locator('[data-action="request-evaluation"]').click();
    await reportRequested.promise;
    await expect(page.locator('[data-pending="true"]')).toContainText(
      "Retrieving report",
    );
    await expect(
      page.locator('[data-action="request-evaluation"]'),
    ).toBeVisible();

    await page.locator('[data-action="request-evaluation"]').click();
    await expect(page.locator('[data-state="expired"]')).toBeVisible();
    await page
      .locator('[data-state="expired"] [data-next-action="return_to_setup"]')
      .click();
    await expect(page.locator("#setup-heading")).toBeVisible();

    // The late report resolves after the epoch reset; it must be ignored.
    reportGate.release();
    await reportFulfilled.promise;
    await page.waitForTimeout(150);

    await expect(page.locator("#setup-heading")).toBeVisible();
    await expect(page.locator("#interview-heading")).toHaveCount(0);
    await expect(page.locator("[data-report-item]")).toHaveCount(0);
    await expect(
      page.locator('[data-section="rehearsal-only-disclaimer"]'),
    ).toHaveCount(0);
    await expect(page.locator('[data-readiness="permitted"]')).toBeVisible();
  });

  test("a delayed session-creation response after returning to setup is discarded", async () => {
    // The wired setup screen exposes no return-to-setup control while creation
    // is in flight, so this epoch guard is exercised through the production
    // controller that renders that screen.
    let resolveCreation: (value: SessionCreationResponse) => void = () => {};
    const creationPromise = new Promise<SessionCreationResponse>((resolve) => {
      resolveCreation = resolve;
    });
    const readiness: ReadinessPayload = {
      capturePermitted: true,
      reason: "supported",
      checkedAtServer: "2026-01-01T00:00:00.000Z",
      validUntilServer: "2026-01-01T00:15:00.000Z",
      operatingWindowSeconds: 900,
    };
    const transport: RehearsalTransport = {
      requestReadiness: async () => readiness,
      createSession: () => creationPromise,
      sendCommand: async () => {
        throw new Error("unexpected command request");
      },
      getRecovery: async () => {
        throw new Error("unexpected recovery request");
      },
      getSnapshot: async () => {
        throw new Error("unexpected snapshot request");
      },
      sendRelay: async () => {
        throw new Error("unexpected relay request");
      },
      getReport: async () => {
        throw new Error("unexpected report request");
      },
    };

    const controller = createRehearsalController({ transport });
    await controller.checkReadiness();
    controller.setTopic(PLACEHOLDER_TOPIC);
    const startPromise = controller.startSession();
    expect(controller.getState().startPending).toBe(true);

    controller.resetToSetup();
    await Promise.resolve();
    resolveCreation(sessionCreationData());
    await startPromise;

    const state = controller.getState();
    expect(state.session).toBeNull();
    expect(state.screen).toBe("setup");
    expect(state.startPending).toBe(false);
    expect(state.report).toBeNull();
  });
});

/* -------------------------------------------------------------------------- */
/* Report route retrieval (actual Next.js route handlers)                      */
/* -------------------------------------------------------------------------- */

const ONE_MINUTE_MS = 60_000;

function createPlaceholderEvaluator(expiresInMs: number): {
  evaluator: Evaluator;
  calls: () => number;
} {
  let calls = 0;
  const evaluator: Evaluator = {
    async evaluate(session): Promise<ReportRecord> {
      calls += 1;
      const createdAtMs = NOW.getTime();
      const evidenceId = `evidence-placeholder-${session.sessionId}`;
      return {
        reportId: `report-placeholder-${session.sessionId}`,
        sessionId: session.sessionId,
        createdAtServer: new Date(createdAtMs).toISOString(),
        expiresAtServer: new Date(createdAtMs + expiresInMs).toISOString(),
        strengths: [
          {
            itemId: "item-placeholder-1",
            kind: "observation",
            text: "placeholder-strength",
            evidenceIds: [evidenceId],
          },
        ],
        opportunities: [],
        nextActions: [],
        limitations: ["placeholder-limitation"],
        fairnessBoundary: "placeholder-fairness-boundary",
        rehearsalOnlyDisclaimer: "placeholder-disclaimer",
      };
    },
  };
  return { evaluator, calls: () => calls };
}

function createReportRouteHarness(expiresInMs = 24 * 60 * 60 * 1000): {
  readonly runtime: SessionRuntime;
  readonly advanceClock: (ms: number) => void;
  readonly evaluatorCalls: () => number;
} {
  const controlled = createPlaceholderEvaluator(expiresInMs);
  const evidence = createStubEvidenceReader();
  const harness = createRouteTestRuntime({
    evaluator: controlled.evaluator,
    evidenceReader: evidence.reader,
  });
  const runtime = bindSessionRuntime(harness.ports, {
    clock: harness.time.clock,
    scheduler: harness.scheduler,
    tariffRegistry: harness.tariffRegistry,
    evidenceReader: evidence.reader,
    generateSessionId: () => PLACEHOLDER_SESSION_ID,
  });
  return {
    runtime,
    advanceClock: (ms) => harness.time.advance(ms),
    evaluatorCalls: controlled.calls,
  };
}

async function createSessionThroughActualRoute(): Promise<{
  readonly sessionId: string;
  readonly cookie: string;
  readonly capability: string;
}> {
  const response = await createSessionPost(
    buildRequest({
      path: "/api/sessions",
      method: "POST",
      body: {
        topic: PLACEHOLDER_TOPIC,
        durationMinutes: 10,
        spendCapDollars: 3,
        cameraSelected: false,
        screenSelected: false,
      },
    }),
  );
  expect(response.status).toBe(200);
  expect(response.headers.get("Cache-Control")).toBe("no-store");
  const envelope = await readEnvelope<SessionCreationResponse>(response);
  if (!envelope.ok) {
    throw new Error(`session creation failed: ${envelope.error.code}`);
  }
  const cookies = extractSessionCookies(response);
  return {
    sessionId: envelope.data.sessionId,
    cookie: buildCookieHeader(cookies.session),
    capability: envelope.data.capability,
  };
}

async function requestEvaluationAuthorization(
  runtime: SessionRuntime,
  session: {
    readonly sessionId: string;
    readonly cookie: string;
    readonly capability: string;
  },
): Promise<void> {
  const ended = await commandPost(
    buildRequest({
      path: `/api/sessions/${session.sessionId}/commands`,
      method: "POST",
      cookie: session.cookie,
      body: { capability: session.capability, action: "end_session" },
    }),
    { params: Promise.resolve({ id: session.sessionId }) },
  );
  expect(ended.status).toBe(200);
  const endedEnvelope = await readEnvelope<SessionCommandResponse>(ended);
  if (!endedEnvelope.ok) {
    throw new Error(`end_session failed: ${endedEnvelope.error.code}`);
  }

  const released = runtime.authority.releaseSession(session.sessionId);
  expect(released.ok).toBe(true);

  const authorized = await commandPost(
    buildRequest({
      path: `/api/sessions/${session.sessionId}/commands`,
      method: "POST",
      cookie: session.cookie,
      body: {
        capability: endedEnvelope.data.successorCapability,
        action: "request_evaluation",
      },
    }),
    { params: Promise.resolve({ id: session.sessionId }) },
  );
  expect(authorized.status).toBe(200);
  const authorizedEnvelope = await readEnvelope<SessionCommandResponse>(authorized);
  if (!authorizedEnvelope.ok) {
    throw new Error(
      `request_evaluation failed: ${authorizedEnvelope.error.code}`,
    );
  }
}

async function fetchReportRoute(
  sessionId: string,
  cookie: string,
): Promise<Response> {
  return reportGet(
    buildRequest({
      path: `/api/sessions/${sessionId}/report`,
      cookie,
    }),
    { params: Promise.resolve({ id: sessionId }) },
  );
}

test.describe("report retrieval through the actual report route", () => {
  test.afterEach(() => {
    const scope = globalThis as unknown as Record<symbol, unknown>;
    delete scope[SESSION_RUNTIME_GLOBAL_KEY];
    delete scope[SESSION_RUNTIME_BINDING_GLOBAL_KEY];
  });

  test("returns report_not_ready for a session that has not reached report state", async () => {
    const { runtime, evaluatorCalls } = createReportRouteHarness();
    const created = await createSessionThroughActualRoute();

    const response = await fetchReportRoute(created.sessionId, created.cookie);
    expect(response.status).toBe(409);
    expect(response.headers.get("Cache-Control")).toBe("no-store");
    const body = await readEnvelope<never>(response);
    expect(body.ok).toBe(false);
    if (body.ok) {
      return;
    }
    expect(body.error.code).toBe("report_not_ready");
    expect(body.error.retryable).toBe(false);
    expect(body.error.nextActions).toEqual(["none"]);
    expect(evaluatorCalls()).toBe(0);
    expect(runtime.repository.getSession(created.sessionId)?.phase).toBe(
      "created",
    );
  });

  test("returns the completed report once without re-evaluating or extending expiry", async () => {
    const { runtime, evaluatorCalls } = createReportRouteHarness();
    const created = await createSessionThroughActualRoute();
    await requestEvaluationAuthorization(runtime, created);

    const first = await fetchReportRoute(created.sessionId, created.cookie);
    expect(first.status).toBe(200);
    expect(first.headers.get("Cache-Control")).toBe("no-store");
    const firstBody = await readEnvelope<ReportRecord>(first);
    expect(firstBody.ok).toBe(true);
    if (!firstBody.ok) {
      return;
    }
    expect(firstBody.data.sessionId).toBe(created.sessionId);
    expect(firstBody.data.reportId).toBe(
      `report-placeholder-${created.sessionId}`,
    );
    expect(firstBody.data.strengths[0]?.evidenceIds).toEqual([
      `evidence-placeholder-${created.sessionId}`,
    ]);
    expect(evaluatorCalls()).toBe(1);

    const second = await fetchReportRoute(created.sessionId, created.cookie);
    expect(second.status).toBe(200);
    const secondBody = await readEnvelope<ReportRecord>(second);
    expect(secondBody.ok).toBe(true);
    if (!secondBody.ok) {
      return;
    }
    expect(secondBody.data).toEqual(firstBody.data);
    expect(evaluatorCalls()).toBe(1);
    expect(
      runtime.repository.getSession(created.sessionId)?.reportId,
    ).toBe(firstBody.data.reportId);
  });

  test("returns report_expired at the retention deadline and never revives the report", async () => {
    const { runtime, advanceClock, evaluatorCalls } =
      createReportRouteHarness(ONE_MINUTE_MS);
    const created = await createSessionThroughActualRoute();
    await requestEvaluationAuthorization(runtime, created);

    const first = await fetchReportRoute(created.sessionId, created.cookie);
    expect(first.status).toBe(200);
    const firstBody = await readEnvelope<ReportRecord>(first);
    expect(firstBody.ok).toBe(true);
    if (!firstBody.ok) {
      return;
    }
    const expiresAtServer = firstBody.data.expiresAtServer;

    advanceClock(ONE_MINUTE_MS - 1000);
    const beforeDeadline = await fetchReportRoute(
      created.sessionId,
      created.cookie,
    );
    expect(beforeDeadline.status).toBe(200);
    const beforeBody = await readEnvelope<ReportRecord>(beforeDeadline);
    expect(beforeBody.ok).toBe(true);
    if (beforeBody.ok) {
      expect(beforeBody.data.expiresAtServer).toBe(expiresAtServer);
    }

    advanceClock(1000);
    const expired = await fetchReportRoute(created.sessionId, created.cookie);
    expect(expired.status).toBe(410);
    expect(expired.headers.get("Cache-Control")).toBe("no-store");
    const expiredBody = await readEnvelope<never>(expired);
    expect(expiredBody.ok).toBe(false);
    if (!expiredBody.ok) {
      expect(expiredBody.error.code).toBe("report_expired");
      expect(expiredBody.error.retryable).toBe(false);
      expect(expiredBody.error.nextActions).toEqual(["return_to_setup"]);
    }
    expect(evaluatorCalls()).toBe(1);

    const repeated = await fetchReportRoute(created.sessionId, created.cookie);
    expect(repeated.status).toBe(410);
    const repeatedBody = await readEnvelope<never>(repeated);
    expect(repeatedBody.ok).toBe(false);
    if (!repeatedBody.ok) {
      expect(repeatedBody.error.code).toBe("report_expired");
    }
  });
});
