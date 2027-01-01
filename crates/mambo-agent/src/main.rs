//! `mambo-agent` binary entry point.
//!
//! Clap resolves `--version` before any configuration is read. A resolved
//! configuration builds the canonical prompt prefix, the gateway client, the
//! stdout JSONL event sink, and one [`ProtocolLoop`] session. Every error
//! path emits exactly one JSON `error` line on stdout (unless stdout itself
//! has failed), writes one redacted stderr line, and exits non-zero.

use std::io::{self, Write};
use std::process::ExitCode;

use clap::Parser;

use mambo_agent::config::{AgentConfig, Cli, LEASE_TOKEN_ENV, Secret};
use mambo_agent::error::{AgentError, AgentErrorCode};
use mambo_agent::events::{Event, EventSink, JsonlEventSink};
use mambo_agent::gateway::GatewayClient;
use mambo_agent::prompt::PromptPrefix;
use mambo_agent::protocol::{ProtocolLoop, Terminal};
use mambo_agent::redaction::Redactor;
use mambo_agent::tools::{
    EditFileTool, ListFilesTool, ReadFileTool, RunCommandTool, SearchFilesTool, ToolError,
    ToolRegistry, WorkspaceContainment, WriteFileTool,
};

/// Constant system prompt forming the first section of the cacheable prefix.
const SYSTEM_PROMPT: &str = "You are mambo-agent, a headless coding agent operating inside a confined workspace. Complete the task faithfully and report when finished.";

#[tokio::main]
async fn main() -> ExitCode {
    let cli = Cli::parse();
    let config = match cli.resolve() {
        Ok(config) => config,
        Err(error) => return fail_without_config(&error),
    };

    let gateway = match GatewayClient::new(&config) {
        Ok(gateway) => gateway,
        Err(error) => {
            let redactor = Redactor::new(&config.lease_token);
            return fail_with_redactor(&error, &redactor);
        }
    };
    let registry = match build_tool_registry(&config) {
        Ok(registry) => registry,
        Err(error) => {
            let redactor = Redactor::new(&config.lease_token);
            return fail_with_redactor(&error, &redactor);
        }
    };
    let prefix = PromptPrefix::new(
        SYSTEM_PROMPT,
        registry.schemas(),
        config.instructions.clone(),
    );
    let redactor = Redactor::new(&config.lease_token);
    let sink = JsonlEventSink::new(io::stdout());
    let mut session = ProtocolLoop::new(config, gateway, prefix, registry, sink);

    match session.run().await {
        Ok(Terminal::Completed { .. }) => ExitCode::SUCCESS,
        Ok(Terminal::Error(error)) | Err(error) => {
            report_stderr(&format!(
                "mambo-agent: {}: {}",
                error.code().as_str(),
                redactor.redact(error.message())
            ));
            ExitCode::from(1)
        }
    }
}

/// Assemble the six T2 workspace tools for one session.
///
/// The workspace must resolve to an existing directory; a misconfigured
/// `--workspace` fails closed before any gateway request is made.
fn build_tool_registry(config: &AgentConfig) -> Result<ToolRegistry, AgentError> {
    let containment =
        WorkspaceContainment::new(&config.workspace).map_err(|error| tool_setup_error(&error))?;
    let mut registry = ToolRegistry::from_config(config);
    registry
        .register(Box::new(ReadFileTool::new(containment.clone())))
        .map_err(|error| tool_setup_error(&error))?;
    registry
        .register(Box::new(EditFileTool::new(containment.clone())))
        .map_err(|error| tool_setup_error(&error))?;
    registry
        .register(Box::new(WriteFileTool::new(containment.clone())))
        .map_err(|error| tool_setup_error(&error))?;
    registry
        .register(Box::new(SearchFilesTool::new(containment.clone())))
        .map_err(|error| tool_setup_error(&error))?;
    registry
        .register(Box::new(ListFilesTool::new(containment)))
        .map_err(|error| tool_setup_error(&error))?;
    registry
        .register(Box::new(
            RunCommandTool::from_config(config).map_err(|error| tool_setup_error(&error))?,
        ))
        .map_err(|error| tool_setup_error(&error))?;
    Ok(registry)
}

fn tool_setup_error(error: &ToolError) -> AgentError {
    AgentError::new(
        AgentErrorCode::Config,
        format!(
            "workspace tool setup failed ({}): {}",
            error.code, error.message
        ),
    )
}

/// Emit the single JSON `error` line and one redacted stderr line for a
/// configuration failure that occurred before a [`Redactor`] existed.
fn fail_without_config(error: &AgentError) -> ExitCode {
    let message = redact_environment_lease_token(error.message());
    let mut sink = JsonlEventSink::new(io::stdout());
    let _ = sink.emit(&Event::Error {
        code: error.code(),
        message: message.clone(),
    });
    report_stderr(&format!(
        "mambo-agent: {}: {message}",
        error.code().as_str()
    ));
    ExitCode::from(1)
}

/// Emit the single JSON `error` line and one redacted stderr line for a
/// failure after configuration resolution.
fn fail_with_redactor(error: &AgentError, redactor: &Redactor) -> ExitCode {
    let message = redactor.redact(error.message());
    let mut sink = JsonlEventSink::new(io::stdout());
    let _ = sink.emit(&Event::Error {
        code: error.code(),
        message: message.clone(),
    });
    report_stderr(&format!(
        "mambo-agent: {}: {message}",
        error.code().as_str()
    ));
    ExitCode::from(1)
}

/// Write exactly one redacted stderr line; embedded newlines are collapsed so
/// a gateway-supplied message cannot turn into multiple stderr lines.
fn report_stderr(line: &str) {
    let collapsed: String = line
        .chars()
        .map(|character| match character {
            '\n' | '\r' => ' ',
            other => other,
        })
        .collect();
    let mut stderr = io::stderr().lock();
    let _ = writeln!(stderr, "{collapsed}");
    let _ = stderr.flush();
}

/// Redact the lease token read from the environment when configuration
/// resolution failed before a `Redactor` existed.
fn redact_environment_lease_token(message: &str) -> String {
    let Ok(raw) = std::env::var(LEASE_TOKEN_ENV) else {
        return message.to_owned();
    };
    let Ok(secret) = Secret::new(raw) else {
        return message.to_owned();
    };
    Redactor::new(&secret).redact(message)
}
