//! Durable dedup/reminder/recovery state machine and append-only JSONL
//! journal (discovery §12.4). Every emitted event is journaled as a
//! `pending` record *before* its delivery attempt and acknowledged with an
//! `ack` record only *after* successful channel delivery, so restart
//! replay reconstructs active/reminder state and retries every
//! unacknowledged event before ordinary reminder suppression resumes.
//! Malformed journal history fails toward re-alerting, never silence.

use std::collections::{BTreeMap, HashSet, VecDeque};
use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::Path;

use chrono::{DateTime, TimeDelta, Utc};
use serde::{Deserialize, Serialize};

use crate::channel::AlertChannel;
use crate::event::{AlertEvent, Check, EventKind};

/// One cycle's verdict for a condition. `Unknown` (a failed check)
/// preserves the condition's last known state and reminder timing — it
/// never recovers and never fires the underlying condition.
#[derive(Debug, Clone, PartialEq)]
pub enum Observation {
    Active(serde_json::Value),
    Inactive,
    Unknown,
}

/// One line of the state journal.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "journal", rename_all = "lowercase")]
pub enum JournalRecord {
    /// Appended before every delivery attempt.
    Pending { event_id: u64, event: AlertEvent },
    /// Appended only after successful channel delivery.
    Ack { event_id: u64 },
}

/// Per-condition dedup state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct ConditionState {
    active: bool,
    last_emitted_at: DateTime<Utc>,
}

/// The tri-state condition state machine: fired on inactive→active,
/// duplicate-suppressed while active, reminder when the configured
/// interval elapses, exactly one recovered on active→inactive.
#[derive(Debug)]
pub struct StateMachine {
    reminder: TimeDelta,
    conditions: BTreeMap<String, ConditionState>,
}

impl StateMachine {
    #[must_use]
    pub fn new(reminder_secs: u64) -> Self {
        Self {
            reminder: TimeDelta::seconds(i64::try_from(reminder_secs).unwrap_or(i64::MAX)),
            conditions: BTreeMap::new(),
        }
    }

    /// Applies one observation; returns the event to emit, if any.
    pub fn observe(
        &mut self,
        condition: &str,
        check: Check,
        observation: Observation,
        now: DateTime<Utc>,
    ) -> Option<AlertEvent> {
        match observation {
            Observation::Unknown => None,
            Observation::Active(detail) => {
                let currently_active = self
                    .conditions
                    .get(condition)
                    .is_some_and(|state| state.active);
                if currently_active {
                    let state = self
                        .conditions
                        .get_mut(condition)
                        .expect("active conditions have state");
                    if now - state.last_emitted_at >= self.reminder {
                        state.last_emitted_at = now;
                        Some(AlertEvent::new(
                            EventKind::Reminder,
                            condition,
                            check,
                            now,
                            detail,
                        ))
                    } else {
                        None
                    }
                } else {
                    self.conditions.insert(
                        condition.to_owned(),
                        ConditionState {
                            active: true,
                            last_emitted_at: now,
                        },
                    );
                    Some(AlertEvent::new(
                        EventKind::Fired,
                        condition,
                        check,
                        now,
                        detail,
                    ))
                }
            }
            Observation::Inactive => {
                let was_active = self
                    .conditions
                    .get(condition)
                    .is_some_and(|state| state.active);
                if was_active {
                    self.conditions.insert(
                        condition.to_owned(),
                        ConditionState {
                            active: false,
                            last_emitted_at: now,
                        },
                    );
                    Some(AlertEvent::new(
                        EventKind::Recovered,
                        condition,
                        check,
                        now,
                        serde_json::json!({}),
                    ))
                } else {
                    None
                }
            }
        }
    }

    /// Reconstructs dedup state from one replayed journal event.
    fn apply_replayed(&mut self, event: &AlertEvent) {
        self.conditions.insert(
            event.condition.clone(),
            ConditionState {
                active: !matches!(event.kind, EventKind::Recovered),
                last_emitted_at: event.at,
            },
        );
    }

    fn snapshot(&self, condition: &str) -> Option<ConditionState> {
        self.conditions.get(condition).copied()
    }

    fn restore(&mut self, condition: &str, prior: Option<ConditionState>) {
        match prior {
            Some(state) => {
                self.conditions.insert(condition.to_owned(), state);
            }
            None => {
                self.conditions.remove(condition);
            }
        }
    }
}

/// Append-only, line-flushed journal writer.
#[derive(Debug)]
pub struct Journal {
    file: File,
}

impl Journal {
    /// Opens (creating if absent) the journal for appending.
    ///
    /// # Errors
    ///
    /// Propagates the open failure (path-only, no secrets involved).
    pub fn open(path: &Path) -> std::io::Result<Self> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let file = OpenOptions::new().create(true).append(true).open(path)?;
        Ok(Self { file })
    }

    /// Appends one record as one line. `File` writes are unbuffered, so
    /// each line reaches the OS at write time.
    ///
    /// # Errors
    ///
    /// Propagates the write failure.
    pub fn append(&mut self, record: &JournalRecord) -> std::io::Result<()> {
        let line = serde_json::to_string(record).expect("journal records are serializable");
        writeln!(self.file, "{line}")
    }
}

/// The reconstructed journal history.
#[derive(Debug, Default)]
pub struct Replay {
    /// Every parsed pending record, in journal order.
    pub events: Vec<(u64, AlertEvent)>,
    /// Every acknowledged event id.
    pub acked: HashSet<u64>,
    /// The next unused event id.
    pub next_event_id: u64,
    /// Count of unparseable (malformed or truncated) lines. Any nonzero
    /// count taints replayed suppression state (discovery §12.4).
    pub malformed_lines: usize,
}

/// Replays the journal. A missing file is a clean slate; malformed
/// interior or truncated final lines are skipped and counted.
///
/// # Errors
///
/// Propagates a read failure other than `NotFound`.
pub fn replay(path: &Path) -> std::io::Result<Replay> {
    let content = match std::fs::read_to_string(path) {
        Ok(content) => content,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(Replay::default());
        }
        Err(error) => return Err(error),
    };
    let mut result = Replay::default();
    for line in content.lines() {
        if line.trim().is_empty() {
            continue;
        }
        match serde_json::from_str::<JournalRecord>(line) {
            Ok(JournalRecord::Pending { event_id, event }) => {
                result.next_event_id = result.next_event_id.max(event_id + 1);
                result.events.push((event_id, event));
            }
            Ok(JournalRecord::Ack { event_id }) => {
                result.next_event_id = result.next_event_id.max(event_id + 1);
                result.acked.insert(event_id);
            }
            Err(_) => result.malformed_lines += 1,
        }
    }
    Ok(result)
}

/// Aggregate delivery visibility for one cycle (replayed retries plus
/// newly generated events).
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct DeliveryCounts {
    pub attempted: usize,
    pub acknowledged: usize,
    pub failed: usize,
    pub pending: usize,
}

/// One cycle's state-machine outcome.
#[derive(Debug, Default)]
pub struct CycleReport {
    /// `"<kind>:<condition>"` for every event emitted this cycle.
    pub transitions: Vec<String>,
    pub counts: DeliveryCounts,
    /// Redaction-safe operational warnings (journal/delivery problems).
    pub warnings: Vec<String>,
}

/// The durable alerting engine: state machine + journal + undelivered
/// pending queue.
pub struct Engine {
    machine: StateMachine,
    journal: Journal,
    pending: VecDeque<(u64, AlertEvent)>,
    next_event_id: u64,
    /// True when replay met malformed history: suppression state was
    /// discarded, so standing conditions re-fire one duplicate alert.
    pub tainted: bool,
}

impl Engine {
    /// Replays the journal at `path` and opens it for appending.
    ///
    /// # Errors
    ///
    /// Propagates journal open/read failures.
    pub fn from_journal(path: &Path, reminder_secs: u64) -> std::io::Result<Self> {
        let replay = replay(path)?;
        let tainted = replay.malformed_lines > 0;
        let mut machine = StateMachine::new(reminder_secs);
        if !tainted {
            // Taint discards suppression state: a standing condition then
            // re-fires one duplicate rather than risking silence.
            for (_, event) in &replay.events {
                machine.apply_replayed(event);
            }
        }
        let pending: VecDeque<(u64, AlertEvent)> = replay
            .events
            .into_iter()
            .filter(|(event_id, _)| !replay.acked.contains(event_id))
            .collect();
        Ok(Self {
            machine,
            journal: Journal::open(path)?,
            pending,
            next_event_id: replay.next_event_id,
            tainted,
        })
    }

    /// Count of undelivered events awaiting retry.
    #[must_use]
    pub fn pending_len(&self) -> usize {
        self.pending.len()
    }

    /// Runs one cycle: retries every undelivered pending event first
    /// (at-least-once), then applies this cycle's observations, journaling
    /// each new event as pending before its single delivery attempt and
    /// acknowledging it only after the channel accepted it. Delivery
    /// failures never block state transitions or other conditions; there
    /// is no in-cycle retry.
    pub async fn process(
        &mut self,
        now: DateTime<Utc>,
        observations: Vec<(String, Check, Observation)>,
        channel: &dyn AlertChannel,
    ) -> CycleReport {
        let mut report = CycleReport::default();

        // Phase 1: retry replayed/previously failed deliveries.
        let retries: Vec<(u64, AlertEvent)> = self.pending.drain(..).collect();
        for (event_id, event) in retries {
            self.attempt(event_id, event, channel, &mut report).await;
        }

        // Phase 2: this cycle's observations.
        for (condition, check, observation) in observations {
            let prior = self.machine.snapshot(&condition);
            let Some(event) = self.machine.observe(&condition, check, observation, now) else {
                continue;
            };
            let event_id = self.next_event_id;
            if let Err(error) = self.journal.append(&JournalRecord::Pending {
                event_id,
                event: event.clone(),
            }) {
                // Durability first: without a pending record the event may
                // not survive a crash, so revert the transition and retry
                // the whole observation next cycle.
                self.machine.restore(&condition, prior);
                report.warnings.push(format!(
                    "journal append failed for {condition}: {}; transition deferred",
                    error.kind()
                ));
                continue;
            }
            self.next_event_id += 1;
            report
                .transitions
                .push(format!("{}:{}", event.kind.as_str(), event.condition));
            self.attempt(event_id, event, channel, &mut report).await;
        }

        report.counts.pending = self.pending.len();
        report
    }

    async fn attempt(
        &mut self,
        event_id: u64,
        event: AlertEvent,
        channel: &dyn AlertChannel,
        report: &mut CycleReport,
    ) {
        report.counts.attempted += 1;
        match channel.deliver(&event).await {
            Ok(()) => {
                report.counts.acknowledged += 1;
                if let Err(error) = self.journal.append(&JournalRecord::Ack { event_id }) {
                    // Delivery succeeded; a lost ack means at most one
                    // duplicate delivery after restart (at-least-once).
                    report.warnings.push(format!(
                        "ack append failed for event {event_id}: {}",
                        error.kind()
                    ));
                }
            }
            Err(error) => {
                report.counts.failed += 1;
                report
                    .warnings
                    .push(format!("delivery failed for event {event_id}: {error}"));
                self.pending.push_back((event_id, event));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;
    use serde_json::json;

    fn at(minute: u32) -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2026, 11, 30, 12, minute, 0).unwrap()
    }

    fn active() -> Observation {
        Observation::Active(json!({"n": 1}))
    }

    #[test]
    fn fires_on_transition_and_suppresses_duplicates_while_active() {
        let mut machine = StateMachine::new(21_600);
        let fired = machine.observe("chain_broken", Check::Chain, active(), at(0));
        assert_eq!(fired.unwrap().kind, EventKind::Fired);
        assert!(
            machine
                .observe("chain_broken", Check::Chain, active(), at(1))
                .is_none()
        );
        assert!(
            machine
                .observe("chain_broken", Check::Chain, active(), at(2))
                .is_none()
        );
    }

    #[test]
    fn reminds_only_after_the_configured_interval() {
        let mut machine = StateMachine::new(600);
        machine.observe("c", Check::Queue, active(), at(0));
        assert!(
            machine
                .observe("c", Check::Queue, active(), at(9))
                .is_none()
        );
        let reminder = machine.observe("c", Check::Queue, active(), at(10));
        assert_eq!(reminder.unwrap().kind, EventKind::Reminder);
        // The reminder clock resets from the reminder itself.
        assert!(
            machine
                .observe("c", Check::Queue, active(), at(19))
                .is_none()
        );
        assert!(
            machine
                .observe("c", Check::Queue, active(), at(20))
                .is_some()
        );
    }

    #[test]
    fn recovers_exactly_once() {
        let mut machine = StateMachine::new(600);
        machine.observe("c", Check::Spend, active(), at(0));
        let recovered = machine.observe("c", Check::Spend, Observation::Inactive, at(1));
        assert_eq!(recovered.unwrap().kind, EventKind::Recovered);
        assert!(
            machine
                .observe("c", Check::Spend, Observation::Inactive, at(2))
                .is_none()
        );
    }

    #[test]
    fn inactive_while_healthy_is_silent() {
        let mut machine = StateMachine::new(600);
        assert!(
            machine
                .observe("c", Check::Chain, Observation::Inactive, at(0))
                .is_none()
        );
    }

    #[test]
    fn unknown_preserves_state_and_reminder_timing() {
        let mut machine = StateMachine::new(600);
        machine.observe("c", Check::Chain, active(), at(0));
        // Unknown never emits, never recovers, never resets the clock.
        assert!(
            machine
                .observe("c", Check::Chain, Observation::Unknown, at(5))
                .is_none()
        );
        // Still active: the next successful active observation reminds on
        // the original schedule rather than re-firing.
        let event = machine.observe("c", Check::Chain, active(), at(10));
        assert_eq!(event.unwrap().kind, EventKind::Reminder);
    }

    #[test]
    fn a_condition_can_refire_after_recovery() {
        let mut machine = StateMachine::new(600);
        machine.observe("c", Check::Queue, active(), at(0));
        machine.observe("c", Check::Queue, Observation::Inactive, at(1));
        let event = machine.observe("c", Check::Queue, active(), at(2));
        assert_eq!(event.unwrap().kind, EventKind::Fired);
    }

    #[test]
    fn journal_records_round_trip() {
        let event = AlertEvent::new(
            EventKind::Fired,
            "chain_broken",
            Check::Chain,
            at(0),
            json!({"seq": 1}),
        );
        for record in [
            JournalRecord::Pending {
                event_id: 3,
                event: event.clone(),
            },
            JournalRecord::Ack { event_id: 3 },
        ] {
            let line = serde_json::to_string(&record).unwrap();
            let back: JournalRecord = serde_json::from_str(&line).unwrap();
            assert_eq!(back, record);
        }
    }
}
