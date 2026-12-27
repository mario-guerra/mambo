import { readFileSync } from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, expectTypeOf, it } from "vitest";

import {
  CENTS_PER_DOLLAR,
  CONNECTION_STATES,
  DEFAULT_DURATION_MINUTES,
  ERROR_CODES,
  EVIDENCE_KINDS,
  EVIDENCE_TTL_HOURS,
  MODALITIES,
  NEXT_ACTIONS,
  READINESS_REASONS,
  REPORT_ITEM_KINDS,
  REPORT_TTL_HOURS,
  SETTLEMENT_GRACE_SECONDS,
  SOURCE_KINDS,
  WARNING_BASIS_PERCENT,
} from "../lib/contracts";
import type {
  ApiFailure,
  EvidenceRecord,
  ReadinessDecision,
  RecoveryResponse,
  RelayEnvelope,
  ReportRecord,
  SessionCommandResponse,
  SessionCreationRequest,
  SessionCreationResponse,
  SnapshotResponse,
} from "../lib/contracts";
import * as fixtures from "../lib/contracts/fixtures";
import {
  API_FAILURE_AUTHORIZATION_FIXTURE,
  API_FAILURE_CAP_READINESS_FIXTURE,
  API_FAILURE_EXPIRY_FIXTURE,
  API_FAILURE_FIXTURES,
  AUDIO_RELAY_ENVELOPE_FIXTURE,
  COMPLETED_REPORT_FIXTURE,
  EVIDENCE_FIXTURES,
  READINESS_BLOCKED_FIXTURE,
  READINESS_FIXTURES,
  READINESS_SUPPORTED_FIXTURE,
  RECOVERY_RESPONSE_FIXTURE,
  RELAY_ENVELOPE_FIXTURES,
  SESSION_COMMAND_RESPONSE_FIXTURE,
  SESSION_CREATION_REQUEST_FIXTURE,
  SESSION_CREATION_RESPONSE_FIXTURE,
  SNAPSHOT_RESPONSE_FIXTURE,
  STATEMENT_SUMMARY_EVIDENCE_FIXTURE,
  VISUAL_OBSERVATION_EVIDENCE_FIXTURE,
  VISUAL_RELAY_ENVELOPE_FIXTURE,
} from "../lib/contracts/fixtures";

const PRODUCT_ROOT = path.resolve(
  path.dirname(fileURLToPath(import.meta.url)),
  "..",
);
const FIXTURE_SOURCE = path.join(
  PRODUCT_ROOT,
  "lib",
  "contracts",
  "fixtures.ts",
);

/**
 * The documented shapes every fixture string may take: a UTC ISO timestamp, a
 * lowercase placeholder word (hyphen-, underscore-, or slash-separated, which
 * also admits the contract's closed-enum values and MIME types), or — for the
 * base64 relay payload only — a tiny synthetic payload. Anything else (a real
 * capability, a cookie, a hash, a credential, or prose) breaks the fixture
 * hygiene bar.
 */
const ISO_TIMESTAMP_PATTERN = /^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}\.\d{3}Z$/;
const PLACEHOLDER_PATTERN = /^[a-z0-9]+(?:[-_/][a-z0-9]+)*$/;
const PLACEHOLDER_TEXT_PATTERN = /^placeholder-[a-z]+(?:-[a-z]+)*$/;
const LONG_UNBROKEN_RUN_PATTERN = /[a-z0-9]{16,}/;
const CREDENTIAL_PATTERN =
  /^(?:sk|pk|rk)[-_]|^(?:ghp|gho|ghu|ghs|ghr)_|^xox[a-z]-|^AKIA|^eyJ/;
const DATA_URI_PATTERN = /^data:/;
const BASE64_PATTERN = /^[A-Za-z0-9+/]+={0,2}$/;

/** Short-placeholder bounds: nothing in the fixtures may grow into real data. */
const MAX_PLACEHOLDER_LENGTH = 48;
const MAX_PAYLOAD_BASE64_LENGTH = 12;
const MAX_PAYLOAD_BYTES = 8;

/** Populated free-text fields that could otherwise carry transcript or report prose. */
const FREE_TEXT_KEYS = [
  "topic",
  "preset",
  "text",
  "statementSummary",
  "event",
  "observation",
  "limitations",
  "fairnessBoundary",
  "rehearsalOnlyDisclaimer",
  "message",
] as const;

/** Top-level `export const` statements, split so each one is checked alone. */
const SATISFIES_BINDING_PATTERN = /^[}\]] satisfies [A-Za-z][\w.[\]|, <>]*;$/m;

interface Leaf {
  path: string;
  value: string | number | boolean;
}

/** Every scalar reachable from `value`, addressed by its path from the root. */
function collectLeaves(value: unknown, at: string): Leaf[] {
  if (Array.isArray(value)) {
    return value.flatMap((entry, index) =>
      collectLeaves(entry, `${at}[${index}]`),
    );
  }
  if (value !== null && typeof value === "object") {
    return Object.entries(value).flatMap(([key, entry]) =>
      collectLeaves(entry, at === "" ? key : `${at}.${key}`),
    );
  }
  if (
    typeof value === "string" ||
    typeof value === "number" ||
    typeof value === "boolean"
  ) {
    return [{ path: at, value }];
  }
  return [];
}

/** Whole seconds between two fixture timestamps; both must parse as ISO-8601. */
function secondsBetween(from: string, to: string): number {
  const start = Date.parse(from);
  const end = Date.parse(to);
  expect(Number.isFinite(start), `${from} is not a parseable timestamp`).toBe(
    true,
  );
  expect(Number.isFinite(end), `${to} is not a parseable timestamp`).toBe(true);
  return (end - start) / 1000;
}

describe("golden fixture bindings", () => {
  it("binds every exported fixture to the contract kernel with satisfies", () => {
    const source = readFileSync(FIXTURE_SOURCE, "utf8");
    const declarations = source.split(/^export const /m).slice(1);

    expect(declarations.length).toBeGreaterThanOrEqual(15);
    for (const declaration of declarations) {
      const name = declaration.slice(0, declaration.indexOf(" "));
      expect(
        SATISFIES_BINDING_PATTERN.test(declaration),
        `${name} must be bound to a contract type with satisfies`,
      ).toBe(true);
    }
  });

  it("keeps the fixtures module data-only with contract-kernel imports only", () => {
    const source = readFileSync(FIXTURE_SOURCE, "utf8");

    // The only permitted import source is the contract kernel itself; any
    // other runtime import would put behavior or secrets into fixtures.
    expect(source).not.toMatch(/^\s*import\s[^;]*from\s+"(?!\.\/index")/m);
    expect(source).not.toMatch(/\brequire\s*\(/);
    expect(source).not.toMatch(/\bexport\s+(async\s+)?function\b/);
    expect(source).not.toMatch(/\bexport\s+(abstract\s+)?class\b/);

    const exported = Object.entries(fixtures);
    expect(exported.length).toBeGreaterThan(0);
    for (const [name, value] of exported) {
      expect(typeof value, `${name} must be data, not behavior`).not.toBe(
        "function",
      );
    }
  });

  it("satisfies the contract types it is bound to", () => {
    expectTypeOf(READINESS_SUPPORTED_FIXTURE).toExtend<ReadinessDecision>();
    expectTypeOf(READINESS_BLOCKED_FIXTURE).toExtend<ReadinessDecision>();
    expectTypeOf(READINESS_FIXTURES).toExtend<ReadinessDecision[]>();
    expectTypeOf(SESSION_CREATION_REQUEST_FIXTURE).toExtend<SessionCreationRequest>();
    expectTypeOf(SESSION_CREATION_RESPONSE_FIXTURE).toExtend<SessionCreationResponse>();
    expectTypeOf(SESSION_COMMAND_RESPONSE_FIXTURE).toExtend<SessionCommandResponse>();
    expectTypeOf(RECOVERY_RESPONSE_FIXTURE).toExtend<RecoveryResponse>();
    expectTypeOf(SNAPSHOT_RESPONSE_FIXTURE).toExtend<SnapshotResponse>();
    expectTypeOf(RELAY_ENVELOPE_FIXTURES).toExtend<RelayEnvelope[]>();
    expectTypeOf(EVIDENCE_FIXTURES).toExtend<EvidenceRecord[]>();
    expectTypeOf(COMPLETED_REPORT_FIXTURE).toExtend<ReportRecord>();
    expectTypeOf(API_FAILURE_FIXTURES).toExtend<ApiFailure[]>();
  });
});

describe("readiness decision fixtures", () => {
  it("grants capture for the supported decision with the full operating window", () => {
    const decision = READINESS_SUPPORTED_FIXTURE;

    expect(decision.capturePermitted).toBe(true);
    expect(decision.reason).toBe("supported");

    const expectedWindow =
      DEFAULT_DURATION_MINUTES * 60 + SETTLEMENT_GRACE_SECONDS;
    expect(decision.operatingWindowSeconds).toBe(expectedWindow);
    expect(
      secondsBetween(decision.checkedAtServer, decision.validUntilServer),
    ).toBe(expectedWindow);
  });

  it("refuses capture for the blocked decision and grants no operating window", () => {
    const decision = READINESS_BLOCKED_FIXTURE;

    expect(decision.capturePermitted).toBe(false);
    expect(READINESS_REASONS).toContain(decision.reason);
    expect(decision.reason).not.toBe("supported");
    expect(decision.operatingWindowSeconds).toBe(0);
    expect(
      secondsBetween(decision.checkedAtServer, decision.validUntilServer),
    ).toBe(0);
  });

  it("keeps capturePermitted equivalent to the supported reason for every decision", () => {
    expect(READINESS_FIXTURES.length).toBeGreaterThanOrEqual(2);

    for (const decision of READINESS_FIXTURES) {
      expect(READINESS_REASONS).toContain(decision.reason);
      expect(decision.capturePermitted).toBe(decision.reason === "supported");
    }

    const reasons = READINESS_FIXTURES.map((decision) => decision.reason);
    expect(reasons).toContain("supported");
    expect(reasons.some((reason) => reason !== "supported")).toBe(true);
  });
});

describe("session lifecycle fixtures", () => {
  it("admits the canonical session with the requested bounds, sources, and cap", () => {
    const request = SESSION_CREATION_REQUEST_FIXTURE;
    const response = SESSION_CREATION_RESPONSE_FIXTURE;

    expect(["created", "active"]).toContain(response.phase);
    expect(response.sessionId.length).toBeGreaterThan(0);
    expect(response.capability.length).toBeGreaterThan(0);
    expect(response.bounds.durationMinutes).toBe(request.durationMinutes);
    expect(response.spendCapDollars).toBe(request.spendCapDollars);
    expect(response.bounds.spendCapCents).toBe(
      request.spendCapDollars * CENTS_PER_DOLLAR,
    );
    expect(response.bounds.reservationCents).toBe(response.bounds.spendCapCents);

    expect(Object.keys(response.sourceSelections).sort()).toEqual(
      [...SOURCE_KINDS].sort(),
    );
    expect(response.sourceSelections.microphone).toBe(true);
    expect(response.sourceSelections.camera).toBe(request.cameraSelected);
    expect(response.sourceSelections.screen).toBe(request.screenSelected);
  });

  it("issues one successor capability and advances the authorization generation", () => {
    const created = SESSION_CREATION_RESPONSE_FIXTURE;
    const command = SESSION_COMMAND_RESPONSE_FIXTURE;

    expect(command.successorCapability.length).toBeGreaterThan(0);
    expect(command.successorCapability).not.toBe(created.capability);
    expect(command.authorizationGeneration).toBe(
      created.authorizationGeneration + 1,
    );
    expect(command.state.authorizationGeneration).toBe(
      command.authorizationGeneration,
    );
    expect(command.state.phase).toBe(command.phase);
    expect(command.state.bounds).toEqual(created.bounds);
    expect(command.state.spendCapCents).toBe(created.bounds.spendCapCents);
  });

  it("reports warning and cutoff states that agree with the spend and elapsed values", () => {
    const views: Array<{
      name: string;
      view: SessionCommandResponse["state"] | SnapshotResponse;
    }> = [
      { name: "command state", view: SESSION_COMMAND_RESPONSE_FIXTURE.state },
      { name: "snapshot", view: SNAPSHOT_RESPONSE_FIXTURE },
    ];

    for (const { name, view } of views) {
      const spendCents =
        view.trustedAccruedCents + view.attributableInFlightCents;
      const durationSeconds = view.bounds.durationMinutes * 60;
      const warningSpendCents = (view.spendCapCents * WARNING_BASIS_PERCENT) / 100;
      const warningSeconds = (durationSeconds * WARNING_BASIS_PERCENT) / 100;
      const warnable =
        spendCents >= warningSpendCents ||
        view.elapsedSecondsServer >= warningSeconds;
      const atCutoff =
        spendCents >= view.spendCapCents ||
        view.elapsedSecondsServer >= durationSeconds;

      expect(view.warningReason === "none", name).toBe(!warnable);
      expect(view.limitState === "cutoff", name).toBe(atCutoff);
    }
  });

  it("exposes the successor chain head on recovery without returning a raw capability", () => {
    const recovery = RECOVERY_RESPONSE_FIXTURE;

    expect(recovery.phase).toBe(SNAPSHOT_RESPONSE_FIXTURE.phase);
    expect(recovery.capabilityChainHead.length).toBeGreaterThan(0);
    expect(recovery.capabilityChainHead).not.toBe(
      SESSION_CREATION_RESPONSE_FIXTURE.capability,
    );
    expect(recovery.capabilityChainHead).not.toBe(
      SESSION_COMMAND_RESPONSE_FIXTURE.successorCapability,
    );
    expect(recovery.capabilityChainHead).toBe(
      SNAPSHOT_RESPONSE_FIXTURE.capabilityChainHead,
    );
  });

  it("reconciles the snapshot with the last accepted command state", () => {
    const state = SESSION_COMMAND_RESPONSE_FIXTURE.state;
    const snapshot = SNAPSHOT_RESPONSE_FIXTURE;

    expect(snapshot.phase).toBe(state.phase);
    expect(snapshot.bounds).toEqual(state.bounds);
    expect(snapshot.elapsedSecondsServer).toBe(state.elapsedSecondsServer);
    expect(snapshot.trustedAccruedCents).toBe(state.trustedAccruedCents);
    expect(snapshot.attributableInFlightCents).toBe(
      state.attributableInFlightCents,
    );
    expect(snapshot.spendCapCents).toBe(state.spendCapCents);
    expect(snapshot.warningReason).toBe(state.warningReason);
    expect(snapshot.limitState).toBe(state.limitState);
    expect(snapshot.sourceSelections).toEqual(state.sourceSelections);
    expect(snapshot.authorizationGeneration).toBe(state.authorizationGeneration);
    expect(snapshot.settlementState).toBe(state.settlementState);
    expect(CONNECTION_STATES).toContain(snapshot.connectionStateHint);
  });

  it("keeps every session-scoped fixture on the one canonical session", () => {
    const sessionId = SESSION_CREATION_RESPONSE_FIXTURE.sessionId;

    expect(COMPLETED_REPORT_FIXTURE.sessionId).toBe(sessionId);
    for (const evidence of EVIDENCE_FIXTURES) {
      expect(evidence.sessionId).toBe(sessionId);
    }
    const evidenceIds = EVIDENCE_FIXTURES.map((evidence) => evidence.evidenceId);
    expect(new Set(evidenceIds).size).toBe(evidenceIds.length);
  });
});

describe("relay envelope fixtures", () => {
  it("covers both modalities with a selected source and the current generation", () => {
    const snapshot = SNAPSHOT_RESPONSE_FIXTURE;

    expect(RELAY_ENVELOPE_FIXTURES.map((envelope) => envelope.kind)).toEqual([
      "audio",
      "visual",
    ]);
    for (const envelope of RELAY_ENVELOPE_FIXTURES) {
      expect(MODALITIES).toContain(envelope.kind);
      expect(SOURCE_KINDS).toContain(envelope.sourceKind);
      expect(snapshot.sourceSelections[envelope.sourceKind]).toBe(true);
      expect(envelope.authorizationGeneration).toBe(
        snapshot.authorizationGeneration,
      );
      expect(Number.isInteger(envelope.sequence)).toBe(true);
      expect(envelope.sequence).toBeGreaterThan(0);
      expect(envelope.payload.mimeType).toMatch(
        envelope.kind === "audio" ? /^audio\// : /^image\//,
      );
    }

    expect(AUDIO_RELAY_ENVELOPE_FIXTURE.sourceKind).toBe("microphone");
    expect(["camera", "screen"]).toContain(
      VISUAL_RELAY_ENVELOPE_FIXTURE.sourceKind,
    );
  });

  it("carries only short base64 placeholder payloads, never raw media", () => {
    for (const envelope of RELAY_ENVELOPE_FIXTURES) {
      const { data } = envelope.payload;

      expect(data).toMatch(BASE64_PATTERN);
      const bytes = Buffer.from(data, "base64");
      expect(bytes.toString("base64")).toBe(data);
      expect(bytes.length).toBeGreaterThan(0);
      expect(bytes.length).toBeLessThanOrEqual(MAX_PAYLOAD_BYTES);
    }
  });
});

describe("evidence and report fixtures", () => {
  it("covers every evidence kind inside the evidence TTL", () => {
    const kinds = EVIDENCE_FIXTURES.map((evidence) => evidence.kind);
    expect([...new Set(kinds)].sort()).toEqual([...EVIDENCE_KINDS].sort());

    for (const evidence of EVIDENCE_FIXTURES) {
      expect(EVIDENCE_KINDS).toContain(evidence.kind);
      const ttlSeconds = secondsBetween(
        evidence.recordedAtServer,
        evidence.expiresAtServer,
      );
      expect(ttlSeconds).toBeGreaterThan(0);
      expect(ttlSeconds).toBeLessThanOrEqual(EVIDENCE_TTL_HOURS * 3600);
    }
  });

  it("records transmission proof and a selected source on the visual observation", () => {
    const visual = VISUAL_OBSERVATION_EVIDENCE_FIXTURE;

    expect(visual.kind).toBe("transmitted_visual_observation");
    expect(visual.sourceKind).toBe("camera");
    expect(visual.sourceState).toBe("active");
    expect(visual.transmissionProofId.length).toBeGreaterThan(0);
    expect(visual.observation.length).toBeGreaterThan(0);
  });

  it("completes the report across strengths, opportunities, and next actions", () => {
    const report = COMPLETED_REPORT_FIXTURE;
    const sections = [report.strengths, report.opportunities, report.nextActions];

    for (const section of sections) {
      expect(section.length).toBeGreaterThan(0);
    }

    const items = sections.flat();
    expect([...new Set(items.map((item) => item.kind))].sort()).toEqual(
      [...REPORT_ITEM_KINDS].sort(),
    );
    expect(new Set(items.map((item) => item.itemId)).size).toBe(items.length);
    expect(report.limitations.length).toBeGreaterThan(0);
    expect(report.fairnessBoundary.length).toBeGreaterThan(0);
    expect(report.rehearsalOnlyDisclaimer.length).toBeGreaterThan(0);
  });

  it("links every substantive report item to valid same-session evidence", () => {
    const report = COMPLETED_REPORT_FIXTURE;
    const evidenceById = new Map(
      EVIDENCE_FIXTURES.map((evidence) => [evidence.evidenceId, evidence]),
    );
    const cited = new Set<string>();
    const items = [
      ...report.strengths,
      ...report.opportunities,
      ...report.nextActions,
    ];

    for (const item of items) {
      expect(
        item.evidenceIds.length,
        `${item.itemId} must cite at least one evidence id`,
      ).toBeGreaterThan(0);
      for (const evidenceId of item.evidenceIds) {
        const evidence = evidenceById.get(evidenceId);
        expect(evidence, `${item.itemId} cites unknown ${evidenceId}`).toBeDefined();
        expect(evidence?.sessionId).toBe(report.sessionId);
        cited.add(evidenceId);
      }
    }

    expect([...cited].sort()).toEqual(
      EVIDENCE_FIXTURES.map((evidence) => evidence.evidenceId).sort(),
    );
  });

  it("records the evidence before the report and expires within the report TTL", () => {
    const report = COMPLETED_REPORT_FIXTURE;
    const createdAt = Date.parse(report.createdAtServer);

    for (const evidence of EVIDENCE_FIXTURES) {
      expect(Date.parse(evidence.recordedAtServer)).toBeLessThan(createdAt);
    }

    const ttlSeconds = secondsBetween(
      report.createdAtServer,
      report.expiresAtServer,
    );
    expect(ttlSeconds).toBeGreaterThan(0);
    expect(ttlSeconds).toBeLessThanOrEqual(REPORT_TTL_HOURS * 3600);
  });
});

describe("api failure fixtures", () => {
  it("covers the authorization, cap/readiness, and expiry failure classes", () => {
    const classes: Array<{
      name: string;
      fixture: ApiFailure;
      codes: string[];
    }> = [
      {
        name: "authorization",
        fixture: API_FAILURE_AUTHORIZATION_FIXTURE,
        codes: [
          "invalid_capability",
          "evaluation_not_authorized",
          "session_not_found",
        ],
      },
      {
        name: "cap/readiness",
        fixture: API_FAILURE_CAP_READINESS_FIXTURE,
        codes: ["readiness_blocked"],
      },
      {
        name: "expiry",
        fixture: API_FAILURE_EXPIRY_FIXTURE,
        codes: ["session_expired", "report_expired"],
      },
    ];

    expect(API_FAILURE_FIXTURES).toHaveLength(classes.length);
    for (const { name, fixture, codes } of classes) {
      expect(fixture.ok, name).toBe(false);
      expect(ERROR_CODES, name).toContain(fixture.error.code);
      expect(codes, `${name} fixture uses ${fixture.error.code}`).toContain(
        fixture.error.code,
      );
    }

    const distinctCodes = new Set(
      API_FAILURE_FIXTURES.map((failure) => failure.error.code),
    );
    expect(distinctCodes.size).toBe(API_FAILURE_FIXTURES.length);
  });

  it("marks every failure class non-retryable with a canonical next action", () => {
    for (const failure of API_FAILURE_FIXTURES) {
      expect(failure.error.retryable).toBe(false);
      expect(failure.error.nextActions.length).toBeGreaterThan(0);
      for (const action of failure.error.nextActions) {
        expect(NEXT_ACTIONS).toContain(action);
      }
    }
  });

  it("keeps failure messages short placeholders free of fixture content", () => {
    const sensitiveFragments = [
      SESSION_CREATION_RESPONSE_FIXTURE.sessionId,
      SESSION_CREATION_RESPONSE_FIXTURE.capability,
      SESSION_COMMAND_RESPONSE_FIXTURE.successorCapability,
      SESSION_CREATION_REQUEST_FIXTURE.topic,
      STATEMENT_SUMMARY_EVIDENCE_FIXTURE.statementSummary,
      ...COMPLETED_REPORT_FIXTURE.strengths.map((item) => item.text),
      ...COMPLETED_REPORT_FIXTURE.opportunities.map((item) => item.text),
    ];

    for (const failure of API_FAILURE_FIXTURES) {
      const { message } = failure.error;
      expect(message.length).toBeGreaterThan(0);
      expect(message.length).toBeLessThanOrEqual(MAX_PLACEHOLDER_LENGTH);
      for (const fragment of sensitiveFragments) {
        expect(message, `${message} leaks ${fragment}`).not.toContain(fragment);
      }
    }
  });
});

describe("placeholder hygiene", () => {
  it("uses only short, low-entropy placeholder strings", () => {
    const leaves = collectLeaves(fixtures, "").filter(
      (leaf): leaf is Leaf & { value: string } => typeof leaf.value === "string",
    );
    expect(leaves.length).toBeGreaterThan(20);

    for (const { path: at, value } of leaves) {
      expect(value.length, `${at} is too long`).toBeLessThanOrEqual(
        MAX_PLACEHOLDER_LENGTH,
      );
      expect(value, `${at} looks like a credential`).not.toMatch(
        CREDENTIAL_PATTERN,
      );
      expect(value, `${at} looks like a data URI`).not.toMatch(DATA_URI_PATTERN);

      if (at.endsWith(".payload.data")) {
        // The contract documents relay payloads as base64 media bytes, so the
        // placeholder is base64 too — but only a few synthetic bytes of it.
        expect(value.length, `${at} is not a tiny payload`).toBeLessThanOrEqual(
          MAX_PAYLOAD_BASE64_LENGTH,
        );
        expect(
          Buffer.from(value, "base64").length,
          `${at} carries raw media`,
        ).toBeLessThanOrEqual(MAX_PAYLOAD_BYTES);
        continue;
      }

      if (ISO_TIMESTAMP_PATTERN.test(value)) {
        continue;
      }
      expect(value, `${at} is not a lowercase placeholder`).toMatch(
        PLACEHOLDER_PATTERN,
      );
      expect(value, `${at} is not a low-entropy placeholder`).not.toMatch(
        LONG_UNBROKEN_RUN_PATTERN,
      );
    }
  });

  it("uses fixed placeholders for every populated free-text field", () => {
    const leaves = collectLeaves(fixtures, "");
    const freeText = leaves.filter(
      (leaf) =>
        typeof leaf.value === "string" &&
        FREE_TEXT_KEYS.some((key) => leaf.path.includes(`.${key}`)),
    );

    expect(freeText.length).toBeGreaterThanOrEqual(10);
    for (const { path: at, value } of freeText) {
      expect(value, `${at} is not a placeholder`).toMatch(
        PLACEHOLDER_TEXT_PATTERN,
      );
    }

    const topics = freeText.filter((leaf) => leaf.path.endsWith(".topic"));
    expect(topics.length).toBeGreaterThan(0);
    expect(new Set(topics.map((leaf) => leaf.value)).size).toBe(1);
  });
});
