//! `mambo-agent` binary entry point.
//!
//! Clap resolves `--version` before any configuration is read. Configuration
//! failures emit exactly one compact JSON `error` line with `code: "config"`
//! on stdout and exit non-zero; a valid configuration constructs the gateway
//! client.

use std::process::ExitCode;

use clap::Parser;

use mambo_agent::config::Cli;
use mambo_agent::error::AgentError;
use mambo_agent::gateway::GatewayClient;

fn main() -> ExitCode {
    let cli = Cli::parse();
    match cli.resolve() {
        Ok(config) => match GatewayClient::new(&config) {
            Ok(_client) => ExitCode::SUCCESS,
            Err(error) => fail(&error),
        },
        Err(error) => fail(&error),
    }
}

fn fail(error: &AgentError) -> ExitCode {
    println!("{}", error.event_line());
    ExitCode::from(1)
}
