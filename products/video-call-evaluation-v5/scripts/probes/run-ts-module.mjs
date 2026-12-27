/**
 * Loads one probe TypeScript module through Vite's SSR module loader.
 *
 * The product's domain modules use extensionless TypeScript imports, so a
 * bare `node` invocation cannot resolve them without a build step. Vite is
 * already a pinned dev dependency and resolves the same TypeScript graph the
 * Vitest suite exercises; this helper stays offline and closes the server as
 * soon as the callback finishes.
 */

import path from "node:path";
import { fileURLToPath } from "node:url";

import { createServer } from "vite";

const PRODUCT_ROOT = path.resolve(
  path.dirname(fileURLToPath(import.meta.url)),
  "..",
  "..",
);

export async function withProbeModule(moduleUrl, callback) {
  const server = await createServer({
    configFile: false,
    root: PRODUCT_ROOT,
    appType: "custom",
    logLevel: "silent",
    server: { middlewareMode: true, hmr: false, watch: null },
    optimizeDeps: { noDiscovery: true },
  });
  try {
    const loaded = await server.ssrLoadModule(moduleUrl);
    return await callback(loaded);
  } finally {
    await server.close();
  }
}
