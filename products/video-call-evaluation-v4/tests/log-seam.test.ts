import { afterEach, describe, expect, expectTypeOf, it, vi } from "vitest";

import { noopLog } from "../lib/contracts";
import type {
  AllowlistedLogEvent,
  AllowlistedLogField,
} from "../lib/contracts";

afterEach(() => {
  vi.restoreAllMocks();
});

const validEvent: AllowlistedLogEvent = {
  event_name: "session.created",
  session_correlation_id: "session-correlation-1",
  server_timestamp: "2026-12-25T00:00:00.000Z",
  phase: "admitted",
  readiness_state: "supported",
  source_state: "not_requested",
  limit_state: "none",
  reservation_state: "reserved",
  settlement_state: "none",
  outcome: "success",
  tariff_id: "tariff-1",
  latency_bucket: "lt_100ms",
  retry_count: 0,
  redacted_failure_class: "none",
};

describe("allowlisted log contract", () => {
  it("permits exactly the fourteen allowlisted fields", () => {
    expectTypeOf<AllowlistedLogField>().toEqualTypeOf<
      | "event_name"
      | "session_correlation_id"
      | "server_timestamp"
      | "phase"
      | "readiness_state"
      | "source_state"
      | "limit_state"
      | "reservation_state"
      | "settlement_state"
      | "outcome"
      | "tariff_id"
      | "latency_bucket"
      | "retry_count"
      | "redacted_failure_class"
    >();

    const fields: readonly AllowlistedLogField[] = [
      "event_name",
      "session_correlation_id",
      "server_timestamp",
      "phase",
      "readiness_state",
      "source_state",
      "limit_state",
      "reservation_state",
      "settlement_state",
      "outcome",
      "tariff_id",
      "latency_bucket",
      "retry_count",
      "redacted_failure_class",
    ];
    expect(fields).toHaveLength(14);
  });

  it("accepts a valid AllowlistedLogEvent without output, I/O, telemetry, or mutation", () => {
    const consoleSpies = [
      vi.spyOn(console, "log"),
      vi.spyOn(console, "info"),
      vi.spyOn(console, "warn"),
      vi.spyOn(console, "error"),
      vi.spyOn(console, "debug"),
      vi.spyOn(console, "trace"),
    ];
    const stdoutSpy = vi.spyOn(process.stdout, "write");
    const stderrSpy = vi.spyOn(process.stderr, "write");
    const fetchSpy = vi.spyOn(globalThis, "fetch");
    const frozenEvent = Object.freeze({ ...validEvent });
    const expectedEvent = { ...validEvent };

    const result = noopLog(frozenEvent);

    expect(result).toBeUndefined();
    expect(frozenEvent).toEqual(expectedEvent);
    for (const spy of consoleSpies) expect(spy).not.toHaveBeenCalled();
    expect(stdoutSpy).not.toHaveBeenCalled();
    expect(stderrSpy).not.toHaveBeenCalled();
    expect(fetchSpy).not.toHaveBeenCalled();
  });

  it("accepts a minimal allowlisted event and returns void", () => {
    expectTypeOf(noopLog).parameter(0).toEqualTypeOf<AllowlistedLogEvent>();
    expectTypeOf(noopLog).returns.toEqualTypeOf<void>();

    const consoleSpy = vi.spyOn(console, "log");
    const result = noopLog({
      event_name: "boot",
      server_timestamp: "2026-12-25T00:00:00.000Z",
    });

    expect(result).toBeUndefined();
    expect(consoleSpy).not.toHaveBeenCalled();
  });

  it("rejects prohibited log-event fields at compile time", () => {
    const base = {
      event_name: "session.created",
      server_timestamp: "2026-12-25T00:00:00.000Z",
    };

    // @ts-expect-error -- raw media is prohibited
    expect(noopLog({ ...base, raw_media: "media" })).toBeUndefined();
    // @ts-expect-error -- frame bytes are prohibited
    expect(noopLog({ ...base, frame_bytes: "bytes" })).toBeUndefined();
    // @ts-expect-error -- unredacted transcript is prohibited
    expect(noopLog({ ...base, unredacted_transcript: "transcript" })).toBeUndefined();
    // @ts-expect-error -- topic text is prohibited
    expect(noopLog({ ...base, topic: "private topic" })).toBeUndefined();
    // @ts-expect-error -- report text is prohibited
    expect(noopLog({ ...base, report_text: "report body" })).toBeUndefined();
    // @ts-expect-error -- evidence summary text is prohibited
    expect(noopLog({ ...base, evidence_summary_text: "evidence summary" })).toBeUndefined();
    // @ts-expect-error -- provider credentials are prohibited
    expect(noopLog({ ...base, provider_credentials: "provider-secret" })).toBeUndefined();
    // @ts-expect-error -- signing material is prohibited
    expect(noopLog({ ...base, signing_material: "signing-secret" })).toBeUndefined();
    // @ts-expect-error -- session secrets are prohibited
    expect(noopLog({ ...base, session_secret: "session-secret" })).toBeUndefined();
    // @ts-expect-error -- capability values are prohibited
    expect(noopLog({ ...base, capability: "capability-value" })).toBeUndefined();
    // @ts-expect-error -- capability hashes are prohibited
    expect(noopLog({ ...base, capability_hash: "capability-hash" })).toBeUndefined();
    // @ts-expect-error -- recovery values are prohibited
    expect(noopLog({ ...base, recovery_value: "recovery-value" })).toBeUndefined();
    // @ts-expect-error -- cookies are prohibited
    expect(noopLog({ ...base, cookie: "session=cookie" })).toBeUndefined();
    // @ts-expect-error -- attestation bodies are prohibited
    expect(noopLog({ ...base, attestation_body: "attestation-body" })).toBeUndefined();
    // @ts-expect-error -- attestation signatures are prohibited
    expect(noopLog({ ...base, attestation_signature: "attestation-signature" })).toBeUndefined();
    // @ts-expect-error -- direct identifiers are prohibited
    expect(noopLog({ ...base, direct_identifier: "participant@example.com" })).toBeUndefined();
  });
});
