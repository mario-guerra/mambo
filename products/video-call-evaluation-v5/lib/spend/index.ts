/**
 * Rehearsal v5 — spend module public surface (MAMBO-57569-03-F2).
 *
 * Exports the tariff-dated ledger, the internal usage sink, the pure limit
 * evaluator, and the dated tariff registry port. Contract symbols
 * (`ProviderUsageEvent`, `LedgerEntry`, `UsageSink`, `WarningReason`,
 * `LimitState`, `IntegerCents`, `Modality`) are imported verbatim from
 * `lib/contracts`; no seam type is redeclared here.
 */

export {
  InMemoryTariffRegistry,
  isIsoCalendarDate,
} from "./tariff";
export type { TariffLookup, TariffRecord, TariffRegistry } from "./tariff";
export {
  SPEND_LEDGER_REJECTION_REASONS,
  SpendLedger,
  SpendLedgerError,
  ceilChargeToIntegerCents,
  ceilRational,
  isSpendLedgerError,
  usdChargeToExactCents,
} from "./ledger";
export type {
  ExactRational,
  SpendLedgerOptions,
  SpendLedgerRejectionReason,
  SpendTotals,
} from "./ledger";
export { SpendUsageSink } from "./usage-sink";
export { evaluateLimits } from "./limits";
export type { LimitEvaluation, LimitEvaluationInput } from "./limits";
