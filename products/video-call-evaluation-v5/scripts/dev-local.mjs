#!/usr/bin/env node
/**
 * Local dev launcher for Rehearsal v5 (`pnpm run dev:local`).
 *
 * Loads `.env` from the product root (or falls back to
 * `docs/products/video-call-evaluation-v5/.env`), generates a fresh ephemeral
 * Ed25519 attestation for `/api/readiness`, opts into the Next.js
 * `instrumentation.ts` runtime bootstrap (`REHEARSAL_DEV_BOOTSTRAP=1`), and
 * starts `next dev`.
 */

import { spawn } from "node:child_process";
import { generateKeyPairSync, sign as signPayload } from "node:crypto";
import { existsSync, readFileSync } from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const PRODUCT_ROOT = path.resolve(
  path.dirname(fileURLToPath(import.meta.url)),
  "..",
);

const CANDIDATE_ENV_PATHS = [
  path.join(PRODUCT_ROOT, ".env"),
  path.resolve(PRODUCT_ROOT, "../../docs/products/video-call-evaluation-v5/.env"),
];

function loadDotEnv(filePath) {
  const loaded = {};
  const raw = readFileSync(filePath, "utf8");
  for (const line of raw.split(/\r?\n/)) {
    const trimmed = line.trim();
    if (!trimmed || trimmed.startsWith("#")) {
      continue;
    }
    const eq = trimmed.indexOf("=");
    if (eq <= 0) {
      continue;
    }
    const key = trimmed.slice(0, eq).trim();
    let value = trimmed.slice(eq + 1).trim();
    if (
      (value.startsWith('"') && value.endsWith('"')) ||
      (value.startsWith("'") && value.endsWith("'"))
    ) {
      value = value.slice(1, -1);
    }
    loaded[key] = value;
  }
  return loaded;
}

const env = { ...process.env };
const envFile = CANDIDATE_ENV_PATHS.find((candidate) => existsSync(candidate));
if (envFile) {
  const parsed = loadDotEnv(envFile);
  for (const [key, value] of Object.entries(parsed)) {
    if (env[key] === undefined) {
      env[key] = value;
    }
  }
  console.log(`[dev:local] loaded env keys from ${path.relative(PRODUCT_ROOT, envFile)}`);
} else {
  console.warn("[dev:local] no .env file found; using current shell environment");
}

if (!env.REHEARSAL_PROVIDER_API_KEY) {
  console.warn(
    "[dev:local] warning: REHEARSAL_PROVIDER_API_KEY is unset; readiness will pass locally, but provider transport open will fail closed",
  );
}

// Generate an ephemeral Ed25519 attestation valid for 2 hours so 5/10/15-min
// sessions all pass `/api/readiness` during local development.
const PINNED_MODEL_ID = "gpt-realtime";
const PINNED_TRANSPORT_ID = "server-owned-websocket.v1";
const PINNED_PRIVACY_POSTURE_ID = "zero-retention/no-training";
const MODEL_CAPABILITY_ID = `realtime-model:${PINNED_MODEL_ID}`;

const ORGANIZATION_ID = "local-dev-org";
const PROJECT_ID = "local-dev-project";
const ATTESTATION_PAYLOAD = "local-dev-readiness-attestation";

const issuedAt = new Date();
const expiresAt = new Date(issuedAt.getTime() + 2 * 60 * 60 * 1000);

const { publicKey, privateKey } = generateKeyPairSync("ed25519");
const verifyKeyBase64 = publicKey
  .export({ format: "der", type: "spki" })
  .toString("base64");
const signatureBase64 = signPayload(
  null,
  Buffer.from(ATTESTATION_PAYLOAD, "utf8"),
  privateKey,
).toString("base64");

if (!env.REHEARSAL_PROVIDER_ATTESTATION) {
  env.REHEARSAL_PROVIDER_ATTESTATION = JSON.stringify({
    payload: ATTESTATION_PAYLOAD,
    signature: signatureBase64,
    organizationId: ORGANIZATION_ID,
    projectId: PROJECT_ID,
    modelId: PINNED_MODEL_ID,
    transport: PINNED_TRANSPORT_ID,
    privacyPosture: PINNED_PRIVACY_POSTURE_ID,
    issuedAt: issuedAt.toISOString(),
    expiresAt: expiresAt.toISOString(),
  });
}

if (!env.REHEARSAL_PROVIDER_DEPLOYMENT_CONFIG) {
  env.REHEARSAL_PROVIDER_DEPLOYMENT_CONFIG = JSON.stringify({
    organizationId: ORGANIZATION_ID,
    projectId: PROJECT_ID,
    modelId: PINNED_MODEL_ID,
    transport: PINNED_TRANSPORT_ID,
    privacyPosture: PINNED_PRIVACY_POSTURE_ID,
    requiredCapability: MODEL_CAPABILITY_ID,
  });
}

if (!env.REHEARSAL_PROVIDER_VERIFY_KEY_BASE64) {
  env.REHEARSAL_PROVIDER_VERIFY_KEY_BASE64 = verifyKeyBase64;
}

env.REHEARSAL_DEV_BOOTSTRAP = "1";

const child = spawn("pnpm", ["exec", "next", "dev", ...process.argv.slice(2)], {
  cwd: PRODUCT_ROOT,
  env,
  stdio: "inherit",
});

child.on("exit", (code, signal) => {
  if (signal) {
    process.kill(process.pid, signal);
  }
  process.exit(code ?? 0);
});
