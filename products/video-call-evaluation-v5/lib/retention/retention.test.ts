import { describe, expect, it, vi } from "vitest";

import {
  EVIDENCE_TTL_HOURS,
  OPERATIONAL_RECORD_KINDS,
  OPERATIONAL_RECORD_TTL_DAYS,
  REPORT_TTL_HOURS,
} from "../contracts";
import type {
  Clock,
  EvidenceRecord,
  OperationalRecord,
  ReportRecord,
} from "../contracts";
import {
  COMPLETED_REPORT_FIXTURE,
  SESSION_CREATION_RESPONSE_FIXTURE,
  STATEMENT_SUMMARY_EVIDENCE_FIXTURE,
} from "../contracts/fixtures";
import {
  DefaultRetentionScheduler,
  RetentionError,
  createEvidenceRetentionStore,
  createOperationalRecordRetentionStore,
  createReportRetentionStore,
  createRetentionScheduler,
  isEvidenceExpired,
  isOperationalRecordExpired,
  isReportExpired,
  isRetentionError,
} from "./index";
import type { RetentionRecordStore } from "./index";

const HOUR_MS = 60 * 60 * 1000;
const DAY_MS = 24 * HOUR_MS;

const EVIDENCE_RECORDED_AT = STATEMENT_SUMMARY_EVIDENCE_FIXTURE.recordedAtServer;
const EVIDENCE_DEADLINE_MS =
  Date.parse(EVIDENCE_RECORDED_AT) + EVIDENCE_TTL_HOURS * HOUR_MS;
const REPORT_CREATED_AT = COMPLETED_REPORT_FIXTURE.createdAtServer;
const REPORT_DEADLINE_MS =
  Date.parse(REPORT_CREATED_AT) + REPORT_TTL_HOURS * HOUR_MS;
const OPERATIONAL_CREATED_AT = "2026-01-01T00:00:00.000Z";
const OPERATIONAL_DEADLINE_MS =
  Date.parse(OPERATIONAL_CREATED_AT) + OPERATIONAL_RECORD_TTL_DAYS * DAY_MS;

function clockAt(iso: string): Clock {
  return { nowServer: () => new Date(iso) };
}

function makeEvidence(
  overrides: Partial<EvidenceRecord> = {},
): EvidenceRecord {
  return {
    ...STATEMENT_SUMMARY_EVIDENCE_FIXTURE,
    evidenceId: "evidence-retention-1",
    ...overrides,
  } as EvidenceRecord;
}

function makeReport(overrides: Partial<ReportRecord> = {}): ReportRecord {
  return {
    ...COMPLETED_REPORT_FIXTURE,
    reportId: "report-retention-1",
    ...overrides,
  };
}

function makeOperational(
  overrides: Partial<OperationalRecord> = {},
): OperationalRecord {
  return {
    recordId: "operational-retention-1",
    kind: "usage",
    sessionId: SESSION_CREATION_RESPONSE_FIXTURE.sessionId,
    recordedAtServer: OPERATIONAL_CREATED_AT,
    expiresAtServer: new Date(OPERATIONAL_DEADLINE_MS).toISOString(),
    ...overrides,
  };
}

interface HarnessInput {
  evidence?: EvidenceRecord[];
  reports?: ReportRecord[];
  operational?: OperationalRecord[];
}

function createHarness(input: HarnessInput = {}) {
  const evidenceStore = createEvidenceRetentionStore();
  for (const record of input.evidence ?? []) {
    evidenceStore.add(record);
  }
  const reportStore = createReportRetentionStore();
  for (const record of input.reports ?? []) {
    reportStore.add(record);
  }
  const operationalRecordStore = createOperationalRecordRetentionStore();
  for (const record of input.operational ?? []) {
    operationalRecordStore.add(record);
  }
  return {
    scheduler: createRetentionScheduler({
      evidenceStore,
      reportStore,
      operationalRecordStore,
    }),
    evidenceStore,
    reportStore,
    operationalRecordStore,
  };
}

function recordingStore<TRecord>(
  records: readonly TRecord[],
  idOf: (record: TRecord) => string,
  removalCalls: string[][],
): RetentionRecordStore<TRecord> {
  const stored = new Map<string, TRecord>();
  for (const record of records) {
    stored.set(idOf(record), record);
  }
  return {
    list: () => [...stored.values()],
    remove: (recordIds) => {
      removalCalls.push([...recordIds]);
      let removed = 0;
      for (const recordId of recordIds) {
        if (stored.delete(recordId)) {
          removed += 1;
        }
      }
      return removed;
    },
  };
}

describe("retention boundaries", () => {
  it("expires evidence exactly at recordedAtServer + 24h and keeps it before", async () => {
    const record = makeEvidence();
    const harness = createHarness({ evidence: [record] });
    const justBefore = await harness.scheduler.sweep(
      new Date(EVIDENCE_DEADLINE_MS - 1),
    );
    expect(justBefore).toEqual({
      expiredEvidence: 0,
      expiredReports: 0,
      expiredOperationalRecords: 0,
    });
    expect(harness.evidenceStore.list()).toEqual([record]);

    const boundary = await harness.scheduler.sweep(
      new Date(EVIDENCE_DEADLINE_MS),
    );
    expect(boundary).toEqual({
      expiredEvidence: 1,
      expiredReports: 0,
      expiredOperationalRecords: 0,
    });
    expect(harness.evidenceStore.list()).toEqual([]);
  });

  it("expires reports exactly at createdAtServer + 24h and keeps them before", async () => {
    const record = makeReport();
    const harness = createHarness({ reports: [record] });
    const justBefore = await harness.scheduler.sweep(
      new Date(REPORT_DEADLINE_MS - 1),
    );
    expect(justBefore).toEqual({
      expiredEvidence: 0,
      expiredReports: 0,
      expiredOperationalRecords: 0,
    });
    expect(harness.reportStore.list()).toEqual([record]);

    const boundary = await harness.scheduler.sweep(
      new Date(REPORT_DEADLINE_MS),
    );
    expect(boundary).toEqual({
      expiredEvidence: 0,
      expiredReports: 1,
      expiredOperationalRecords: 0,
    });
    expect(harness.reportStore.list()).toEqual([]);
  });

  it("expires every operational record kind exactly at recordedAtServer + 90d", async () => {
    const records = OPERATIONAL_RECORD_KINDS.map((kind) =>
      makeOperational({
        recordId: `operational-retention-${kind}`,
        kind,
      }),
    );
    const harness = createHarness({ operational: records });
    const justBefore = await harness.scheduler.sweep(
      new Date(OPERATIONAL_DEADLINE_MS - 1),
    );
    expect(justBefore).toEqual({
      expiredEvidence: 0,
      expiredReports: 0,
      expiredOperationalRecords: 0,
    });
    expect(harness.operationalRecordStore.list()).toHaveLength(records.length);

    const boundary = await harness.scheduler.sweep(
      new Date(OPERATIONAL_DEADLINE_MS),
    );
    expect(boundary).toEqual({
      expiredEvidence: 0,
      expiredReports: 0,
      expiredOperationalRecords: records.length,
    });
    expect(harness.operationalRecordStore.list()).toEqual([]);
  });

  it("never retains a record beyond its class ceiling when expiresAtServer is later", async () => {
    const evidenceHarness = createHarness({
      evidence: [
        makeEvidence({
          expiresAtServer: new Date(
            EVIDENCE_DEADLINE_MS + 48 * HOUR_MS,
          ).toISOString(),
        }),
      ],
    });
    expect(
      (
        await evidenceHarness.scheduler.sweep(
          new Date(EVIDENCE_DEADLINE_MS - 1),
        )
      ).expiredEvidence,
    ).toBe(0);
    expect(
      (
        await evidenceHarness.scheduler.sweep(
          new Date(EVIDENCE_DEADLINE_MS),
        )
      ).expiredEvidence,
    ).toBe(1);

    const reportHarness = createHarness({
      reports: [
        makeReport({
          expiresAtServer: new Date(
            REPORT_DEADLINE_MS + 48 * HOUR_MS,
          ).toISOString(),
        }),
      ],
    });
    expect(
      (
        await reportHarness.scheduler.sweep(new Date(REPORT_DEADLINE_MS - 1))
      ).expiredReports,
    ).toBe(0);
    expect(
      (await reportHarness.scheduler.sweep(new Date(REPORT_DEADLINE_MS)))
        .expiredReports,
    ).toBe(1);

    const operationalHarness = createHarness({
      operational: [
        makeOperational({
          expiresAtServer: new Date(
            OPERATIONAL_DEADLINE_MS + 30 * DAY_MS,
          ).toISOString(),
        }),
      ],
    });
    expect(
      (
        await operationalHarness.scheduler.sweep(
          new Date(OPERATIONAL_DEADLINE_MS - 1),
        )
      ).expiredOperationalRecords,
    ).toBe(0);
    expect(
      (
        await operationalHarness.scheduler.sweep(
          new Date(OPERATIONAL_DEADLINE_MS),
        )
      ).expiredOperationalRecords,
    ).toBe(1);
  });

  it("honors an earlier expiresAtServer before the class ceiling", async () => {
    const earlierExpiry = "2026-01-01T01:00:20.000Z";
    const harness = createHarness({
      evidence: [makeEvidence({ expiresAtServer: earlierExpiry })],
    });
    expect(
      (
        await harness.scheduler.sweep(
          new Date(Date.parse(earlierExpiry) - 1),
        )
      ).expiredEvidence,
    ).toBe(0);
    expect(
      (await harness.scheduler.sweep(new Date(earlierExpiry))).expiredEvidence,
    ).toBe(1);
  });

  it("does not expire a record whose creation time is after serverNow", async () => {
    const harness = createHarness({
      evidence: [
        makeEvidence({
          recordedAtServer: "2026-01-02T00:00:00.000Z",
          expiresAtServer: "2026-01-03T00:00:00.000Z",
        }),
      ],
    });
    const result = await harness.scheduler.sweep(
      new Date("2026-01-01T00:00:00.000Z"),
    );
    expect(result.expiredEvidence).toBe(0);
    expect(harness.evidenceStore.list()).toHaveLength(1);
  });

  it("expires all three record classes in a single sweep with accurate counts", async () => {
    const harness = createHarness({
      evidence: [makeEvidence()],
      reports: [makeReport()],
      operational: [makeOperational()],
    });
    const result = await harness.scheduler.sweep(
      new Date(OPERATIONAL_DEADLINE_MS),
    );
    expect(result).toEqual({
      expiredEvidence: 1,
      expiredReports: 1,
      expiredOperationalRecords: 1,
    });
    expect(harness.evidenceStore.list()).toEqual([]);
    expect(harness.reportStore.list()).toEqual([]);
    expect(harness.operationalRecordStore.list()).toEqual([]);
  });
});

describe("sweep determinism and idempotency", () => {
  it("depends only on records and serverNow, never on the ambient clock", async () => {
    vi.useFakeTimers();
    try {
      vi.setSystemTime(new Date("1999-01-01T00:00:00.000Z"));
      const harness = createHarness({
        evidence: [makeEvidence()],
        reports: [makeReport()],
        operational: [makeOperational()],
      });
      const result = await harness.scheduler.sweep(
        new Date(OPERATIONAL_DEADLINE_MS),
      );
      expect(result).toEqual({
        expiredEvidence: 1,
        expiredReports: 1,
        expiredOperationalRecords: 1,
      });
    } finally {
      vi.useRealTimers();
    }
  });

  it("selects the same records regardless of store iteration order", async () => {
    const evidenceA = makeEvidence({ evidenceId: "evidence-retention-b" });
    const evidenceB = makeEvidence({ evidenceId: "evidence-retention-a" });
    const callsA: string[][] = [];
    const callsB: string[][] = [];
    const schedulerA = createRetentionScheduler({
      evidenceStore: recordingStore(
        [evidenceA, evidenceB],
        (record) => record.evidenceId,
        callsA,
      ),
      reportStore: createReportRetentionStore(),
      operationalRecordStore: createOperationalRecordRetentionStore(),
    });
    const schedulerB = createRetentionScheduler({
      evidenceStore: recordingStore(
        [evidenceB, evidenceA],
        (record) => record.evidenceId,
        callsB,
      ),
      reportStore: createReportRetentionStore(),
      operationalRecordStore: createOperationalRecordRetentionStore(),
    });
    const serverNow = clockAt(new Date(EVIDENCE_DEADLINE_MS).toISOString()).nowServer();

    const resultA = await schedulerA.sweep(serverNow);
    const resultB = await schedulerB.sweep(serverNow);

    expect(resultA).toEqual(resultB);
    expect(callsA).toEqual([
      ["evidence-retention-a", "evidence-retention-b"],
    ]);
    expect(callsB).toEqual(callsA);
  });

  it("repeated sweeps converge with no double effects", async () => {
    const expired = makeEvidence({
      evidenceId: "evidence-expired",
      recordedAtServer: "2025-12-31T23:00:00.000Z",
      expiresAtServer: "2026-01-01T23:00:00.000Z",
    });
    const live = makeEvidence({
      evidenceId: "evidence-live",
      recordedAtServer: "2026-01-01T00:00:00.000Z",
      expiresAtServer: "2026-01-02T00:00:00.000Z",
    });
    const harness = createHarness({ evidence: [expired, live] });
    const serverNow = new Date("2026-01-01T23:00:00.000Z");

    const first = await harness.scheduler.sweep(serverNow);
    expect(first).toEqual({
      expiredEvidence: 1,
      expiredReports: 0,
      expiredOperationalRecords: 0,
    });
    expect(harness.evidenceStore.list()).toEqual([live]);

    const second = await harness.scheduler.sweep(serverNow);
    expect(second).toEqual({
      expiredEvidence: 0,
      expiredReports: 0,
      expiredOperationalRecords: 0,
    });
    expect(harness.evidenceStore.list()).toEqual([live]);

    const third = await harness.scheduler.sweep(
      new Date(serverNow.getTime() + 1),
    );
    expect(third).toEqual({
      expiredEvidence: 0,
      expiredReports: 0,
      expiredOperationalRecords: 0,
    });
    expect(harness.evidenceStore.list()).toEqual([live]);
  });

  it("retries after a partial removal failure without double-counting", async () => {
    const expiredEvidence = ["e1", "e2", "e3"].map((evidenceId) =>
      makeEvidence({ evidenceId }),
    );
    const calls: string[][] = [];
    const stored = new Map(
      expiredEvidence.map((record) => [record.evidenceId, record]),
    );
    let failNextRemoval = true;
    const evidenceStore: RetentionRecordStore<EvidenceRecord> = {
      list: () => [...stored.values()],
      remove: (recordIds) => {
        calls.push([...recordIds]);
        if (failNextRemoval) {
          failNextRemoval = false;
          const firstRemoved = recordIds[0];
          if (firstRemoved !== undefined) {
            stored.delete(firstRemoved);
          }
          throw new Error("injected partial retention failure");
        }
        let removed = 0;
        for (const recordId of recordIds) {
          if (stored.delete(recordId)) {
            removed += 1;
          }
        }
        return removed;
      },
    };
    const reportStore = createReportRetentionStore();
    reportStore.add(makeReport());
    const scheduler = createRetentionScheduler({
      evidenceStore,
      reportStore,
      operationalRecordStore: createOperationalRecordRetentionStore(),
    });
    const serverNow = new Date(REPORT_DEADLINE_MS);

    await expect(scheduler.sweep(serverNow)).rejects.toThrow(
      "injected partial retention failure",
    );
    expect(calls).toEqual([["e1", "e2", "e3"]]);
    expect([...stored.keys()]).toEqual(["e2", "e3"]);
    expect(reportStore.list()).toHaveLength(1);

    const retry = await scheduler.sweep(serverNow);
    expect(retry).toEqual({
      expiredEvidence: 2,
      expiredReports: 1,
      expiredOperationalRecords: 0,
    });
    expect(stored.size).toBe(0);
    expect(reportStore.list()).toHaveLength(0);

    const third = await scheduler.sweep(serverNow);
    expect(third).toEqual({
      expiredEvidence: 0,
      expiredReports: 0,
      expiredOperationalRecords: 0,
    });
    expect(calls).toEqual([
      ["e1", "e2", "e3"],
      ["e2", "e3"],
    ]);
  });
});

describe("no expiry extension", () => {
  it("retrieval never mutates timestamps or revives an expired record", () => {
    const record = makeEvidence();
    const evidenceStore = createEvidenceRetentionStore();
    evidenceStore.add(record);
    const snapshot = JSON.stringify(record);
    const justBefore = new Date(EVIDENCE_DEADLINE_MS - 1);

    expect(evidenceStore.retrieve(record.evidenceId, justBefore)).toBe(record);
    expect(evidenceStore.retrieve(record.evidenceId, justBefore)).toBe(record);
    expect(JSON.stringify(record)).toBe(snapshot);

    expect(
      evidenceStore.retrieve(record.evidenceId, new Date(EVIDENCE_DEADLINE_MS)),
    ).toBeNull();
    expect(evidenceStore.list()).toEqual([record]);
    expect(JSON.stringify(record)).toBe(snapshot);
  });

  it("sweep and retry never mutate creation or expiry timestamps", async () => {
    const evidence = makeEvidence();
    const report = makeReport();
    const operational = makeOperational();
    const snapshots = [
      JSON.stringify(evidence),
      JSON.stringify(report),
      JSON.stringify(operational),
    ];
    const harness = createHarness({
      evidence: [evidence],
      reports: [report],
      operational: [operational],
    });
    const liveNow = new Date("2026-01-01T00:00:30.000Z");

    expect(await harness.scheduler.sweep(liveNow)).toEqual({
      expiredEvidence: 0,
      expiredReports: 0,
      expiredOperationalRecords: 0,
    });
    expect(await harness.scheduler.sweep(liveNow)).toEqual({
      expiredEvidence: 0,
      expiredReports: 0,
      expiredOperationalRecords: 0,
    });
    expect(JSON.stringify(evidence)).toBe(snapshots[0]);
    expect(JSON.stringify(report)).toBe(snapshots[1]);
    expect(JSON.stringify(operational)).toBe(snapshots[2]);

    expect(
      await harness.scheduler.sweep(new Date(OPERATIONAL_DEADLINE_MS)),
    ).toEqual({
      expiredEvidence: 1,
      expiredReports: 1,
      expiredOperationalRecords: 1,
    });
    expect(JSON.stringify(evidence)).toBe(snapshots[0]);
    expect(JSON.stringify(report)).toBe(snapshots[1]);
    expect(JSON.stringify(operational)).toBe(snapshots[2]);

    expect(
      await harness.scheduler.sweep(new Date(OPERATIONAL_DEADLINE_MS)),
    ).toEqual({
      expiredEvidence: 0,
      expiredReports: 0,
      expiredOperationalRecords: 0,
    });
    expect(
      harness.evidenceStore.retrieve(
        evidence.evidenceId,
        new Date(EVIDENCE_DEADLINE_MS - 1),
      ),
    ).toBeNull();
  });
});

describe("validation and failure modes", () => {
  it("rejects an invalid serverNow before touching stores", async () => {
    const calls: string[][] = [];
    const scheduler = createRetentionScheduler({
      evidenceStore: recordingStore(
        [makeEvidence()],
        (record) => record.evidenceId,
        calls,
      ),
      reportStore: createReportRetentionStore(),
      operationalRecordStore: createOperationalRecordRetentionStore(),
    });

    await expect(
      scheduler.sweep(new Date("not-a-date")),
    ).rejects.toMatchObject({ reason: "malformed_server_now" });
    await expect(
      scheduler.sweep(null as unknown as Date),
    ).rejects.toMatchObject({ reason: "malformed_server_now" });
    expect(calls).toEqual([]);
  });

  it("fails closed on a malformed record timestamp instead of skipping it", async () => {
    const bad = makeEvidence({
      evidenceId: "evidence-bad",
      recordedAtServer: "not-a-timestamp",
    });
    const harness = createHarness({ evidence: [bad] });

    let caught: unknown;
    try {
      await harness.scheduler.sweep(new Date(EVIDENCE_DEADLINE_MS));
    } catch (error) {
      caught = error;
    }
    expect(caught).toBeInstanceOf(RetentionError);
    expect(isRetentionError(caught)).toBe(true);
    if (isRetentionError(caught)) {
      expect(caught.reason).toBe("malformed_record");
    }
    expect(harness.evidenceStore.list()).toEqual([bad]);
  });

  it("rejects store dependencies without list and remove functions", () => {
    expect(
      () =>
        new DefaultRetentionScheduler({
          evidenceStore: {
            list: () => [],
          } as unknown as RetentionRecordStore<EvidenceRecord>,
          reportStore: createReportRetentionStore(),
          operationalRecordStore: createOperationalRecordRetentionStore(),
        }),
    ).toThrow(TypeError);
  });

  it("rejects a store that reports an impossible removal count", async () => {
    const evidenceStore: RetentionRecordStore<EvidenceRecord> = {
      list: () => [makeEvidence()],
      remove: () => 2,
    };
    const scheduler = createRetentionScheduler({
      evidenceStore,
      reportStore: createReportRetentionStore(),
      operationalRecordStore: createOperationalRecordRetentionStore(),
    });

    await expect(
      scheduler.sweep(new Date(EVIDENCE_DEADLINE_MS)),
    ).rejects.toMatchObject({ reason: "malformed_store" });
  });
});

describe("expiry helpers", () => {
  it("treat the exact boundary as expired for all three classes", () => {
    expect(
      isEvidenceExpired(makeEvidence(), new Date(EVIDENCE_DEADLINE_MS - 1)),
    ).toBe(false);
    expect(
      isEvidenceExpired(makeEvidence(), new Date(EVIDENCE_DEADLINE_MS)),
    ).toBe(true);
    expect(
      isReportExpired(makeReport(), new Date(REPORT_DEADLINE_MS - 1)),
    ).toBe(false);
    expect(isReportExpired(makeReport(), new Date(REPORT_DEADLINE_MS))).toBe(
      true,
    );
    expect(
      isOperationalRecordExpired(
        makeOperational(),
        new Date(OPERATIONAL_DEADLINE_MS - 1),
      ),
    ).toBe(false);
    expect(
      isOperationalRecordExpired(
        makeOperational(),
        new Date(OPERATIONAL_DEADLINE_MS),
      ),
    ).toBe(true);
  });
});
