//! Scratch verification-database lifecycle (discovery §6): uniquely
//! named `salsa_backup_verify_*` databases created, restored into,
//! verified, and dropped through the admin pool — with a code-level
//! guard that refuses to CREATE or DROP anything outside that prefix
//! (and so can never address `factory` or any real store), per the
//! approved §5.3 disposition.

use std::str::FromStr;

use sqlx::postgres::{PgConnectOptions, PgPool, PgPoolOptions};
use uuid::Uuid;

/// Every scratch database this crate may CREATE, DROP, or sweep carries
/// this prefix. The sweep and the guard are both scoped to it.
pub const SCRATCH_PREFIX: &str = "salsa_backup_verify_";

/// Unique, bounded (≤ 63 bytes), `[a-z0-9_]`-safe scratch identifier.
#[must_use]
pub fn scratch_name() -> String {
    format!(
        "{SCRATCH_PREFIX}{}_{}",
        std::process::id(),
        Uuid::now_v7().simple()
    )
}

/// The DDL guard (discovery §5.3, approved with constraints): the name
/// must carry [`SCRATCH_PREFIX`], stay within PostgreSQL's identifier
/// bound, use only `[a-z0-9_]`, and can therefore never be `factory` —
/// which is additionally rejected by name as defense in depth.
///
/// # Errors
///
/// A diagnostic naming the violated rule (never any URL).
pub fn ensure_scratch_name(name: &str) -> Result<(), String> {
    if name.eq_ignore_ascii_case("factory") {
        return Err("refusing to address the `factory` database with scratch DDL".to_owned());
    }
    if !name.starts_with(SCRATCH_PREFIX) {
        return Err(format!(
            "refusing scratch DDL against `{name}`: it does not carry the {SCRATCH_PREFIX} prefix"
        ));
    }
    if name.len() > 63 {
        return Err(format!(
            "refusing scratch DDL against `{name}`: longer than 63 bytes"
        ));
    }
    if !name
        .chars()
        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
    {
        return Err(format!(
            "refusing scratch DDL against `{name}`: only [a-z0-9_] is allowed"
        ));
    }
    Ok(())
}

/// A short-lived, single-connection admin pool for lifecycle DDL,
/// bounded so an unreachable server cannot hang a cycle. A pool (not a
/// bare connection) because `&PgPool` is the executor shape every crate
/// in this workspace drives from `Send` futures.
///
/// # Errors
///
/// The (caller-redacted) URL parse diagnostic.
pub fn admin_pool(admin_url: &str) -> Result<PgPool, String> {
    let options = PgConnectOptions::from_str(admin_url)
        .map_err(|error| format!("admin URL parse failed: {error}"))?;
    Ok(PgPoolOptions::new()
        .max_connections(1)
        .acquire_timeout(std::time::Duration::from_secs(10))
        .connect_lazy_with(options))
}

/// `CREATE DATABASE <name>` through the guard.
///
/// # Errors
///
/// Guard refusal or the database error.
pub async fn create(admin: &PgPool, name: &str) -> Result<(), String> {
    ensure_scratch_name(name)?;
    sqlx::raw_sql(&format!("CREATE DATABASE {name}"))
        .execute(admin)
        .await
        .map_err(|error| format!("scratch CREATE DATABASE failed: {error}"))?;
    Ok(())
}

/// `DROP DATABASE <name> WITH (FORCE)` through the guard, then asserts
/// absence via `pg_database` (the residue discipline).
///
/// # Errors
///
/// Guard refusal, the database error, or detected residue.
pub async fn drop(admin: &PgPool, name: &str) -> Result<(), String> {
    ensure_scratch_name(name)?;
    sqlx::raw_sql(&format!("DROP DATABASE IF EXISTS {name} WITH (FORCE)"))
        .execute(admin)
        .await
        .map_err(|error| format!("scratch DROP DATABASE failed: {error}"))?;
    let residue: i64 =
        sqlx::query_scalar("SELECT COUNT(*)::bigint FROM pg_database WHERE datname = $1")
            .bind(name)
            .fetch_one(admin)
            .await
            .map_err(|error| format!("scratch residue check failed: {error}"))?;
    if residue != 0 {
        return Err(format!("scratch database {name} still exists after drop"));
    }
    Ok(())
}

/// Drops every leftover `salsa_backup_verify_*` database (crash-safe
/// self-healing, run at the start of every cycle). Returns the names it
/// dropped.
///
/// # Errors
///
/// The first lookup or drop error.
pub async fn sweep(admin: &PgPool) -> Result<Vec<String>, String> {
    let names: Vec<String> =
        sqlx::query_scalar("SELECT datname FROM pg_database WHERE datname LIKE $1")
            .bind(format!("{SCRATCH_PREFIX}%"))
            .fetch_all(admin)
            .await
            .map_err(|error| format!("scratch sweep lookup failed: {error}"))?;
    for name in &names {
        drop(admin, name).await?;
    }
    Ok(names)
}

/// Retargets the admin URL at the scratch database for the verification
/// pool, through the guard. String surgery on the path only; the result
/// is as secret as its input.
///
/// # Errors
///
/// Guard refusal or a URL without a database path.
pub fn retarget(admin_url: &str, database: &str) -> Result<String, String> {
    ensure_scratch_name(database)?;
    let (left, query) = match admin_url.split_once('?') {
        Some((left, query)) => (left, Some(query)),
        None => (admin_url, None),
    };
    let (prefix, _) = left
        .rsplit_once('/')
        .ok_or_else(|| "admin URL has no database path to retarget".to_owned())?;
    Ok(match query {
        Some(query) => format!("{prefix}/{database}?{query}"),
        None => format!("{prefix}/{database}"),
    })
}

/// The bounded verification pool over the restored scratch database —
/// the pool `evidence::verify_chain` runs on.
///
/// # Errors
///
/// The (caller-redacted) URL parse diagnostic.
pub fn verification_pool(scratch_url: &str) -> Result<PgPool, String> {
    let options = PgConnectOptions::from_str(scratch_url)
        .map_err(|error| format!("scratch URL parse failed: {error}"))?;
    Ok(PgPoolOptions::new()
        .acquire_timeout(std::time::Duration::from_secs(10))
        .connect_lazy_with(options))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scratch_names_are_prefixed_bounded_and_unique() {
        let first = scratch_name();
        let second = scratch_name();
        assert_ne!(first, second);
        for name in [first, second] {
            ensure_scratch_name(&name).unwrap();
            assert!(name.len() <= 63, "{name}");
        }
    }

    #[test]
    fn the_guard_refuses_factory_and_unprefixed_names() {
        // The factory-name guard regression (ledger_postgres precedent).
        assert!(ensure_scratch_name("factory").is_err());
        assert!(ensure_scratch_name("FACTORY").is_err());
        assert!(ensure_scratch_name("postgres").is_err());
        assert!(ensure_scratch_name("salsa_alerter_1_2").is_err());
        assert!(
            ensure_scratch_name(&format!("{SCRATCH_PREFIX}ok_1")).is_ok(),
            "prefixed names pass"
        );
        // Injection-shaped and oversized names are refused.
        assert!(ensure_scratch_name(&format!("{SCRATCH_PREFIX}x; DROP DATABASE y")).is_err());
        assert!(ensure_scratch_name(&format!("{SCRATCH_PREFIX}{}", "a".repeat(60))).is_err());
    }

    #[test]
    fn retarget_swaps_only_the_database_path() {
        let scratch = format!("{SCRATCH_PREFIX}1_2");
        assert_eq!(
            retarget("postgresql://postgres:pw@h:5432/factory", &scratch).unwrap(),
            format!("postgresql://postgres:pw@h:5432/{scratch}")
        );
        assert_eq!(
            retarget(
                "postgresql://postgres:pw@h:5432/factory?sslmode=disable",
                &scratch
            )
            .unwrap(),
            format!("postgresql://postgres:pw@h:5432/{scratch}?sslmode=disable")
        );
        assert!(retarget("postgresql://postgres:pw@h:5432/factory", "factory").is_err());
    }
}
