/**
 * MAMBO-4752-15-B — retention domain and session-bound retrieval route matrix.
 *
 * Exercises the exported C14 domain functions (`effectiveExpiry`,
 * `ExpiryTombstoneRegistry`, `OperationalJournal`, `RetentionStore`,
 * `runExpirySweep`, `ensureExpiryScheduler`) and both retrieval route
 * handlers (`GET /api/sessions/{id}/report`,
 * `GET /api/sessions/{id}/evidence/{evidenceId}`) against synthetic fixtures
 * with injected deterministic clock, per-session limiter, and
 * recovery-cookie verifier seams. No network, credentials, provider transport,
 * or browser hardware is touched.
 */

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import type { EvidenceRecord, Report } from "../contracts";
import {
  EVIDENCE_RETENTION_TTL_MS,
  EXPIRY_SWEEP_INTERVAL_MS,
  ExpiryTombstoneRegistry,
  OperationalJournal,
  OPERATIONAL_RETENTION_TTL_MS,
  REPORT_RETENTION_TTL_MS,
  RetentionStore,
  effectiveExpiry,
  effectiveExpiryMs,
  ensureExpiryScheduler,
  expirySchedulerState,
  projectEvidenceRecord,
  projectReport,
  retentionStore,
  runExpirySweep,
} from "./expiry";
import type { OperationalJournalFileSystem } from "./expiry";
import {
  RETRIEVAL_ROUTE_TEST_SEAMS_GLOBAL_KEYS,
  capabilityChain,
  recoveryAuthority,
  sessionRepository,
} from "../session/runtime";
import { GET as reportGet } from "../../app/api/sessions/[id]/report/route";
import { GET as evidenceGet } from "../../app/api/sessions/[id]/evidence/[evidenceId]/route";

const SEAMS_KEY = RETRIEVAL_ROUTE_TEST_SEAMS_GLOBAL_KEYS[0];
const BASE_NOW_MS = Date.UTC(2026, 11, 27, 12, 0, 0, 0);
const HOUR_MS = 60 * 60 * 1000;
const DAY_MS = 24 * HOUR_MS;

const ALLOWED_REPORT_FIELDS = [
  "createdAt",
  "expiresAt",
  "fairnessBoundary",
  "limitations",
  "nextActions",
  "opportunities",
  "rehearsalDisclaimer",
  "reportId",
  "retryCount",
  "schema_version",
  "sessionId",
  "strengths",
].sort();

const ALLOWED_EVIDENCE_FIELDS = [
  "createdAt",
  "evidenceId",
  "expiresAt",
  "kind",
  "redactedSummary",
  "schema_version",
  "sessionId",
  "sourceEventRef",
].sort();

function iso(ms: number): string {
  return new Date(ms).toISOString();
}

type MetricCall = { readonly name: string; readonly class: string };

type SeamLimiterCall = {
  readonly sessionId: string;
  readonly nowMs: number;
};

type VerifierCall = {
  readonly sessionId: string;
  readonly cookieValue: string;
};

type TestSeams = {
  readonly nowMs: () => number;
  store: RetentionStore;
  verifyRecoveryCookie?: (sessionId: string, cookieValue: string) => unknown;
  rateLimiter?: {
    check?: (sessionId: string, request: Request, nowMs: number) => unknown;
  };
};

let currentNowMs = BASE_NOW_MS;
let store: RetentionStore;
let metricCalls: MetricCall[];
let seams: TestSeams;
let sessionCounter = 0;

function setNow(nextMs: number): void {
  currentNowMs = nextMs;
}

function installSeams(): void {
  seams = {
    nowMs: () => currentNowMs,
    store,
  };
  (globalThis as Record<string, unknown>)[SEAMS_KEY] = seams;
}

beforeEach(() => {
  currentNowMs = BASE_NOW_MS;
  metricCalls = [];
  store = new RetentionStore({
    now: () => iso(currentNowMs),
    metrics: {
      increment: (name, labels) => {
        metricCalls.push({ name, class: labels.class });
      },
    },
  });
  installSeams();
});

afterEach(() => {
  delete (globalThis as Record<string, unknown>)[SEAMS_KEY];
});

type SeededSession = {
  readonly sessionId: string;
  readonly capability: string;
  readonly cookieValue: string;
  readonly expiresAt: string;
};

async function seedSession(
  options: { readonly expiresAt?: string } = {},
): Promise<SeededSession> {
  sessionCounter += 1;
  const sessionId = `sess-ret-${sessionCounter}`;
  const created = sessionRepository.createSession({
    sessionId,
    bounds: { durationMinutes: 10, spendCapDollars: 3 },
    ...(options.expiresAt === undefined
      ? {}
      : { expiresAt: options.expiresAt }),
  });
  if (!created.ok) throw new Error(`seed create failed: ${created.error}`);
  const issued = capabilityChain.issueInitial(sessionId, {
    expiresAt: created.session.expiresAt,
  });
  if (!issued.ok) throw new Error(`seed issue failed: ${issued.error}`);
  const cookie = await recoveryAuthority.issueCookie(sessionId);
  if (!cookie.ok) throw new Error(`seed cookie failed: ${cookie.error}`);
  return {
    sessionId,
    capability: issued.capability,
    cookieValue: cookie.value,
    expiresAt: created.session.expiresAt,
  };
}

function makeReport(
  sessionId: string,
  overrides: Partial<Report> = {},
): Report {
  return {
    schema_version: "report.v1",
    reportId: `report-${sessionId}`,
    sessionId,
    createdAt: iso(BASE_NOW_MS),
    expiresAt: iso(BASE_NOW_MS + REPORT_RETENTION_TTL_MS),
    strengths: [
      {
        itemId: "s1",
        kind: "observation",
        text: "Clear opening structure.",
        evidenceIds: ["ev-1"],
      },
    ],
    opportunities: [
      {
        itemId: "o1",
        kind: "coaching_item",
        text: "Pause after key points.",
        evidenceIds: ["ev-1"],
      },
    ],
    nextActions: [
      {
        itemId: "n1",
        kind: "next_action",
        text: "Rehearse the closing.",
        evidenceIds: ["ev-1"],
      },
    ],
    limitations: [
      "Camera/screen not used — limitation, not a negative signal.",
    ],
    fairnessBoundary: "Assessment is limited to observable rehearsal content.",
    rehearsalDisclaimer: "This rehearsal report is for practice only.",
    retryCount: 0,
    ...overrides,
  };
}

function makeEvidence(
  sessionId: string,
  evidenceId: string,
  overrides: Partial<EvidenceRecord> = {},
): EvidenceRecord {
  return {
    schema_version: "evidence.v1",
    evidenceId,
    sessionId,
    kind: "statement_summary",
    sourceEventRef: "stmt-1",
    redactedSummary: "Summarized rehearsal statement.",
    createdAt: iso(BASE_NOW_MS),
    expiresAt: iso(BASE_NOW_MS + EVIDENCE_RETENTION_TTL_MS),
    ...overrides,
  };
}

function cookieHeader(value: string): string {
  return `recovery=${value}`;
}

type CallOptions = {
  readonly cookie?: string | null;
  readonly cookieHeaderValue?: string;
  readonly query?: string;
  readonly evidenceId?: string;
};

async function callReport(
  sessionId: string,
  options: CallOptions = {},
): Promise<Response> {
  const headers = new Headers();
  if (options.cookieHeaderValue !== undefined) {
    headers.set("cookie", options.cookieHeaderValue);
  } else if (options.cookie !== undefined && options.cookie !== null) {
    headers.set("cookie", cookieHeader(options.cookie));
  }
  const url =
    `https://rehearsal.test/api/sessions/${encodeURIComponent(sessionId)}/report` +
    (options.query ?? "");
  const request = new Request(url, { method: "GET", headers });
  return reportGet(request, {
    params: Promise.resolve({ id: sessionId }),
  });
}

async function callEvidence(
  sessionId: string,
  options: CallOptions = {},
): Promise<Response> {
  const headers = new Headers();
  if (options.cookieHeaderValue !== undefined) {
    headers.set("cookie", options.cookieHeaderValue);
  } else if (options.cookie !== undefined && options.cookie !== null) {
    headers.set("cookie", cookieHeader(options.cookie));
  }
  const evidenceId = options.evidenceId ?? "ev-1";
  const url =
    `https://rehearsal.test/api/sessions/${encodeURIComponent(sessionId)}/evidence/${encodeURIComponent(evidenceId)}` +
    (options.query ?? "");
  const request = new Request(url, { method: "GET", headers });
  return evidenceGet(request, {
    params: Promise.resolve({ id: sessionId, evidenceId }),
  });
}

async function readJson(response: Response): Promise<Record<string, unknown>> {
  return (await response.json()) as Record<string, unknown>;
}

async function expectErrorResponse(
  response: Response,
  status: number,
  code: string,
): Promise<void> {
  expect(response.status).toBe(status);
  expect(response.headers.get("cache-control")).toBe("no-store");
  expect(await response.json()).toEqual({ error: { code } });
}

async function expectEvidenceError(
  response: Response,
  status: number,
  reason: string,
): Promise<void> {
  expect(response.status).toBe(status);
  expect(response.headers.get("cache-control")).toBe("no-store");
  expect(await response.json()).toEqual({
    error: { code: "EVIDENCE_INVALID", reason },
  });
}

function createMemoryFileSystem(
  initial: Record<string, string> = {},
): {
  readonly files: Map<string, string>;
  readonly fileSystem: OperationalJournalFileSystem;
} {
  const files = new Map<string, string>(Object.entries(initial));
  const fileSystem: OperationalJournalFileSystem = {
    readFile: (path) => files.get(path) ?? null,
    writeFile: (path, contents) => {
      files.set(path, contents);
    },
  };
  return { files, fileSystem };
}

describe("retention TTL constants and effective expiry", () => {
  it("computes report and evidence expiry at 24 hours and operational expiry at 90 days", () => {
    const createdAt = "2026-12-27T12:00:00.000Z";
    expect(effectiveExpiry(createdAt, "report")).toBe(
      iso(BASE_NOW_MS + 24 * HOUR_MS),
    );
    expect(effectiveExpiry(createdAt, "evidence")).toBe(
      iso(BASE_NOW_MS + 24 * HOUR_MS),
    );
    expect(effectiveExpiry(createdAt, "operational")).toBe(
      iso(BASE_NOW_MS + 90 * DAY_MS),
    );
    expect(REPORT_RETENTION_TTL_MS).toBeLessThanOrEqual(24 * HOUR_MS);
    expect(EVIDENCE_RETENTION_TTL_MS).toBeLessThanOrEqual(24 * HOUR_MS);
    expect(OPERATIONAL_RETENTION_TTL_MS).toBeLessThanOrEqual(90 * DAY_MS);
  });

  it("clamps effective expiry to an earlier external ceiling and ignores a later one", () => {
    const createdAt = "2026-12-27T12:00:00.000Z";
    const earlyCeiling = iso(BASE_NOW_MS + HOUR_MS);
    const lateCeiling = iso(BASE_NOW_MS + 10 * DAY_MS);
    expect(effectiveExpiry(createdAt, "report", earlyCeiling)).toBe(
      earlyCeiling,
    );
    expect(effectiveExpiry(createdAt, "report", lateCeiling)).toBe(
      iso(BASE_NOW_MS + 24 * HOUR_MS),
    );
    expect(
      effectiveExpiryMs(BASE_NOW_MS, "operational", BASE_NOW_MS + DAY_MS),
    ).toBe(BASE_NOW_MS + DAY_MS);
  });

  it("returns null for malformed instants and non-integer milliseconds", () => {
    expect(effectiveExpiry("not-an-instant", "report")).toBeNull();
    expect(effectiveExpiry("2026-12-27T12:00:00.000Z", "report", "bad")).toBeNull();
    expect(effectiveExpiryMs(Number.NaN, "report")).toBeNull();
    expect(effectiveExpiryMs(1.5, "report")).toBeNull();
  });

  it("rejects reports whose expiresAt exceeds 24 hours or that carry payload fields", () => {
    const sessionId = "sess-projection";
    const valid = makeReport(sessionId);
    expect(projectReport(valid)?.report.expiresAt).toBe(valid.expiresAt);

    const overLong = makeReport(sessionId, {
      expiresAt: iso(BASE_NOW_MS + 24 * HOUR_MS + 1),
    });
    expect(projectReport(overLong)).toBeNull();
    expect(store.addReport(overLong)).toBe(false);

    const withPayload = {
      ...makeReport(sessionId),
      raw_media: "frame-bytes",
    };
    expect(projectReport(withPayload)).toBeNull();
    expect(store.addReport(withPayload)).toBe(false);
  });

  it("projects report items to the contract allowlist and rejects evidence payload fields", () => {
    const sessionId = "sess-projection-2";
    const withLinks = {
      ...makeReport(sessionId),
      strengths: [
        {
          itemId: "s1",
          kind: "observation",
          text: "Clear opening structure.",
          evidenceIds: ["ev-1"],
          evidenceLinks: [
            {
              evidenceId: "ev-1",
              target: {
                resource: "session_evidence",
                sessionId,
                evidenceId: "ev-1",
              },
            },
          ],
        },
      ],
    };
    expect(store.addReport(withLinks)).toBe(true);
    const result = store.getReport(sessionId, BASE_NOW_MS);
    expect(result.status).toBe("available");
    if (result.status !== "available") throw new Error("expected available");
    expect(Object.keys(result.report.strengths[0]).sort()).toEqual(
      ["evidenceIds", "itemId", "kind", "text"].sort(),
    );

    const evidence = {
      ...makeEvidence(sessionId, "ev-payload"),
      raw_media: "frame-bytes",
    };
    expect(projectEvidenceRecord(evidence)).toBeNull();
    expect(store.addEvidence(evidence)).toBe(false);

    const overLongEvidence = makeEvidence(sessionId, "ev-long", {
      expiresAt: iso(BASE_NOW_MS + 24 * HOUR_MS + 1),
    });
    expect(store.addEvidence(overLongEvidence)).toBe(false);
  });
});

describe("bounded session-scoped expiry tombstones", () => {
  it("bounds tombstones per session oldest-first and isolates sessions", () => {
    const registry = new ExpiryTombstoneRegistry({
      maxPerSession: 2,
      maxSessions: 2,
    });
    registry.record("sess-a", "evidence", "ev-1", iso(BASE_NOW_MS));
    registry.record("sess-a", "evidence", "ev-2", iso(BASE_NOW_MS));
    registry.record("sess-a", "evidence", "ev-3", iso(BASE_NOW_MS));

    expect(registry.countForSession("sess-a")).toBe(2);
    expect(registry.has("sess-a", "evidence", "ev-1")).toBe(false);
    expect(registry.has("sess-a", "evidence", "ev-2")).toBe(true);
    expect(registry.has("sess-a", "evidence", "ev-3")).toBe(true);

    expect(registry.has("sess-b", "evidence", "ev-2")).toBe(false);
    registry.record("sess-b", "report", "sess-b", iso(BASE_NOW_MS));
    registry.record("sess-c", "report", "sess-c", iso(BASE_NOW_MS));
    expect(registry.has("sess-a", "evidence", "ev-3")).toBe(false);
    expect(registry.countForSession("sess-a")).toBe(0);
    expect(registry.count()).toBe(2);
  });

  it("tombstones expired records during a sweep and keeps cross-session lookups unavailable", () => {
    const bounded = new RetentionStore({
      now: () => iso(currentNowMs),
      maxTombstonesPerSession: 1,
    });
    const sessionId = "sess-tomb";
    const shortExpiry = iso(BASE_NOW_MS + HOUR_MS);
    expect(
      bounded.addEvidence(
        makeEvidence(sessionId, "ev-1", { expiresAt: shortExpiry }),
      ),
    ).toBe(true);
    expect(
      bounded.addEvidence(
        makeEvidence(sessionId, "ev-2", { expiresAt: shortExpiry }),
      ),
    ).toBe(true);
    expect(bounded.tombstoneCount()).toBe(0);

    const swept = bounded.sweep(iso(BASE_NOW_MS + 2 * HOUR_MS));
    expect(swept.expiredEvidence).toBe(2);
    expect(bounded.tombstoneCount()).toBe(1);
    expect(
      bounded.getEvidence(sessionId, "ev-1", BASE_NOW_MS + 2 * HOUR_MS).status,
    ).toBe("unavailable");
    expect(
      bounded.getEvidence(sessionId, "ev-2", BASE_NOW_MS + 2 * HOUR_MS).status,
    ).toBe("expired");
    expect(
      bounded.getEvidence("other-session", "ev-2", BASE_NOW_MS + 2 * HOUR_MS)
        .status,
    ).toBe("unavailable");
  });
});

describe("deterministic expiry sweep and operational journal", () => {
  it("sweeps expired reports/evidence with retention_expiries_total{class} and is idempotent", () => {
    const sessionId = "sess-sweep";
    const shortExpiry = iso(BASE_NOW_MS + HOUR_MS);
    expect(
      store.addReport(makeReport(sessionId, { expiresAt: shortExpiry }), {
        sessionExpiresAt: iso(BASE_NOW_MS + 2 * DAY_MS),
      }),
    ).toBe(true);
    expect(
      store.addEvidence(
        makeEvidence(sessionId, "ev-sweep", { expiresAt: shortExpiry }),
      ),
    ).toBe(true);

    const earlySweep = store.sweep(iso(BASE_NOW_MS + HOUR_MS - 1));
    expect(earlySweep.expiredReports).toBe(0);
    expect(earlySweep.expiredEvidence).toBe(0);
    expect(metricCalls).toEqual([]);
    expect(store.liveCounts()).toEqual({ reports: 1, evidence: 1 });

    const first = store.sweep(iso(BASE_NOW_MS + HOUR_MS));
    expect(first.expiredReports).toBe(1);
    expect(first.expiredEvidence).toBe(1);
    expect(first.expiredOperationalRecords).toBe(0);
    expect(first.journalSweepFailed).toBe(false);
    expect(store.liveCounts()).toEqual({ reports: 0, evidence: 0 });
    expect(metricCalls).toEqual([
      { name: "retention_expiries_total", class: "report" },
      { name: "retention_expiries_total", class: "evidence" },
    ]);

    const second = store.sweep(iso(BASE_NOW_MS + HOUR_MS));
    expect(second.expiredReports).toBe(0);
    expect(second.expiredEvidence).toBe(0);
    expect(metricCalls).toHaveLength(2);

    expect(store.getReport(sessionId, BASE_NOW_MS + HOUR_MS).status).toBe(
      "expired",
    );
    expect(
      store.getEvidence(sessionId, "ev-sweep", BASE_NOW_MS + HOUR_MS).status,
    ).toBe("expired");
  });

  it("appends strict redacted operational records and compacts them after 90 days idempotently", () => {
    const { files, fileSystem } = createMemoryFileSystem();
    let ids = 0;
    const journal = new OperationalJournal({
      path: "/var/lib/mambo/journal.jsonl",
      fileSystem,
      newRecordId: () => `rec-${++ids}`,
    });
    expect(
      journal.append({
        sessionId: "sess-j",
        event: "lifecycle.transition",
        createdAt: iso(BASE_NOW_MS),
      }).ok,
    ).toBe(true);
    expect(
      journal.append({
        sessionId: "sess-j",
        event: "settlement.settled",
        createdAt: iso(BASE_NOW_MS + 80 * DAY_MS),
      }).ok,
    ).toBe(true);
    expect(
      journal.append({
        sessionId: "sess-j",
        event: "lifecycle.transition",
        createdAt: iso(BASE_NOW_MS),
        raw_media: "frame-bytes",
      }).ok,
    ).toBe(false);
    expect(
      journal.append({
        sessionId: "sess-j",
        event: "x",
        createdAt: "not-an-instant",
      }).ok,
    ).toBe(false);

    const records = journal.list();
    expect(records).toHaveLength(2);
    expect(records[0].expiresAt).toBe(iso(BASE_NOW_MS + 90 * DAY_MS));
    expect(records[1].expiresAt).toBe(iso(BASE_NOW_MS + 170 * DAY_MS));
    expect(files.get("/var/lib/mambo/journal.jsonl")).toContain(
      "lifecycle.transition",
    );
    // No raw-media field is ever persisted.
    expect(files.get("/var/lib/mambo/journal.jsonl")).not.toContain("raw_media");

    const compacted = journal.compact(iso(BASE_NOW_MS + 90 * DAY_MS));
    expect(compacted.removed).toBe(1);
    expect(compacted.retained).toBe(1);
    expect(journal.list()).toHaveLength(1);
    expect(journal.compact(iso(BASE_NOW_MS + 90 * DAY_MS)).removed).toBe(0);
  });

  it("sweeps the configured journal, counts operational expiries, and surfaces journal failure", () => {
    const { fileSystem } = createMemoryFileSystem();
    const journal = new OperationalJournal({
      path: "/var/lib/mambo/journal.jsonl",
      fileSystem,
      newRecordId: () => "rec-op",
    });
    journal.append({
      sessionId: "sess-op",
      event: "lifecycle.transition",
      createdAt: iso(BASE_NOW_MS),
    });
    const withJournal = new RetentionStore({
      now: () => iso(currentNowMs),
      journal,
      metrics: {
        increment: (name, labels) => {
          metricCalls.push({ name, class: labels.class });
        },
      },
    });
    const sweep = withJournal.sweep(iso(BASE_NOW_MS + 90 * DAY_MS + 1));
    expect(sweep.expiredOperationalRecords).toBe(1);
    expect(sweep.journalSweepFailed).toBe(false);
    expect(metricCalls).toEqual([
      { name: "retention_expiries_total", class: "operational" },
    ]);
    expect(journal.list()).toEqual([]);

    const failingFs: OperationalJournalFileSystem = {
      readFile: () => "[]",
      writeFile: () => {
        throw new Error("disk full");
      },
    };
    const failingJournal = new OperationalJournal({
      path: "/var/lib/mambo/journal.jsonl",
      fileSystem: failingFs,
    });
    const failingStore = new RetentionStore({
      now: () => iso(currentNowMs),
      journal: failingJournal,
    });
    expect(
      failingStore.sweep(iso(BASE_NOW_MS + 91 * DAY_MS)).journalSweepFailed,
    ).toBe(true);
  });

  it("arms the expiry scheduler idempotently at module load and delegates runExpirySweep", () => {
    expect(EXPIRY_SWEEP_INTERVAL_MS).toBeLessThanOrEqual(60_000);
    expect(expirySchedulerState().armed).toBe(true);
    expect(ensureExpiryScheduler()).toBe(false);
    expect(expirySchedulerState().armed).toBe(true);

    const sessionId = "sess-run-sweep";
    store.addEvidence(
      makeEvidence(sessionId, "ev-run", {
        expiresAt: iso(BASE_NOW_MS + HOUR_MS),
      }),
    );
    const result = runExpirySweep(iso(BASE_NOW_MS + 2 * HOUR_MS), store);
    expect(result.expiredEvidence).toBe(1);
    expect(store.getEvidence(sessionId, "ev-run", BASE_NOW_MS + 2 * HOUR_MS)).toEqual({
      status: "expired",
    });
  });
});

describe("GET /api/sessions/[id]/report — session-bound read-only retrieval", () => {
  it("returns 200 with only the path session's report and Cache-Control: no-store", async () => {
    const session = await seedSession();
    const other = await seedSession();
    expect(
      store.addReport(makeReport(session.sessionId), {
        sessionExpiresAt: session.expiresAt,
      }),
    ).toBe(true);
    expect(
      store.addReport(makeReport(other.sessionId), {
        sessionExpiresAt: other.expiresAt,
      }),
    ).toBe(true);

    const response = await callReport(session.sessionId, {
      cookie: session.cookieValue,
    });
    const body = await readJson(response);

    expect(response.status).toBe(200);
    expect(response.headers.get("cache-control")).toBe("no-store");
    expect(response.headers.get("set-cookie")).toBeNull();
    expect(Object.keys(body).sort()).toEqual(ALLOWED_REPORT_FIELDS);
    expect(body.sessionId).toBe(session.sessionId);
    expect(body.reportId).toBe(`report-${session.sessionId}`);
    expect(body.retryCount).toBe(0);
    expect(body.strengths).toEqual(makeReport(session.sessionId).strengths);
    const serialized = JSON.stringify(body);
    expect(serialized).not.toContain(session.cookieValue);
    expect(serialized).not.toContain(session.capability);
  });

  it("is idempotent across repeated retrieval and never mutates createdAt/expiresAt", async () => {
    const session = await seedSession({ expiresAt: iso(BASE_NOW_MS + 2 * DAY_MS) });
    const report = makeReport(session.sessionId, {
      expiresAt: iso(BASE_NOW_MS + 12 * HOUR_MS),
    });
    expect(
      store.addReport(report, { sessionExpiresAt: session.expiresAt }),
    ).toBe(true);

    const first = await readJson(
      await callReport(session.sessionId, { cookie: session.cookieValue }),
    );
    const second = await readJson(
      await callReport(session.sessionId, { cookie: session.cookieValue }),
    );
    expect(second).toEqual(first);
    expect(second.createdAt).toBe(report.createdAt);
    expect(second.expiresAt).toBe(report.expiresAt);
    expect(store.liveCounts().reports).toBe(1);

    setNow(BASE_NOW_MS + HOUR_MS);
    const later = await readJson(
      await callReport(session.sessionId, { cookie: session.cookieValue }),
    );
    expect(later).toEqual(first);
    expect(later.createdAt).toBe(report.createdAt);
    expect(later.expiresAt).toBe(report.expiresAt);
  });

  it("requires a valid session-bound recovery cookie and refuses query fallback", async () => {
    const session = await seedSession();
    const other = await seedSession();
    store.addReport(makeReport(session.sessionId));

    await expectErrorResponse(
      await callReport(session.sessionId),
      401,
      "RECOVERY_AUTH_INVALID",
    );
    await expectErrorResponse(
      await callReport(session.sessionId, { cookie: "not-a-valid-token" }),
      401,
      "RECOVERY_AUTH_INVALID",
    );
    await expectErrorResponse(
      await callReport(session.sessionId, { cookie: other.cookieValue }),
      401,
      "RECOVERY_AUTH_INVALID",
    );
    await expectErrorResponse(
      await callReport(session.sessionId, {
        cookieHeaderValue: `${cookieHeader(session.cookieValue)}; ${cookieHeader(session.cookieValue)}`,
      }),
      401,
      "RECOVERY_AUTH_INVALID",
    );
    await expectErrorResponse(
      await callReport(session.sessionId, {
        cookie: session.cookieValue,
        query: `?capability=${encodeURIComponent(session.capability)}`,
      }),
      400,
      "MALFORMED_INPUT",
    );
    await expectErrorResponse(
      await callReport(session.sessionId, {
        query: `?capability=${encodeURIComponent(session.capability)}`,
      }),
      400,
      "MALFORMED_INPUT",
    );
  });

  it("maps missing, lost, and expired sessions to their typed session errors", async () => {
    const missingId = "sess-never-created";
    seams.verifyRecoveryCookie = () => true;
    await expectErrorResponse(
      await callReport(missingId, { cookie: "seam-token" }),
      404,
      "SESSION_NOT_FOUND",
    );

    const lost = await seedSession();
    sessionRepository.simulateProcessLoss();
    await expectErrorResponse(
      await callReport(lost.sessionId, { cookie: lost.cookieValue }),
      410,
      "SESSION_LOST",
    );
  });

  it("returns 410 SESSION_EXPIRED for an elapsed session and for a terminal expired phase", async () => {
    const elapsed = await seedSession({ expiresAt: iso(BASE_NOW_MS + HOUR_MS) });
    setNow(BASE_NOW_MS + 2 * HOUR_MS);
    // A valid cookie authority is injected so the elapsed-session branch is
    // reached (the real cookie Max-Age is bounded by the session lifetime).
    seams.verifyRecoveryCookie = () => true;
    await expectErrorResponse(
      await callReport(elapsed.sessionId, { cookie: elapsed.cookieValue }),
      410,
      "SESSION_EXPIRED",
    );
    delete seams.verifyRecoveryCookie;

    setNow(BASE_NOW_MS);
    const expiredPhase = await seedSession();
    const transitioned = sessionRepository.transition(
      expiredPhase.sessionId,
      "expire",
    );
    if (!transitioned.ok) throw new Error("expire transition failed");
    await expectErrorResponse(
      await callReport(expiredPhase.sessionId, {
        cookie: expiredPhase.cookieValue,
      }),
      410,
      "SESSION_EXPIRED",
    );
  });

  it("returns 410 REPORT_EXPIRED post-expiry and never revives the report on retry", async () => {
    const session = await seedSession({ expiresAt: iso(BASE_NOW_MS + 2 * DAY_MS) });
    const report = makeReport(session.sessionId, {
      expiresAt: iso(BASE_NOW_MS + HOUR_MS),
    });
    expect(
      store.addReport(report, { sessionExpiresAt: session.expiresAt }),
    ).toBe(true);

    setNow(BASE_NOW_MS + HOUR_MS);
    await expectErrorResponse(
      await callReport(session.sessionId, { cookie: session.cookieValue }),
      410,
      "REPORT_EXPIRED",
    );
    setNow(BASE_NOW_MS + 3 * HOUR_MS);
    await expectErrorResponse(
      await callReport(session.sessionId, { cookie: session.cookieValue }),
      410,
      "REPORT_EXPIRED",
    );
    expect(store.liveCounts().reports).toBe(1);
    const stored = store.getReport(session.sessionId, BASE_NOW_MS);
    expect(stored.status).toBe("available");
    if (stored.status !== "available") throw new Error("expected available");
    expect(stored.report.expiresAt).toBe(report.expiresAt);
  });

  it("parks the never-available report branch without misleading REPORT_EXPIRED or session codes", async () => {
    const session = await seedSession();
    const response = await callReport(session.sessionId, {
      cookie: session.cookieValue,
    });
    const body = await readJson(response);

    expect(response.status).toBe(404);
    expect(response.headers.get("cache-control")).toBe("no-store");
    expect(body).toEqual({ error: { code: "REPORT_UNAVAILABLE" } });
    const code = (body.error as { code: string }).code;
    expect(code).not.toBe("REPORT_EXPIRED");
    expect(code.startsWith("SESSION_")).toBe(false);
  });

  it("rejects malformed path segments and missing route params with 400 MALFORMED_INPUT", async () => {
    const session = await seedSession();
    for (const badId of ["", "a/b", "..", ".", "bad id", "x".repeat(129)]) {
      const request = new Request(
        "https://rehearsal.test/api/sessions/bad/report",
        { method: "GET", headers: { cookie: cookieHeader(session.cookieValue) } },
      );
      const response = await reportGet(request, {
        params: Promise.resolve({ id: badId }),
      });
      await expectErrorResponse(response, 400, "MALFORMED_INPUT");
    }
    const missingParams = await reportGet(
      new Request("https://rehearsal.test/api/sessions/x/report"),
      {},
    );
    await expectErrorResponse(missingParams, 400, "MALFORMED_INPUT");

    const rejecting = await reportGet(
      new Request("https://rehearsal.test/api/sessions/x/report"),
      { params: Promise.reject(new Error("bad params")) },
    );
    await expectErrorResponse(rejecting, 400, "MALFORMED_INPUT");
  });
});

describe("GET /api/sessions/[id]/evidence/[evidenceId] — session-scoped redacted retrieval", () => {
  it("returns 200 with only redacted evidence and validity facts for the path session", async () => {
    const session = await seedSession();
    const record = makeEvidence(session.sessionId, "ev-1");
    expect(store.addEvidence(record)).toBe(true);

    const response = await callEvidence(session.sessionId, {
      cookie: session.cookieValue,
      evidenceId: "ev-1",
    });
    const body = await readJson(response);
    const evidence = body.evidence as Record<string, unknown>;
    const validity = body.validity as Record<string, unknown>;

    expect(response.status).toBe(200);
    expect(response.headers.get("cache-control")).toBe("no-store");
    expect(Object.keys(body).sort()).toEqual(
      ["evidence", "schema_version", "validity"].sort(),
    );
    expect(body.schema_version).toBe("evidence.v1");
    expect(Object.keys(evidence).sort()).toEqual(ALLOWED_EVIDENCE_FIELDS);
    expect(evidence.evidenceId).toBe("ev-1");
    expect(evidence.sessionId).toBe(session.sessionId);
    expect(evidence.redactedSummary).toBe(record.redactedSummary);
    expect(validity).toEqual({
      valid: true,
      evaluatedAt: iso(BASE_NOW_MS),
      expiresAt: record.expiresAt,
    });
    const serialized = JSON.stringify(body);
    expect(serialized).not.toContain(session.cookieValue);
    expect(serialized).not.toContain(session.capability);
    expect(serialized).not.toContain("raw_media");
  });

  it("is repeatable without mutating the stored record's createdAt/expiresAt", async () => {
    const session = await seedSession({
      expiresAt: iso(BASE_NOW_MS + 2 * DAY_MS),
    });
    const record = makeEvidence(session.sessionId, "ev-repeat", {
      expiresAt: iso(BASE_NOW_MS + 12 * HOUR_MS),
    });
    expect(store.addEvidence(record)).toBe(true);

    const first = await readJson(
      await callEvidence(session.sessionId, {
        cookie: session.cookieValue,
        evidenceId: "ev-repeat",
      }),
    );
    const second = await readJson(
      await callEvidence(session.sessionId, {
        cookie: session.cookieValue,
        evidenceId: "ev-repeat",
      }),
    );
    expect(second).toEqual(first);
    setNow(BASE_NOW_MS + HOUR_MS);
    const later = await readJson(
      await callEvidence(session.sessionId, {
        cookie: session.cookieValue,
        evidenceId: "ev-repeat",
      }),
    );
    const laterEvidence = later.evidence as Record<string, unknown>;
    expect(laterEvidence.createdAt).toBe(record.createdAt);
    expect(laterEvidence.expiresAt).toBe(record.expiresAt);
  });

  it("makes cross-session and unknown evidence indistinguishable as 404 unavailable", async () => {
    const owner = await seedSession();
    const other = await seedSession();
    expect(
      store.addEvidence(makeEvidence(owner.sessionId, "ev-owned")),
    ).toBe(true);
    expect(
      store.addEvidence(
        makeEvidence(other.sessionId, "ev-owned", {
          redactedSummary: "Other session summary.",
        }),
      ),
    ).toBe(true);

    const crossUnknown = await callEvidence(other.sessionId, {
      cookie: other.cookieValue,
      evidenceId: "ev-from-owner-only",
    });
    const unknown = await callEvidence(other.sessionId, {
      cookie: other.cookieValue,
      evidenceId: "ev-does-not-exist",
    });
    await expectEvidenceError(crossUnknown, 404, "unavailable");
    await expectEvidenceError(unknown, 404, "unavailable");

    // Path-session scoping: each session reads its own record, never the other's.
    const ownResult = await callEvidence(owner.sessionId, {
      cookie: owner.cookieValue,
      evidenceId: "ev-owned",
    });
    const otherResult = await callEvidence(other.sessionId, {
      cookie: other.cookieValue,
      evidenceId: "ev-owned",
    });
    expect(
      ((await readJson(ownResult)).evidence as Record<string, unknown>)
        .redactedSummary,
    ).toBe("Summarized rehearsal statement.");
    expect(
      ((await readJson(otherResult)).evidence as Record<string, unknown>)
        .redactedSummary,
    ).toBe("Other session summary.");

    const ownerOnly = await seedSession();
    store.addEvidence(makeEvidence(ownerOnly.sessionId, "ev-only-owner"));
    const crossSession = await callEvidence(other.sessionId, {
      cookie: other.cookieValue,
      evidenceId: "ev-only-owner",
    });
    await expectEvidenceError(crossSession, 404, "unavailable");
  });

  it("requires the session-bound recovery cookie", async () => {
    const session = await seedSession();
    const other = await seedSession();
    store.addEvidence(makeEvidence(session.sessionId, "ev-1"));

    await expectErrorResponse(
      await callEvidence(session.sessionId, { evidenceId: "ev-1" }),
      401,
      "RECOVERY_AUTH_INVALID",
    );
    await expectErrorResponse(
      await callEvidence(session.sessionId, {
        cookie: other.cookieValue,
        evidenceId: "ev-1",
      }),
      401,
      "RECOVERY_AUTH_INVALID",
    );
  });

  it("returns 410 EVIDENCE_INVALID {reason: expired} after evidence expiry and never revives", async () => {
    const session = await seedSession({
      expiresAt: iso(BASE_NOW_MS + 2 * DAY_MS),
    });
    const record = makeEvidence(session.sessionId, "ev-expiring", {
      expiresAt: iso(BASE_NOW_MS + HOUR_MS),
    });
    expect(store.addEvidence(record)).toBe(true);

    setNow(BASE_NOW_MS + HOUR_MS);
    await expectEvidenceError(
      await callEvidence(session.sessionId, {
        cookie: session.cookieValue,
        evidenceId: "ev-expiring",
      }),
      410,
      "expired",
    );
    setNow(BASE_NOW_MS + 4 * HOUR_MS);
    await expectEvidenceError(
      await callEvidence(session.sessionId, {
        cookie: session.cookieValue,
        evidenceId: "ev-expiring",
      }),
      410,
      "expired",
    );
  });

  it("maps missing, lost, and expired sessions for evidence retrieval", async () => {
    seams.verifyRecoveryCookie = () => true;
    await expectErrorResponse(
      await callEvidence("sess-ev-missing", { cookie: "seam-token" }),
      404,
      "SESSION_NOT_FOUND",
    );

    const lost = await seedSession();
    sessionRepository.simulateProcessLoss();
    await expectErrorResponse(
      await callEvidence(lost.sessionId, { cookie: lost.cookieValue }),
      410,
      "SESSION_LOST",
    );

    const elapsed = await seedSession({ expiresAt: iso(BASE_NOW_MS + HOUR_MS) });
    setNow(BASE_NOW_MS + 2 * HOUR_MS);
    seams.verifyRecoveryCookie = () => true;
    await expectErrorResponse(
      await callEvidence(elapsed.sessionId, {
        cookie: elapsed.cookieValue,
        evidenceId: "ev-1",
      }),
      410,
      "SESSION_EXPIRED",
    );
  });

  it("rejects malformed evidence and session path segments with 400 MALFORMED_INPUT", async () => {
    const session = await seedSession();
    for (const badEvidenceId of ["", "a/b", "..", ".", "bad id", "y".repeat(129)]) {
      const request = new Request(
        "https://rehearsal.test/api/sessions/ok/evidence/bad",
        { method: "GET", headers: { cookie: cookieHeader(session.cookieValue) } },
      );
      const response = await evidenceGet(request, {
        params: Promise.resolve({
          id: session.sessionId,
          evidenceId: badEvidenceId,
        }),
      });
      await expectErrorResponse(response, 400, "MALFORMED_INPUT");
    }
    const badSession = await evidenceGet(
      new Request("https://rehearsal.test/api/sessions/bad/evidence/ev-1"),
      { params: Promise.resolve({ id: "..", evidenceId: "ev-1" }) },
    );
    await expectErrorResponse(badSession, 400, "MALFORMED_INPUT");
    const query = await callEvidence(session.sessionId, {
      cookie: session.cookieValue,
      evidenceId: "ev-1",
      query: "?capability=abc",
    });
    await expectErrorResponse(query, 400, "MALFORMED_INPUT");
  });
});

describe("retrieval rate limit — 30/min/session with 429 RATE_LIMITED", () => {
  it("allows 30 retrieval requests per session per minute and rejects the excess", async () => {
    const session = await seedSession({
      expiresAt: iso(BASE_NOW_MS + 2 * DAY_MS),
    });
    const other = await seedSession({
      expiresAt: iso(BASE_NOW_MS + 2 * DAY_MS),
    });
    store.addReport(makeReport(session.sessionId));
    store.addReport(makeReport(other.sessionId));
    store.addEvidence(makeEvidence(session.sessionId, "ev-1"));

    for (let index = 0; index < 30; index += 1) {
      const response =
        index % 2 === 0
          ? await callReport(session.sessionId, { cookie: session.cookieValue })
          : await callEvidence(session.sessionId, {
              cookie: session.cookieValue,
              evidenceId: "ev-1",
            });
      expect(response.status).toBe(200);
    }

    await expectErrorResponse(
      await callReport(session.sessionId, { cookie: session.cookieValue }),
      429,
      "RATE_LIMITED",
    );
    await expectErrorResponse(
      await callEvidence(session.sessionId, {
        cookie: session.cookieValue,
        evidenceId: "ev-1",
      }),
      429,
      "RATE_LIMITED",
    );

    // A different session has its own budget.
    const otherResponse = await callReport(other.sessionId, {
      cookie: other.cookieValue,
    });
    expect(otherResponse.status).toBe(200);

    // The next fixed one-minute window admits the session again.
    setNow(BASE_NOW_MS + 60_000);
    const nextWindow = await callReport(session.sessionId, {
      cookie: session.cookieValue,
    });
    expect(nextWindow.status).toBe(200);
  });

  it("uses the injected limiter seam and denies before touching the cookie", async () => {
    const session = await seedSession();
    store.addReport(makeReport(session.sessionId));
    const limiterCalls: SeamLimiterCall[] = [];
    seams.rateLimiter = {
      check: (sessionId, _request, nowMs) => {
        limiterCalls.push({ sessionId, nowMs });
        return limiterCalls.length <= 1;
      },
    };

    const first = await callReport(session.sessionId, {
      cookie: session.cookieValue,
    });
    expect(first.status).toBe(200);
    const second = await callReport(session.sessionId, {
      cookie: session.cookieValue,
    });
    await expectErrorResponse(second, 429, "RATE_LIMITED");
    expect(limiterCalls).toEqual([
      { sessionId: session.sessionId, nowMs: BASE_NOW_MS },
      { sessionId: session.sessionId, nowMs: BASE_NOW_MS },
    ]);

    seams.rateLimiter = { check: () => false };
    await expectErrorResponse(
      await callReport(session.sessionId),
      429,
      "RATE_LIMITED",
    );
  });
});

describe("post-sweep non-revival and journal isolation", () => {
  it("returns typed expired errors after a sweep and cannot be revived by retrieval or retry", async () => {
    const session = await seedSession({
      expiresAt: iso(BASE_NOW_MS + 2 * DAY_MS),
    });
    const expiry = iso(BASE_NOW_MS + HOUR_MS);
    expect(
      store.addReport(
        makeReport(session.sessionId, { expiresAt: expiry }),
        { sessionExpiresAt: session.expiresAt },
      ),
    ).toBe(true);
    expect(
      store.addEvidence(
        makeEvidence(session.sessionId, "ev-1", { expiresAt: expiry }),
      ),
    ).toBe(true);

    setNow(BASE_NOW_MS + 2 * HOUR_MS);
    const firstSweep = store.sweep(iso(BASE_NOW_MS + 2 * HOUR_MS));
    expect(firstSweep.expiredReports).toBe(1);
    expect(firstSweep.expiredEvidence).toBe(1);
    expect(store.liveCounts()).toEqual({ reports: 0, evidence: 0 });
    expect(store.tombstoneCount()).toBe(2);
    expect(store.sweep(iso(BASE_NOW_MS + 2 * HOUR_MS))).toMatchObject({
      expiredReports: 0,
      expiredEvidence: 0,
    });

    await expectErrorResponse(
      await callReport(session.sessionId, { cookie: session.cookieValue }),
      410,
      "REPORT_EXPIRED",
    );
    await expectEvidenceError(
      await callEvidence(session.sessionId, {
        cookie: session.cookieValue,
        evidenceId: "ev-1",
      }),
      410,
      "expired",
    );

    setNow(BASE_NOW_MS + 3 * HOUR_MS);
    store.sweep();
    await expectErrorResponse(
      await callReport(session.sessionId, { cookie: session.cookieValue }),
      410,
      "REPORT_EXPIRED",
    );
    await expectEvidenceError(
      await callEvidence(session.sessionId, {
        cookie: session.cookieValue,
        evidenceId: "ev-1",
      }),
      410,
      "expired",
    );
    expect(store.liveCounts()).toEqual({ reports: 0, evidence: 0 });
  });

  it("never replays the operational journal into session, capability, or recovery authority", async () => {
    const { fileSystem } = createMemoryFileSystem();
    const journal = new OperationalJournal({
      path: "/var/lib/mambo/journal.jsonl",
      fileSystem,
      newRecordId: () => "rec-ghost",
    });
    const ghostSessionId = "sess-ghost-from-journal";
    expect(
      journal.append({
        sessionId: ghostSessionId,
        event: "lifecycle.transition",
        createdAt: iso(BASE_NOW_MS),
      }).ok,
    ).toBe(true);
    const journaled = new RetentionStore({
      now: () => iso(currentNowMs),
      journal,
    });
    // Point the route at a store that owns the journal, then sweep it.
    seams.store = journaled;

    seams.verifyRecoveryCookie = () => true;
    const before = sessionRepository.getSession(ghostSessionId);
    expect(before.ok).toBe(false);

    await expectErrorResponse(
      await callReport(ghostSessionId, { cookie: "seam-token" }),
      404,
      "SESSION_NOT_FOUND",
    );
    await expectErrorResponse(
      await callEvidence(ghostSessionId, {
        cookie: "seam-token",
        evidenceId: "ev-1",
      }),
      404,
      "SESSION_NOT_FOUND",
    );

    setNow(BASE_NOW_MS + 91 * DAY_MS);
    const sweep = journaled.sweep();
    expect(sweep.expiredOperationalRecords).toBe(1);
    expect(journal.list()).toEqual([]);

    await expectErrorResponse(
      await callReport(ghostSessionId, { cookie: "seam-token" }),
      404,
      "SESSION_NOT_FOUND",
    );
    expect(sessionRepository.getSession(ghostSessionId).ok).toBe(false);
    const head = await capabilityChain.readHeadForRecovery(ghostSessionId);
    expect(head.ok).toBe(false);
    expect(recoveryAuthority.verifyRecoveryCookie(ghostSessionId, "x")).toBe(
      false,
    );
  });

  it("does not surface journal or report data for a live session without a report", async () => {
    const session = await seedSession();
    const { fileSystem } = createMemoryFileSystem();
    const journal = new OperationalJournal({
      path: "/var/lib/mambo/journal.jsonl",
      fileSystem,
    });
    journal.append({
      sessionId: session.sessionId,
      event: "evaluation.succeeded",
      createdAt: iso(BASE_NOW_MS),
    });
    const journaled = new RetentionStore({
      now: () => iso(currentNowMs),
      journal,
    });
    seams.store = journaled;

    await expectErrorResponse(
      await callReport(session.sessionId, { cookie: session.cookieValue }),
      404,
      "REPORT_UNAVAILABLE",
    );
  });
});

describe("retrieval route injection seams", () => {
  it("uses the injected clock, verifier, and store seams deterministically", async () => {
    const calls: VerifierCall[] = [];
    const sessionId = "sess-seam-verifier";
    seams.verifyRecoveryCookie = (checkedSessionId, cookieValue) => {
      calls.push({ sessionId: checkedSessionId, cookieValue });
      return checkedSessionId === sessionId && cookieValue === "seam-cookie";
    };
    setNow(BASE_NOW_MS + 5 * HOUR_MS);

    // Session created through the shared clock seam, without a real cookie.
    const created = sessionRepository.createSession({
      sessionId,
      bounds: { durationMinutes: 5, spendCapDollars: 1 },
      expiresAt: iso(BASE_NOW_MS + DAY_MS),
    });
    if (!created.ok) throw new Error("seam session create failed");
    store.addReport(
      makeReport(sessionId, {
        createdAt: iso(BASE_NOW_MS + 5 * HOUR_MS),
        expiresAt: iso(BASE_NOW_MS + 5 * HOUR_MS + HOUR_MS),
      }),
    );

    const response = await callReport(sessionId, { cookie: "seam-cookie" });
    expect(response.status).toBe(200);
    expect(calls).toEqual([
      { sessionId, cookieValue: "seam-cookie" },
    ]);

    const denied = await callReport(sessionId, { cookie: "wrong-cookie" });
    await expectErrorResponse(denied, 401, "RECOVERY_AUTH_INVALID");
    expect(calls).toHaveLength(2);
  });

  it("ignores the injected verifier when production env is set", async () => {
    const session = await seedSession({
      expiresAt: iso(BASE_NOW_MS + 2 * DAY_MS),
    });
    const report = makeReport(session.sessionId);
    store.addReport(report, { sessionExpiresAt: session.expiresAt });
    // Production disables every route seam, so the default store singleton
    // must own the report for the production-mode request.
    retentionStore.addReport(report, {
      sessionExpiresAt: session.expiresAt,
    });
    seams.verifyRecoveryCookie = () => false;

    // Outside production the seam denies the otherwise valid cookie.
    await expectErrorResponse(
      await callReport(session.sessionId, { cookie: session.cookieValue }),
      401,
      "RECOVERY_AUTH_INVALID",
    );

    try {
      vi.stubEnv("NODE_ENV", "production");
      vi.useFakeTimers();
      vi.setSystemTime(BASE_NOW_MS);
      const response = await callReport(session.sessionId, {
        cookie: session.cookieValue,
      });
      expect(response.status).toBe(200);
    } finally {
      vi.useRealTimers();
      vi.unstubAllEnvs();
    }
  });
});
