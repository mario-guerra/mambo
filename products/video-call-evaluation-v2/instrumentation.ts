/**
 * Next.js production startup hook (stable since Next 15; no experimental
 * flag required). Next.js calls `register()` exactly once per server
 * process, before any route handler can run, in both `next dev` and
 * `next start` (see https://nextjs.org/docs/app/guides/instrumentation).
 * This is the "production startup path" the ticket requires the
 * session-authority singleton to be initialized on: eagerly creating the
 * `globalThis` authority state here (rather than lazily on first request)
 * ensures authority availability never depends on which route happens to
 * be hit first.
 *
 * Guarded to the Node.js runtime: the authority module imports
 * `node:crypto` and the `server-only` marker, neither of which is valid
 * under the Edge runtime, and this product never configures an Edge route.
 */
export async function register(): Promise<void> {
  if (process.env.NEXT_RUNTIME === "nodejs") {
    const { initializeAuthority } = await import("@/src/authority");
    initializeAuthority();
  }
}
