import { generateKeyPairSync, sign as signPayload } from "node:crypto";

import { defineConfig, devices } from "@playwright/test";

import {
  SETTLEMENT_GRACE_SECONDS,
  SUPPORTED_DURATION_MINUTES,
} from "../../lib/contracts";
import {
  MODEL_CAPABILITY_ID,
  PINNED_MODEL_ID,
  PINNED_PRIVACY_POSTURE_ID,
  PINNED_TRANSPORT_ID,
} from "../../lib/provider-facts";

/**
 * MAMBO-57569-05-E2E — deterministic Playwright configuration for the wired
 * participant application.
 *
 * The `webServer` below builds and serves the real production application
 * (`next build` + `next start`) on one fixed local port. Chromium is resolved
 * from the sandbox's pre-installed browser directory via
 * `PLAYWRIGHT_BROWSERS_PATH`; `playwright install` is never invoked because
 * the sandbox has no browser-download egress.
 *
 * Readiness is exercised through the real `POST /api/readiness` route, which
 * verifies a signed provider attestation with the four
 * `REHEARSAL_PROVIDER_*` environment variables. This config generates an
 * ephemeral Ed25519 keypair at runtime, signs one short placeholder payload,
 * and passes the attestation, deployment configuration, and public key to the
 * webServer environment. Nothing derived from the keypair is committed: the
 * private key is discarded after the signature is produced.
 *
 * The attestation expiry is pinned to the operating window of the longest
 * supported duration (`15 minutes + settlement grace`). Because the server
 * clock is always later than `issuedAt` by the time requests arrive, the
 * 15-minute selection always fails the remaining-freshness predicate
 * truthfully while the 10-minute default stays permitted for the first five
 * minutes after config load. That gives one real server both a permitted and
 * a blocked readiness outcome without a second server or any credentials.
 */
const HOST = "127.0.0.1";
const PORT = 4315;
const BASE_URL = `http://${HOST}:${PORT}`;

/** Sandbox-pinned browser directory; browser downloads are never performed. */
const PLAYWRIGHT_BROWSERS_PATH = "/usr/local/playwright-browsers";
process.env.PLAYWRIGHT_BROWSERS_PATH = PLAYWRIGHT_BROWSERS_PATH;

const ORGANIZATION_ID = "placeholder-organization";
const PROJECT_ID = "placeholder-project";
const ATTESTATION_PAYLOAD = "placeholder-attestation-payload";

const issuedAt = new Date();
const maxDurationMinutes = Math.max(...SUPPORTED_DURATION_MINUTES);
const maxOperatingWindowMs =
  (maxDurationMinutes * 60 + SETTLEMENT_GRACE_SECONDS) * 1000;
const expiresAt = new Date(issuedAt.getTime() + maxOperatingWindowMs);

const { publicKey, privateKey } = generateKeyPairSync("ed25519");
const verifyKeyBase64 = publicKey
  .export({ format: "der", type: "spki" })
  .toString("base64");
const signatureBase64 = signPayload(
  null,
  Buffer.from(ATTESTATION_PAYLOAD, "utf8"),
  privateKey,
).toString("base64");

const providerAttestation = {
  payload: ATTESTATION_PAYLOAD,
  signature: signatureBase64,
  organizationId: ORGANIZATION_ID,
  projectId: PROJECT_ID,
  modelId: PINNED_MODEL_ID,
  transport: PINNED_TRANSPORT_ID,
  privacyPosture: PINNED_PRIVACY_POSTURE_ID,
  issuedAt: issuedAt.toISOString(),
  expiresAt: expiresAt.toISOString(),
};

const providerDeploymentConfig = {
  organizationId: ORGANIZATION_ID,
  projectId: PROJECT_ID,
  modelId: PINNED_MODEL_ID,
  transport: PINNED_TRANSPORT_ID,
  privacyPosture: PINNED_PRIVACY_POSTURE_ID,
  requiredCapability: MODEL_CAPABILITY_ID,
};

export default defineConfig({
  testDir: ".",
  fullyParallel: false,
  forbidOnly: true,
  retries: 0,
  reporter: "list",
  timeout: 60_000,
  expect: { timeout: 10_000 },
  use: {
    baseURL: BASE_URL,
    headless: true,
    trace: "retain-on-failure",
    launchOptions: {
      // Headless Chromium in the sandbox runs without operator hardware.
      args: [
        "--use-fake-device-for-media-stream",
        "--use-fake-ui-for-media-stream",
      ],
    },
  },
  projects: [
    {
      name: "chromium",
      use: { ...devices["Desktop Chrome"] },
    },
  ],
  webServer: {
    // Config-relative working directory: the product root owns package.json
    // and the production Next.js build.
    cwd: "../..",
    command: `pnpm run build && pnpm exec next start -H ${HOST} -p ${PORT}`,
    url: `${BASE_URL}/`,
    // Never reuse a server: a reused process would carry a different
    // ephemeral attestation and stale build than this config describes.
    reuseExistingServer: false,
    timeout: 180_000,
    env: {
      REHEARSAL_PROVIDER_ATTESTATION: JSON.stringify(providerAttestation),
      REHEARSAL_PROVIDER_DEPLOYMENT_CONFIG: JSON.stringify(
        providerDeploymentConfig,
      ),
      REHEARSAL_PROVIDER_VERIFY_KEY_BASE64: verifyKeyBase64,
    },
  },
  outputDir: "../../node_modules/.cache/playwright-e2e-results",
});
