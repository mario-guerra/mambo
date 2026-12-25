/**
 * MAMBO-4752-07-01 — deterministic C6 spend-and-time authority suite.
 *
 * PHASE-0 VERIFIED FACTS (read directly from the pinned-base tree before any
 * edit in this take; every citation is `path:line` in this repository).
 *
 * 1. Shared contracts and spec shapes.
 *    - `products/video-call-evaluation-v4/lib/contracts/index.ts:103-122`
 *      declares the closed `Phase` union and `SettlementState`
 *      (`none | pending | settled | released | blocked_unsettled`).
 *    - `products/video-call-evaluation-v4/lib/contracts/index.ts:184-205`
 *      declares `ProviderUsageEvent` (`schema_version: "usage.v1"`) and
 *      `LedgerEntry`; `:263-265` declare `USAGE_UNSUPPORTED`,
 *      `USAGE_MALFORMED`, `USAGE_UNATTRIBUTABLE`.
 *    - Architecture spec `docs/tickets/01a2a98d-6aac-7612-868b-8798da0bc650/spec.md:324-335`
 *      fixes `SettlementState` and `LimitView`; `:399-413` fix
 *      `ProviderUsageEvent` and `LedgerEntry`; `:416` fixes per-charge
 *      rounding, in-flight warning-only spend, and trusted-only cutoff;
 *      `:515` fixes zero-usage release, blocked unsettled, and the 60 s
 *      stuck-reservation threshold; `:217` fixes the `TariffEntry` shape.
 *    - C6 architecture responsibility: spec `:222`.
 * 2. Seam discipline. `lib/spend/authority.ts` imports only the shared
 *    contract types (`../contracts`) and the pure instant parser from C4
 *    (`../session/lifecycle.ts:169-202`); it does not import the C1 tariff
 *    registry. Tariffs and every clock instant are injected.
 * 3. `.lockedfiles` status. `.lockedfiles:5-18` lists the protected globs;
 *    `products/video-call-evaluation-v4/lib/spend/*` matches none of them.
 *    No locked path is created, modified, or deleted by this ticket.
 * 4. Test runner and TypeScript integration (inspected only; no harness edit).
 *    - `products/video-call-evaluation-v4/vitest.config.ts:12-21` sets
 *      `environment: "node"` (`:13`) and collects `lib/**\/*.test.{ts,tsx}`
 *      (`:19`), so this colocated suite is discovered by the registered test
 *      command.
 *    - `products/video-call-evaluation-v4/package.json:13-14` maps `test` to
 *      `vitest run` and `lint` to `eslint . --max-warnings=0 && tsc --noEmit`.
 *    - `products/video-call-evaluation-v4/tsconfig.json:5` enables `strict`
 *      and `:21` includes `**\/*.ts`.
 *    - `config/test-commands.v2.toml:114-128` registers install, build, test,
 *      and lint for this product.
 * 5. Determinism. Every instant is an injected `Date`; every tariff is an
 *    injected lookup fixture; usage events are deterministic
 *    `ProviderUsageEvent` fixtures. No network, credentials, ambient clock, or
 *    product source is read.
 */

import { describe, expect, it, vi } from "vitest";

import {
  SpendAuthority,
  STUCK_RESERVATION_THRESHOLD_MS,
} from "./authority";
import type {
  DurationMinutes,
  LedgerEntry,
  LimitState,
  ProviderUsageEvent,
  SettlementDecision,
  SettlementRequest,
  SpendAuthorityOptions,
  SpendCapDollars,
  TariffEntry,
  TariffLookup,
  UsageErrorCode,
  UsageResult,
} from "./authority";

const SESSION_ID = "session-spend-1";
const START = new Date("2026-12-25T10:00:00.000Z");
const OBSERVED_AT = "2026-12-25T10:00:10.000Z";

const TARIFF_AUDIO_IN: TariffEntry = Object.freeze({
  tariffId: "tariff_audio_in",
  modality: "audio_in",
  unit: "second",
  tariffDecimal: "0.07",
  effectiveFrom: "2026-12-25",
  sourceRef: "fixture://tariffs/audio_in",
});

const TARIFF_AUDIO_OUT: TariffEntry = Object.freeze({
  tariffId: "tariff_audio_out",
  modality: "audio_out",
  unit: "second",
  tariffDecimal: "0.02",
  effectiveFrom: "2026-12-25",
  sourceRef: "fixture://tariffs/audio_out",
});

const TARIFF_VISUAL_IN: TariffEntry = Object.freeze({
  tariffId: "tariff_visual_in",
  modality: "visual_in",
  unit: "minute",
  tariffDecimal: "0.05",
  effectiveFrom: "2026-12-25",
  sourceRef: "fixture://tariffs/visual_in",
});

const TARIFF_UNIT: TariffEntry = Object.freeze({
  tariffId: "tariff_unit",
  modality: "audio_in",
  unit: "unit",
  tariffDecimal: "0.01",
  effectiveFrom: "2026-12-25",
  sourceRef: "fixture://tariffs/unit",
});

const DEFAULT_TARIFFS: readonly TariffEntry[] = Object.freeze([
  TARIFF_AUDIO_IN,
  TARIFF_AUDIO_OUT,
  TARIFF_VISUAL_IN,
  TARIFF_UNIT,
]);

function lookupFrom(entries: readonly TariffEntry[]): TariffLookup {
  return ({ tariffId, modality, at }) =>
    entries.find(
      (entry) =>
        entry.tariffId === tariffId &&
        entry.modality === modality &&
        entry.effectiveFrom <= at,
    );
}

function createAuthority(
  overrides: Partial<SpendAuthorityOptions> = {},
): SpendAuthority {
  return new SpendAuthority({
    sessionId: SESSION_ID,
    durationMinutes: 5,
    spendCapDollars: 3,
    startedAt: START,
    tariffLookup: lookupFrom(DEFAULT_TARIFFS),
    ...overrides,
  });
}

function usageEvent(
  overrides: Partial<ProviderUsageEvent> = {},
): ProviderUsageEvent {
  return {
    schema_version: "usage.v1",
    providerEventId: "evt-1",
    sessionId: SESSION_ID,
    modality: "audio_in",
    quantity: 10,
    tariffId: "tariff_audio_in",
    observedAt: OBSERVED_AT,
    ...overrides,
  };
}

function accepted(result: UsageResult): LedgerEntry {
  if (!result.accepted) {
    throw new Error(`expected accepted usage, got ${result.error}: ${result.reason}`);
  }
  return result.entry;
}

function rejected(result: UsageResult, error: UsageErrorCode): void {
  expect(result.accepted).toBe(false);
  if (result.accepted) return;
  expect(result.error).toBe(error);
  expect(result.reason.length).toBeGreaterThan(0);
}

function accrueCents(
  authority: SpendAuthority,
  cents: number,
  providerEventId = `evt-${cents}`,
): LedgerEntry {
  return accepted(
    authority.applyUsageEvent(
      usageEvent({
        providerEventId,
        tariffId: "tariff_unit",
        modality: "audio_in",
        quantity: cents,
      }),
    ),
  );
}

function eventRecord(
  overrides: Record<string, unknown> = {},
): Record<string, unknown> {
  return {
    schema_version: "usage.v1",
    providerEventId: "evt-1",
    sessionId: SESSION_ID,
    modality: "audio_in",
    quantity: 10,
    tariffId: "tariff_audio_in",
    observedAt: OBSERVED_AT,
    ...overrides,
  };
}

function withoutEventKey(key: string): Record<string, unknown> {
  const record = eventRecord();
  delete record[key];
  return record;
}

function atSeconds(seconds: number): Date {
  return new Date(START.getTime() + seconds * 1000);
}

function beginPending(
  authority: SpendAuthority,
  when: Date = START,
): SettlementDecision {
  const decision = authority.beginSettlement(when);
  expect(decision.ok).toBe(true);
  expect(decision.state).toBe("pending");
  return decision;
}

describe("SpendAuthority construction and exact reservation", () => {
  it.each([
    [5, 1],
    [5, 2],
    [5, 3],
    [5, 4],
    [5, 5],
    [10, 1],
    [10, 3],
    [10, 5],
    [15, 1],
    [15, 2],
    [15, 4],
    [15, 5],
  ] as const)(
    "reserves exactly spendCapDollars * 100 cents for %i minutes and $%i",
    (durationMinutes, spendCapDollars) => {
      const authority = createAuthority({ durationMinutes, spendCapDollars });
      const limits = authority.deriveLimits(START);

      expect(limits.reservationCents).toBe(spendCapDollars * 100);
      expect(limits.spendCapCents).toBe(spendCapDollars * 100);
      expect(Number.isInteger(limits.reservationCents)).toBe(true);
      expect(limits.spendCapDollars).toBe(`$${spendCapDollars}`);
      expect(limits.durationSeconds).toBe(durationMinutes * 60);
      expect(limits.elapsedSeconds).toBe(0);
      expect(limits.trustedSpendCents).toBe(0);
      expect(limits.trustedSpendDollars).toBe("$0");
      expect(limits.inFlightAttributableCents).toBe(0);
      expect(limits.inFlightAttributableDollars).toBe("$0");
      expect(limits.warning).toBe("none");
      expect(limits.cutoffReached).toBe(false);
      expect(limits.cutoffReasons).toEqual([]);
      expect(limits.settlementState).toBe("none");
      expect(limits.stuckReservation).toBe(false);
      expect(limits.evaluationAuthorized).toBe(false);
    },
  );

  it("rejects unsupported durations, caps, instants, and lookup options", () => {
    const base: SpendAuthorityOptions = {
      sessionId: SESSION_ID,
      durationMinutes: 5,
      spendCapDollars: 3,
      startedAt: START,
      tariffLookup: lookupFrom(DEFAULT_TARIFFS),
    };

    const invalidDuration = {
      ...base,
      durationMinutes: 7 as unknown as DurationMinutes,
    };
    const invalidCap = {
      ...base,
      spendCapDollars: 6 as unknown as SpendCapDollars,
    };
    const invalidStartedAt = { ...base, startedAt: new Date("not-a-date") };

    expect(() => new SpendAuthority(invalidDuration)).toThrow(RangeError);
    expect(() => new SpendAuthority(invalidCap)).toThrow(RangeError);
    expect(() => new SpendAuthority(invalidStartedAt)).toThrow(RangeError);
    expect(
      () => new SpendAuthority({ ...base, sessionId: "  " }),
    ).toThrow(TypeError);
    expect(
      () =>
        new SpendAuthority({
          ...base,
          tariffLookup: null as unknown as TariffLookup,
        }),
    ).toThrow(TypeError);
    expect(
      () =>
        new SpendAuthority({ ...base, inFlightAttributableCents: -1 }),
    ).toThrow(RangeError);
    expect(
      () =>
        new SpendAuthority({ ...base, inFlightAttributableCents: 1.5 }),
    ).toThrow(RangeError);
    expect(
      () => new SpendAuthority(null as unknown as SpendAuthorityOptions),
    ).toThrow(TypeError);
  });

  it("rejects invalid Date arguments for limit and stuck-reservation reads", () => {
    const authority = createAuthority();
    const invalid = new Date("not-a-date");
    expect(() => authority.deriveLimits(invalid)).toThrow(RangeError);
    expect(() => authority.detectStuckReservation(invalid)).toThrow(RangeError);
  });
});

describe("applyUsageEvent — tariff-dated ledger and exact per-charge ceiling", () => {
  it("emits a frozen tariff-dated ledger entry and passes observed tariff date to lookup", () => {
    const lookupArgs: Array<Parameters<TariffLookup>[0]> = [];
    const authority = createAuthority({
      tariffLookup: (args) => {
        lookupArgs.push(args);
        return TARIFF_AUDIO_IN;
      },
    });
    const event = usageEvent({
      observedAt: "2026-12-26T23:59:59.000Z",
    });

    const entry = accepted(authority.applyUsageEvent(event));

    expect(lookupArgs).toEqual([
      {
        tariffId: "tariff_audio_in",
        modality: "audio_in",
        at: "2026-12-26",
      },
    ]);
    expect(entry).toEqual({
      entryId: "ledger_evt-1",
      sessionId: SESSION_ID,
      modality: "audio_in",
      tariffId: "tariff_audio_in",
      tariffDate: "2026-12-26",
      quantity: 10,
      chargeCents: 70,
      sourceEventId: "evt-1",
      createdAt: "2026-12-26T23:59:59.000Z",
    });
    expect(Object.isFrozen(entry)).toBe(true);
    expect(authority.getLedgerEntries()).toEqual([entry]);
  });

  it.each([
    ["audio_in", "tariff_audio_in", 10, 70],
    ["audio_out", "tariff_audio_out", 10, 20],
    ["visual_in", "tariff_visual_in", 10, 50],
  ] as const)(
    "accepts supported modality %s with its tariff-dated rate",
    (modality, tariffId, quantity, expectedChargeCents) => {
      const authority = createAuthority();
      const entry = accepted(
        authority.applyUsageEvent(
          usageEvent({
            providerEventId: `evt-${modality}`,
            modality,
            tariffId,
            quantity,
          }),
        ),
      );
      expect(entry.modality).toBe(modality);
      expect(entry.tariffId).toBe(tariffId);
      expect(entry.chargeCents).toBe(expectedChargeCents);
    },
  );

  it("rounds each charge upward independently before summing", () => {
    const fractionalTariff: TariffEntry = Object.freeze({
      tariffId: "tariff_fractional",
      modality: "audio_in",
      unit: "unit",
      tariffDecimal: "0.004",
      effectiveFrom: "2026-12-25",
      sourceRef: "fixture://tariffs/fractional",
    });
    const authority = createAuthority({
      tariffLookup: lookupFrom([fractionalTariff]),
      spendCapDollars: 5,
    });

    const first = accepted(
      authority.applyUsageEvent(
        usageEvent({
          providerEventId: "evt-fractional-1",
          modality: "audio_in",
          tariffId: "tariff_fractional",
          quantity: 1,
        }),
      ),
    );
    const second = accepted(
      authority.applyUsageEvent(
        usageEvent({
          providerEventId: "evt-fractional-2",
          modality: "audio_in",
          tariffId: "tariff_fractional",
          quantity: 1,
        }),
      ),
    );

    // Each 0.4-cent charge rounds independently to 1 cent; summing the
    // fractional 0.8-cent total first would have produced 1 cent instead of 2.
    expect(first.chargeCents).toBe(1);
    expect(second.chargeCents).toBe(1);
    const limits = authority.deriveLimits(START);
    expect(limits.trustedSpendCents).toBe(2);
    expect(limits.trustedSpendDollars).toBe("$0.02");
  });

  it.each([
    ["0.1", 3, 30],
    ["0.14", 50, 700],
    ["0.01", 3.333, 4],
    ["0.01", 3, 3],
  ] as const)(
    "computes exact scaled-integer charge for tariff %s x quantity %s",
    (tariffDecimal, quantity, expectedChargeCents) => {
      const tariff: TariffEntry = Object.freeze({
        tariffId: "tariff_exact",
        modality: "audio_in",
        unit: "unit",
        tariffDecimal,
        effectiveFrom: "2026-12-25",
        sourceRef: "fixture://tariffs/exact",
      });
      const authority = createAuthority({
        tariffLookup: lookupFrom([tariff]),
        spendCapDollars: 5,
      });
      const entry = accepted(
        authority.applyUsageEvent(
          usageEvent({
            providerEventId: "evt-exact",
            tariffId: "tariff_exact",
            quantity,
          }),
        ),
      );
      // Naive binary floating point yields 30.000000000000004 -> ceil 31 for
      // 0.1 x 3 and 700.0000000000001 -> ceil 701 for 0.14 x 50; exact
      // decimal arithmetic must yield the exact integer-cent ceiling.
      expect(entry.chargeCents).toBe(expectedChargeCents);
    },
  );

  it("exposes immutable ledger entries and immutable limit state", () => {
    const authority = createAuthority();
    const entry = accepted(authority.applyUsageEvent(usageEvent()));
    const entries = authority.getLedgerEntries();

    expect(Object.isFrozen(entries)).toBe(true);
    expect(Object.isFrozen(entries[0])).toBe(true);
    expect(entries).not.toBe(authority.getLedgerEntries());
    expect(() =>
      (entries as unknown as LedgerEntry[]).push(entry),
    ).toThrow(TypeError);
    expect(() => {
      (entries[0] as { chargeCents: number }).chargeCents = 1;
    }).toThrow(TypeError);

    const limits = authority.deriveLimits(START);
    expect(Object.isFrozen(limits)).toBe(true);
    expect(Object.isFrozen(limits.cutoffReasons)).toBe(true);
    expect(authority.getLedgerEntries()).toHaveLength(1);
    expect(authority.getLedgerEntries()[0].chargeCents).toBe(70);
  });
});

describe("applyUsageEvent — rejection without ledger mutation and defect recording", () => {
  const malformedCases: ReadonlyArray<[string, unknown]> = [
    ["non-object event", null],
    ["array event", [eventRecord()]],
    ["string event", "usage"],
    ["unknown field", eventRecord({ extra: true })],
    ["missing observedAt", withoutEventKey("observedAt")],
    ["missing providerEventId", withoutEventKey("providerEventId")],
    ["wrong schema_version", eventRecord({ schema_version: "usage.v2" })],
    ["empty providerEventId", eventRecord({ providerEventId: "" })],
    ["zero quantity", eventRecord({ quantity: 0 })],
    ["negative quantity", eventRecord({ quantity: -1 })],
    ["NaN quantity", eventRecord({ quantity: Number.NaN })],
    ["infinite quantity", eventRecord({ quantity: Number.POSITIVE_INFINITY })],
    ["string quantity", eventRecord({ quantity: "10" })],
    ["malformed observedAt", eventRecord({ observedAt: "not-a-date" })],
    [
      "impossible observedAt date",
      eventRecord({ observedAt: "2026-02-30T10:00:00.000Z" }),
    ],
    ["empty tariffId", eventRecord({ tariffId: "" })],
  ];

  it.each(malformedCases)(
    "rejects %s as USAGE_MALFORMED without ledger mutation",
    (_label, badEvent) => {
      const authority = createAuthority();
      rejected(authority.applyUsageEvent(badEvent), "USAGE_MALFORMED");
      expect(authority.getLedgerEntries()).toEqual([]);
      expect(authority.deriveLimits(START).trustedSpendCents).toBe(0);
    },
  );

  it("rejects session binding mismatch as USAGE_UNATTRIBUTABLE", () => {
    const authority = createAuthority();
    rejected(
      authority.applyUsageEvent(eventRecord({ sessionId: "other-session" })),
      "USAGE_UNATTRIBUTABLE",
    );
    expect(authority.getLedgerEntries()).toEqual([]);
  });

  it("rejects unsupported modality as USAGE_UNSUPPORTED", () => {
    const authority = createAuthority();
    rejected(
      authority.applyUsageEvent(eventRecord({ modality: "video_in" })),
      "USAGE_UNSUPPORTED",
    );
    expect(authority.getLedgerEntries()).toEqual([]);
  });

  it("rejects a duplicate providerEventId without double charging", () => {
    const authority = createAuthority();
    accepted(authority.applyUsageEvent(usageEvent()));
    const duplicate = authority.applyUsageEvent(usageEvent());

    rejected(duplicate, "USAGE_UNATTRIBUTABLE");
    expect(authority.getLedgerEntries()).toHaveLength(1);
    expect(authority.deriveLimits(START).trustedSpendCents).toBe(70);
  });

  const tariffFailures: ReadonlyArray<
    [string, TariffLookup, Record<string, unknown>]
  > = [
    ["missing tariff", () => undefined, {}],
    [
      "inactive tariff",
      () => ({
        ...TARIFF_AUDIO_IN,
        effectiveFrom: "2026-12-26",
      }),
      {},
    ],
    [
      "modality-mismatched tariff",
      () => TARIFF_AUDIO_IN,
      { modality: "audio_out", tariffId: "tariff_audio_in" },
    ],
    [
      "tariff id mismatch",
      () => ({ ...TARIFF_AUDIO_IN, tariffId: "other_tariff" }),
      {},
    ],
    [
      "missing tariff unit",
      () => ({ ...TARIFF_AUDIO_IN, unit: "" }),
      {},
    ],
    [
      "missing tariff sourceRef",
      () => ({ ...TARIFF_AUDIO_IN, sourceRef: "" }),
      {},
    ],
    [
      "invalid effectiveFrom",
      () => ({ ...TARIFF_AUDIO_IN, effectiveFrom: "2026-13-01" }),
      {},
    ],
    [
      "non-canonical exponent tariff",
      () => ({ ...TARIFF_AUDIO_IN, tariffDecimal: "7e-2" }),
      {},
    ],
    [
      "leading-zero tariff",
      () => ({ ...TARIFF_AUDIO_IN, tariffDecimal: "00.07" }),
      {},
    ],
    [
      "negative tariff",
      () => ({ ...TARIFF_AUDIO_IN, tariffDecimal: "-0.07" }),
      {},
    ],
    [
      "zero tariff",
      () => ({ ...TARIFF_AUDIO_IN, tariffDecimal: "0" }),
      {},
    ],
    [
      "throwing lookup",
      () => {
        throw new Error("lookup unavailable");
      },
      {},
    ],
  ];

  it.each(tariffFailures)(
    "rejects %s as USAGE_UNSUPPORTED without creating a ledger entry",
    (_label, tariffLookup, overrides) => {
      const authority = createAuthority({ tariffLookup });
      rejected(
        authority.applyUsageEvent(eventRecord(overrides)),
        "USAGE_UNSUPPORTED",
      );
      expect(authority.getLedgerEntries()).toEqual([]);
      expect(authority.deriveLimits(START).trustedSpendCents).toBe(0);
    },
  );

  it.each([
    ["malformed", eventRecord({ schema_version: "usage.v2" }), "USAGE_MALFORMED"],
    ["unsupported", eventRecord({ modality: "video_in" }), "USAGE_UNSUPPORTED"],
    [
      "unattributable",
      eventRecord({ sessionId: "other-session" }),
      "USAGE_UNATTRIBUTABLE",
    ],
  ] as const)(
    "records a %s usage defect that pins complete settlement to blocked_unsettled",
    (_label, badEvent, expectedError) => {
      const authority = createAuthority();
      rejected(authority.applyUsageEvent(badEvent), expectedError);
      expect(authority.getLedgerEntries()).toEqual([]);

      beginPending(authority);
      const decision = authority.settle(atSeconds(1), { usageComplete: true });

      expect(decision.ok).toBe(true);
      expect(decision.state).toBe("blocked_unsettled");
      expect(decision.reason).toBe("usage_defect");
      expect(decision.defectCount).toBe(1);
      expect(decision.defects).toHaveLength(1);
      expect(decision.defects[0].error).toBe(expectedError);
      expect(authority.getSettlementState()).toBe("blocked_unsettled");
      expect(authority.isEvaluationAuthorized()).toBe(false);
    },
  );

  it("blocks complete settlement on a defect even when valid spend accrued", () => {
    const authority = createAuthority();
    accrueCents(authority, 10, "evt-valid");
    rejected(
      authority.applyUsageEvent(eventRecord({ sessionId: "other-session" })),
      "USAGE_UNATTRIBUTABLE",
    );

    beginPending(authority);
    const decision = authority.settle(atSeconds(1), { usageComplete: true });
    expect(decision.state).toBe("blocked_unsettled");
    expect(decision.trustedSpendCents).toBe(10);
    expect(decision.defects).toHaveLength(1);
    expect(authority.getLedgerEntries()).toHaveLength(1);
  });
});

describe("deriveLimits — warnings, cutoffs, and in-flight warning-only spend", () => {
  it("never warns from reservation alone below the 80% time threshold", () => {
    const authority = createAuthority({
      durationMinutes: 10,
      spendCapDollars: 5,
    });
    const early = authority.deriveLimits(atSeconds(479));
    expect(early.warning).toBe("none");
    expect(early.cutoffReached).toBe(false);
    expect(early.trustedSpendCents).toBe(0);
    expect(early.inFlightAttributableCents).toBe(0);
    expect(early.reservationCents).toBe(500);
  });

  it.each([
    [5, 240],
    [10, 480],
    [15, 720],
  ] as const)(
    "warns at exactly 80%% of the %i-minute duration and cuts off at duration",
    (durationMinutes, warningSeconds) => {
      const authority = createAuthority({ durationMinutes, spendCapDollars: 3 });
      const durationSeconds = durationMinutes * 60;

      expect(authority.deriveLimits(atSeconds(warningSeconds - 1)).warning).toBe(
        "none",
      );
      const atWarning = authority.deriveLimits(atSeconds(warningSeconds));
      expect(atWarning.warning).toBe("time");
      expect(atWarning.cutoffReached).toBe(false);

      const justBeforeCutoff = authority.deriveLimits(
        atSeconds(durationSeconds - 1),
      );
      expect(justBeforeCutoff.cutoffReached).toBe(false);
      expect(justBeforeCutoff.cutoffReasons).toEqual([]);

      const atCutoff = authority.deriveLimits(atSeconds(durationSeconds));
      expect(atCutoff.elapsedSeconds).toBe(durationSeconds);
      expect(atCutoff.cutoffReached).toBe(true);
      expect(atCutoff.cutoffReasons).toEqual(["time"]);
      expect(atCutoff.warning).toBe("time");
      expect(authority.getSettlementState()).toBe("none");
      expect(atCutoff.settlementState).toBe("none");
      expect(authority.isEvaluationAuthorized()).toBe(false);
    },
  );

  it.each([
    [1, 80],
    [2, 160],
    [3, 240],
    [4, 320],
    [5, 400],
  ] as const)(
    "warns at exactly 80%% of the $%i trusted spend cap (%i cents)",
    (spendCapDollars, warningCents) => {
      const below = createAuthority({
        durationMinutes: 10,
        spendCapDollars,
      });
      accrueCents(below, warningCents - 1, "evt-below");
      const belowLimits = below.deriveLimits(START);
      expect(belowLimits.warning).toBe("none");
      expect(belowLimits.cutoffReached).toBe(false);

      const atThreshold = createAuthority({
        durationMinutes: 10,
        spendCapDollars,
      });
      accrueCents(atThreshold, warningCents, "evt-at");
      const atLimits = atThreshold.deriveLimits(START);
      expect(atLimits.trustedSpendCents).toBe(warningCents);
      expect(atLimits.warning).toBe("spend");
      expect(atLimits.cutoffReached).toBe(false);
    },
  );

  it("warns when trusted accrued plus attributable in-flight spend reaches 80%", () => {
    const authority = createAuthority({
      durationMinutes: 10,
      spendCapDollars: 3,
      inFlightAttributableCents: 140,
    });
    accrueCents(authority, 100, "evt-trusted");

    const limits = authority.deriveLimits(START);
    expect(limits.trustedSpendCents).toBe(100);
    expect(limits.inFlightAttributableCents).toBe(140);
    expect(limits.warning).toBe("spend");
    expect(limits.cutoffReached).toBe(false);
    expect(limits.cutoffReasons).toEqual([]);
  });

  it("warns on attributable in-flight spend alone and never warns below 80%", () => {
    const below = createAuthority({
      durationMinutes: 10,
      spendCapDollars: 3,
      inFlightAttributableCents: 239,
    });
    expect(below.deriveLimits(START).warning).toBe("none");

    const atThreshold = createAuthority({
      durationMinutes: 10,
      spendCapDollars: 3,
      inFlightAttributableCents: 240,
    });
    expect(atThreshold.deriveLimits(START).warning).toBe("spend");
  });

  it("never triggers spend cutoff from attributable in-flight spend", () => {
    const authority = createAuthority({
      durationMinutes: 10,
      spendCapDollars: 3,
      inFlightAttributableCents: 5_000,
    });
    accrueCents(authority, 299, "evt-just-below-cap");

    const limits = authority.deriveLimits(START);
    expect(limits.trustedSpendCents).toBe(299);
    expect(limits.warning).toBe("spend");
    expect(limits.cutoffReached).toBe(false);
    expect(limits.cutoffReasons).toEqual([]);
  });

  it("triggers spend cutoff only when trusted spend reaches the reservation", () => {
    const below = createAuthority({ durationMinutes: 10, spendCapDollars: 3 });
    accrueCents(below, 299, "evt-299");
    const belowLimits = below.deriveLimits(START);
    expect(belowLimits.cutoffReached).toBe(false);
    expect(belowLimits.cutoffReasons).toEqual([]);

    const atCap = createAuthority({ durationMinutes: 10, spendCapDollars: 3 });
    accrueCents(atCap, 300, "evt-300");
    const atLimits = atCap.deriveLimits(START);
    expect(atLimits.cutoffReached).toBe(true);
    expect(atLimits.cutoffReasons).toEqual(["spend"]);
    expect(atLimits.warning).toBe("spend");

    const overCap = createAuthority({ durationMinutes: 10, spendCapDollars: 3 });
    accrueCents(overCap, 350, "evt-350");
    const overLimits = overCap.deriveLimits(START);
    expect(overLimits.trustedSpendCents).toBe(350);
    expect(overLimits.cutoffReached).toBe(true);
    expect(overLimits.cutoffReasons).toEqual(["spend"]);
  });

  it("reports both cutoff reasons and both warnings without mutating settlement", () => {
    const authority = createAuthority({
      durationMinutes: 5,
      spendCapDollars: 3,
      inFlightAttributableCents: 400,
    });
    accrueCents(authority, 300, "evt-cap");
    const entriesBefore = authority.getLedgerEntries();

    const limits = authority.deriveLimits(atSeconds(300));
    expect(limits.warning).toBe("both");
    expect(limits.cutoffReached).toBe(true);
    expect(limits.cutoffReasons).toEqual(["time", "spend"]);
    expect(limits.settlementState).toBe("none");
    expect(limits.evaluationAuthorized).toBe(false);
    expect(authority.getSettlementState()).toBe("none");
    expect(authority.isEvaluationAuthorized()).toBe(false);
    expect(authority.getLedgerEntries()).toEqual(entriesBefore);
    expect(authority.deriveLimits(atSeconds(300))).toEqual(limits);
  });

  it("keeps attributable in-flight spend out of the ledger and settlement", () => {
    const authority = createAuthority({
      durationMinutes: 10,
      spendCapDollars: 1,
      inFlightAttributableCents: 500,
    });
    accrueCents(authority, 10, "evt-trusted");

    expect(authority.getLedgerEntries()).toHaveLength(1);
    expect(authority.getLedgerEntries()[0].chargeCents).toBe(10);
    beginPending(authority);
    const decision = authority.settle(atSeconds(1), { usageComplete: true });

    expect(decision.state).toBe("settled");
    expect(decision.trustedSpendCents).toBe(10);
    expect(authority.deriveLimits(atSeconds(1)).trustedSpendCents).toBe(10);
    expect(authority.deriveLimits(atSeconds(1)).trustedSpendDollars).toBe(
      "$0.10",
    );
  });

  it("releases a zero-usage reservation even with in-flight spend present", () => {
    const authority = createAuthority({
      durationMinutes: 10,
      spendCapDollars: 3,
      inFlightAttributableCents: 240,
    });
    beginPending(authority);
    const decision = authority.settle(atSeconds(1), { usageComplete: true });

    expect(decision.state).toBe("released");
    expect(decision.trustedSpendCents).toBe(0);
    expect(authority.getLedgerEntries()).toEqual([]);
    expect(authority.isEvaluationAuthorized()).toBe(true);
  });
});

describe("participant-facing dollar strings", () => {
  it.each([
    [0, "$0"],
    [5, "$0.05"],
    [70, "$0.70"],
    [100, "$1"],
    [105, "$1.05"],
    [142, "$1.42"],
    [500, "$5"],
  ] as const)(
    "renders %i cents as the dollar-only string %s",
    (cents, expectedDollars) => {
      const inFlightAuthority = createAuthority({
        spendCapDollars: 5,
        inFlightAttributableCents: cents,
      });
      const inFlightLimits = inFlightAuthority.deriveLimits(START);
      expect(inFlightLimits.inFlightAttributableCents).toBe(cents);
      expect(inFlightLimits.inFlightAttributableDollars).toBe(expectedDollars);
      expect(inFlightLimits.inFlightAttributableDollars).toMatch(
        /^\$(0|[1-9]\d*)(\.\d{2})?$/,
      );

      const trustedAuthority = createAuthority({ spendCapDollars: 5 });
      if (cents > 0) accrueCents(trustedAuthority, cents, `evt-${cents}`);
      const trustedLimits = trustedAuthority.deriveLimits(START);
      expect(trustedLimits.trustedSpendCents).toBe(cents);
      expect(trustedLimits.trustedSpendDollars).toBe(expectedDollars);
      expect(trustedLimits.trustedSpendDollars).toMatch(
        /^\$(0|[1-9]\d*)(\.\d{2})?$/,
      );
    },
  );
});

describe("settlement lifecycle — begin, settle, release, terminal idempotence", () => {
  it("starts in none and rejects settle/release before beginSettlement", () => {
    const authority = createAuthority();
    expect(authority.getSettlementState()).toBe("none");
    expect(authority.isEvaluationAuthorized()).toBe(false);

    const settleDecision = authority.settle(START, { usageComplete: true });
    expect(settleDecision.ok).toBe(false);
    expect(settleDecision.error).toBe("SETTLEMENT_NOT_PENDING");
    expect(settleDecision.state).toBe("none");

    const releaseDecision = authority.releaseExplicitly(START, {
      usageComplete: true,
    });
    expect(releaseDecision.ok).toBe(false);
    expect(releaseDecision.error).toBe("SETTLEMENT_NOT_PENDING");
    expect(releaseDecision.state).toBe("none");
    expect(authority.getSettlementState()).toBe("none");
  });

  it("transitions none to pending and preserves settlementStartedAt", () => {
    const authority = createAuthority();
    const started = authority.beginSettlement(atSeconds(5));

    expect(started.ok).toBe(true);
    expect(started.state).toBe("pending");
    expect(started.reason).toBe("pending_started");
    expect(started.settlementStartedAt).toBe(atSeconds(5).toISOString());
    expect(started.decidedAt).toBeNull();
    expect(authority.getSettlementState()).toBe("pending");
    expect(authority.deriveLimits(atSeconds(5)).settlementState).toBe("pending");
    expect(authority.isEvaluationAuthorized()).toBe(false);

    const again = authority.beginSettlement(atSeconds(35));
    expect(again.ok).toBe(true);
    expect(again.state).toBe("pending");
    expect(again.settlementStartedAt).toBe(atSeconds(5).toISOString());
    expect(authority.deriveLimits(atSeconds(65)).stuckReservation).toBe(true);
  });

  it("keeps incomplete usage pending in every usage condition", () => {
    const zeroUsage = createAuthority();
    beginPending(zeroUsage, atSeconds(5));
    const zeroDecision = zeroUsage.settle(atSeconds(6), { usageComplete: false });
    expect(zeroDecision.ok).toBe(true);
    expect(zeroDecision.state).toBe("pending");
    expect(zeroDecision.reason).toBe("incomplete_usage");
    expect(zeroDecision.decidedAt).toBeNull();
    expect(zeroUsage.getSettlementState()).toBe("pending");
    expect(zeroUsage.isEvaluationAuthorized()).toBe(false);

    const withUsage = createAuthority();
    accrueCents(withUsage, 10, "evt-10");
    beginPending(withUsage, atSeconds(5));
    expect(withUsage.settle(atSeconds(6), { usageComplete: false }).state).toBe(
      "pending",
    );
    expect(withUsage.getSettlementState()).toBe("pending");

    const withDefect = createAuthority();
    rejected(
      withDefect.applyUsageEvent(eventRecord({ sessionId: "other-session" })),
      "USAGE_UNATTRIBUTABLE",
    );
    beginPending(withDefect, atSeconds(5));
    const defectDecision = withDefect.settle(atSeconds(6), {
      usageComplete: false,
    });
    expect(defectDecision.state).toBe("pending");
    expect(defectDecision.defectCount).toBe(1);
    expect(withDefect.getSettlementState()).toBe("pending");
  });

  it("releases complete zero trusted usage and authorizes evaluation", () => {
    const authority = createAuthority();
    beginPending(authority, atSeconds(5));
    const decision = authority.settle(atSeconds(7), { usageComplete: true });

    expect(decision.ok).toBe(true);
    expect(decision.state).toBe("released");
    expect(decision.reason).toBe("zero_trusted_usage");
    expect(decision.decidedAt).toBe(atSeconds(7).toISOString());
    expect(decision.trustedSpendCents).toBe(0);
    expect(decision.defectCount).toBe(0);
    expect(authority.getSettlementState()).toBe("released");
    expect(authority.isEvaluationAuthorized()).toBe(true);
    expect(authority.deriveLimits(atSeconds(7)).evaluationAuthorized).toBe(true);
  });

  it("settles complete valid trusted usage and authorizes evaluation", () => {
    const authority = createAuthority({
      durationMinutes: 10,
      spendCapDollars: 3,
    });
    accrueCents(authority, 142, "evt-142");
    beginPending(authority, atSeconds(5));
    const decision = authority.settle(atSeconds(7), { usageComplete: true });

    expect(decision.ok).toBe(true);
    expect(decision.state).toBe("settled");
    expect(decision.reason).toBe("trusted_usage");
    expect(decision.decidedAt).toBe(atSeconds(7).toISOString());
    expect(decision.trustedSpendCents).toBe(142);
    expect(authority.getSettlementState()).toBe("settled");
    expect(authority.isEvaluationAuthorized()).toBe(true);
    expect(authority.deriveLimits(atSeconds(7)).trustedSpendDollars).toBe(
      "$1.42",
    );
    expect(authority.deriveLimits(atSeconds(7)).evaluationAuthorized).toBe(true);
  });

  it("is idempotent for all terminal settlement states", () => {
    const settled = createAuthority();
    accrueCents(settled, 10, "evt-10");
    beginPending(settled, atSeconds(5));
    const settledDecision = settled.settle(atSeconds(7), {
      usageComplete: true,
    });
    const settledRetry = settled.settle(atSeconds(70), {
      usageComplete: false,
    });
    expect(settledRetry).toEqual(settledDecision);
    expect(settled.getSettlementState()).toBe("settled");
    expect(settled.settle(atSeconds(70), { usageComplete: true })).toEqual(
      settledDecision,
    );

    const released = createAuthority();
    beginPending(released, atSeconds(5));
    const releasedDecision = released.settle(atSeconds(7), {
      usageComplete: true,
    });
    expect(
      released.settle(atSeconds(70), { usageComplete: true }),
    ).toEqual(releasedDecision);
    expect(
      released.releaseExplicitly(atSeconds(70), { usageComplete: true }),
    ).toEqual(releasedDecision);

    const blocked = createAuthority();
    rejected(
      blocked.applyUsageEvent(eventRecord({ schema_version: "usage.v2" })),
      "USAGE_MALFORMED",
    );
    beginPending(blocked, atSeconds(5));
    const blockedDecision = blocked.settle(atSeconds(7), {
      usageComplete: true,
    });
    expect(blockedDecision.state).toBe("blocked_unsettled");
    expect(blocked.settle(atSeconds(70), { usageComplete: true })).toEqual(
      blockedDecision,
    );
    expect(blocked.getSettlementState()).toBe("blocked_unsettled");
    expect(blocked.isEvaluationAuthorized()).toBe(false);
  });

  it.each(["settled", "released", "blocked_unsettled"] as const)(
    "rejects late usage with SETTLEMENT_TERMINAL in %s state",
    (terminalState) => {
      const authority = createAuthority({ durationMinutes: 10 });
      if (terminalState === "settled") {
        accrueCents(authority, 10, "evt-initial");
      }
      if (terminalState === "blocked_unsettled") {
        rejected(
          authority.applyUsageEvent(
            eventRecord({ sessionId: "other-session" }),
          ),
          "USAGE_UNATTRIBUTABLE",
        );
      }
      beginPending(authority, atSeconds(5));
      const terminal = authority.settle(atSeconds(7), {
        usageComplete: true,
      });
      expect(terminal.state).toBe(terminalState);
      const entriesBefore = authority.getLedgerEntries();
      const defectsBefore = terminal.defectCount;

      const late = authority.applyUsageEvent(
        usageEvent({ providerEventId: "evt-late" }),
      );
      rejected(late, "SETTLEMENT_TERMINAL");
      expect(authority.getLedgerEntries()).toEqual(entriesBefore);
      expect(authority.getSettlementState()).toBe(terminalState);
      const after = authority.settle(atSeconds(8), { usageComplete: true });
      expect(after.state).toBe(terminalState);
      expect(after.defectCount).toBe(defectsBefore);
    },
  );

  it("rejects beginSettlement after a terminal decision", () => {
    const authority = createAuthority();
    accrueCents(authority, 10, "evt-10");
    beginPending(authority, atSeconds(5));
    const terminal = authority.settle(atSeconds(7), { usageComplete: true });

    const begunAgain = authority.beginSettlement(atSeconds(8));
    expect(begunAgain.ok).toBe(false);
    expect(begunAgain.error).toBe("SETTLEMENT_TERMINAL");
    expect(begunAgain.state).toBe("settled");
    expect(begunAgain.settlementStartedAt).toBe(terminal.settlementStartedAt);
    expect(authority.getSettlementState()).toBe("settled");
  });

  it("rejects malformed settlement requests and instants without mutation", () => {
    const authority = createAuthority();
    const invalidDate = new Date("not-a-date");
    const badRequest = { usageComplete: "yes" } as unknown as SettlementRequest;

    const invalidBegin = authority.beginSettlement(invalidDate);
    expect(invalidBegin.ok).toBe(false);
    expect(invalidBegin.error).toBe("MALFORMED_INPUT");
    expect(authority.getSettlementState()).toBe("none");

    const invalidSettle = authority.settle(START, badRequest);
    expect(invalidSettle.ok).toBe(false);
    expect(invalidSettle.error).toBe("MALFORMED_INPUT");
    expect(authority.getSettlementState()).toBe("none");

    const invalidRelease = authority.releaseExplicitly(invalidDate, {
      usageComplete: true,
    });
    expect(invalidRelease.ok).toBe(false);
    expect(invalidRelease.error).toBe("MALFORMED_INPUT");
    expect(authority.getSettlementState()).toBe("none");
  });
});

describe("releaseExplicitly — eligibility identical to zero-usage settle", () => {
  it("produces the identical released decision as zero-usage settle", () => {
    const viaSettle = createAuthority();
    const viaRelease = createAuthority();
    beginPending(viaSettle, atSeconds(5));
    beginPending(viaRelease, atSeconds(5));

    const settleDecision = viaSettle.settle(atSeconds(9), {
      usageComplete: true,
    });
    const releaseDecision = viaRelease.releaseExplicitly(atSeconds(9), {
      usageComplete: true,
    });

    expect(settleDecision.state).toBe("released");
    expect(releaseDecision).toEqual(settleDecision);
    expect(viaSettle.getSettlementState()).toBe("released");
    expect(viaRelease.getSettlementState()).toBe("released");
    expect(viaRelease.isEvaluationAuthorized()).toBe(true);
  });

  it("refuses release when usage intake is incomplete", () => {
    const authority = createAuthority();
    beginPending(authority, atSeconds(5));
    const decision = authority.releaseExplicitly(atSeconds(9), {
      usageComplete: false,
    });

    expect(decision.ok).toBe(false);
    expect(decision.error).toBe("RELEASE_NOT_ELIGIBLE");
    expect(decision.state).toBe("pending");
    expect(authority.getSettlementState()).toBe("pending");
    expect(authority.isEvaluationAuthorized()).toBe(false);
  });

  it("refuses release when trusted spend is nonzero", () => {
    const authority = createAuthority();
    accrueCents(authority, 1, "evt-1");
    beginPending(authority, atSeconds(5));
    const decision = authority.releaseExplicitly(atSeconds(9), {
      usageComplete: true,
    });

    expect(decision.ok).toBe(false);
    expect(decision.error).toBe("RELEASE_NOT_ELIGIBLE");
    expect(decision.state).toBe("pending");
    expect(authority.getSettlementState()).toBe("pending");

    const settled = authority.settle(atSeconds(10), { usageComplete: true });
    expect(settled.state).toBe("settled");
    expect(settled.trustedSpendCents).toBe(1);
  });

  it("refuses release when a usage defect exists", () => {
    const authority = createAuthority();
    rejected(
      authority.applyUsageEvent(eventRecord({ modality: "video_in" })),
      "USAGE_UNSUPPORTED",
    );
    beginPending(authority, atSeconds(5));
    const decision = authority.releaseExplicitly(atSeconds(9), {
      usageComplete: true,
    });

    expect(decision.ok).toBe(false);
    expect(decision.error).toBe("RELEASE_NOT_ELIGIBLE");
    expect(decision.state).toBe("pending");
    expect(authority.getSettlementState()).toBe("pending");

    const blocked = authority.settle(atSeconds(10), { usageComplete: true });
    expect(blocked.state).toBe("blocked_unsettled");
  });

  it("refuses release after settled or blocked terminal states", () => {
    const settled = createAuthority();
    accrueCents(settled, 10, "evt-10");
    beginPending(settled, atSeconds(5));
    settled.settle(atSeconds(7), { usageComplete: true });
    const settledRelease = settled.releaseExplicitly(atSeconds(8), {
      usageComplete: true,
    });
    expect(settledRelease.ok).toBe(false);
    expect(settledRelease.error).toBe("RELEASE_NOT_ELIGIBLE");
    expect(settledRelease.state).toBe("settled");
    expect(settled.isEvaluationAuthorized()).toBe(true);

    const blocked = createAuthority();
    rejected(
      blocked.applyUsageEvent(eventRecord({ sessionId: "other-session" })),
      "USAGE_UNATTRIBUTABLE",
    );
    beginPending(blocked, atSeconds(5));
    blocked.settle(atSeconds(7), { usageComplete: true });
    const blockedRelease = blocked.releaseExplicitly(atSeconds(8), {
      usageComplete: true,
    });
    expect(blockedRelease.ok).toBe(false);
    expect(blockedRelease.error).toBe("RELEASE_NOT_ELIGIBLE");
    expect(blockedRelease.state).toBe("blocked_unsettled");
    expect(blocked.isEvaluationAuthorized()).toBe(false);
  });
});

describe("stuck-reservation detection", () => {
  it("flags zero-trusted pending settlement at exactly 60 seconds", () => {
    const authority = createAuthority();
    beginPending(authority, atSeconds(5));

    expect(STUCK_RESERVATION_THRESHOLD_MS).toBe(60_000);
    expect(
      authority.detectStuckReservation(
        new Date(atSeconds(5).getTime() + 59_999),
      ),
    ).toBe(false);
    expect(
      authority.detectStuckReservation(atSeconds(65)),
    ).toBe(true);
    expect(authority.deriveLimits(atSeconds(65)).stuckReservation).toBe(true);
    expect(
      authority.deriveLimits(
        new Date(atSeconds(5).getTime() + 59_999),
      ).stuckReservation,
    ).toBe(false);
  });

  it("flags pending settlement at 60 seconds regardless of trusted usage", () => {
    const withUsage = createAuthority();
    accrueCents(withUsage, 250, "evt-250");
    beginPending(withUsage, atSeconds(5));
    expect(withUsage.detectStuckReservation(atSeconds(65))).toBe(true);
    expect(withUsage.deriveLimits(atSeconds(65)).stuckReservation).toBe(true);

    const withDefect = createAuthority();
    rejected(
      withDefect.applyUsageEvent(eventRecord({ schema_version: "usage.v2" })),
      "USAGE_MALFORMED",
    );
    beginPending(withDefect, atSeconds(5));
    expect(withDefect.detectStuckReservation(atSeconds(65))).toBe(true);
  });

  it("does not flag reservations that are none or terminal", () => {
    const noneState = createAuthority();
    expect(noneState.detectStuckReservation(atSeconds(600))).toBe(false);
    expect(noneState.deriveLimits(atSeconds(600)).stuckReservation).toBe(false);

    const settled = createAuthority();
    accrueCents(settled, 10, "evt-10");
    beginPending(settled, atSeconds(5));
    settled.settle(atSeconds(7), { usageComplete: true });
    expect(settled.detectStuckReservation(atSeconds(600))).toBe(false);
    expect(settled.deriveLimits(atSeconds(600)).stuckReservation).toBe(false);

    const released = createAuthority();
    beginPending(released, atSeconds(5));
    released.settle(atSeconds(7), { usageComplete: true });
    expect(released.detectStuckReservation(atSeconds(600))).toBe(false);

    const blocked = createAuthority();
    rejected(
      blocked.applyUsageEvent(eventRecord({ sessionId: "other-session" })),
      "USAGE_UNATTRIBUTABLE",
    );
    beginPending(blocked, atSeconds(5));
    blocked.settle(atSeconds(7), { usageComplete: true });
    expect(blocked.detectStuckReservation(atSeconds(600))).toBe(false);
  });
});

describe("determinism and evaluation gating", () => {
  it("uses only injected instants and produces identical repeated limit states", () => {
    const nowSpy = vi.spyOn(Date, "now");
    try {
      const authority = createAuthority({
        durationMinutes: 10,
        spendCapDollars: 3,
        inFlightAttributableCents: 80,
      });
      accepted(
        authority.applyUsageEvent(
          usageEvent({
            providerEventId: "evt-det",
            tariffId: "tariff_unit",
            quantity: 160,
          }),
        ),
      );
      const first = authority.deriveLimits(atSeconds(480));
      const second = authority.deriveLimits(atSeconds(480));
      expect(first).toEqual(second);
      expect(first.warning).toBe("both");
      expect(first.cutoffReached).toBe(false);

      beginPending(authority, atSeconds(481));
      expect(authority.detectStuckReservation(atSeconds(541))).toBe(true);
      const settled = authority.settle(atSeconds(542), {
        usageComplete: true,
      });
      expect(settled.state).toBe("settled");
      expect(nowSpy).not.toHaveBeenCalled();
    } finally {
      nowSpy.mockRestore();
    }
  });

  it("authorizes evaluation only for settled or released terminal states", () => {
    const none = createAuthority();
    expect(none.isEvaluationAuthorized()).toBe(false);

    const pending = createAuthority();
    beginPending(pending, atSeconds(5));
    expect(pending.isEvaluationAuthorized()).toBe(false);
    expect(pending.deriveLimits(atSeconds(5)).evaluationAuthorized).toBe(false);

    const settled = createAuthority();
    accrueCents(settled, 1, "evt-1");
    beginPending(settled, atSeconds(5));
    settled.settle(atSeconds(6), { usageComplete: true });
    expect(settled.isEvaluationAuthorized()).toBe(true);

    const released = createAuthority();
    beginPending(released, atSeconds(5));
    released.settle(atSeconds(6), { usageComplete: true });
    expect(released.isEvaluationAuthorized()).toBe(true);

    const blocked = createAuthority();
    rejected(
      blocked.applyUsageEvent(eventRecord({ modality: "video_in" })),
      "USAGE_UNSUPPORTED",
    );
    beginPending(blocked, atSeconds(5));
    blocked.settle(atSeconds(6), { usageComplete: true });
    expect(blocked.isEvaluationAuthorized()).toBe(false);
    expect(blocked.deriveLimits(atSeconds(6)).evaluationAuthorized).toBe(false);
  });

  it("keeps LimitState free of relay or session-phase mutation fields", () => {
    const authority = createAuthority();
    const limits: LimitState = authority.deriveLimits(atSeconds(300));
    expect(limits.cutoffReached).toBe(true);
    expect(Object.keys(limits).sort()).toEqual(
      [
        "cutoffReached",
        "cutoffReasons",
        "durationSeconds",
        "elapsedSeconds",
        "evaluationAuthorized",
        "inFlightAttributableCents",
        "inFlightAttributableDollars",
        "reservationCents",
        "settlementState",
        "spendCapCents",
        "spendCapDollars",
        "stuckReservation",
        "trustedSpendCents",
        "trustedSpendDollars",
        "warning",
      ].sort(),
    );
    expect(authority.getSettlementState()).toBe("none");
  });
});
