/**
 * Closed-enum display labels shared by the presentational views (C1).
 *
 * Every mapping is keyed by a contract enum imported verbatim from
 * `lib/contracts/index.ts` so a contract enum change fails compilation here
 * instead of drifting silently. Lookups tolerate unknown runtime values by
 * returning a neutral fallback instead of throwing.
 */

import {
  EVIDENCE_KINDS,
  NEXT_ACTIONS,
  PHASES,
  REPORT_ITEM_KINDS,
  SOURCE_KINDS,
  SOURCE_STATES,
} from "../../lib/contracts";
import type {
  EvidenceKind,
  NextAction,
  Phase,
  ReportItemKind,
  SourceKind,
  SourceState,
  WarningReason,
} from "../../lib/contracts";

export const SOURCE_KIND_LABELS: Record<SourceKind, string> = {
  microphone: "Microphone",
  camera: "Camera",
  screen: "Screen",
};

export const SOURCE_STATE_LABELS: Record<SourceState, string> = {
  not_requested: "Not requested",
  requesting: "Requesting",
  active: "Active",
  denied: "Denied",
  ended: "Ended",
  unavailable: "Unavailable",
  blocked: "Blocked",
};

export const SOURCE_STATE_BADGE_CLASSES: Record<SourceState, string> = {
  not_requested: "border-slate-200 bg-slate-100 text-slate-700",
  requesting: "border-sky-200 bg-sky-100 text-sky-800",
  active: "border-emerald-200 bg-emerald-100 text-emerald-800",
  denied: "border-rose-200 bg-rose-100 text-rose-800",
  ended: "border-slate-200 bg-slate-100 text-slate-700",
  unavailable: "border-rose-200 bg-rose-100 text-rose-800",
  blocked: "border-rose-200 bg-rose-100 text-rose-800",
};

export const PHASE_LABELS: Record<Phase, string> = {
  created: "Created",
  active: "Active",
  ending: "Ending",
  settling: "Settling",
  settled: "Settled",
  released: "Released",
  evaluation_authorized: "Evaluation authorized",
  evaluating: "Evaluating",
  evaluation_failed: "Evaluation failed",
  report_ready: "Report ready",
  expired: "Expired",
  blocked: "Blocked",
};

export const WARNING_REASON_LABELS: Record<WarningReason, string> = {
  none: "No warning threshold reached",
  time_80: "Time warning: 80% of the selected duration has elapsed",
  spend_80: "Spend warning: 80% of the selected spend cap has been reached",
  both: "Time and spend warning: 80% thresholds reached",
};

export const NEXT_ACTION_LABELS: Record<NextAction, string> = {
  review_disclosure: "Review disclosure",
  recheck_readiness: "Recheck readiness",
  recover_session: "Recover session",
  enable_microphone: "Enable microphone",
  select_optional_source: "Select optional source",
  end_session: "End session",
  retry_evaluation: "Retry evaluation",
  view_report: "View report",
  return_to_setup: "Return to setup",
  none: "No action",
};

export const REPORT_ITEM_KIND_LABELS: Record<ReportItemKind, string> = {
  observation: "Observation",
  coaching: "Coaching",
  next_action: "Next action",
};

export const REPORT_ITEM_KIND_CLASSES: Record<ReportItemKind, string> = {
  observation: "border-slate-200 bg-slate-100 text-slate-700",
  coaching: "border-indigo-200 bg-indigo-50 text-indigo-800",
  next_action: "border-emerald-200 bg-emerald-50 text-emerald-800",
};

export const EVIDENCE_KIND_LABELS: Record<EvidenceKind, string> = {
  statement_summary: "Statement summary",
  lifecycle_event: "Lifecycle event",
  interview_event: "Interview event",
  transmitted_visual_observation: "Transmitted visual observation",
};

const UNKNOWN_SOURCE_STATE_CLASS =
  "border-slate-200 bg-slate-100 text-slate-700";

export function isSourceState(value: unknown): value is SourceState {
  return (
    typeof value === "string" &&
    (SOURCE_STATES as readonly string[]).includes(value)
  );
}

export function sourceKindLabel(kind: SourceKind): string {
  return (SOURCE_KINDS as readonly string[]).includes(kind)
    ? SOURCE_KIND_LABELS[kind]
    : "Capture source";
}

export function sourceStateLabel(state: SourceState): string {
  return isSourceState(state) ? SOURCE_STATE_LABELS[state] : "Unknown";
}

export function sourceStateBadgeClass(state: SourceState): string {
  return isSourceState(state)
    ? SOURCE_STATE_BADGE_CLASSES[state]
    : UNKNOWN_SOURCE_STATE_CLASS;
}

export function phaseLabel(phase: Phase): string {
  return (PHASES as readonly string[]).includes(phase)
    ? PHASE_LABELS[phase]
    : "Unknown phase";
}

export function warningReasonLabel(reason: WarningReason): string {
  return Object.prototype.hasOwnProperty.call(WARNING_REASON_LABELS, reason)
    ? WARNING_REASON_LABELS[reason]
    : "Usage warning";
}

export function reportItemKindLabel(kind: ReportItemKind): string {
  return (REPORT_ITEM_KINDS as readonly string[]).includes(kind)
    ? REPORT_ITEM_KIND_LABELS[kind]
    : "Unknown kind";
}

export function reportItemKindClass(kind: ReportItemKind): string {
  return (REPORT_ITEM_KINDS as readonly string[]).includes(kind)
    ? REPORT_ITEM_KIND_CLASSES[kind]
    : UNKNOWN_SOURCE_STATE_CLASS;
}

export function evidenceKindLabel(kind: EvidenceKind): string {
  return (EVIDENCE_KINDS as readonly string[]).includes(kind)
    ? EVIDENCE_KIND_LABELS[kind]
    : "Unknown evidence";
}

/**
 * Returns only the supplied `NextAction` values, dropping `none`, unknown
 * runtime values, and duplicates while preserving first-seen order.
 */
export function normalizeNextActions(
  actions: readonly NextAction[] | undefined,
): NextAction[] {
  if (actions === undefined) {
    return [];
  }
  const seen = new Set<NextAction>();
  const normalized: NextAction[] = [];
  for (const action of actions) {
    if (action === "none") {
      continue;
    }
    if (!(NEXT_ACTIONS as readonly string[]).includes(action)) {
      continue;
    }
    if (seen.has(action)) {
      continue;
    }
    seen.add(action);
    normalized.push(action);
  }
  return normalized;
}

export function nextActionLabel(action: NextAction): string {
  return Object.prototype.hasOwnProperty.call(NEXT_ACTION_LABELS, action)
    ? NEXT_ACTION_LABELS[action]
    : "Unavailable action";
}
