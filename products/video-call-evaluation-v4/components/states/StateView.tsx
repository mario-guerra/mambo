/**
 * VERIFIED-FACTS — MAMBO-4752-11-F1 (C10 failure/lifecycle state surfaces
 * and source-state truthfulness).
 *
 * Facts read from the pinned-base tree f7728a8 before authoring this module:
 *
 * - Shared closed vocabularies: `lib/contracts/index.ts:134-141`
 *   (`SourceState`: `not_requested | requesting | active | denied | ended |
 *   unavailable | blocked`), `:24-36` (`ReadinessReason`), `:38-55`
 *   (`ReadinessDecision`, with `reasonCodes` at `:43`), and `:248-277`
 *   (`ErrorCode`, including `RECOVERY_AUTH_INVALID` at `:260` and
 *   `RECOVERY_RATE_LIMITED` at `:261`). `lib/capture/sourceManager.ts:70`
 *   re-exports the same `SourceState` union used by C9.
 * - Evaluation retry ceiling: `lib/session/lifecycle.ts:35`
 *   (`DEFAULT_MAX_EVALUATION_RETRIES = 2`) and the authoritative transition
 *   table at `docs/tickets/01a2a98d-6aac-7612-868b-8798da0bc650/spec.md:355-356`
 *   (`retry_evaluation` legal for `retryCount < 2`; rejected at
 *   `retryCount === 2`). The retry guard below fails closed when the supplied
 *   count is missing, negative, fractional, or at/above the ceiling.
 * - Surface requirements: `docs/tickets/01a2a98d-6aac-7612-868b-8798da0bc650/spec.md:52`
 *   (F-17: eleven distinct truthful states with only valid next actions),
 *   `:226` (C10), and `:345-357` (cutoff, unsettled, evaluation, expiry
 *   transitions); `docs/epics/MAMBO-E-03-rehearsal-v4.md:242` (AC-21) and
 *   `:155,157,161` (INV-02, INV-04, INV-08).
 * - `components/states/` and `components/views.test.tsx` are absent at the
 *   pinned base (`find components` showed only `components/capture`); this
 *   module and its suite are created in this take.
 * - `.lockedfiles:5-18` protects none of `components/**` or
 *   `vitest.config.ts`; no locked file is touched.
 *
 * This component is presentational: every rendered title, explanation,
 * reason code, timestamp, retry count, error code, and next action is derived
 * only from the supplied `FailureSurface` and its authoritative payloads. It
 * never calls a server, reads a clock, or invents a lifecycle phase.
 */

"use client";

import type {
  ErrorCode,
  ReadinessDecision,
  ReadinessReason,
  SourceState,
} from "../../lib/contracts";

/** Capture sources that can produce a permission or availability surface. */
export type SurfaceSourceKind = "microphone" | "camera" | "screen";

/** Recovery rejection codes consumed by the `recovery_rejected` surface. */
export type RecoveryRejectionCode = Extract<
  ErrorCode,
  "RECOVERY_AUTH_INVALID" | "RECOVERY_RATE_LIMITED"
>;

/** Closed union of action identifiers a state surface may expose. */
export type NextActionKind =
  | "retry_source"
  | "retry_connection"
  | "retry_recovery"
  | "retry_evaluation"
  | "leave"
  | "start_new_rehearsal";

/**
 * The eleven declared failure/lifecycle surfaces. Each variant carries only
 * the authoritative state the surface needs to render truthfully; the
 * discriminant is `surface`.
 */
export type FailureSurface =
  | {
      readonly surface: "permission_denied";
      readonly source: SurfaceSourceKind;
    }
  | {
      readonly surface: "device_unavailable";
      readonly source: SurfaceSourceKind;
    }
  | {
      readonly surface: "provider_blocked";
      readonly readiness: ReadinessDecision;
    }
  | {
      readonly surface: "revoked";
    }
  | {
      readonly surface: "expiry";
      readonly expiresAt?: string;
    }
  | {
      readonly surface: "connection_lost";
    }
  | {
      readonly surface: "cutoff";
      readonly trigger?: "time" | "spend";
    }
  | {
      readonly surface: "unsettled_usage";
    }
  | {
      readonly surface: "recovery_rejected";
      readonly errorCode: RecoveryRejectionCode;
    }
  | {
      readonly surface: "evaluation_failed";
      readonly retryCount: number;
    }
  | {
      readonly surface: "expired_report";
      readonly expiresAt?: string;
    };

/** Truthful participant-facing label for one `SourceState` value. */
export type SourceStateLabel = {
  readonly label: string;
  readonly isActive: boolean;
};

const SOURCE_STATE_LABELS: Readonly<Record<SourceState, SourceStateLabel>> =
  Object.freeze({
    not_requested: Object.freeze({ label: "Not requested", isActive: false }),
    requesting: Object.freeze({ label: "Requesting", isActive: false }),
    active: Object.freeze({ label: "Active", isActive: true }),
    denied: Object.freeze({ label: "Denied", isActive: false }),
    ended: Object.freeze({ label: "Ended", isActive: false }),
    unavailable: Object.freeze({ label: "Unavailable", isActive: false }),
    blocked: Object.freeze({ label: "Blocked", isActive: false }),
  });

const UNKNOWN_SOURCE_STATE_LABEL: SourceStateLabel = Object.freeze({
  label: "Unknown",
  isActive: false,
});

/**
 * Exported mapping from a `SourceState` to its participant-facing label and
 * whether it may be presented as active. Only `active` is ever active; every
 * other declared state and any unrecognized runtime value fail closed to
 * `isActive: false`.
 */
export function sourceStateLabel(state: SourceState): SourceStateLabel {
  const label: SourceStateLabel | undefined = SOURCE_STATE_LABELS[state];
  if (label === undefined) {
    return UNKNOWN_SOURCE_STATE_LABEL;
  }
  return label;
}

const READINESS_REASON_COPY: Readonly<Record<ReadinessReason, string>> =
  Object.freeze({
    READINESS_SUPPORTED:
      "The provider readiness verification reports the provider as supported.",
    SIG_INVALID:
      "The provider readiness verification signature could not be validated.",
    BINDING_MISMATCH:
      "The provider readiness verification does not match this deployment's binding.",
    PRIVACY_POSTURE_UNSUPPORTED:
      "The provider privacy posture is not supported for this rehearsal.",
    CAPABILITY_UNSUPPORTED:
      "A required provider capability is not supported.",
    ISSUE_TIME_FUTURE_SKEW:
      "The provider readiness verification was issued further in the future than permitted.",
    AGE_EXCEEDS_24H:
      "The provider readiness verification is older than the permitted 24 hours.",
    EXPIRY_INSUFFICIENT: "The provider readiness verification has expired.",
    WINDOW_EXCEEDS_REMAINING_FRESHNESS:
      "The remaining readiness freshness does not cover the selected duration plus settlement grace.",
    REVOKED: "The provider readiness verification has been revoked.",
    CONFIG_UNVERIFIABLE:
      "The provider configuration could not be verified.",
    MALFORMED_INPUT: "The readiness input was malformed.",
  });

function readinessReasonText(reason: ReadinessReason): string {
  const copy: string | undefined = READINESS_REASON_COPY[reason];
  if (copy === undefined) {
    return `Unrecognized readiness reason code: ${String(reason)}.`;
  }
  return copy;
}

const NEXT_ACTION_LABELS: Readonly<Record<NextActionKind, string>> =
  Object.freeze({
    retry_source: "Retry source access",
    retry_connection: "Retry connection",
    retry_recovery: "Retry recovery",
    retry_evaluation: "Retry evaluation",
    leave: "Leave",
    start_new_rehearsal: "Start a new rehearsal",
  });

/** Authoritative evaluation retry ceiling (`lifecycle.ts:35`). */
const EVALUATION_RETRY_LIMIT = 2;

type SurfaceDetail = {
  readonly text: string;
  readonly code?: string;
};

type SurfaceAction = {
  readonly kind: NextActionKind;
  readonly label: string;
};

type SurfaceContent = {
  readonly title: string;
  readonly description: string;
  readonly details: readonly SurfaceDetail[];
  readonly actions: readonly SurfaceAction[];
};

function action(kind: NextActionKind, label?: string): SurfaceAction {
  return { kind, label: label ?? NEXT_ACTION_LABELS[kind] };
}

function isSurfaceSourceKind(value: unknown): value is SurfaceSourceKind {
  return value === "microphone" || value === "camera" || value === "screen";
}

function isNonEmptyString(value: unknown): value is string {
  return typeof value === "string" && value.trim().length > 0;
}

function expiryDetail(expiresAt: unknown): readonly SurfaceDetail[] {
  if (!isNonEmptyString(expiresAt)) {
    return [];
  }
  return [{ text: `Expired at ${expiresAt.trim()}.` }];
}

function resolveSurface(surface: FailureSurface): SurfaceContent {
  switch (surface.surface) {
    case "permission_denied": {
      const source = isSurfaceSourceKind(surface.source)
        ? surface.source
        : null;
      return {
        title: "Device permission denied",
        description:
          source === null
            ? "Permission for a capture source was denied; capture is not active."
            : `Permission for the ${source} was denied; ${source} capture is not active.`,
        details: [
          {
            text: `Source state: ${sourceStateLabel("denied").label}`,
          },
        ],
        actions:
          source === null
            ? [action("leave")]
            : [
                action("retry_source", `Retry ${source} access`),
                action("leave"),
              ],
      };
    }
    case "device_unavailable": {
      const source = isSurfaceSourceKind(surface.source)
        ? surface.source
        : null;
      return {
        title: "Device unavailable",
        description:
          source === null
            ? "A capture source is unavailable; capture is not active."
            : `The ${source} is unavailable; ${source} capture is not active.`,
        details: [
          {
            text: `Source state: ${sourceStateLabel("unavailable").label}`,
          },
        ],
        actions:
          source === null
            ? [action("leave")]
            : [
                action("retry_source", `Retry ${source} access`),
                action("leave"),
              ],
      };
    }
    case "provider_blocked": {
      const reasonCodes = Array.isArray(surface.readiness?.reasonCodes)
        ? surface.readiness.reasonCodes
        : [];
      const details: SurfaceDetail[] =
        reasonCodes.length === 0
          ? [
              {
                text: "No readiness reason code was supplied by the authoritative readiness decision.",
              },
            ]
          : reasonCodes.map((reason) => ({
              text: readinessReasonText(reason),
              code: String(reason),
            }));
      return {
        title: "Provider readiness blocked",
        description:
          "Capture is not available because provider readiness verification is blocked.",
        details,
        actions: [action("leave")],
      };
    }
    case "revoked":
      return {
        title: "Authorization revoked",
        description:
          "Provider or session authorization has been revoked; capture is no longer permitted.",
        details: [],
        actions: [action("leave")],
      };
    case "expiry":
      return {
        title: "Session expired",
        description:
          "This session has expired and cannot be resumed.",
        details: expiryDetail(surface.expiresAt),
        actions: [action("start_new_rehearsal"), action("leave")],
      };
    case "connection_lost":
      return {
        title: "Connection lost",
        description:
          "The connection to the session authority was lost. Retry the connection or leave; no lifecycle state is inferred.",
        details: [],
        actions: [action("retry_connection"), action("leave")],
      };
    case "cutoff": {
      let description =
        "The session cutoff was reached; capture and relay have stopped.";
      if (surface.trigger === "time") {
        description =
          "The session duration limit was reached; capture and relay have stopped.";
      } else if (surface.trigger === "spend") {
        description =
          "The session spend cap was reached; capture and relay have stopped.";
      }
      const details: readonly SurfaceDetail[] =
        surface.trigger === "time" || surface.trigger === "spend"
          ? [{ text: `Cutoff trigger: ${surface.trigger}.` }]
          : [];
      return {
        title: "Session cutoff reached",
        description,
        details,
        actions: [action("leave")],
      };
    }
    case "unsettled_usage":
      return {
        title: "Usage could not be settled",
        description:
          "Usage for this session could not be settled. No evaluation will be produced and this session cannot be resolved in the product.",
        details: [],
        actions: [action("leave"), action("start_new_rehearsal")],
      };
    case "recovery_rejected": {
      if (surface.errorCode === "RECOVERY_RATE_LIMITED") {
        return {
          title: "Recovery temporarily limited",
          description:
            "Too many recovery attempts were made. Wait before trying recovery again.",
          details: [
            {
              text: `Recovery error: ${surface.errorCode}`,
              code: surface.errorCode,
            },
          ],
          actions: [action("retry_recovery"), action("leave")],
        };
      }
      if (surface.errorCode === "RECOVERY_AUTH_INVALID") {
        return {
          title: "Recovery rejected",
          description:
            "The recovery credential is invalid, expired, or revoked. This session cannot be recovered with it.",
          details: [
            {
              text: `Recovery error: ${surface.errorCode}`,
              code: surface.errorCode,
            },
          ],
          actions: [action("start_new_rehearsal"), action("leave")],
        };
      }
      return {
        title: "Recovery rejected",
        description: `Recovery was rejected with an unrecognized error code: ${String(surface.errorCode)}.`,
        details: [],
        actions: [action("leave")],
      };
    }
    case "evaluation_failed": {
      const retryCount = surface.retryCount;
      const retryCountValid =
        typeof retryCount === "number" &&
        Number.isInteger(retryCount) &&
        retryCount >= 0;
      const retryAllowed = retryCountValid && retryCount < EVALUATION_RETRY_LIMIT;
      const details: SurfaceDetail[] = retryCountValid
        ? [
            {
              text: `Retry count: ${retryCount} of ${EVALUATION_RETRY_LIMIT}.`,
            },
            ...(retryAllowed
              ? []
              : [
                  {
                    text: "The evaluation retry limit has been reached.",
                  },
                ]),
          ]
        : [
            {
              text: "The supplied evaluation retry count is not a valid attempt count.",
            },
          ];
      return {
        title: "Evaluation failed",
        description:
          "The evaluation did not produce a report. No report is available for this attempt.",
        details,
        actions: retryAllowed
          ? [action("retry_evaluation"), action("leave")]
          : [action("leave")],
      };
    }
    case "expired_report":
      return {
        title: "Report expired",
        description:
          "This report has expired and is no longer available.",
        details: expiryDetail(surface.expiresAt),
        actions: [action("start_new_rehearsal"), action("leave")],
      };
    default:
      return {
        title: "State unavailable",
        description:
          "The supplied state surface is not one of the declared failure or lifecycle surfaces, so no action is offered.",
        details: [],
        actions: [],
      };
  }
}

export type StateViewProps = {
  readonly surface: FailureSurface;
  readonly onAction?: (action: NextActionKind) => void;
};

/**
 * Presentational renderer for the eleven declared failure/lifecycle
 * surfaces. Renders an accessible status region containing the surface's
 * authoritative title, explanation, supplied details, and only its valid
 * next actions.
 */
export function StateView({ surface, onAction }: StateViewProps) {
  const content = resolveSurface(surface);
  const surfaceKind = (surface as { readonly surface?: unknown }).surface;
  const dataSurface =
    typeof surfaceKind === "string" ? surfaceKind : "unrecognized";
  return (
    <section
      role="status"
      aria-live="polite"
      aria-atomic="true"
      aria-label={content.title}
      data-surface={dataSurface}
      className="max-w-xl rounded-md border border-gray-300 p-6"
    >
      <h2 className="text-xl font-semibold">{content.title}</h2>
      <p className="mt-3">{content.description}</p>
      {content.details.length > 0 ? (
        <ul className="mt-3 list-disc pl-5">
          {content.details.map((detail, index) => (
            <li
              key={`${detail.code ?? "detail"}-${index}`}
              data-detail-code={detail.code}
            >
              {detail.text}
            </li>
          ))}
        </ul>
      ) : null}
      {content.actions.length > 0 ? (
        <ul className="mt-4 flex flex-wrap gap-2" aria-label="Next actions">
          {content.actions.map((next) => (
            <li key={next.kind}>
              <button
                type="button"
                data-next-action={next.kind}
                onClick={() => onAction?.(next.kind)}
              >
                {next.label}
              </button>
            </li>
          ))}
        </ul>
      ) : null}
    </section>
  );
}
