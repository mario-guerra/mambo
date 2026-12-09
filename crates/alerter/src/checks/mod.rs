//! The five scheduled checks (discovery §12.2; the backup check added by
//! SALSA-3-23, the failed-invocation check by MAMBO-5-05) and the
//! per-cycle assembly of condition observations.
//! Each check is independent: one failing check raises its
//! `check_failed:<check>` condition while the others still run,
//! underlying conditions keep their last known state on unknown/error,
//! and only a successful inactive observation recovers.

pub mod backup;
pub mod chain;
pub mod invocations;
pub mod merge;
pub mod queue;
pub mod spend;

use serde_json::json;

use crate::config::Config;
use crate::event::{AlertEvent, Check};
use crate::event::{
    CHECK_FAILED_BACKUP, CHECK_FAILED_CHAIN, CHECK_FAILED_INVOCATIONS, CHECK_FAILED_MERGE,
    CHECK_FAILED_QUEUE, CHECK_FAILED_SPEND,
};
use crate::state::Observation;

/// One check's cycle-log status.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CheckStatus {
    Ok,
    Active,
    Error,
}

impl CheckStatus {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Ok => "ok",
            Self::Active => "active",
            Self::Error => "error",
        }
    }
}

/// The raw check results of one cycle (five at SALSA-3-23/MAMBO-5-05;
/// the merge tripwire appended by SALSA-3-26). Error strings MUST be
/// pre-redacted by the caller before they enter this structure — they are
/// embedded verbatim in `check_failed:*` payloads and the cycle log.
#[derive(Debug)]
pub struct CycleInput {
    pub chain: Result<evidence::ChainVerification, String>,
    pub queue: Result<Vec<runs::RunSummary>, String>,
    pub spend: Result<spend::SpendReading, String>,
    pub backup: Result<backup::BackupReading, String>,
    pub invocations: Result<Vec<invocations::FailedInvocation>, String>,
    /// SALSA-3-26: the merge-bearing evidence records, as fetched.
    pub merge: Result<Vec<evidence::EvidenceRecord>, String>,
}

/// One cycle's assembled observations plus per-check statuses.
#[derive(Debug)]
pub struct CycleObservations {
    pub observations: Vec<(String, Check, Observation)>,
    pub chain_status: CheckStatus,
    pub queue_status: CheckStatus,
    pub spend_status: CheckStatus,
    pub backup_status: CheckStatus,
    pub invocations_status: CheckStatus,
    pub merge_status: CheckStatus,
}

fn push_check(
    observations: &mut Vec<(String, Check, Observation)>,
    check: Check,
    failed_key: &str,
    underlying: Result<Vec<(String, Observation)>, &String>,
) -> CheckStatus {
    match underlying {
        Ok(conditions) => {
            let any_active = conditions
                .iter()
                .any(|(_, observation)| matches!(observation, Observation::Active(_)));
            for (condition, observation) in conditions {
                observations.push((condition, check, observation));
            }
            // A successful check evaluates its own failure condition
            // inactive, producing the ordinary recovery when applicable.
            observations.push((failed_key.to_owned(), check, Observation::Inactive));
            if any_active {
                CheckStatus::Active
            } else {
                CheckStatus::Ok
            }
        }
        Err(error) => {
            // Unknown/error: every underlying condition of this check
            // keeps its last known state; only `check_failed:<check>`
            // activates, carrying the (pre-redacted) error.
            for condition in underlying_keys(check) {
                observations.push(((*condition).to_owned(), check, Observation::Unknown));
            }
            observations.push((
                failed_key.to_owned(),
                check,
                Observation::Active(json!({ "error": error })),
            ));
            CheckStatus::Error
        }
    }
}

const fn underlying_keys(check: Check) -> &'static [&'static str] {
    match check {
        Check::Chain => &[crate::event::CHAIN_BROKEN],
        Check::Queue => &[
            crate::event::QUEUE_ESCALATED,
            crate::event::QUEUE_UNREADABLE,
            crate::event::QUEUE_AWAITING_RATIFICATION_DEPTH,
            crate::event::QUEUE_IN_FLIGHT_DEPTH,
        ],
        Check::Spend => &[crate::event::DAILY_SPEND_WARNING],
        Check::Backup => &[
            crate::event::BACKUP_STALE,
            crate::event::BACKUP_VERIFICATION_FAILED,
        ],
        Check::Invocations => &[crate::event::INVOCATION_FAILED],
        Check::Merge => &[
            crate::event::MERGE_REVERTED,
            crate::event::MERGE_VERDICT_INCONSISTENT,
        ],
    }
}

/// Derives every condition observation of one cycle from the five raw
/// check results (chain, then queue, then spend — discovery §12.2 order —
/// then backup, appended by SALSA-3-23, then invocations, appended by
/// MAMBO-5-05).
#[must_use]
pub fn assemble(config: &Config, input: CycleInput) -> CycleObservations {
    let mut observations = Vec::new();

    let chain_status = push_check(
        &mut observations,
        Check::Chain,
        CHECK_FAILED_CHAIN,
        input.chain.as_ref().map(chain::conditions),
    );
    let queue_status = push_check(
        &mut observations,
        Check::Queue,
        CHECK_FAILED_QUEUE,
        input.queue.as_ref().map(|summaries| {
            queue::conditions(
                summaries,
                config.awaiting_ratification_max,
                config.in_flight_max,
            )
        }),
    );
    let spend_status = push_check(
        &mut observations,
        Check::Spend,
        CHECK_FAILED_SPEND,
        input
            .spend
            .as_ref()
            .map(|reading| vec![spend::condition(reading, config.spend_warn_fraction)]),
    );
    let backup_status = push_check(
        &mut observations,
        Check::Backup,
        CHECK_FAILED_BACKUP,
        input
            .backup
            .as_ref()
            .map(|reading| backup::conditions(reading, config.backup_max_age_secs)),
    );
    let invocations_status = push_check(
        &mut observations,
        Check::Invocations,
        CHECK_FAILED_INVOCATIONS,
        input
            .invocations
            .as_ref()
            .map(|failed| vec![invocations::condition(failed)]),
    );

    // SALSA-3-26: appended last, additive — no existing check's inputs,
    // conditions, or ordering change.
    let merge_status = push_check(
        &mut observations,
        Check::Merge,
        CHECK_FAILED_MERGE,
        input
            .merge
            .as_ref()
            .map(|records| merge::conditions(records)),
    );

    CycleObservations {
        observations,
        chain_status,
        queue_status,
        spend_status,
        backup_status,
        invocations_status,
        merge_status,
    }
}

/// Convenience used by integration tests: true when `event` is a fired
/// event for `condition`.
#[must_use]
pub fn is_fired_for(event: &AlertEvent, condition: &str) -> bool {
    matches!(event.kind, crate::event::EventKind::Fired) && event.condition == condition
}
