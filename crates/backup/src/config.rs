//! Validated environment configuration (SALSA-3-23 discovery §10.2).
//! With only `MAMBO_BACKUP_ADMIN_DATABASE_URL` set, every other knob
//! takes a usable default: `/var/lib/mambo/backups`, a 21 600 s (6 h)
//! interval — the documented RPO — retention of the last 7 verified
//! dumps, and a 1 800 s per-command timeout. Invalid values fail startup
//! with a message that never echoes a secret.

use std::collections::HashMap;
use std::fmt;
use std::path::PathBuf;

pub const ENV_ADMIN_DATABASE_URL: &str = "MAMBO_BACKUP_ADMIN_DATABASE_URL";
pub const ENV_BACKUP_DIR: &str = "MAMBO_BACKUP_DIR";
pub const ENV_INTERVAL_SECS: &str = "MAMBO_BACKUP_INTERVAL_SECS";
pub const ENV_RETAIN_VERIFIED: &str = "MAMBO_BACKUP_RETAIN_VERIFIED";
pub const ENV_COMMAND_TIMEOUT_SECS: &str = "MAMBO_BACKUP_COMMAND_TIMEOUT_SECS";

const DEFAULT_BACKUP_DIR: &str = "/var/lib/mambo/backups";
const READY_MARKER_NAME: &str = "backup-ready";

/// A configuration failure. Messages name the offending variable and the
/// rule it violated — never the value, which may be a secret.
#[derive(Debug, PartialEq, Eq)]
pub struct ConfigError(String);

impl fmt::Display for ConfigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for ConfigError {}

/// Connection parameters derived from the admin URL, passed to
/// `pg_dump`/`pg_restore` exclusively through the libpq `PG*`
/// environment variables — the URL (and so the password) never enters
/// any argv (discovery §5.2).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PgParams {
    pub host: String,
    pub port: String,
    pub user: String,
    pub password: String,
    pub database: String,
}

/// Splits a `postgresql://user[:password]@host[:port]/database[?query]`
/// URL into libpq parameters. Diagnostics never include the URL or any
/// component of it.
///
/// # Errors
///
/// A secret-free [`ConfigError`] naming the structural defect.
pub fn parse_pg_url(url: &str) -> Result<PgParams, ConfigError> {
    let rest = url
        .strip_prefix("postgresql://")
        .or_else(|| url.strip_prefix("postgres://"))
        .ok_or_else(|| {
            ConfigError(format!(
                "{ENV_ADMIN_DATABASE_URL} must start with postgresql:// or postgres://"
            ))
        })?;
    let rest = rest.split_once('?').map_or(rest, |(left, _)| left);
    let (authority, database) = rest.split_once('/').ok_or_else(|| {
        ConfigError(format!(
            "{ENV_ADMIN_DATABASE_URL} must name a database path"
        ))
    })?;
    if database.is_empty() {
        return Err(ConfigError(format!(
            "{ENV_ADMIN_DATABASE_URL} must name a database path"
        )));
    }
    let (userinfo, hostport) = authority.rsplit_once('@').ok_or_else(|| {
        ConfigError(format!(
            "{ENV_ADMIN_DATABASE_URL} must carry user credentials"
        ))
    })?;
    let (user, password) = match userinfo.split_once(':') {
        Some((user, password)) => (user, password),
        None => (userinfo, ""),
    };
    if user.is_empty() {
        return Err(ConfigError(format!(
            "{ENV_ADMIN_DATABASE_URL} must carry a user name"
        )));
    }
    let (host, port) = match hostport.rsplit_once(':') {
        Some((host, port)) => (host, port),
        None => (hostport, "5432"),
    };
    if host.is_empty() {
        return Err(ConfigError(format!(
            "{ENV_ADMIN_DATABASE_URL} must carry a host"
        )));
    }
    Ok(PgParams {
        host: host.to_owned(),
        port: port.to_owned(),
        user: user.to_owned(),
        password: password.to_owned(),
        database: database.to_owned(),
    })
}

/// The validated backup configuration (discovery §10.2 matrix).
#[derive(Debug, Clone)]
pub struct Config {
    pub admin_database_url: String,
    pub backup_dir: PathBuf,
    pub interval_secs: u64,
    pub retain_verified: u64,
    pub command_timeout_secs: u64,
}

impl Config {
    /// Parses and validates the process environment.
    ///
    /// # Errors
    ///
    /// A secret-free [`ConfigError`] naming the first invalid variable.
    pub fn from_env() -> Result<Self, ConfigError> {
        Self::from_vars(&std::env::vars().collect())
    }

    /// Parses and validates an explicit variable map (the testable core
    /// of [`Config::from_env`]). Empty-string values count as unset so
    /// compose `${VAR:-}` pass-through never trips validation.
    ///
    /// # Errors
    ///
    /// A secret-free [`ConfigError`] naming the first invalid variable.
    pub fn from_vars(vars: &HashMap<String, String>) -> Result<Self, ConfigError> {
        let get = |name: &str| -> Option<&str> {
            vars.get(name).map(String::as_str).and_then(|value| {
                let value = value.trim();
                if value.is_empty() { None } else { Some(value) }
            })
        };

        let admin_database_url = get(ENV_ADMIN_DATABASE_URL)
            .ok_or_else(|| ConfigError(format!("{ENV_ADMIN_DATABASE_URL} is required")))?
            .to_owned();
        // Fail closed at startup on a structurally unusable URL.
        parse_pg_url(&admin_database_url)?;

        let parse_u64 = |name: &str, default: u64| -> Result<u64, ConfigError> {
            match get(name) {
                None => Ok(default),
                Some(raw) => raw
                    .parse::<u64>()
                    .map_err(|_| ConfigError(format!("{name} must be an unsigned integer"))),
            }
        };
        let interval_secs = parse_u64(ENV_INTERVAL_SECS, 21_600)?;
        if interval_secs < 1 {
            return Err(ConfigError(format!("{ENV_INTERVAL_SECS} must be >= 1")));
        }
        let retain_verified = parse_u64(ENV_RETAIN_VERIFIED, 7)?;
        if retain_verified < 1 {
            return Err(ConfigError(format!("{ENV_RETAIN_VERIFIED} must be >= 1")));
        }
        let command_timeout_secs = parse_u64(ENV_COMMAND_TIMEOUT_SECS, 1_800)?;
        if command_timeout_secs < 1 {
            return Err(ConfigError(format!(
                "{ENV_COMMAND_TIMEOUT_SECS} must be >= 1"
            )));
        }

        Ok(Self {
            admin_database_url,
            backup_dir: PathBuf::from(get(ENV_BACKUP_DIR).unwrap_or(DEFAULT_BACKUP_DIR)),
            interval_secs,
            retain_verified,
            command_timeout_secs,
        })
    }

    /// The derived libpq parameters (validated at construction).
    ///
    /// # Errors
    ///
    /// Never after a successful [`Config::from_vars`]; kept fallible so
    /// the parse has exactly one implementation.
    pub fn pg_params(&self) -> Result<PgParams, ConfigError> {
        parse_pg_url(&self.admin_database_url)
    }

    /// The manifest path inside the backup directory (discovery §7).
    #[must_use]
    pub fn manifest_path(&self) -> PathBuf {
        self.backup_dir.join("manifest.jsonl")
    }

    /// The readiness-marker path: `backup-ready` in the process temp
    /// directory — `/tmp/backup-ready` in the container (the compose
    /// healthcheck target, discovery §10.2); tests relocate it with
    /// `TMPDIR`.
    #[must_use]
    pub fn ready_marker_path(&self) -> PathBuf {
        std::env::temp_dir().join(READY_MARKER_NAME)
    }

    /// Every secret value that must never reach a log line or
    /// diagnostic: the admin URL and the password parsed out of it.
    #[must_use]
    pub fn secrets(&self) -> Vec<String> {
        let mut secrets = vec![self.admin_database_url.clone()];
        if let Ok(params) = self.pg_params()
            && !params.password.is_empty()
        {
            secrets.push(params.password);
        }
        secrets
    }
}

/// Replaces every occurrence of each secret with `<redacted>`. Applied
/// to every error string before it can reach a log or manifest record
/// (the `config::redact` discipline of the alerter, discovery §5.2).
#[must_use]
pub fn redact(text: &str, secrets: &[String]) -> String {
    let mut redacted = text.to_owned();
    for secret in secrets {
        if !secret.is_empty() {
            redacted = redacted.replace(secret.as_str(), "<redacted>");
        }
    }
    redacted
}

#[cfg(test)]
mod tests {
    use super::*;

    fn base_vars() -> HashMap<String, String> {
        HashMap::from([(
            ENV_ADMIN_DATABASE_URL.to_owned(),
            "postgresql://postgres:hunter2@postgres:5432/factory".to_owned(),
        )])
    }

    #[test]
    fn admin_url_alone_yields_the_full_default_matrix() {
        let config = Config::from_vars(&base_vars()).unwrap();
        assert_eq!(config.backup_dir, PathBuf::from(DEFAULT_BACKUP_DIR));
        assert_eq!(config.interval_secs, 21_600);
        assert_eq!(config.retain_verified, 7);
        assert_eq!(config.command_timeout_secs, 1_800);
        assert_eq!(
            config.manifest_path(),
            PathBuf::from("/var/lib/mambo/backups/manifest.jsonl")
        );
        let params = config.pg_params().unwrap();
        assert_eq!(
            params,
            PgParams {
                host: "postgres".to_owned(),
                port: "5432".to_owned(),
                user: "postgres".to_owned(),
                password: "hunter2".to_owned(),
                database: "factory".to_owned(),
            }
        );
    }

    #[test]
    fn missing_or_malformed_admin_url_is_rejected_without_echoing_values() {
        let error = Config::from_vars(&HashMap::new()).unwrap_err();
        assert_eq!(
            error.to_string(),
            format!("{ENV_ADMIN_DATABASE_URL} is required")
        );
        for bad in [
            "mysql://u:p@h/d",
            "postgresql://no-user-info/db",
            "postgresql://user:pw@host",
            "postgresql://user:pw@host/",
            "postgresql://:pw@host/db",
            "postgresql://user:pw@/db",
        ] {
            let mut vars = HashMap::new();
            vars.insert(ENV_ADMIN_DATABASE_URL.to_owned(), bad.to_owned());
            let error = Config::from_vars(&vars).unwrap_err();
            assert!(!error.to_string().contains("pw"), "echoed a value: {error}");
        }
    }

    #[test]
    fn url_variants_parse_defaults_and_query_strings() {
        let params = parse_pg_url("postgres://postgres@db/factory?sslmode=disable").unwrap();
        assert_eq!(params.port, "5432");
        assert_eq!(params.password, "");
        assert_eq!(params.database, "factory");
    }

    #[test]
    fn knob_validation_enforces_minimums_and_integers() {
        for (name, value) in [
            (ENV_INTERVAL_SECS, "0"),
            (ENV_RETAIN_VERIFIED, "0"),
            (ENV_COMMAND_TIMEOUT_SECS, "0"),
            (ENV_INTERVAL_SECS, "soon"),
            (ENV_RETAIN_VERIFIED, "-1"),
        ] {
            let mut vars = base_vars();
            vars.insert(name.to_owned(), value.to_owned());
            let error = Config::from_vars(&vars).unwrap_err();
            assert!(error.to_string().contains(name), "{error}");
        }
        // Empty strings count as unset (compose `${VAR:-}` pass-through).
        let mut vars = base_vars();
        vars.insert(ENV_INTERVAL_SECS.to_owned(), String::new());
        assert_eq!(Config::from_vars(&vars).unwrap().interval_secs, 21_600);
    }

    #[test]
    fn redaction_strips_the_url_and_the_parsed_password() {
        let config = Config::from_vars(&base_vars()).unwrap();
        let noisy = format!(
            "connect to {} failed; FATAL password \"hunter2\" rejected",
            config.admin_database_url
        );
        let clean = redact(&noisy, &config.secrets());
        assert!(!clean.contains("hunter2"), "{clean}");
    }
}
