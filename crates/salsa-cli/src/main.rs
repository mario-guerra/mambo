//! Command-line entry point for SALSA / MAMBO: a thin shim over the
//! `salsa-cli` library crate so the MCP operator server (MAMBO-5-09) can
//! call the exact same verb implementations the CLI runs.

use std::process::ExitCode;

fn main() -> ExitCode {
    salsa_cli::cli_main()
}
