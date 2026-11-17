//! Command-line entry point for FAB.

use std::{
    io::{self, Write},
    process::ExitCode,
};

use clap::{Parser, Subcommand};
use evidence::{
    ChainBreak, ChainVerification, EvidenceRecord, get_by_request_id_database_url,
    verify_chain_database_url,
};

const DATABASE_URL_ENV: &str = "FACTORY_WRITER_DATABASE_URL";
const NOT_FOUND_EXIT_CODE: u8 = 2;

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
    /// Retrieve all stored evidence envelopes for a request.
    Evidence {
        /// Evidence request UUID.
        request_id: String,
        /// Print the stored envelope bytes verbatim.
        #[arg(long, conflicts_with = "hash")]
        raw: bool,
        /// Print only chain metadata for each record.
        #[arg(long, conflicts_with = "raw")]
        hash: bool,
        /// Verify the evidence chain before printing the envelopes.
        #[arg(long)]
        verify: bool,
    },
}

fn main() -> ExitCode {
    match Cli::parse().command {
        Some(Command::VerifyChain { json }) => verify_chain_command(json),
        Some(Command::Evidence {
            request_id,
            raw,
            hash,
            verify,
        }) => evidence_command(&request_id, raw, hash, verify),
        None => {
            println!("fab {}", env!("CARGO_PKG_VERSION"));
            ExitCode::SUCCESS
        }
    }
}

fn database_url() -> Result<String, std::env::VarError> {
    std::env::var(DATABASE_URL_ENV)
}

fn verify_chain_command(json: bool) -> ExitCode {
    let database_url = match database_url() {
        Ok(url) => url,
        Err(_) => {
            if json {
                println!("{{\"status\":\"error\",\"reason\":\"missing_database_url\"}}");
            } else {
                eprintln!("verification failed: {DATABASE_URL_ENV} is not set");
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

fn evidence_command(request_id: &str, raw: bool, hash: bool, verify: bool) -> ExitCode {
    let database_url = match database_url() {
        Ok(url) => url,
        Err(_) => {
            eprintln!("evidence retrieval failed: {DATABASE_URL_ENV} is not set");
            return ExitCode::FAILURE;
        }
    };

    let verification_failed = verify && !verify_before_retrieval(&database_url);
    let records = match get_by_request_id_database_url(&database_url, request_id) {
        Ok(records) if records.is_empty() => {
            eprintln!("evidence request id not found: {request_id}");
            return ExitCode::from(NOT_FOUND_EXIT_CODE);
        }
        Ok(records) => records,
        Err(error) => {
            eprintln!("evidence retrieval failed for {request_id}: {error}");
            return ExitCode::FAILURE;
        }
    };

    let output = if raw {
        write_raw(&records)
    } else if hash {
        write_hashes(&records)
    } else {
        write_pretty(&records)
    };
    if let Err(error) = output {
        eprintln!("evidence output failed: {error}");
        return ExitCode::FAILURE;
    }

    if verification_failed {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    }
}

fn verify_before_retrieval(database_url: &str) -> bool {
    match verify_chain_database_url(database_url) {
        Ok(ChainVerification::Clean {
            records_checked,
            chain_head,
        }) => {
            eprintln!(
                "evidence chain verification: clean ({records_checked} records, head seq {})",
                chain_head.last_seq
            );
            true
        }
        Ok(ChainVerification::Broken(chain_break)) => {
            eprintln!(
                "WARNING: EVIDENCE CHAIN VERIFICATION FAILED at seq {}: {}. Serving evidence anyway.",
                chain_break.seq,
                chain_break.reason.as_str()
            );
            false
        }
        Err(error) => {
            eprintln!(
                "WARNING: EVIDENCE CHAIN VERIFICATION FAILED: {error}. Serving evidence anyway."
            );
            false
        }
    }
}

fn write_raw(records: &[EvidenceRecord]) -> io::Result<()> {
    let mut stdout = io::stdout().lock();
    for record in records {
        stdout.write_all(&record.envelope)?;
    }
    stdout.flush()
}

fn write_hashes(records: &[EvidenceRecord]) -> io::Result<()> {
    let mut stdout = io::stdout().lock();
    for record in records {
        writeln!(
            stdout,
            "seq={} record_hash={} prev_record_hash={}",
            record.seq, record.record_hash, record.prev_record_hash
        )?;
    }
    Ok(())
}

fn write_pretty(records: &[EvidenceRecord]) -> io::Result<()> {
    let mut stdout = io::stdout().lock();
    for record in records {
        stdout.write_all(&pretty_json(&record.envelope))?;
        stdout.write_all(b"\n")?;
    }
    Ok(())
}

fn pretty_json(input: &[u8]) -> Vec<u8> {
    let mut output = Vec::with_capacity(input.len() + input.len() / 2);
    let mut indent = 0_usize;
    let mut in_string = false;
    let mut escaped = false;

    for (index, &byte) in input.iter().enumerate() {
        if in_string {
            output.push(byte);
            if escaped {
                escaped = false;
            } else if byte == b'\\' {
                escaped = true;
            } else if byte == b'"' {
                in_string = false;
            }
            continue;
        }

        match byte {
            b'"' => {
                in_string = true;
                output.push(byte);
            }
            b'{' | b'[' => {
                output.push(byte);
                let closing = if byte == b'{' { b'}' } else { b']' };
                if input[index + 1..]
                    .iter()
                    .find(|next| !next.is_ascii_whitespace())
                    != Some(&closing)
                {
                    indent += 1;
                    output.push(b'\n');
                    write_indent(&mut output, indent);
                }
            }
            b'}' | b']' => {
                if !matches!(output.last(), Some(b'{') | Some(b'[')) {
                    indent = indent.saturating_sub(1);
                    output.push(b'\n');
                    write_indent(&mut output, indent);
                }
                output.push(byte);
            }
            b',' => {
                output.push(byte);
                output.push(b'\n');
                write_indent(&mut output, indent);
            }
            b':' => output.extend_from_slice(b": "),
            byte if byte.is_ascii_whitespace() => {}
            _ => output.push(byte),
        }
    }

    output
}

fn write_indent(output: &mut Vec<u8>, indent: usize) {
    output.extend(std::iter::repeat_n(b' ', indent * 2));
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
    use super::{Cli, Command, pretty_json};
    use clap::Parser;

    #[test]
    fn parses_all_evidence_modes() {
        for mode in [None, Some("--raw"), Some("--hash"), Some("--verify")] {
            let mut arguments = vec!["fab", "evidence", "01900000-0000-7000-8000-000000000001"];
            arguments.extend(mode);
            assert!(Cli::try_parse_from(arguments).is_ok());
        }
    }

    #[test]
    fn raw_and_hash_modes_conflict() {
        assert!(
            Cli::try_parse_from([
                "fab",
                "evidence",
                "01900000-0000-7000-8000-000000000001",
                "--raw",
                "--hash",
            ])
            .is_err()
        );
    }

    #[test]
    fn evidence_arguments_are_preserved() {
        let cli = Cli::try_parse_from([
            "fab",
            "evidence",
            "01900000-0000-7000-8000-000000000001",
            "--raw",
            "--verify",
        ])
        .unwrap();
        assert!(matches!(
            cli.command,
            Some(Command::Evidence {
                raw: true,
                hash: false,
                verify: true,
                ..
            })
        ));
    }

    #[test]
    fn pretty_prints_json_without_changing_string_contents() {
        assert_eq!(
            pretty_json(br#"{"message":"comma, brace } and escaped \" quote","items":[]}"#),
            b"{\n  \"message\": \"comma, brace } and escaped \\\" quote\",\n  \"items\": []\n}"
        );
    }

    #[test]
    fn parses_json_verification_mode() {
        let cli = Cli::try_parse_from(["fab", "verify-chain", "--json"]);
        assert!(cli.is_ok());
    }
}
