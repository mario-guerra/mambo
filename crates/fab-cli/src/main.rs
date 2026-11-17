//! Command-line entry point for FAB.

use std::process::ExitCode;

use clap::{Parser, Subcommand};
use evidence::{ChainBreak, ChainVerification, verify_chain_database_url};

#[derive(Debug, Parser)]
#[command(name = "fab", version, about = "FAB control-plane command line")]
struct Cli {
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Verify the complete evidence hash chain using FACTORY_WRITER_DATABASE_URL.
    VerifyChain {
        /// Emit stable JSON fields: status, records_checked, last_seq, chain_head,
        /// first_broken_seq, and reason.
        #[arg(long)]
        json: bool,
    },
}

fn main() -> ExitCode {
    match Cli::parse().command {
        Some(Command::VerifyChain { json }) => verify_chain(json),
        None => {
            println!("fab {}", env!("CARGO_PKG_VERSION"));
            ExitCode::SUCCESS
        }
    }
}

fn verify_chain(json: bool) -> ExitCode {
    let database_url = match std::env::var("FACTORY_WRITER_DATABASE_URL") {
        Ok(url) => url,
        Err(_) => {
            if json {
                println!("{{\"status\":\"error\",\"reason\":\"missing_database_url\"}}");
            } else {
                eprintln!("verification failed: FACTORY_WRITER_DATABASE_URL is not set");
            }
            return ExitCode::FAILURE;
        }
    };

    match verify_chain_database_url(&database_url) {
        Ok(ChainVerification::Clean {
            records_checked,
            chain_head,
        }) => {
            if json {
                println!(
                    "{{\"status\":\"clean\",\"records_checked\":{records_checked},\"last_seq\":{},\"chain_head\":\"{}\"}}",
                    chain_head.last_seq, chain_head.last_hash
                );
            } else {
                println!(
                    "Evidence chain is clean: {records_checked} records checked; head seq {} hash {}",
                    chain_head.last_seq, chain_head.last_hash
                );
            }
            ExitCode::SUCCESS
        }
        Ok(ChainVerification::Broken(chain_break)) => {
            emit_broken(json, &chain_break);
            ExitCode::FAILURE
        }
        Err(error) => {
            if json {
                println!("{{\"status\":\"error\",\"reason\":\"database_error\"}}");
            } else {
                eprintln!("verification failed: {error}");
            }
            ExitCode::FAILURE
        }
    }
}

fn emit_broken(json: bool, chain_break: &ChainBreak) {
    if json {
        println!(
            "{{\"status\":\"broken\",\"first_broken_seq\":{},\"reason\":\"{}\"}}",
            chain_break.seq,
            chain_break.reason.as_str()
        );
    } else {
        println!(
            "Evidence chain is broken at seq {}: {}",
            chain_break.seq,
            chain_break.reason.as_str()
        );
    }
}

#[cfg(test)]
mod tests {
    use super::Cli;
    use clap::Parser;

    #[test]
    fn parses_json_verification_mode() {
        let cli = Cli::try_parse_from(["fab", "verify-chain", "--json"]);
        assert!(cli.is_ok());
    }
}
