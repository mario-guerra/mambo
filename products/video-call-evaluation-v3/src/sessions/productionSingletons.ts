import { createProductionDependencies } from "./sessionService";

/**
 * One process-lifetime set of in-memory stores (the sessions
 * repository and the browser-admission-subject repository), shared by
 * every route in this product that needs them (`GET /api/readiness`'s
 * bootstrap, `POST /api/sessions`, `GET /api/sessions/{id}/recovery`).
 * Mirrors the singleton in-memory store pattern already established by
 * `products/video-call-evaluation/src/store.ts`. Test files never import
 * this module: they construct isolated dependencies per test via
 * `createProductionDependencies`/`InMemorySessionRepository` directly, so
 * no test can observe another test's state through this singleton.
 */
export const productionDependencies = createProductionDependencies();
