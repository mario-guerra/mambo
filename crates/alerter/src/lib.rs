//! Minimal alerting (SALSA-3-20): scheduled verify-chain, queue depth,
//! and daily-spend checks over read-only factory connections, with a
//! durable dedup/reminder/recovery state machine and exactly one
//! notification channel per process (local JSONL by default, generic
//! webhook when selected).
//!
//! Binding specification: `docs/reports/phase-3/SALSA-3-20-discovery.md`
//! §12, approved via the ticket §6 Amendment. The alerter never writes to
//! any factory store: its pool sets `default_transaction_read_only=on` at
//! the connection level and its only writable surfaces are its own state
//! journal and (in local mode) its alerts sink file.

pub mod channel;
pub mod checks;
pub mod config;
pub mod event;
pub mod state;

use std::str::FromStr;

use sqlx::postgres::{PgConnectOptions, PgPool, PgPoolOptions};

/// Builds the alerter's lazily connecting pool with every connection
/// forced read-only at the session level (`default_transaction_read_only
/// = on`), per discovery §7 and the ticket §6 Amendment: the
/// `factory_writer` credential cannot write through this pool because
/// PostgreSQL itself rejects writes on every transaction it opens.
///
/// # Errors
///
/// Returns the (redaction-safe, URL-free) parse error when
/// `database_url` is not a valid PostgreSQL URL.
pub fn read_only_pool(database_url: &str) -> Result<PgPool, sqlx::Error> {
    let options = PgConnectOptions::from_str(database_url)?
        .options([("default_transaction_read_only", "on")]);
    // A bounded acquire keeps each check cycle short when the database
    // is unreachable (§12.2 maps that to `check_failed:*`), so shutdown
    // — which waits for the current cycle (§12.4) — stays prompt.
    Ok(PgPoolOptions::new()
        .acquire_timeout(std::time::Duration::from_secs(10))
        .connect_lazy_with(options))
}
