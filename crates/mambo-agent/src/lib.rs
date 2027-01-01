//! Headless coding agent for MAMBO execution stages.
//!
//! This crate speaks the OpenAI-compatible `/v1/chat/completions` contract to
//! the local model-gateway facade. The slice in this tree provides the CLI
//! declaration, configuration resolution, typed errors, and the gateway HTTP
//! client.

pub mod config;
pub mod error;
pub mod gateway;

pub use config::{AgentConfig, Cli, LEASE_TOKEN_ENV, Secret, StageHeaders};
pub use error::{AgentError, AgentErrorCode};
pub use gateway::{ChatRequest, ChatResponse, GatewayClient};
