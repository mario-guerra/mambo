/**
 * Fail-closed live probe (MAMBO-57569-04-C1VALIDATION).
 *
 * The live probe validates that every required operator configuration value
 * is present before it invokes any network or capture boundary. When any
 * required value is absent or malformed it throws an explicit fail-closed
 * error that names only the offending configuration keys — credential values
 * are never echoed into errors, output, or artifacts.
 *
 * Live execution never runs at merge. The configuration gate and boundary
 * ordering are exercised deterministically with injected boundaries in tests.
 */

/** Required configuration keys checked before any network or capture call. */
export const LIVE_PROBE_REQUIRED_ENV_KEYS = [
  "REHEARSAL_PROVIDER_API_KEY",
  "REHEARSAL_PROVIDER_ATTESTATION",
  "REHEARSAL_PROVIDER_DEPLOYMENT_CONFIG",
  "REHEARSAL_PROVIDER_VERIFY_KEY_BASE64",
  "REHEARSAL_LIVE_CAPTURE_CONSENT",
] as const;

export type LiveProbeEnvKey = (typeof LIVE_PROBE_REQUIRED_ENV_KEYS)[number];

/** Fixed provider endpoint used by the default network boundary. */
export const LIVE_PROVIDER_PROBE_URL = "https://api.openai.com/v1/models";

const JSON_CONFIG_KEYS: readonly LiveProbeEnvKey[] = [
  "REHEARSAL_PROVIDER_ATTESTATION",
  "REHEARSAL_PROVIDER_DEPLOYMENT_CONFIG",
];

const CAPTURE_CONSENT_KEY: LiveProbeEnvKey = "REHEARSAL_LIVE_CAPTURE_CONSENT";

/** Error whose message is safe to print: it names configuration keys only. */
export class LiveProbeError extends Error {
  constructor(message: string) {
    super(message);
    this.name = "LiveProbeError";
  }
}

export function isLiveProbeError(error: unknown): error is LiveProbeError {
  return error instanceof LiveProbeError;
}

/** Maps any caught value to a message that never echoes configuration. */
export function safeLiveProbeErrorMessage(error: unknown): string {
  if (isLiveProbeError(error)) {
    return error.message;
  }
  return "live probe failed closed: unexpected error";
}

export interface LiveProbeConfig {
  readonly providerApiKey: string;
}

export interface LiveProbeNetworkBoundary {
  probeProvider(
    endpoint: string,
    credential: string,
  ): Promise<{ readonly reachable: boolean }>;
}

export interface LiveProbeCaptureBoundary {
  probeCapture(): Promise<{ readonly active: boolean }>;
}

export interface LiveProbeBoundaries {
  readonly network: LiveProbeNetworkBoundary;
  readonly capture: LiveProbeCaptureBoundary;
}

export interface LiveProbeOptions {
  readonly env?: Readonly<Record<string, string | undefined>>;
  readonly boundaries?: LiveProbeBoundaries;
}

export interface LiveProbeOutcome {
  readonly probe: "live";
  readonly configurationValidated: true;
  readonly networkReachable: boolean;
  readonly captureActive: boolean;
  readonly liveSuccess: boolean;
}

function hasValue(
  env: Readonly<Record<string, string | undefined>>,
  key: string,
): boolean {
  const value = env[key];
  return typeof value === "string" && value.trim().length > 0;
}

function isJsonObject(value: string): boolean {
  try {
    const parsed: unknown = JSON.parse(value);
    return typeof parsed === "object" && parsed !== null && !Array.isArray(parsed);
  } catch {
    return false;
  }
}

/**
 * Validates configuration presence and local well-formedness without echoing
 * any value. Returns the credential needed by the authenticated network
 * boundary; callers must not serialize the returned config.
 */
export function readLiveProbeConfig(
  env: Readonly<Record<string, string | undefined>>,
): LiveProbeConfig {
  const missing: string[] = [];
  const invalid: string[] = [];

  for (const key of LIVE_PROBE_REQUIRED_ENV_KEYS) {
    if (!hasValue(env, key)) {
      missing.push(key);
    }
  }

  if (!missing.includes(CAPTURE_CONSENT_KEY)) {
    if (env[CAPTURE_CONSENT_KEY]?.trim() !== "true") {
      invalid.push(CAPTURE_CONSENT_KEY);
    }
  }

  for (const key of JSON_CONFIG_KEYS) {
    if (!missing.includes(key)) {
      const value = env[key]?.trim() ?? "";
      if (!isJsonObject(value)) {
        invalid.push(key);
      }
    }
  }

  if (missing.length > 0 || invalid.length > 0) {
    const details: string[] = [];
    if (missing.length > 0) {
      details.push(`missing required configuration: ${missing.join(", ")}`);
    }
    if (invalid.length > 0) {
      details.push(`invalid configuration: ${invalid.join(", ")}`);
    }
    throw new LiveProbeError(`live probe failed closed: ${details.join("; ")}`);
  }

  return {
    providerApiKey: env.REHEARSAL_PROVIDER_API_KEY?.trim() ?? "",
  };
}

function defaultNetworkBoundary(fetchImpl: typeof fetch): LiveProbeNetworkBoundary {
  return {
    async probeProvider(endpoint, credential) {
      if (typeof fetchImpl !== "function") {
        throw new LiveProbeError(
          "live probe failed closed: provider network boundary is unavailable",
        );
      }
      let response: Response;
      try {
        response = await fetchImpl(endpoint, {
          method: "GET",
          headers: { authorization: `Bearer ${credential}` },
        });
      } catch (error) {
        const name =
          error instanceof Error && error.name.length > 0
            ? error.name
            : "network-error";
        throw new LiveProbeError(
          `live probe failed closed: provider network boundary error (${name})`,
        );
      }
      if (response.body !== null) {
        try {
          await response.body.cancel();
        } catch (error) {
          // A closed or locked body needs no cleanup; no credential or body is logged.
          void error;
        }
      }
      if (!response.ok) {
        throw new LiveProbeError(
          `live probe failed closed: provider network boundary returned HTTP ${response.status}`,
        );
      }
      return { reachable: true };
    },
  };
}

function defaultCaptureBoundary(): LiveProbeCaptureBoundary {
  return {
    async probeCapture() {
      const navigatorObject = (globalThis as { navigator?: Navigator })
        .navigator;
      const mediaDevices = navigatorObject?.mediaDevices;
      if (
        mediaDevices === undefined ||
        typeof mediaDevices.getUserMedia !== "function"
      ) {
        throw new LiveProbeError(
          "live probe failed closed: browser capture boundary is unavailable in this environment",
        );
      }
      try {
        const stream = await mediaDevices.getUserMedia({
          audio: true,
          video: false,
        });
        for (const track of stream.getTracks()) {
          track.stop();
        }
        return { active: true };
      } catch (error) {
        const name =
          error instanceof Error && error.name.length > 0
            ? error.name
            : "capture-error";
        throw new LiveProbeError(
          `live probe failed closed: browser capture boundary unavailable (${name})`,
        );
      }
    },
  };
}

/** Builds the real network and browser capture boundaries for live operation. */
export function createDefaultLiveProbeBoundaries(
  fetchImpl: typeof fetch = globalThis.fetch,
): LiveProbeBoundaries {
  return {
    network: defaultNetworkBoundary(fetchImpl),
    capture: defaultCaptureBoundary(),
  };
}

/**
 * Runs the live probe. Configuration is validated first, so a missing or
 * malformed configuration fails closed before any network or capture call.
 */
export async function runLiveProbe(
  options: LiveProbeOptions = {},
): Promise<LiveProbeOutcome> {
  const env = options.env ?? process.env;
  const config = readLiveProbeConfig(env);
  const boundaries =
    options.boundaries ?? createDefaultLiveProbeBoundaries();

  const network = await boundaries.network.probeProvider(
    LIVE_PROVIDER_PROBE_URL,
    config.providerApiKey,
  );
  const capture = await boundaries.capture.probeCapture();

  return {
    probe: "live",
    configurationValidated: true,
    networkReachable: network.reachable,
    captureActive: capture.active,
    liveSuccess: network.reachable && capture.active,
  };
}
