/**
 * Rehearsal v5 — process-scoped global session runtime singleton
 * (MAMBO-57569-03-F4).
 *
 * Next.js compiles separate route bundles for each segment, so a module-level
 * repository would give every bundle its own independent authority. The
 * `GlobalRepositorySingleton` seam anchors one composed runtime (and its
 * in-memory `SessionRepository`) on `globalThis` under `Symbol.for` keys so
 * every route bundle in one process shares the same session authority, relay
 * gateway, capability chain, rate buckets, and source-state registry.
 *
 * Access is guarded by a server-runtime check and fails closed when the five
 * required ports have not been bound server-side by the integration lane.
 * Tests inject isolated runtimes through the handler factories and never
 * depend on this singleton.
 */

import type { SessionRuntime, SessionRuntimeOptions, SessionRuntimePorts } from "./runtime";
import {
  RuntimeDependencyError,
  assertServerRuntime,
  createSessionRuntime,
} from "./runtime";

/** `Symbol.for` keys are shared across every route bundle in one process. */
export const SESSION_RUNTIME_GLOBAL_KEY = Symbol.for(
  "mambo.rehearsal-v5.api.sessions.runtime",
);
export const SESSION_RUNTIME_BINDING_GLOBAL_KEY = Symbol.for(
  "mambo.rehearsal-v5.api.sessions.binding",
);

interface RuntimeBinding {
  readonly ports: SessionRuntimePorts;
  readonly options: SessionRuntimeOptions;
}

function globalScope(): Record<symbol, unknown> {
  return globalThis as unknown as Record<symbol, unknown>;
}

function isRuntimeBinding(value: unknown): value is RuntimeBinding {
  if (typeof value !== "object" || value === null) {
    return false;
  }
  const candidate = value as { ports?: unknown; options?: unknown };
  return (
    typeof candidate.ports === "object" &&
    candidate.ports !== null &&
    typeof candidate.options === "object" &&
    candidate.options !== null
  );
}

/**
 * Binds the five required server ports and constructs the process-scoped
 * runtime. Fails closed when any port is missing or malformed, and rejects
 * browser-runtime use.
 */
export function bindSessionRuntime(
  ports: SessionRuntimePorts,
  options: SessionRuntimeOptions = {},
): SessionRuntime {
  assertServerRuntime();
  const runtime = createSessionRuntime(ports, options);
  const scope = globalScope();
  const binding: RuntimeBinding = { ports, options };
  scope[SESSION_RUNTIME_BINDING_GLOBAL_KEY] = binding;
  scope[SESSION_RUNTIME_GLOBAL_KEY] = runtime;
  return runtime;
}

/**
 * Returns the process-scoped runtime shared by every route bundle in this
 * process. Lazily composes it from the bound ports on first access and fails
 * closed with `RuntimeDependencyError` when no binding exists.
 */
export function getGlobalSessionRuntime(): SessionRuntime {
  assertServerRuntime();
  const scope = globalScope();
  const existing = scope[SESSION_RUNTIME_GLOBAL_KEY];
  if (existing !== undefined) {
    return existing as SessionRuntime;
  }
  const binding = scope[SESSION_RUNTIME_BINDING_GLOBAL_KEY];
  if (!isRuntimeBinding(binding)) {
    throw new RuntimeDependencyError(
      "runtime",
      "Session runtime dependencies are not bound.",
    );
  }
  const runtime = createSessionRuntime(binding.ports, binding.options);
  scope[SESSION_RUNTIME_GLOBAL_KEY] = runtime;
  return runtime;
}
