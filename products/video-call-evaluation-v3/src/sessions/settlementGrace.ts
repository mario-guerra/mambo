/**
 * Configured settlement-grace source
 * (MAMBO-69249-04-01 Technical step 5: "evaluate selected session
 * duration plus configured settlement grace using server time").
 *
 * No operator-stated settlement-grace number exists anywhere in
 * `docs/tickets/01a272c9-1aaa-7d78-a58d-8a4c3962b161/MAMBO-69249-04.md` or
 * `spec.md` (unlike the MAMBO-69249-02 `verify.ts` constants, which cite
 * an exact operator-stated NFR/FR number each): this member therefore
 * commits a single, explicit, conservatively small constant as this
 * product's first settlement-grace configuration, chosen consistent with
 * `spec.md`'s "Timeout policy" row (relay heartbeat <= 15 seconds; session
 * mutation <= 10 seconds) so a session's end-of-interview settlement
 * window comfortably exceeds one heartbeat interval. This is a recorded
 * implementation default, not a fabricated "operator-stated" fact, and is
 * exported as the single source of truth so a later operator-held policy
 * can replace it without touching any call site.
 */
export const CONFIGURED_SETTLEMENT_GRACE_SECONDS = 30;

export function loadConfiguredSettlementGraceSeconds(): number {
  return CONFIGURED_SETTLEMENT_GRACE_SECONDS;
}
