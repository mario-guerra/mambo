//! Headless coding agent for MAMBO execution stages.
//!
//! This crate speaks the OpenAI-compatible `/v1/chat/completions` contract to
//! the local model-gateway facade. The slice in this tree provides the CLI
//! declaration, configuration resolution, typed errors, the gateway HTTP
//! client, the canonical prompt prefix, the doom-loop guard, redaction, typed
//! JSONL events, UTC timestamp formatting, the tool-dispatch seam, and the
//! protocol loop that drives one session end to end.

pub mod budget_stop;
pub mod compaction;
pub mod config;
pub mod doom_loop;
pub mod error;
pub mod events;
pub mod gateway;
pub mod ledger;
pub mod prompt;
pub mod protocol;
pub mod redaction;
pub mod time;
pub mod tools;

pub use compaction::{
    CompactionController, CompactionOutcome, CompactionTrigger, NewCacheEpoch, PinnedStateBlock,
    TokenEstimator,
};
pub use config::{AgentConfig, Cli, LEASE_TOKEN_ENV, Secret, StageHeaders};
pub use doom_loop::{DoomDecision, DoomLoopGuard};
pub use error::{AgentError, AgentErrorCode};
pub use events::{Event, EventSink, JsonlEventSink};
pub use gateway::{ChatRequest, ChatResponse, GatewayClient};
pub use ledger::{CommandOutcome, ToolLedger, ToolLedgerEntry};
pub use prompt::{Message, PromptPrefix};
pub use protocol::{ProtocolLoop, Terminal};
pub use redaction::Redactor;
pub use time::{utc_rfc3339_from_unix_seconds, utc_rfc3339_now};
pub use tools::{ToolDispatcher, ToolResultPayload, UnavailableToolDispatcher};
