/**
 * Rehearsal v5 — internal provider usage sink (MAMBO-57569-03-F2).
 *
 * Implements the frozen `UsageSink` seam from `lib/contracts/index.ts`:
 * `accept(event: ProviderUsageEvent): Promise<LedgerEntry>`. The sink is
 * server-internal only: no HTTP route exposes it, and the browser is never a
 * usage authority. Events originate from server-observed provider transport
 * observation and are ingested into the tariff-dated spend ledger.
 *
 * Rejected events (malformed, future-dated, unsupported tariff, or
 * unattributable) reject the returned promise and leave the session's
 * reservation unsettled so evaluation stays blocked.
 */

import type { LedgerEntry, ProviderUsageEvent, UsageSink } from "../contracts";
import type { SpendLedger } from "./ledger";

/** Server-internal usage sink writing accepted events into the spend ledger. */
export class SpendUsageSink implements UsageSink {
  readonly #ledger: SpendLedger;

  constructor(ledger: SpendLedger) {
    if (
      typeof ledger !== "object" ||
      ledger === null ||
      typeof ledger.accept !== "function"
    ) {
      throw new TypeError("SpendUsageSink requires a SpendLedger");
    }
    this.#ledger = ledger;
  }

  async accept(event: ProviderUsageEvent): Promise<LedgerEntry> {
    return this.#ledger.accept(event);
  }
}
