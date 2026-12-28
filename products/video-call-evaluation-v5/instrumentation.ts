/**
 * Next.js server bootstrap for local development (`pnpm run dev:local`).
 *
 * Binds the process-scoped global session runtime only when explicitly opted in
 * via `REHEARSAL_DEV_BOOTSTRAP=1` (set by `scripts/dev-local.mjs`). Production
 * and unit-test environments remain fail-closed unless bound explicitly.
 *
 * Dynamic imports keep the Edge instrumentation bundle free of Node-only
 * `node:crypto` and `node:tls` modules.
 */

export async function register(): Promise<void> {
  if (
    process.env.NEXT_RUNTIME !== "nodejs" ||
    process.env.REHEARSAL_DEV_BOOTSTRAP !== "1"
  ) {
    return;
  }

  const [
    { bindSessionRuntime },
    { createEvaluator },
    { InMemoryLogSink, createAllowlistLogger, createInMemoryMetrics },
    { PINNED_MODEL_ID, PINNED_TRANSPORT_ID },
    { createDefaultReadinessDeps, createReadinessVerifier },
    { createProviderAdapter, createTlsProviderTransport },
    { TimerScheduler },
  ] = await Promise.all([
    import("./app/api/sessions/_lib/global-runtime"),
    import("./lib/evaluation"),
    import("./lib/observability"),
    import("./lib/provider-facts"),
    import("./lib/readiness"),
    import("./lib/relay"),
    import("./lib/session"),
  ]);

  const clock = { nowServer: () => new Date() };
  const scheduler = new TimerScheduler();
  const readinessVerifier = createReadinessVerifier(
    createDefaultReadinessDeps(),
  );
  const metrics = createInMemoryMetrics();
  const logger = createAllowlistLogger({
    sink: new InMemoryLogSink(),
    metrics,
    clock,
  });
  const evaluator = createEvaluator({ clock });

  const host = (process.env.OPENAI_API_HOST || "api.openai.com")
    .replace(/^https?:\/\//, "")
    .replace(/\/.*$/, "");

  const transport = createTlsProviderTransport({
    endpoint: {
      host,
      port: 443,
      servername: host,
    },
    clock,
    scheduler,
    onTerminalConnectionLoss: () => {},
  });

  const providerAdapter = createProviderAdapter("production", transport, {
    readinessVerifier,
    bindingContext: {
      organizationId: "local-dev-org",
      projectId: "local-dev-project",
      modelId: PINNED_MODEL_ID,
      transport: PINNED_TRANSPORT_ID,
    },
    supportedModalities: ["audio", "visual"],
  });

  bindSessionRuntime(
    {
      readinessVerifier,
      evaluator,
      providerAdapter,
      logger,
      metrics,
    },
    { clock, scheduler },
  );
}
