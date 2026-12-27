import { describe, expect, it } from "vitest";

import {
  DEFAULT_TARIFFS,
  NOW,
  TARIFF_EFFECTIVE_DATE,
  TARIFF_ID,
  createClock,
  makeUsageEvent,
} from "./support/session-authority-harness";
import {
  InMemoryTariffRegistry,
  SpendLedger,
  SpendLedgerError,
  SpendUsageSink,
  ceilChargeToIntegerCents,
  ceilRational,
  evaluateLimits,
  isSpendLedgerError,
  usdChargeToExactCents,
} from "../lib/spend";
import type { TariffRecord } from "../lib/spend";

const SESSION_ID = "session-fixture-ledger";

function createLedger(
  records: readonly TariffRecord[] = DEFAULT_TARIFFS,
): { ledger: SpendLedger; time: ReturnType<typeof createClock> } {
  const time = createClock(NOW);
  const ledger = new SpendLedger({
    tariffRegistry: new InMemoryTariffRegistry(records),
    clock: time.clock,
  });
  return { ledger, time };
}

function expectRejection(fn: () => unknown): SpendLedgerError {
  try {
    fn();
  } catch (error) {
    expect(isSpendLedgerError(error)).toBe(true);
    return error as SpendLedgerError;
  }
  throw new Error("expected the ledger to reject the usage event");
}

describe("BigInt rational integer-cent rounding", () => {
  it("converts decimal provider charges to exact rational cents", () => {
    expect(usdChargeToExactCents(0.011)).toEqual({
      numerator: 11n,
      denominator: 10n,
    });
    expect(usdChargeToExactCents(0)).toEqual({ numerator: 0n, denominator: 1n });
    expect(usdChargeToExactCents(1.25)).toEqual({
      numerator: 125n,
      denominator: 1n,
    });
  });

  it("ceils per provider charge without binary floating-point drift", () => {
    // 0.1 * 100 in IEEE-754 is 10.000000000000002, so a float ceiling would
    // wrongly bill 11 cents; exact rational arithmetic bills 10 cents.
    expect(ceilChargeToIntegerCents(0.1)).toBe(10);
    // 0.7 * 100 is 70.00000000000001, so a float ceiling would bill 71 cents.
    expect(ceilChargeToIntegerCents(0.7)).toBe(70);
    expect(ceilChargeToIntegerCents(0.011)).toBe(2);
    expect(ceilChargeToIntegerCents(0.001)).toBe(1);
    expect(ceilChargeToIntegerCents(1e-7)).toBe(1);
  });

  it("ceils a rational upward and rejects invalid rationals", () => {
    expect(ceilRational({ numerator: 1n, denominator: 10n })).toBe(1n);
    expect(ceilRational({ numerator: 10n, denominator: 1n })).toBe(10n);
    expect(() => ceilRational({ numerator: 1n, denominator: 0n })).toThrow(
      RangeError,
    );
    expect(() => ceilRational({ numerator: -1n, denominator: 2n })).toThrow(
      RangeError,
    );
  });

  it("rejects non-finite and negative provider charges", () => {
    expect(() => ceilChargeToIntegerCents(Number.NaN)).toThrow(TypeError);
    expect(() => ceilChargeToIntegerCents(Number.POSITIVE_INFINITY)).toThrow(
      TypeError,
    );
    expect(() => ceilChargeToIntegerCents(-0.5)).toThrow(RangeError);
  });
});

describe("SpendLedger ingestion", () => {
  it("normalizes one supported event into an independent in-flight modality entry", () => {
    const { ledger } = createLedger();
    const event = makeUsageEvent(SESSION_ID, { chargeUsd: 0.011 });
    const entry = ledger.accept(event);

    expect(entry.sessionId).toBe(SESSION_ID);
    expect(entry.modality).toBe("audio");
    expect(entry.providerEventId).toBe(event.providerEventId);
    expect(entry.tariffId).toBe(TARIFF_ID);
    expect(entry.tariffEffectiveDate).toBe(TARIFF_EFFECTIVE_DATE);
    expect(entry.amountCents).toBe(2);
    expect(entry.state).toBe("in_flight");
    expect(entry.recordedAtServer).toBe(NOW.toISOString());
    expect(ledger.usageEntryCount(SESSION_ID)).toBe(1);
    expect(ledger.totals(SESSION_ID)).toEqual({
      trustedAccruedCents: 0,
      attributableInFlightCents: 2,
    });
  });

  it("applies the ceiling per entry before summation, never to the sum", () => {
    const { ledger } = createLedger();
    // Two sub-cent charges: each is ceiled to 1 cent, so the in-flight total
    // is 2 cents and not ceil(0.002 USD) = 1 cent.
    ledger.accept(makeUsageEvent(SESSION_ID, { chargeUsd: 0.001 }));
    ledger.accept(
      makeUsageEvent(SESSION_ID, { chargeUsd: 0.001, modality: "visual" }),
    );

    expect(ledger.listSessionEntries(SESSION_ID).map((e) => e.amountCents)).toEqual([
      1, 1,
    ]);
    expect(ledger.totals(SESSION_ID).attributableInFlightCents).toBe(2);
  });

  it("records tariff-dated modality entries for audio and visual separately", () => {
    const { ledger } = createLedger();
    ledger.accept(makeUsageEvent(SESSION_ID, { modality: "audio", chargeUsd: 0.02 }));
    ledger.accept(makeUsageEvent(SESSION_ID, { modality: "visual", chargeUsd: 0.03 }));

    const entries = ledger.listSessionEntries(SESSION_ID);
    expect(entries.map((e) => e.modality)).toEqual(["audio", "visual"]);
    expect(entries.map((e) => e.amountCents)).toEqual([2, 3]);
    expect(ledger.totals(SESSION_ID).attributableInFlightCents).toBe(5);
  });

  it("is idempotent by provider event id while unsettled and after settlement", () => {
    const { ledger } = createLedger();
    const event = makeUsageEvent(SESSION_ID, { chargeUsd: 0.02 });
    const first = ledger.accept(event);
    const duplicate = ledger.accept({ ...event });

    expect(duplicate.ledgerEntryId).toBe(first.ledgerEntryId);
    expect(ledger.usageEntryCount(SESSION_ID)).toBe(1);
    expect(ledger.totals(SESSION_ID).attributableInFlightCents).toBe(2);

    ledger.markAccrued(SESSION_ID);
    ledger.markSettled(SESSION_ID);
    const afterSettlement = ledger.accept({ ...event });
    expect(afterSettlement.ledgerEntryId).toBe(first.ledgerEntryId);
    expect(afterSettlement.state).toBe("settled");
    expect(ledger.totals(SESSION_ID)).toEqual({
      trustedAccruedCents: 2,
      attributableInFlightCents: 0,
    });
  });

  it("rejects a provider event id reused across sessions as unattributable", () => {
    const { ledger } = createLedger();
    const event = makeUsageEvent(SESSION_ID);
    ledger.accept(event);

    const error = expectRejection(() =>
      ledger.accept({ ...event, sessionId: "session-fixture-other" }),
    );
    expect(error.reason).toBe("unattributable_usage");
    expect(ledger.usageEntryCount("session-fixture-other")).toBe(0);
    expect(ledger.hasUnsupportedUsage("session-fixture-other")).toBe(true);
  });

  it("promotes in-flight entries to trusted accrued and then settled", () => {
    const { ledger } = createLedger();
    ledger.accept(makeUsageEvent(SESSION_ID, { chargeUsd: 0.011 }));
    ledger.accept(makeUsageEvent(SESSION_ID, { chargeUsd: 0.019 }));

    expect(ledger.markAccrued(SESSION_ID).map((e) => e.state)).toEqual([
      "accrued",
      "accrued",
    ]);
    expect(ledger.totals(SESSION_ID)).toEqual({
      trustedAccruedCents: 4,
      attributableInFlightCents: 0,
    });

    expect(ledger.markSettled(SESSION_ID).map((e) => e.state)).toEqual([
      "settled",
      "settled",
    ]);
    expect(ledger.totals(SESSION_ID)).toEqual({
      trustedAccruedCents: 4,
      attributableInFlightCents: 0,
    });
  });

  it("feeds the limit evaluator with trusted accrued plus attributable in-flight cents", () => {
    const { ledger } = createLedger();
    ledger.accept(makeUsageEvent(SESSION_ID, { chargeUsd: 1 }));
    ledger.accept(makeUsageEvent(SESSION_ID, { chargeUsd: 1 }));
    const totals = ledger.totals(SESSION_ID);

    const evaluation = evaluateLimits({
      elapsedSecondsServer: 0,
      durationSeconds: 600,
      trustedAccruedCents: totals.trustedAccruedCents,
      attributableInFlightCents: totals.attributableInFlightCents,
      spendCapCents: 300,
    });
    expect(evaluation).toEqual({ warningReason: "none", limitState: "none" });

    ledger.accept(makeUsageEvent(SESSION_ID, { chargeUsd: 0.4 }));
    const warned = evaluateLimits({
      elapsedSecondsServer: 0,
      durationSeconds: 600,
      trustedAccruedCents: 0,
      attributableInFlightCents: ledger.totals(SESSION_ID).attributableInFlightCents,
      spendCapCents: 300,
    });
    expect(warned).toEqual({ warningReason: "spend_80", limitState: "warning" });
  });
});

describe("SpendLedger fail-closed tariff and event validation", () => {
  it("rejects unknown tariff ids as unsupported", () => {
    const { ledger } = createLedger();
    const error = expectRejection(() =>
      ledger.accept(makeUsageEvent(SESSION_ID, { tariffId: "unknown-tariff" })),
    );
    expect(error.reason).toBe("unsupported_tariff");
    expect(ledger.usageEntryCount(SESSION_ID)).toBe(0);
    expect(ledger.hasUnsupportedUsage(SESSION_ID)).toBe(true);
    expect(ledger.totals(SESSION_ID).attributableInFlightCents).toBe(0);
  });

  it("rejects unknown and stale tariff effective dates", () => {
    const { ledger } = createLedger([
      {
        tariffId: TARIFF_ID,
        effectiveDate: "2026-02-01",
        supersededOn: "2026-02-15",
        modalities: ["audio"],
      },
    ]);
    const unsupportedDate = expectRejection(() =>
      ledger.accept(makeUsageEvent(SESSION_ID)),
    );
    expect(unsupportedDate.reason).toBe("unsupported_tariff");

    const staleDate = expectRejection(() =>
      ledger.accept(
        makeUsageEvent(SESSION_ID, { tariffEffectiveDate: "2026-02-01" }),
      ),
    );
    expect(staleDate.reason).toBe("unsupported_tariff");

    const staleAfter = expectRejection(() =>
      ledger.accept(
        makeUsageEvent(SESSION_ID, {
          tariffEffectiveDate: "2026-02-01",
          occurredAtServer: new Date("2026-02-20T00:00:00.000Z").toISOString(),
        }),
      ),
    );
    expect(staleAfter.reason).toBe("unsupported_tariff");
  });

  it("rejects a modality the dated tariff does not price", () => {
    const { ledger } = createLedger([
      {
        tariffId: TARIFF_ID,
        effectiveDate: TARIFF_EFFECTIVE_DATE,
        supersededOn: null,
        modalities: ["audio"],
      },
    ]);
    const error = expectRejection(() =>
      ledger.accept(makeUsageEvent(SESSION_ID, { modality: "visual" })),
    );
    expect(error.reason).toBe("unsupported_tariff");
  });

  it("rejects malformed, negative, future-dated, and unattributable events", () => {
    const { ledger } = createLedger();

    expect(
      expectRejection(() => ledger.accept("not-an-event" as never)).reason,
    ).toBe("malformed_usage_event");
    expect(
      expectRejection(() =>
        ledger.accept(makeUsageEvent(SESSION_ID, { chargeUsd: -1 })),
      ).reason,
    ).toBe("malformed_usage_event");
    expect(
      expectRejection(() =>
        ledger.accept(makeUsageEvent(SESSION_ID, { chargeUsd: Number.NaN })),
      ).reason,
    ).toBe("malformed_usage_event");
    expect(
      expectRejection(() =>
        ledger.accept(makeUsageEvent(SESSION_ID, { modality: "video" as never })),
      ).reason,
    ).toBe("malformed_usage_event");
    expect(
      expectRejection(() =>
        ledger.accept(
          makeUsageEvent(SESSION_ID, { occurredAtServer: "not-a-timestamp" }),
        ),
      ).reason,
    ).toBe("malformed_usage_event");
    expect(
      expectRejection(() =>
        ledger.accept(
          makeUsageEvent(SESSION_ID, {
            occurredAtServer: new Date(NOW.getTime() + 60_000).toISOString(),
          }),
        ),
      ).reason,
    ).toBe("future_usage_event");
    expect(
      expectRejection(() =>
        ledger.accept(makeUsageEvent(SESSION_ID, { providerEventId: "  " })),
      ).reason,
    ).toBe("unattributable_usage");
    expect(ledger.usageEntryCount(SESSION_ID)).toBe(0);
  });
});

describe("SpendUsageSink", () => {
  it("accepts a supported server-observed event and returns its ledger entry", async () => {
    const { ledger } = createLedger();
    const sink = new SpendUsageSink(ledger);
    const entry = await sink.accept(
      makeUsageEvent(SESSION_ID, { chargeUsd: 0.011 }),
    );
    expect(entry.amountCents).toBe(2);
    expect(entry.state).toBe("in_flight");
    expect(ledger.getEntry(entry.ledgerEntryId)).toEqual(entry);
  });

  it("rejects unsupported usage instead of inventing a charge", async () => {
    const { ledger } = createLedger();
    const sink = new SpendUsageSink(ledger);
    await expect(
      sink.accept(makeUsageEvent(SESSION_ID, { tariffId: "missing-tariff" })),
    ).rejects.toMatchObject({ reason: "unsupported_tariff" });
    expect(ledger.usageEntryCount(SESSION_ID)).toBe(0);
  });
});

describe("InMemoryTariffRegistry", () => {
  it("rejects duplicate tariff dates and invalid tariff records", () => {
    expect(
      () => new InMemoryTariffRegistry([...DEFAULT_TARIFFS, ...DEFAULT_TARIFFS]),
    ).toThrow(/Duplicate tariff record/);
    expect(
      () =>
        new InMemoryTariffRegistry([
          {
            tariffId: "t",
            effectiveDate: "2026-13-01",
            supersededOn: null,
            modalities: ["audio"],
          },
        ]),
    ).toThrow(RangeError);
    expect(
      () =>
        new InMemoryTariffRegistry([
          {
            tariffId: "t",
            effectiveDate: "2026-03-01",
            supersededOn: "2026-03-01",
            modalities: ["audio"],
          },
        ]),
    ).toThrow(RangeError);
    expect(
      () =>
        new InMemoryTariffRegistry([
          {
            tariffId: "t",
            effectiveDate: "2026-03-01",
            supersededOn: null,
            modalities: [],
          },
        ]),
    ).toThrow(TypeError);
  });
});
