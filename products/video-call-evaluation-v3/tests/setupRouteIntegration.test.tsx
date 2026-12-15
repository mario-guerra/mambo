// @vitest-environment jsdom
import { describe, it, expect, vi, afterEach } from "vitest";
import { cleanup, render, screen } from "@testing-library/react";
import { NextRequest } from "next/server";
import { READINESS_SCHEMA_VERSION } from "@/src/readiness";
import type { ReadinessStatus } from "@/src/readiness";
import { CaptureSetup } from "@/app/components/CaptureSetup";
// Side-effect-only warmup import (`setupRouteIntegration-route-import-cold-start-flake`
// remediation). Every other module this file touches (`next/server`,
// `@/src/readiness`, `@/app/components/CaptureSetup`) is already
// statically imported above, so its transform/instantiation cost is
// paid once during this file's own collection phase — outside any
// individual test's bounded timeout. `@/app/api/readiness/route.ts` is
// the one module graph in this file that was previously loaded for the
// first time only inside a dynamic `await import(...)` *inside* a test
// (`renderCaptureSetupFromReadinessRoute` below): it alone additionally
// pulls in `@/src/sessions`'s production singleton wiring (the
// credential-derivation authority, the in-memory session/admission
// repositories, and admission-source construction), a strictly larger,
// previously-unwarmed module subgraph than anything else in this file.
// Paying that one-time cost inside a test's default 5-second budget is
// exactly what made the first "production readiness route integration"
// test intermittently exceed it under build-machine CPU contention
// (`TestTimeoutError`), which in turn left that test's `render(...)`
// call still pending when the next test started — observed as stray,
// uncleaned checkboxes corrupting the following test's assertion. This
// import mirrors `tests/readinessRoute.test.ts`'s own static
// `import { GET } from "@/app/api/readiness/route"`, which already warms
// the identical graph for that file and has never exhibited this flake.
// `vi.resetModules()` below still forces every test's own fresh,
// per-test-mocked re-import; this import only pre-populates vite-node's
// underlying transform cache, which `resetModules()` does not clear.
import "@/app/api/readiness/route";

afterEach(() => {
  vi.doUnmock("@/src/readiness");
  vi.resetModules();
  cleanup();
});

/**
 * Mocks only the production readiness-domain factory
 * (`readinessEnvelope`, `@/src/readiness`) to return a
 * repository-controlled decision, then freshly re-imports and renders
 * the real, committed application setup route (`app/page.tsx`,
 * unmodified and undriven otherwise), exactly mirroring
 * `tests/readinessRoute.test.ts`'s established `vi.doMock` +
 * fresh-`await import` pattern for exercising a production boundary's
 * actual consumer with scripted server behavior. This proves the real
 * setup route — not a copy of it — mounts `CaptureSetup` against
 * whatever `readinessEnvelope()` (the production readiness client this
 * route consumes) actually returns.
 */
async function renderSetupRouteWithReadiness(data: unknown, schemaVersion: string = READINESS_SCHEMA_VERSION) {
  vi.resetModules();
  vi.doMock("@/src/readiness", async () => {
    const actual = await vi.importActual<typeof import("@/src/readiness")>("@/src/readiness");
    return {
      ...actual,
      readinessEnvelope: () => ({ schemaVersion, data }),
    };
  });

  const { default: Page } = await import("@/app/page");
  return render(<Page />);
}

/**
 * `app/page.tsx` evaluates readiness against the real system clock (it
 * renders synchronously, through the real, unmocked `CaptureSetup`,
 * exactly as production does), so this fixture's `checkedAt`/
 * `expiresAt` are derived from the actual time the test runs rather
 * than a hardcoded past instant — see `tests/captureSetup.test.tsx`'s
 * identical rationale.
 */
const NOW_MS = Date.now();
const READY: ReadinessStatus = {
  state: "ready",
  supported: true,
  fresh: true,
  capturePermitted: true,
  reasons: [],
  checkedAt: new Date(NOW_MS).toISOString(),
  expiresAt: new Date(NOW_MS + 5 * 60 * 1000).toISOString(),
};

describe("production setup route integration — mounts the real app/page.tsx against a repository-controlled readiness response", () => {
  it("enables the capture-source controls when the readiness consumer reports a fully coherent capturePermitted=true decision", async () => {
    await renderSetupRouteWithReadiness(READY);

    const camera = screen.getByRole("checkbox", { name: /include camera/i }) as HTMLInputElement;
    expect(camera.disabled).toBe(false);
    expect(screen.getByText(/provider verification is confirmed/i)).toBeTruthy();
  });

  it("keeps every capture-source control absent for the canonical blocked decision", async () => {
    await renderSetupRouteWithReadiness({
      state: "blocked",
      supported: false,
      fresh: false,
      capturePermitted: false,
      reasons: ["live_provider_facts_absent"],
      checkedAt: "2026-01-01T00:00:00.000Z",
    });

    expect(screen.queryAllByRole("checkbox")).toHaveLength(0);
    expect(screen.getByTestId("capture-setup-blocked")).toBeTruthy();
  });

  it("keeps every capture-source control absent when the readiness consumer returns a malformed/contradictory decision", async () => {
    await renderSetupRouteWithReadiness({ ...READY, supported: false });

    expect(screen.queryAllByRole("checkbox")).toHaveLength(0);
  });

  it("still renders all six disclosures even for a blocked decision", async () => {
    await renderSetupRouteWithReadiness({
      state: "blocked",
      supported: false,
      fresh: false,
      capturePermitted: false,
      reasons: ["verification_unavailable"],
      checkedAt: "2026-01-01T00:00:00.000Z",
    });

    expect(screen.getByTestId("disclosure-microphone")).toBeTruthy();
    expect(screen.getByTestId("disclosure-camera")).toBeTruthy();
    expect(screen.getByTestId("disclosure-screen-share")).toBeTruthy();
    expect(screen.getByTestId("disclosure-provider-destination")).toBeTruthy();
    expect(screen.getByTestId("disclosure-retention")).toBeTruthy();
    expect(screen.getByTestId("disclosure-provider-data-control")).toBeTruthy();
  });

  it("keeps every capture-source control absent for a structurally/coherently ready decision whose expiresAt has already passed", async () => {
    await renderSetupRouteWithReadiness({
      ...READY,
      checkedAt: new Date(NOW_MS - 10 * 60 * 1000).toISOString(),
      expiresAt: new Date(NOW_MS - 60 * 1000).toISOString(),
    });

    expect(screen.queryAllByRole("checkbox")).toHaveLength(0);
    expect(screen.getByTestId("capture-setup-blocked")).toBeTruthy();
  });

  /**
   * Mirrors `tests/readinessRoute.test.ts`'s "failure boundary" describe
   * block, applied to the real setup route instead of the API route:
   * proves the production page falls back to the identical schema-stable
   * `verification_unavailable` envelope the route itself falls back to
   * (`app/api/readiness/route.ts`'s own try/catch around `readinessEnvelope()`),
   * rather than crashing the page, when the shared readiness factory
   * throws.
   */
  it("falls back to the same verification_unavailable blocked envelope the API route falls back to when the readiness consumer throws", async () => {
    vi.resetModules();
    vi.doMock("@/src/readiness", async () => {
      const actual = await vi.importActual<typeof import("@/src/readiness")>("@/src/readiness");
      return {
        ...actual,
        readinessEnvelope: () => {
          throw new Error("simulated verification pipeline failure");
        },
      };
    });

    const { default: Page } = await import("@/app/page");
    render(<Page />);

    expect(screen.queryAllByRole("checkbox")).toHaveLength(0);
    expect(screen.getByTestId("capture-setup-blocked")).toBeTruthy();
    expect(screen.getByTestId("readiness-reasons").textContent).toContain("verification_unavailable");
  });
});

function buildReadinessRouteRequest(): NextRequest {
  return new NextRequest("https://rehearsal.example/api/readiness", { method: "GET" });
}

/**
 * Mocks only the production readiness-domain factory, exactly as the
 * describe block above does, then additionally invokes the real,
 * committed `GET /api/readiness` route handler
 * (`app/api/readiness/route.ts`, not a copy, not a re-implementation)
 * with a real `NextRequest`, and renders the real, committed
 * `CaptureSetup` component directly against that handler's own
 * serialized-then-deserialized JSON response body — never a
 * hand-constructed envelope.
 *
 * This is the "production readiness client/route path" the ticket's
 * Live Seams section requires covered
 * (`integration-still-mocks-readiness-factory` remediation): the describe
 * block above mounts `app/page.tsx`, which calls `readinessEnvelope()`
 * directly, in-process, and never itself calls, serializes through, or
 * deserializes `app/api/readiness/route.ts`'s actual HTTP response —
 * leaving the route handler's own request/response boundary (its
 * `NextResponse.json(...)` serialization, HTTP status, and the exact
 * JSON shape a real browser fetch of this endpoint would receive)
 * completely unexercised by this file. This helper closes that gap by
 * driving the real route handler end to end and feeding its own JSON
 * output — round-tripped through `Response.json()`, exactly as a real
 * network response would be — into the real production component.
 */
async function renderCaptureSetupFromReadinessRoute(data: unknown, schemaVersion: string = READINESS_SCHEMA_VERSION) {
  vi.resetModules();
  vi.doMock("@/src/readiness", async () => {
    const actual = await vi.importActual<typeof import("@/src/readiness")>("@/src/readiness");
    return {
      ...actual,
      readinessEnvelope: () => ({ schemaVersion, data }),
    };
  });

  const { GET: readinessRouteGet } = await import("@/app/api/readiness/route");
  const response = await readinessRouteGet(buildReadinessRouteRequest());
  expect(response.status).toBe(200);
  expect(response.headers.get("content-type")).toContain("application/json");
  const body = await response.json();

  return render(<CaptureSetup response={body} />);
}

describe("production readiness route integration — mounts the real CaptureSetup against GET /api/readiness's actual HTTP response", () => {
  it("enables capture-source controls when the real route's JSON response is a fully coherent capturePermitted=true decision", async () => {
    await renderCaptureSetupFromReadinessRoute(READY);

    const camera = screen.getByRole("checkbox", { name: /include camera/i }) as HTMLInputElement;
    const screenShare = screen.getByRole("checkbox", { name: /include screen sharing/i }) as HTMLInputElement;
    expect(camera.disabled).toBe(false);
    expect(screenShare.disabled).toBe(false);
    expect(screen.queryByTestId("capture-setup-blocked")).toBeNull();
  });

  it("keeps every capture-source control absent when the real route's JSON response is the canonical blocked decision", async () => {
    await renderCaptureSetupFromReadinessRoute({
      state: "blocked",
      supported: false,
      fresh: false,
      capturePermitted: false,
      reasons: ["live_provider_facts_absent"],
      checkedAt: "2026-01-01T00:00:00.000Z",
    });

    expect(screen.queryAllByRole("checkbox")).toHaveLength(0);
    expect(screen.getByTestId("capture-setup-blocked")).toBeTruthy();
  });

  it("keeps every capture-source control absent when the real route's JSON response is a malformed/contradictory decision", async () => {
    await renderCaptureSetupFromReadinessRoute({ ...READY, supported: false });

    expect(screen.queryAllByRole("checkbox")).toHaveLength(0);
  });

  it("keeps every capture-source control absent when the real route serves an unsupported schema version", async () => {
    await renderCaptureSetupFromReadinessRoute(READY, "rehearsal-v3.v2-unreleased");

    expect(screen.queryAllByRole("checkbox")).toHaveLength(0);
    expect(screen.getByTestId("capture-setup-blocked")).toBeTruthy();
  });

  it("round-trips the real route's verification_unavailable failure-boundary response into a blocked CaptureSetup render", async () => {
    vi.resetModules();
    vi.doMock("@/src/readiness", async () => {
      const actual = await vi.importActual<typeof import("@/src/readiness")>("@/src/readiness");
      return {
        ...actual,
        readinessEnvelope: () => {
          throw new Error("simulated verification pipeline failure");
        },
      };
    });

    const { GET: readinessRouteGet } = await import("@/app/api/readiness/route");
    const response = await readinessRouteGet(buildReadinessRouteRequest());
    expect(response.status).toBe(200);
    const body = await response.json();
    expect(body.data.reasons).toEqual(["verification_unavailable"]);

    render(<CaptureSetup response={body} />);

    expect(screen.queryAllByRole("checkbox")).toHaveLength(0);
    expect(screen.getByTestId("capture-setup-blocked")).toBeTruthy();
  });
});
