/**
 * Truthful state surfaces (C1 presentational views).
 *
 * Rose alert cards represent blocked, revoked, expired, denied, unavailable,
 * and failed states. Amber cards represent warning, cutoff, and
 * connection-lost states. Each surface renders only the `NextAction` values
 * supplied by its caller.
 */

import type { NextAction } from "../../lib/contracts";
import { AlertCard, type AlertTone } from "./AlertCard";

export const ROSE_STATE_SURFACES = [
  "blocked",
  "revoked",
  "expired",
  "denied",
  "unavailable",
  "failed",
] as const;
export type RoseStateSurface = (typeof ROSE_STATE_SURFACES)[number];

export const AMBER_STATE_SURFACES = [
  "warning",
  "cutoff",
  "connection_lost",
] as const;
export type AmberStateSurface = (typeof AMBER_STATE_SURFACES)[number];

export type StateSurface = RoseStateSurface | AmberStateSurface;

export interface StateSurfaceDefinition {
  tone: AlertTone;
  role: "alert" | "status";
  ariaLive: "assertive" | "polite";
  title: string;
  message: string;
}

export const STATE_SURFACE_DEFINITIONS: Record<
  StateSurface,
  StateSurfaceDefinition
> = {
  blocked: {
    tone: "rose",
    role: "alert",
    ariaLive: "assertive",
    title: "Session blocked",
    message: "This session is blocked and cannot continue. Use only the supplied next actions.",
  },
  revoked: {
    tone: "rose",
    role: "alert",
    ariaLive: "assertive",
    title: "Authorization revoked",
    message: "Session authorization was revoked. Capture and relay have stopped.",
  },
  expired: {
    tone: "rose",
    role: "alert",
    ariaLive: "assertive",
    title: "Session expired",
    message: "This session or its retained records have expired and cannot be recovered.",
  },
  denied: {
    tone: "rose",
    role: "alert",
    ariaLive: "assertive",
    title: "Permission denied",
    message: "Browser capture permission was denied for the requested source.",
  },
  unavailable: {
    tone: "rose",
    role: "alert",
    ariaLive: "assertive",
    title: "Source unavailable",
    message: "The requested capture source is unavailable.",
  },
  failed: {
    tone: "rose",
    role: "alert",
    ariaLive: "assertive",
    title: "Operation failed",
    message: "The operation did not complete. No success is implied.",
  },
  warning: {
    tone: "amber",
    role: "status",
    ariaLive: "polite",
    title: "Usage warning",
    message: "Elapsed time or trusted spend has reached 80% of the selected bound.",
  },
  cutoff: {
    tone: "amber",
    role: "alert",
    ariaLive: "assertive",
    title: "Session cutoff",
    message: "The selected duration or spend cap was reached. Capture and relay have stopped.",
  },
  connection_lost: {
    tone: "amber",
    role: "alert",
    ariaLive: "assertive",
    title: "Connection lost",
    message: "The provider connection was lost. Capture and relay have stopped.",
  },
};

export interface StateViewProps {
  surface: StateSurface;
  title?: string;
  message?: string;
  nextActions?: readonly NextAction[];
  onNextAction?: (action: NextAction) => void;
}

export function StateView({
  surface,
  title,
  message,
  nextActions,
  onNextAction,
}: StateViewProps) {
  const definition =
    STATE_SURFACE_DEFINITIONS[surface] ?? STATE_SURFACE_DEFINITIONS.blocked;
  return (
    <AlertCard
      tone={definition.tone}
      role={definition.role}
      ariaLive={definition.ariaLive}
      state={surface}
      title={title ?? definition.title}
      message={message ?? definition.message}
      nextActions={nextActions}
      onNextAction={onNextAction}
    />
  );
}
