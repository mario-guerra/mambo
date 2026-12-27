import { readFileSync } from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, expectTypeOf, it } from "vitest";

import * as contracts from "../lib/contracts";
import {
  ATTESTATION_MAX_AGE_HOURS,
  CAPABILITY_DECISIONS,
  CAPABILITY_ENTROPY_BITS,
  CENTS_PER_DOLLAR,
  CONNECTION_STATES,
  DEFAULT_DURATION_MINUTES,
  DEFAULT_SPEND_CAP_DOLLARS,
  ERROR_CODES,
  EVIDENCE_KINDS,
  EVIDENCE_TTL_HOURS,
  EVALUATION_RETRY_MAXIMUM,
  LIMIT_STATES,
  LOG_OUTCOMES,
  METRIC_NAMES,
  MODALITIES,
  NEXT_ACTIONS,
  NO_STORE_CACHE_CONTROL,
  OPERATIONAL_RECORD_KINDS,
  OPERATIONAL_RECORD_TTL_DAYS,
  PHASES,
  PROVIDER_FACT_STATUSES,
  READINESS_FUTURE_SKEW_LIMIT_SECONDS,
  READINESS_REASONS,
  RECOVERY_RATE_LIMIT,
  REPORT_ITEM_KINDS,
  REPORT_TTL_HOURS,
  RESERVATION_STATES,
  RUNTIME_PROFILES,
  SESSION_COMMAND_ACTIONS,
  SETTLEMENT_GRACE_SECONDS,
  SETTLEMENT_STATES,
  SNAPSHOT_RATE_LIMIT,
  SNAPSHOT_RECONCILIATION_INTERVAL_SECONDS,
  SOURCE_KINDS,
  SOURCE_STATES,
  SUPPORTED_DURATION_MINUTES,
  SUPPORTED_SPEND_CAP_DOLLARS,
  WARNING_BASIS_PERCENT,
  WARNING_REASONS,
} from "../lib/contracts";
import type {
  ConnectionState,
  DurationMinutes,
  ErrorCode,
  EvidenceKind,
  LimitState,
  NextAction,
  Phase,
  ReadinessReason,
  ReportItemKind,
  ReservationState,
  RuntimeProfile,
  SettlementState,
  SourceKind,
  SourceState,
  SpendCapDollars,
  WarningReason,
} from "../lib/contracts";

const PRODUCT_ROOT = path.resolve(
  path.dirname(fileURLToPath(import.meta.url)),
  "..",
);
const CONTRACT_SOURCE = path.join(PRODUCT_ROOT, "lib", "contracts", "index.ts");

/** Asserts a closed tuple has the exact membership, order, and no duplicates. */
function expectClosedTuple(
  actual: readonly string[],
  expected: readonly string[],
): void {
  expect(Array.isArray(actual)).toBe(true);
  expect(actual).toEqual(expected);
  expect(new Set(actual).size).toBe(actual.length);
  for (const value of actual) {
    expect(typeof value).toBe("string");
  }
}

describe("closed enums", () => {
  it.each<[string, readonly string[], readonly string[]]>([
    ["SourceKind", SOURCE_KINDS, ["microphone", "camera", "screen"]],
    [
      "SourceState",
      SOURCE_STATES,
      [
        "not_requested",
        "requesting",
        "active",
        "denied",
        "ended",
        "unavailable",
        "blocked",
      ],
    ],
    [
      "ConnectionState",
      CONNECTION_STATES,
      ["connected", "reconnecting", "lost", "closed"],
    ],
    [
      "Phase",
      PHASES,
      [
        "created",
        "active",
        "ending",
        "settling",
        "settled",
        "released",
        "evaluation_authorized",
        "evaluating",
        "evaluation_failed",
        "report_ready",
        "expired",
        "blocked",
      ],
    ],
    [
      "SettlementState",
      SETTLEMENT_STATES,
      ["not_started", "settling", "settled", "released", "blocked_unsettled"],
    ],
    [
      "ReservationState",
      RESERVATION_STATES,
      ["none", "reserved", "partially_settled", "settled", "released"],
    ],
    ["LimitState", LIMIT_STATES, ["none", "warning", "cutoff"]],
    ["WarningReason", WARNING_REASONS, ["none", "time_80", "spend_80", "both"]],
    [
      "ReadinessReason",
      READINESS_REASONS,
      [
        "supported",
        "missing_signature",
        "invalid_signature",
        "organization_mismatch",
        "project_mismatch",
        "model_unsupported",
        "transport_unsupported",
        "privacy_posture_unverified",
        "issue_time_in_future",
        "attestation_too_old",
        "expires_during_operating_window",
        "insufficient_remaining_freshness",
        "binding_mismatch",
        "revoked",
        "malformed_input",
        "unsupported_capability",
        "unverifiable_configuration",
      ],
    ],
    [
      "ReportItemKind",
      REPORT_ITEM_KINDS,
      ["observation", "coaching", "next_action"],
    ],
    [
      "EvidenceKind",
      EVIDENCE_KINDS,
      [
        "statement_summary",
        "lifecycle_event",
        "interview_event",
        "transmitted_visual_observation",
      ],
    ],
    [
      "NextAction",
      NEXT_ACTIONS,
      [
        "review_disclosure",
        "recheck_readiness",
        "recover_session",
        "enable_microphone",
        "select_optional_source",
        "end_session",
        "retry_evaluation",
        "view_report",
        "return_to_setup",
        "none",
      ],
    ],
    ["RuntimeProfile", RUNTIME_PROFILES, ["production", "deterministic_test"]],
    [
      "ErrorCode",
      ERROR_CODES,
      [
        "malformed_request",
        "readiness_blocked",
        "session_exists",
        "invalid_capability",
        "evaluation_not_authorized",
        "retry_limit_reached",
        "recovery_rate_limited",
        "snapshot_rate_limited",
        "session_not_found",
        "session_expired",
        "process_loss",
        "relay_rejected",
        "report_not_ready",
        "report_expired",
        "internal_error",
      ],
    ],
  ])("publishes the exact %s membership", (_name, actual, expected) => {
    expectClosedTuple(actual, expected);
  });

  it.each<[string, readonly string[], readonly string[]]>([
    ["Modality", MODALITIES, ["audio", "visual"]],
    [
      "LedgerEntryState",
      contracts.LEDGER_ENTRY_STATES,
      ["in_flight", "accrued", "settled", "rejected"],
    ],
    [
      "SessionCommandAction",
      SESSION_COMMAND_ACTIONS,
      [
        "end_session",
        "select_sources",
        "request_evaluation",
        "retry_evaluation",
      ],
    ],
    [
      "OperationalRecordKind",
      OPERATIONAL_RECORD_KINDS,
      ["operational", "usage", "reservation", "settlement", "audit"],
    ],
    [
      "ProviderFactStatus",
      PROVIDER_FACT_STATUSES,
      ["supported", "unsupported", "unverifiable"],
    ],
    [
      "CapabilityDecision",
      CAPABILITY_DECISIONS,
      ["enabled", "disabled"],
    ],
    ["LogOutcome", LOG_OUTCOMES, ["success", "failure", "rejected", "blocked"]],
    [
      "MetricName",
      METRIC_NAMES,
      [
        "readiness_blocks",
        "capture_before_readiness_rejections",
        "active_sessions",
        "cutoffs",
        "stale_acquisition_disposals",
        "stuck_reservations",
        "settlement_latency",
        "recovery_outcomes",
        "relay_terminations",
        "evaluation_retries",
        "invalid_evidence",
        "redaction_rejections",
        "retention_expiries",
      ],
    ],
  ])("publishes the exact %s membership", (_name, actual, expected) => {
    expectClosedTuple(actual, expected);
  });

  it("derives each named union type from its closed tuple", () => {
    expectTypeOf<SourceKind>().toEqualTypeOf<
      "microphone" | "camera" | "screen"
    >();
    expectTypeOf<SourceState>().toEqualTypeOf<
      | "not_requested"
      | "requesting"
      | "active"
      | "denied"
      | "ended"
      | "unavailable"
      | "blocked"
    >();
    expectTypeOf<ConnectionState>().toEqualTypeOf<
      "connected" | "reconnecting" | "lost" | "closed"
    >();
    expectTypeOf<Phase>().toEqualTypeOf<
      | "created"
      | "active"
      | "ending"
      | "settling"
      | "settled"
      | "released"
      | "evaluation_authorized"
      | "evaluating"
      | "evaluation_failed"
      | "report_ready"
      | "expired"
      | "blocked"
    >();
    expectTypeOf<SettlementState>().toEqualTypeOf<
      "not_started" | "settling" | "settled" | "released" | "blocked_unsettled"
    >();
    expectTypeOf<ReservationState>().toEqualTypeOf<
      "none" | "reserved" | "partially_settled" | "settled" | "released"
    >();
    expectTypeOf<LimitState>().toEqualTypeOf<"none" | "warning" | "cutoff">();
    expectTypeOf<WarningReason>().toEqualTypeOf<
      "none" | "time_80" | "spend_80" | "both"
    >();
    expectTypeOf<ReadinessReason>().toEqualTypeOf<
      | "supported"
      | "missing_signature"
      | "invalid_signature"
      | "organization_mismatch"
      | "project_mismatch"
      | "model_unsupported"
      | "transport_unsupported"
      | "privacy_posture_unverified"
      | "issue_time_in_future"
      | "attestation_too_old"
      | "expires_during_operating_window"
      | "insufficient_remaining_freshness"
      | "binding_mismatch"
      | "revoked"
      | "malformed_input"
      | "unsupported_capability"
      | "unverifiable_configuration"
    >();
    expectTypeOf<ReportItemKind>().toEqualTypeOf<
      "observation" | "coaching" | "next_action"
    >();
    expectTypeOf<EvidenceKind>().toEqualTypeOf<
      | "statement_summary"
      | "lifecycle_event"
      | "interview_event"
      | "transmitted_visual_observation"
    >();
    expectTypeOf<NextAction>().toEqualTypeOf<
      | "review_disclosure"
      | "recheck_readiness"
      | "recover_session"
      | "enable_microphone"
      | "select_optional_source"
      | "end_session"
      | "retry_evaluation"
      | "view_report"
      | "return_to_setup"
      | "none"
    >();
    expectTypeOf<RuntimeProfile>().toEqualTypeOf<
      "production" | "deterministic_test"
    >();
    expectTypeOf<ErrorCode>().toEqualTypeOf<
      | "malformed_request"
      | "readiness_blocked"
      | "session_exists"
      | "invalid_capability"
      | "evaluation_not_authorized"
      | "retry_limit_reached"
      | "recovery_rate_limited"
      | "snapshot_rate_limited"
      | "session_not_found"
      | "session_expired"
      | "process_loss"
      | "relay_rejected"
      | "report_not_ready"
      | "report_expired"
      | "internal_error"
    >();
    expectTypeOf<DurationMinutes>().toEqualTypeOf<5 | 10 | 15>();
    expectTypeOf<SpendCapDollars>().toEqualTypeOf<1 | 2 | 3 | 4 | 5>();
  });
});

describe("canonical values", () => {
  it("publishes the supported durations and default", () => {
    expect(SUPPORTED_DURATION_MINUTES).toEqual([5, 10, 15]);
    expect(DEFAULT_DURATION_MINUTES).toBe(10);
    expect(SUPPORTED_DURATION_MINUTES).toContain(DEFAULT_DURATION_MINUTES);
  });

  it("publishes the supported spend caps, default, and cents conversion", () => {
    expect(SUPPORTED_SPEND_CAP_DOLLARS).toEqual([1, 2, 3, 4, 5]);
    expect(DEFAULT_SPEND_CAP_DOLLARS).toBe(3);
    expect(SUPPORTED_SPEND_CAP_DOLLARS).toContain(DEFAULT_SPEND_CAP_DOLLARS);
    expect(CENTS_PER_DOLLAR).toBe(100);
    expect(SUPPORTED_SPEND_CAP_DOLLARS.map((d) => d * CENTS_PER_DOLLAR)).toEqual(
      [100, 200, 300, 400, 500],
    );
  });

  it("publishes the 80% warning basis", () => {
    expect(WARNING_BASIS_PERCENT).toBe(80);
  });

  it("publishes the 300-second settlement grace and future-skew limit", () => {
    expect(SETTLEMENT_GRACE_SECONDS).toBe(300);
    expect(READINESS_FUTURE_SKEW_LIMIT_SECONDS).toBe(300);
    expect(SETTLEMENT_GRACE_SECONDS).toBe(5 * 60);
  });

  it("publishes the 24-hour attestation, report, and evidence limits", () => {
    expect(ATTESTATION_MAX_AGE_HOURS).toBe(24);
    expect(REPORT_TTL_HOURS).toBe(24);
    expect(EVIDENCE_TTL_HOURS).toBe(24);
  });

  it("publishes the 90-day operational TTL", () => {
    expect(OPERATIONAL_RECORD_TTL_DAYS).toBe(90);
  });

  it("publishes the evaluation retry maximum of two", () => {
    expect(EVALUATION_RETRY_MAXIMUM).toBe(2);
  });

  it("publishes the recovery and snapshot rate limits", () => {
    expect(RECOVERY_RATE_LIMIT).toEqual({ maxRequests: 10, windowSeconds: 60 });
    expect(SNAPSHOT_RATE_LIMIT).toEqual({ maxRequests: 12, windowSeconds: 60 });
  });

  it("publishes the 15-second reconciliation interval", () => {
    expect(SNAPSHOT_RECONCILIATION_INTERVAL_SECONDS).toBe(15);
  });

  it("publishes the capability entropy and no-store policy constants", () => {
    expect(CAPABILITY_ENTROPY_BITS).toBe(256);
    expect(NO_STORE_CACHE_CONTROL).toBe("no-store");
  });
});

describe("contract module purity", () => {
  it("declares no runtime imports and no behavioral exports", () => {
    const source = readFileSync(CONTRACT_SOURCE, "utf8");
    expect(source).not.toMatch(/^\s*import\s/m);
    expect(source).not.toMatch(/\brequire\s*\(/);
    expect(source).not.toMatch(/\bexport\s+(async\s+)?function\b/);
    expect(source).not.toMatch(/\bexport\s+(abstract\s+)?class\b/);

    const exported = Object.entries(contracts);
    expect(exported.length).toBeGreaterThan(0);
    for (const [name, value] of exported) {
      expect(typeof value, `${name} must be a constant, not behavior`).not.toBe(
        "function",
      );
    }
  });

  it("exports only plain data constants", () => {
    for (const [name, value] of Object.entries(contracts)) {
      if (typeof value === "object" && value !== null) {
        const isPlainData =
          Array.isArray(value) ||
          Object.getPrototypeOf(value) === Object.prototype;
        expect(isPlainData, `${name} must be plain data`).toBe(true);
      } else {
        expect(
          ["number", "string", "boolean"],
          `${name} must be a primitive constant`,
        ).toContain(typeof value);
      }
    }
  });
});
