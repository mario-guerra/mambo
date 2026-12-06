// Operator live probe for the OpenAI Realtime provider seam
// (MAMBO-10-04 §3.3). Performs ONE real mint against
// POST /v1/realtime/client_secrets with the exact GA payload the session
// route sends, using OPENAI_API_KEY from the environment (package.json
// passes --env-file-if-exists=.env so the product's .env is honored).
//
// Success: prints minted model, session id, credential prefix (first 5
// characters only) and expiry, exits 0.
// Failure: prints the HTTP status and provider error classification
// (code/param/type — never credentials, never whole bodies), exits 1.
//
// This script is the post-deploy acceptance step for the provider seam.
// It is NOT wired into any offline test command.

// Region-pinned keys must probe their regional host (OPENAI_API_HOST,
// e.g. us.api.openai.com), mirroring src/config.ts.
const HOST = process.env.OPENAI_API_HOST ?? "api.openai.com";
const MINT_URL = `https://${HOST}/v1/realtime/client_secrets`;

// Mirrors the pinned values in src/config.ts and the session route's GA
// payload (verified live 2026-12-04).
const session = {
  type: "realtime",
  model: "gpt-realtime-2.1",
  audio: {
    input: {
      transcription: { model: "gpt-4o-mini-transcribe" },
      turn_detection: { type: "server_vad" },
    },
    output: { voice: "verse" },
  },
  truncation: { type: "retention_ratio", retention_ratio: 0.8 },
  max_output_tokens: 500,
};

const apiKey = process.env.OPENAI_API_KEY;
if (!apiKey) {
  console.error("probe:openai FAILED — OPENAI_API_KEY is not set in the environment");
  process.exit(1);
}

let response;
try {
  response = await fetch(MINT_URL, {
    method: "POST",
    headers: { Authorization: `Bearer ${apiKey}`, "Content-Type": "application/json" },
    body: JSON.stringify({ session }),
  });
} catch (cause) {
  console.error(`probe:openai FAILED — network error reaching ${MINT_URL}: ${cause?.message ?? cause}`);
  process.exit(1);
}

if (!response.ok) {
  let code, param, type;
  try {
    const body = await response.json();
    code = body?.error?.code;
    param = body?.error?.param;
    type = body?.error?.type;
  } catch {
    // Non-JSON body: status alone still classifies the failure.
  }
  console.error(
    `probe:openai FAILED — status=${response.status} code=${String(code)} param=${String(param)} type=${String(type)}`,
  );
  process.exit(1);
}

const body = await response.json();
const credential = typeof body.value === "string" && body.value.length > 0 ? body.value : undefined;
if (!credential) {
  console.error("probe:openai FAILED — provider returned ok but no documented top-level `value` credential");
  process.exit(1);
}

console.log("probe:openai OK");
console.log(`  minted model:      ${body.session?.model ?? session.model}`);
console.log(`  session id:        ${body.session?.id ?? "(not echoed)"}`);
console.log(`  credential prefix: ${credential.slice(0, 5)}…`);
console.log(`  expires at:        ${body.expires_at ?? "(not provided)"}`);
