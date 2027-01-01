//! Deterministic automatic context compaction.
//!
//! The estimator is a documented byte heuristic: every outbound message's
//! canonical UTF-8 bytes are divided by [`ESTIMATOR_BYTES_PER_TOKEN`] with a
//! ceiling, plus [`ESTIMATOR_MESSAGE_OVERHEAD_TOKENS`] per message. Compaction
//! triggers only when that estimate strictly exceeds
//! `(max_context_tokens * 75) / 100`. The pinned state block is a deterministic
//! projection of the session tool ledger and the last assistant statement: no
//! gateway request and no model-generated summary are involved. A compaction
//! preserves the constant system prompt, task brief, and the most recent
//! [`KEEP_RECENT_TURNS`] turns verbatim, opening a new cache epoch on the T1
//! prefix.

use serde::Serialize;

use crate::config::AgentConfig;
use crate::events::Event;
use crate::ledger::{CommandOutcome, ToolLedger};
use crate::prompt::{Message, PromptPrefix};
use crate::tools::{KEEP_RECENT_TURNS, truncate_head_tail};

/// Bytes represented by one estimated token (ceiling division).
pub const ESTIMATOR_BYTES_PER_TOKEN: u64 = 3;
/// Fixed per-message overhead added to every estimated token count.
pub const ESTIMATOR_MESSAGE_OVERHEAD_TOKENS: u64 = 8;
/// Default compaction threshold as a percentage of `max_context_tokens`.
pub const COMPACTION_THRESHOLD_PCT: u64 = 75;
/// Marker prefixing every rendered pinned state block.
pub const PINNED_STATE_MARKER: &str = "[pinned-state]";
/// Maximum number of recent `run_command` outcomes in the pinned state block.
pub const PINNED_STATE_RECENT_COMMAND_LIMIT: usize = 5;
/// Maximum bytes for each bounded pinned-state preview.
pub const PINNED_STATE_PREVIEW_BYTES: usize = 512;
/// Maximum argv entries kept per command outcome before an elision marker.
pub const PINNED_STATE_MAX_COMMAND_ARGS: usize = 32;

/// Deterministic prompt token estimator.
///
/// `estimated_tokens = ceil(total_utf8_bytes / 3) + 8 * message_count`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct TokenEstimator;

impl TokenEstimator {
    /// Estimate tokens from a total UTF-8 byte count and message count.
    #[must_use]
    pub fn estimated_tokens(total_utf8_bytes: u64, message_count: u64) -> u64 {
        total_utf8_bytes
            .div_ceil(ESTIMATOR_BYTES_PER_TOKEN)
            .saturating_add(message_count.saturating_mul(ESTIMATOR_MESSAGE_OVERHEAD_TOKENS))
    }

    /// Estimate tokens for a slice of canonical messages.
    #[must_use]
    pub fn estimate_messages(messages: &[Message]) -> u64 {
        let total_bytes = messages.iter().fold(0u64, |total, message| {
            total.saturating_add(message.canonical_bytes().len() as u64)
        });
        Self::estimated_tokens(total_bytes, messages.len() as u64)
    }

    /// Estimate tokens for the outbound messages of a prompt prefix.
    #[must_use]
    pub fn estimate_prefix(prefix: &PromptPrefix) -> u64 {
        Self::estimate_messages(&prefix.messages())
    }

    /// Estimate tokens for a candidate history under a prefix's constant
    /// system prompt and task instructions.
    #[must_use]
    pub fn estimate_prefix_with_history(prefix: &PromptPrefix, history: &[Message]) -> u64 {
        let mut messages = Vec::with_capacity(history.len() + 2);
        messages.push(Message::System {
            content: prefix.system_prompt().to_owned(),
        });
        messages.push(Message::User {
            content: prefix.task_instructions().to_owned(),
        });
        messages.extend_from_slice(history);
        Self::estimate_messages(&messages)
    }
}

/// Strict threshold gate for automatic compaction.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CompactionTrigger {
    max_context_tokens: u64,
    threshold_pct: u64,
}

impl CompactionTrigger {
    /// Build the default 75% trigger for `max_context_tokens`.
    #[must_use]
    pub fn new(max_context_tokens: u64) -> Self {
        Self::with_threshold_pct(max_context_tokens, COMPACTION_THRESHOLD_PCT)
    }

    /// Build a trigger with an explicit percentage, clamped to `100`.
    #[must_use]
    pub fn with_threshold_pct(max_context_tokens: u64, threshold_pct: u64) -> Self {
        Self {
            max_context_tokens,
            threshold_pct: threshold_pct.min(100),
        }
    }

    /// Build the trigger from a resolved agent configuration.
    #[must_use]
    pub fn from_config(config: &AgentConfig) -> Self {
        Self::with_threshold_pct(
            config.max_context_tokens,
            u64::from(config.compaction_threshold_pct),
        )
    }

    /// Configured context ceiling.
    #[must_use]
    pub fn max_context_tokens(&self) -> u64 {
        self.max_context_tokens
    }

    /// Configured threshold percentage.
    #[must_use]
    pub fn threshold_pct(&self) -> u64 {
        self.threshold_pct
    }

    /// The token threshold `(max_context_tokens * threshold_pct) / 100`
    /// (integer floor). Reaching the threshold exactly does not trigger.
    #[must_use]
    pub fn threshold_tokens(&self) -> u64 {
        let product = u128::from(self.max_context_tokens) * u128::from(self.threshold_pct);
        u64::try_from(product / 100).unwrap_or(u64::MAX)
    }

    /// Whether `estimated_tokens` strictly exceeds the threshold.
    #[must_use]
    pub fn should_trigger(&self, estimated_tokens: u64) -> bool {
        estimated_tokens > self.threshold_tokens()
    }
}

/// Deterministic pinned state block built from the session ledger.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PinnedStateBlock {
    /// Cache epoch opened by the compaction that produced this block.
    pub epoch: u64,
    /// Number of recent assistant turns preserved verbatim alongside it.
    pub kept_turns: u32,
    /// Sorted, deduplicated paths modified by successful edit/write calls.
    pub modified_files: Vec<String>,
    /// Most recent `run_command` outcomes.
    pub recent_commands: Vec<CommandOutcome>,
    /// Last non-empty assistant statement, bounded for context safety.
    pub last_assistant_statement: Option<String>,
}

impl PinnedStateBlock {
    /// Project a deterministic pinned state block from a ledger snapshot.
    ///
    /// Every preview is bounded through the T2.1
    /// [`truncate_head_tail`] function, and every collection is ordered
    /// deterministically.
    #[must_use]
    pub fn from_ledger(
        ledger: &ToolLedger,
        epoch: u64,
        kept_turns: u32,
        last_assistant_statement: Option<&str>,
    ) -> Self {
        let modified_files = ledger.modified_files();
        let recent_commands = ledger
            .recent_run_command_outcomes(PINNED_STATE_RECENT_COMMAND_LIMIT)
            .into_iter()
            .map(|mut command| {
                if command.argv.len() > PINNED_STATE_MAX_COMMAND_ARGS {
                    let omitted = command.argv.len() - PINNED_STATE_MAX_COMMAND_ARGS;
                    command.argv.truncate(PINNED_STATE_MAX_COMMAND_ARGS);
                    command.argv.push(format!("[{omitted} args omitted]"));
                }
                command.argv = command
                    .argv
                    .into_iter()
                    .map(|argument| truncate_head_tail(&argument, PINNED_STATE_PREVIEW_BYTES))
                    .collect();
                command.outcome = truncate_head_tail(&command.outcome, PINNED_STATE_PREVIEW_BYTES);
                command
            })
            .collect();
        let last_assistant_statement = last_assistant_statement
            .map(|statement| truncate_head_tail(statement, PINNED_STATE_PREVIEW_BYTES));
        Self {
            epoch,
            kept_turns,
            modified_files,
            recent_commands,
            last_assistant_statement,
        }
    }

    /// Deterministic text form placed in the compacted history.
    #[must_use]
    pub fn render(&self) -> String {
        let body = serde_json::to_string(self)
            .expect("serializing a pinned state block to JSON cannot fail");
        format!("{PINNED_STATE_MARKER} {body}")
    }
}

/// Result of opening a new cache epoch during compaction.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NewCacheEpoch {
    /// The new cache epoch written to the prefix and event.
    pub epoch: u64,
    /// Estimated tokens before the compaction rewrite.
    pub before_tokens: u64,
    /// Estimated tokens after the compaction rewrite.
    pub after_tokens: u64,
    /// Number of recent assistant turns preserved verbatim.
    pub kept_turns: u32,
}

/// Complete result of one compaction rewrite.
#[derive(Debug, Clone, PartialEq)]
pub struct CompactionOutcome {
    /// Epoch and token accounting for the rewrite.
    pub new_epoch: NewCacheEpoch,
    /// Deterministic pinned state block written to the compacted history.
    pub pinned_state: PinnedStateBlock,
    /// Rewritten history: pinned state block followed by kept turns.
    pub history: Vec<Message>,
}

impl CompactionOutcome {
    /// Build the `compaction` event for this outcome at `turn`.
    #[must_use]
    pub fn event(&self, turn: u32) -> Event {
        Event::Compaction {
            turn,
            epoch: self.new_epoch.epoch,
            before_tokens: self.new_epoch.before_tokens,
            after_tokens: self.new_epoch.after_tokens,
            kept_turns: self.new_epoch.kept_turns,
        }
    }
}

/// Session-scoped compaction controller enforcing the trigger and growth
/// guard from `t2-facts.md`.
#[derive(Debug, Clone)]
pub struct CompactionController {
    trigger: CompactionTrigger,
    last_compacted_history_len: Option<usize>,
}

impl CompactionController {
    /// Build a controller whose trigger is `trigger`.
    #[must_use]
    pub fn new(trigger: CompactionTrigger) -> Self {
        Self {
            trigger,
            last_compacted_history_len: None,
        }
    }

    /// The configured compaction trigger.
    #[must_use]
    pub fn trigger(&self) -> CompactionTrigger {
        self.trigger
    }

    /// Compact `prefix` when the estimate exceeds the threshold and the
    /// history has grown since the last compaction.
    ///
    /// The growth guard bounds compaction to one rewrite per growth step: if
    /// the post-compaction estimate is still above the threshold, nothing
    /// happens until at least one new message is appended.
    pub fn maybe_compact(
        &mut self,
        prefix: &mut PromptPrefix,
        ledger: &ToolLedger,
        last_assistant_statement: Option<&str>,
    ) -> Option<CompactionOutcome> {
        let before_tokens = TokenEstimator::estimate_prefix(prefix);
        if !self.trigger.should_trigger(before_tokens) {
            return None;
        }
        let history_len = prefix.history().len();
        let baseline = self.last_compacted_history_len.unwrap_or(0);
        if history_len <= baseline {
            return None;
        }
        let outcome = compact_prefix(
            prefix,
            ledger,
            last_assistant_statement,
            self.trigger,
            before_tokens,
        );
        self.last_compacted_history_len = Some(prefix.history().len());
        Some(outcome)
    }
}

#[derive(Debug, Clone, Copy)]
struct TurnRange {
    start: usize,
    end: usize,
}

struct CompactedHistory {
    kept_turns: u32,
    pinned_state: PinnedStateBlock,
    history: Vec<Message>,
    after_tokens: u64,
}

/// A turn is one assistant message plus every immediately following
/// contiguous tool message answering it (advisory 6).
fn segment_turns(history: &[Message]) -> Vec<TurnRange> {
    let mut turns = Vec::new();
    let mut index = 0;
    while index < history.len() {
        if matches!(history[index], Message::Assistant { .. }) {
            let start = index;
            index += 1;
            while index < history.len() && matches!(history[index], Message::Tool { .. }) {
                index += 1;
            }
            turns.push(TurnRange { start, end: index });
        } else {
            index += 1;
        }
    }
    turns
}

fn compact_prefix(
    prefix: &mut PromptPrefix,
    ledger: &ToolLedger,
    last_assistant_statement: Option<&str>,
    trigger: CompactionTrigger,
    before_tokens: u64,
) -> CompactionOutcome {
    let next_epoch = prefix.epoch().saturating_add(1);
    let old_history = prefix.history().to_vec();
    let turns = segment_turns(&old_history);
    let compacted = build_compacted_history(
        prefix,
        ledger,
        last_assistant_statement,
        trigger,
        next_epoch,
        &old_history,
        &turns,
    );
    let epoch = prefix.open_new_cache_epoch(compacted.history.clone());
    CompactionOutcome {
        new_epoch: NewCacheEpoch {
            epoch,
            before_tokens,
            after_tokens: compacted.after_tokens,
            kept_turns: compacted.kept_turns,
        },
        pinned_state: compacted.pinned_state,
        history: compacted.history,
    }
}

fn build_compacted_history(
    prefix: &PromptPrefix,
    ledger: &ToolLedger,
    last_assistant_statement: Option<&str>,
    trigger: CompactionTrigger,
    next_epoch: u64,
    old_history: &[Message],
    turns: &[TurnRange],
) -> CompactedHistory {
    let max_keep = turns.len().min(KEEP_RECENT_TURNS);
    if max_keep == 0 {
        let pinned_state =
            PinnedStateBlock::from_ledger(ledger, next_epoch, 0, last_assistant_statement);
        let history = vec![Message::System {
            content: pinned_state.render(),
        }];
        let after_tokens = TokenEstimator::estimate_prefix_with_history(prefix, &history);
        return CompactedHistory {
            kept_turns: 0,
            pinned_state,
            history,
            after_tokens,
        };
    }

    let mut chosen = None;
    for keep in (1..=max_keep).rev() {
        let kept_turns = u32::try_from(keep).unwrap_or(u32::MAX);
        let pinned_state =
            PinnedStateBlock::from_ledger(ledger, next_epoch, kept_turns, last_assistant_statement);
        let mut history = Vec::new();
        history.push(Message::System {
            content: pinned_state.render(),
        });
        for turn in &turns[turns.len() - keep..] {
            history.extend_from_slice(&old_history[turn.start..turn.end]);
        }
        let after_tokens = TokenEstimator::estimate_prefix_with_history(prefix, &history);
        let below_threshold = after_tokens <= trigger.threshold_tokens();
        chosen = Some(CompactedHistory {
            kept_turns,
            pinned_state,
            history,
            after_tokens,
        });
        if below_threshold {
            break;
        }
    }
    chosen.expect("max_keep is at least one when turns are present")
}
