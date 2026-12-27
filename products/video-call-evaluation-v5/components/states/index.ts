/**
 * Shared presentational state surface public exports (C1).
 */

export { AlertCard } from "./AlertCard";
export type { AlertCardProps, AlertTone } from "./AlertCard";
export { SourceBadge } from "./SourceBadge";
export type { SourceBadgeProps } from "./SourceBadge";
export {
  AMBER_STATE_SURFACES,
  ROSE_STATE_SURFACES,
  STATE_SURFACE_DEFINITIONS,
  StateView,
} from "./StateViews";
export type {
  AmberStateSurface,
  RoseStateSurface,
  StateSurface,
  StateSurfaceDefinition,
  StateViewProps,
} from "./StateViews";
export { formatCentsAsDollars, formatClockSeconds } from "./format";
export {
  EVIDENCE_KIND_LABELS,
  NEXT_ACTION_LABELS,
  PHASE_LABELS,
  REPORT_ITEM_KIND_CLASSES,
  REPORT_ITEM_KIND_LABELS,
  SOURCE_KIND_LABELS,
  SOURCE_STATE_BADGE_CLASSES,
  SOURCE_STATE_LABELS,
  WARNING_REASON_LABELS,
  evidenceKindLabel,
  isSourceState,
  nextActionLabel,
  normalizeNextActions,
  phaseLabel,
  reportItemKindClass,
  reportItemKindLabel,
  sourceKindLabel,
  sourceStateBadgeClass,
  sourceStateLabel,
  warningReasonLabel,
} from "./labels";
