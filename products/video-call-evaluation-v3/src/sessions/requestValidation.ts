import { READINESS_SCHEMA_VERSION } from "../readiness/types";
import { validateNonNegativeSafeIntegerCents } from "./money";
import type { CreateSessionRequestPayload, MediaSelection } from "./types";

/**
 * This product's single shared schema version, reused unchanged from the
 * readiness domain (`src/readiness/types.ts:104`) per
 * `spec.md`'s API Contracts section: "A server shall reject an unsupported
 * request schema version" and "Common request/response `schemaVersion`"
 * — one product-wide envelope version, not a per-route literal.
 */
export const SESSIONS_SCHEMA_VERSION = READINESS_SCHEMA_VERSION;

const SUPPORTED_PRESETS: ReadonlySet<string> = new Set(["behavioral", "technical", "portfolio"]);

export type CreateSessionValidation =
  | { ok: true; value: CreateSessionRequestPayload }
  | { ok: false; reason: "unsupported_schema_version" }
  | { ok: false; reason: "invalid_request"; details: string[] };

function isPlainObject(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

function validateMediaSelection(value: unknown, details: string[]): MediaSelection | null {
  if (!isPlainObject(value)) {
    details.push("mediaSelection: missing or not an object");
    return null;
  }
  if (value.microphone !== true) {
    details.push("mediaSelection.microphone: must be exactly true");
    return null;
  }
  if (typeof value.camera !== "boolean") {
    details.push("mediaSelection.camera: must be a boolean");
    return null;
  }
  if (typeof value.screen !== "boolean") {
    details.push("mediaSelection.screen: must be a boolean");
    return null;
  }
  return { microphone: true, camera: value.camera, screen: value.screen };
}

function isPositiveSafeIntegerSeconds(value: unknown): value is number {
  return (
    typeof value === "number" &&
    Number.isFinite(value) &&
    Number.isSafeInteger(value) &&
    value > 0
  );
}

/**
 * Validates `POST /api/sessions`' request body against the exact
 * `CreateSessionRequest` shape `spec.md:256` declares, including schema-
 * version validation performed before any other check — "schema-version
 * validation before mutation according to the verified product
 * convention" (MAMBO-69249-04-01 Technical step 3) — so an unsupported
 * schema version is reported distinctly from, and prior to, any field-
 * level rejection.
 */
export function validateCreateSessionRequest(body: unknown): CreateSessionValidation {
  if (!isPlainObject(body)) {
    return { ok: false, reason: "invalid_request", details: ["request body: missing or not an object"] };
  }
  if (typeof body.schemaVersion !== "string" || body.schemaVersion !== SESSIONS_SCHEMA_VERSION) {
    return { ok: false, reason: "unsupported_schema_version" };
  }

  const details: string[] = [];

  if (typeof body.topic !== "string" || body.topic.trim().length === 0) {
    details.push("topic: must be a non-empty string");
  }

  let preset: CreateSessionRequestPayload["preset"];
  if (body.preset !== undefined) {
    if (typeof body.preset !== "string" || !SUPPORTED_PRESETS.has(body.preset)) {
      details.push("preset: must be one of behavioral, technical, portfolio");
    } else {
      preset = body.preset as CreateSessionRequestPayload["preset"];
    }
  }

  if (!isPositiveSafeIntegerSeconds(body.maxDurationSeconds)) {
    details.push("maxDurationSeconds: must be a positive safe integer");
  }

  const moneyValidation = validateNonNegativeSafeIntegerCents(body.maxSpendCents);
  if (!moneyValidation.ok) {
    details.push("maxSpendCents: must be a non-negative safe integer");
  }

  const mediaSelection = validateMediaSelection(body.mediaSelection, details);

  if (details.length > 0 || mediaSelection === null || !moneyValidation.ok || !isPositiveSafeIntegerSeconds(body.maxDurationSeconds)) {
    return { ok: false, reason: "invalid_request", details };
  }

  return {
    ok: true,
    value: {
      schemaVersion: body.schemaVersion,
      topic: body.topic as string,
      preset,
      maxDurationSeconds: body.maxDurationSeconds,
      maxSpendCents: moneyValidation.value,
      mediaSelection,
    },
  };
}
