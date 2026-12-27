/**
 * Per-source status badge (C1 presentational views).
 *
 * The badge echoes the supplied `SourceState` verbatim through `data-source-state`
 * and a label/tone mapping, so a source is never presented as active unless the
 * supplied authoritative state is `active`.
 */

import type { SourceKind, SourceState } from "../../lib/contracts";
import {
  sourceKindLabel,
  sourceStateBadgeClass,
  sourceStateLabel,
} from "./labels";

export interface SourceBadgeProps {
  sourceKind: SourceKind;
  state: SourceState;
}

export function SourceBadge({ sourceKind, state }: SourceBadgeProps) {
  return (
    <span
      data-source={sourceKind}
      data-source-state={state}
      className={`inline-flex items-center rounded-full border px-2.5 py-0.5 text-xs font-medium ${sourceStateBadgeClass(state)}`}
    >
      {sourceKindLabel(sourceKind)}: {sourceStateLabel(state)}
    </span>
  );
}
