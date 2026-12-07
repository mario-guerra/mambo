//! Command-line entry point for MAMBO / MAMBO: a thin shim over the
//! `mambo-cli` library crate so the MCP operator server (MAMBO-5-09) can
//! call the exact same verb implementations the CLI runs.

use std::process::ExitCode;

fn main() -> ExitCode {
    mambo_cli::cli_main()
}
