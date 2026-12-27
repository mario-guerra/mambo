/**
 * Semantic alert card (C1 presentational views).
 *
 * Rose tone marks blocked/revoked/expired/denied/unavailable/failed surfaces;
 * amber tone marks warning/cutoff/connection-lost surfaces. The card renders
 * only the supplied `NextAction` values and forwards clicks to the supplied
 * callback.
 */

"use client";

import type { NextAction } from "../../lib/contracts";
import { nextActionLabel, normalizeNextActions } from "./labels";

export type AlertTone = "rose" | "amber";

export interface AlertCardProps {
  tone: AlertTone;
  role: "alert" | "status";
  ariaLive: "assertive" | "polite";
  state: string;
  title: string;
  message: string;
  nextActions?: readonly NextAction[];
  onNextAction?: (action: NextAction) => void;
}

const TONE_CLASSES: Record<
  AlertTone,
  { card: string; title: string; body: string; button: string }
> = {
  rose: {
    card: "rounded-xl border border-rose-200 bg-rose-50 p-5 text-rose-900",
    title: "text-base font-semibold text-rose-800",
    body: "mt-1 text-sm text-rose-700",
    button:
      "rounded-lg border border-rose-300 bg-white px-3 py-1.5 text-sm font-medium text-rose-800 hover:bg-rose-100 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-rose-500",
  },
  amber: {
    card: "rounded-xl border border-amber-200 bg-amber-50 p-5 text-amber-900",
    title: "text-base font-semibold text-amber-800",
    body: "mt-1 text-sm text-amber-700",
    button:
      "rounded-lg border border-amber-300 bg-white px-3 py-1.5 text-sm font-medium text-amber-800 hover:bg-amber-100 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-amber-500",
  },
};

export function AlertCard({
  tone,
  role,
  ariaLive,
  state,
  title,
  message,
  nextActions,
  onNextAction,
}: AlertCardProps) {
  const actions = normalizeNextActions(nextActions);
  const classes = TONE_CLASSES[tone];
  return (
    <div
      role={role}
      aria-live={ariaLive}
      data-state={state}
      data-tone={tone}
      className={classes.card}
    >
      <p className={classes.title}>{title}</p>
      <p className={classes.body}>{message}</p>
      {actions.length > 0 ? (
        <ul className="mt-3 flex flex-wrap gap-2">
          {actions.map((action) => (
            <li key={action}>
              <button
                type="button"
                data-next-action={action}
                onClick={
                  onNextAction === undefined
                    ? undefined
                    : () => onNextAction(action)
                }
                className={classes.button}
              >
                {nextActionLabel(action)}
              </button>
            </li>
          ))}
        </ul>
      ) : null}
    </div>
  );
}
