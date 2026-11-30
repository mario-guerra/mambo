//! `dashboard` binary: the read-only operator dashboard (SALSA-3-19).
//!
//! Boot order follows the SALSA-3-16 regression pattern (E3-08): parse
//! configuration, build the multi-thread runtime, *then* construct the
//! lazy pool and store inside the runtime context, then serve. The pool is
//! lazy (`connect_lazy_with`), so boot never touches the database and
//! `/health` answers while PostgreSQL is down.

use std::net::{IpAddr, SocketAddr};
use std::process::ExitCode;

use runs::RunsStore;

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("dashboard failed: {message}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> Result<(), String> {
    let database_url = std::env::var("FACTORY_WRITER_DATABASE_URL")
        .map_err(|_| "FACTORY_WRITER_DATABASE_URL is not set".to_owned())?;
    let bind_addr: IpAddr = std::env::var("SALSA_DASHBOARD_BIND_ADDR")
        .unwrap_or_else(|_| dashboard::DEFAULT_BIND_ADDR.to_owned())
        .parse()
        .map_err(|error| format!("SALSA_DASHBOARD_BIND_ADDR is not an IP address: {error}"))?;
    let port: u16 = match std::env::var("SALSA_DASHBOARD_PORT") {
        Ok(value) => value
            .parse()
            .map_err(|error| format!("SALSA_DASHBOARD_PORT is not a port: {error}"))?,
        Err(_) => dashboard::DEFAULT_PORT,
    };
    let address = SocketAddr::new(bind_addr, port);

    // Runtime before any sqlx construction (SALSA-3-16 / E3-08: sqlx types
    // must be created inside a Tokio runtime context).
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .map_err(|error| format!("tokio runtime: {error}"))?;

    let state = {
        let _guard = runtime.enter();
        // The parse error is redaction-safe and URL-free (alerter
        // precedent) — never echo the URL itself.
        let pool = dashboard::read_only_pool(&database_url)
            .map_err(|error| format!("database URL rejected: {error}"))?;
        dashboard::DashboardState::new(RunsStore::new(pool))
    };

    eprintln!("dashboard: listening on http://{address}");
    runtime
        .block_on(dashboard::serve(state, address))
        .map_err(|error| format!("serve: {error}"))
}
