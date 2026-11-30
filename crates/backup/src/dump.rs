//! `pg_dump`/`pg_restore` execution (discovery §4/§5): argument-vector
//! spawning — never a shell — with a hermetic child environment carrying
//! the connection exclusively through the libpq `PG*` variables, so no
//! credential ever enters argv. Children are `kill_on_drop`: the caller
//! bounds each leg with `tokio::time::timeout`, and an elapsed timeout
//! drops the future, killing the child.

use std::path::Path;
use std::process::Stdio;

use crate::config::PgParams;

/// Runs one client command to completion, capturing stderr for the
/// (unredacted) error diagnostic — the caller redacts before use.
///
/// # Errors
///
/// Spawn failure or a non-zero exit, with trimmed stderr.
async fn run_command(program: &str, args: &[&str], params: &PgParams) -> Result<(), String> {
    let path = std::env::var("PATH").unwrap_or_default();
    let mut command = tokio::process::Command::new(program);
    command
        .args(args)
        .env_clear()
        .env("PATH", path)
        .env("PGHOST", &params.host)
        .env("PGPORT", &params.port)
        .env("PGUSER", &params.user)
        .env("PGPASSWORD", &params.password)
        .env("PGDATABASE", &params.database)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    let child = command
        .spawn()
        .map_err(|error| format!("{program} spawn failed: {error}"))?;
    let output = child
        .wait_with_output()
        .await
        .map_err(|error| format!("{program} wait failed: {error}"))?;
    if output.status.success() {
        Ok(())
    } else {
        Err(format!(
            "{program} exited with {}: {}",
            output.status,
            String::from_utf8_lossy(&output.stderr).trim()
        ))
    }
}

/// `pg_dump --format=custom` of `params.database` into `out_path` —
/// custom format carries built-in compression and an internal TOC, so a
/// corrupted or truncated archive fails `pg_restore --exit-on-error`
/// unambiguously (discovery §4).
///
/// # Errors
///
/// Spawn failure or a non-zero `pg_dump` exit.
pub async fn pg_dump(params: &PgParams, out_path: &Path) -> Result<(), String> {
    let out = out_path.to_string_lossy();
    run_command(
        "pg_dump",
        &[
            "--format=custom",
            "--file",
            out.as_ref(),
            "--dbname",
            &params.database,
        ],
        params,
    )
    .await
}

/// `pg_restore --exit-on-error` of `dump_path` into the scratch database
/// `database` on the same server.
///
/// # Errors
///
/// Spawn failure or a non-zero `pg_restore` exit (which a corrupted
/// archive guarantees).
pub async fn pg_restore(params: &PgParams, database: &str, dump_path: &Path) -> Result<(), String> {
    let dump = dump_path.to_string_lossy();
    run_command(
        "pg_restore",
        &["--exit-on-error", "--dbname", database, dump.as_ref()],
        params,
    )
    .await
}
