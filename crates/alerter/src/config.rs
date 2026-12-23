//! Validated environment configuration (discovery §12.5). With only
//! `FACTORY_WRITER_DATABASE_URL` set, every other knob takes a usable
//! default: local JSONL channel, `/var/lib/mambo/alerts` paths, 300 s
//! interval, 21 600 s reminder, 10 s webhook timeout, thresholds 10/5,
//! spend-warning fraction 0.8. Invalid values fail startup with a message
//! that never echoes a secret.

use std::collections::HashMap;
use std::fmt;
use std::path::{Path, PathBuf};

pub const ENV_DATABASE_URL: &str = "FACTORY_WRITER_DATABASE_URL";
pub const ENV_CHANNEL: &str = "MAMBO_ALERTER_CHANNEL";
pub const ENV_ALERTS_PATH: &str = "MAMBO_ALERTER_ALERTS_PATH";
pub const ENV_STATE_PATH: &str = "MAMBO_ALERTER_STATE_PATH";
pub const ENV_WEBHOOK_URL: &str = "MAMBO_ALERTER_WEBHOOK_URL";
pub const ENV_WEBHOOK_TIMEOUT_SECS: &str = "MAMBO_ALERTER_WEBHOOK_TIMEOUT_SECS";
pub const ENV_INTERVAL_SECS: &str = "MAMBO_ALERTER_INTERVAL_SECS";
pub const ENV_REMINDER_SECS: &str = "MAMBO_ALERTER_REMINDER_SECS";
pub const ENV_IN_FLIGHT_MAX: &str = "MAMBO_ALERTER_IN_FLIGHT_MAX";
pub const ENV_AWAITING_RATIFICATION_MAX: &str = "MAMBO_ALERTER_AWAITING_RATIFICATION_MAX";
pub const ENV_SPEND_WARN_FRACTION: &str = "MAMBO_ALERTER_SPEND_WARN_FRACTION";
pub const ENV_CONFIG_ROOT: &str = "MAMBO_ALERTER_CONFIG_ROOT";
pub const ENV_ROUTING_TABLE_PATH: &str = model_gateway::ROUTING_TABLE_PATH_ENV;
pub const ENV_BACKUP_MANIFEST_PATH: &str = "MAMBO_ALERTER_BACKUP_MANIFEST_PATH";
pub const ENV_BACKUP_MAX_AGE_SECS: &str = "MAMBO_ALERTER_BACKUP_MAX_AGE_SECS";
pub const ENV_STUCK_RUN_THRESHOLD_SECS: &str = "MAMBO_ALERTER_STUCK_RUN_THRESHOLD_SECS";

const DEFAULT_ALERTS_PATH: &str = "/var/lib/mambo/alerts/alerts.jsonl";
const DEFAULT_STATE_PATH: &str = "/var/lib/mambo/alerts/state.jsonl";
const DEFAULT_BACKUP_MANIFEST_PATH: &str = "/var/lib/mambo/backups/manifest.jsonl";
/// 2 h: comfortably above the longest legitimate single derivation (the
/// retired endpoint's 75-minute stage wall budget), so a stuck run means
/// the engine is down or wedged, not merely slow.
const DEFAULT_STUCK_RUN_THRESHOLD_SECS: u64 = 7_200;
const READY_MARKER_NAME: &str = "alerter-ready";

/// Exactly one notification backend is instantiated per process.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChannelKind {
    Local,
    Webhook,
}

impl ChannelKind {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Local => "local",
            Self::Webhook => "webhook",
        }
    }
}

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

/// The validated alerter configuration (discovery §12.5 matrix).
#[derive(Debug, Clone)]
pub struct Config {
    pub database_url: String,
    pub channel: ChannelKind,
    pub alerts_path: PathBuf,
    pub state_path: PathBuf,
    pub webhook_url: Option<String>,
    pub webhook_timeout_secs: u64,
    pub interval_secs: u64,
    pub reminder_secs: u64,
    pub in_flight_max: u64,
    pub awaiting_ratification_max: u64,
    pub spend_warn_fraction: f64,
    pub config_root: PathBuf,
    pub routing_table_path_override: Option<String>,
    pub backup_manifest_path: PathBuf,
    pub backup_max_age_secs: u64,
    pub stuck_run_threshold_secs: u64,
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

        let database_url = get(ENV_DATABASE_URL)
            .ok_or_else(|| ConfigError(format!("{ENV_DATABASE_URL} is required")))?
            .to_owned();

        let channel = match get(ENV_CHANNEL) {
            None => ChannelKind::Local,
            Some("local") => ChannelKind::Local,
            Some("webhook") => ChannelKind::Webhook,
            Some(_) => {
                return Err(ConfigError(format!(
                    "{ENV_CHANNEL} must be `local` or `webhook`"
                )));
            }
        };

        let webhook_url = match (channel, get(ENV_WEBHOOK_URL)) {
            (ChannelKind::Webhook, None) => {
                return Err(ConfigError(format!(
                    "{ENV_WEBHOOK_URL} is required when {ENV_CHANNEL}=webhook"
                )));
            }
            (ChannelKind::Webhook, Some(url)) => {
                if !(url.starts_with("http://") || url.starts_with("https://")) {
                    return Err(ConfigError(format!(
                        "{ENV_WEBHOOK_URL} must be an http(s) URL"
                    )));
                }
                Some(url.to_owned())
            }
            (ChannelKind::Local, _) => None,
        };

        let parse_u64 = |name: &str, default: u64| -> Result<u64, ConfigError> {
            match get(name) {
                None => Ok(default),
                Some(raw) => raw
                    .parse::<u64>()
                    .map_err(|_| ConfigError(format!("{name} must be an unsigned integer"))),
            }
        };

        let webhook_timeout_secs = parse_u64(ENV_WEBHOOK_TIMEOUT_SECS, 10)?;
        if webhook_timeout_secs < 1 {
            return Err(ConfigError(format!(
                "{ENV_WEBHOOK_TIMEOUT_SECS} must be >= 1"
            )));
        }
        let interval_secs = parse_u64(ENV_INTERVAL_SECS, 300)?;
        if interval_secs < 1 {
            return Err(ConfigError(format!("{ENV_INTERVAL_SECS} must be >= 1")));
        }
        let reminder_secs = parse_u64(ENV_REMINDER_SECS, 21_600)?;
        if reminder_secs < interval_secs {
            return Err(ConfigError(format!(
                "{ENV_REMINDER_SECS} must be >= {ENV_INTERVAL_SECS}"
            )));
        }
        let in_flight_max = parse_u64(ENV_IN_FLIGHT_MAX, 10)?;
        let awaiting_ratification_max = parse_u64(ENV_AWAITING_RATIFICATION_MAX, 5)?;

        let spend_warn_fraction = match get(ENV_SPEND_WARN_FRACTION) {
            None => 0.8,
            Some(raw) => raw
                .parse::<f64>()
                .map_err(|_| ConfigError(format!("{ENV_SPEND_WARN_FRACTION} must be a number")))?,
        };
        if !spend_warn_fraction.is_finite()
            || spend_warn_fraction <= 0.0
            || spend_warn_fraction > 1.0
        {
            return Err(ConfigError(format!(
                "{ENV_SPEND_WARN_FRACTION} must be finite and in (0, 1]"
            )));
        }

        // SALSA-3-23 §10: 86 400 s (24 h) default is deliberately lax for
        // a laptop deployment that sleeps; servers tighten it.
        let backup_max_age_secs = parse_u64(ENV_BACKUP_MAX_AGE_SECS, 86_400)?;
        if backup_max_age_secs < 1 {
            return Err(ConfigError(format!(
                "{ENV_BACKUP_MAX_AGE_SECS} must be >= 1"
            )));
        }

        // MAMBO-5-05 re-based by ADR-0014 §S2: the stuck-run check reads
        // the run-state projection over the existing database pool.
        let stuck_run_threshold_secs = parse_u64(
            ENV_STUCK_RUN_THRESHOLD_SECS,
            DEFAULT_STUCK_RUN_THRESHOLD_SECS,
        )?;
        if stuck_run_threshold_secs < 1 {
            return Err(ConfigError(format!(
                "{ENV_STUCK_RUN_THRESHOLD_SECS} must be >= 1"
            )));
        }

        Ok(Self {
            database_url,
            channel,
            alerts_path: PathBuf::from(get(ENV_ALERTS_PATH).unwrap_or(DEFAULT_ALERTS_PATH)),
            state_path: PathBuf::from(get(ENV_STATE_PATH).unwrap_or(DEFAULT_STATE_PATH)),
            webhook_url,
            webhook_timeout_secs,
            interval_secs,
            reminder_secs,
            in_flight_max,
            awaiting_ratification_max,
            spend_warn_fraction,
            config_root: PathBuf::from(get(ENV_CONFIG_ROOT).unwrap_or(".")),
            routing_table_path_override: get(ENV_ROUTING_TABLE_PATH).map(str::to_owned),
            backup_manifest_path: PathBuf::from(
                get(ENV_BACKUP_MANIFEST_PATH).unwrap_or(DEFAULT_BACKUP_MANIFEST_PATH),
            ),
            backup_max_age_secs,
            stuck_run_threshold_secs,
        })
    }

    /// The readiness-marker path: `alerter-ready` beside the alerts sink
    /// (discovery §12.7; compose healthcheck
    /// `test -f /var/lib/mambo/alerts/alerter-ready`).
    #[must_use]
    pub fn ready_marker_path(&self) -> PathBuf {
        self.alerts_path
            .parent()
            .unwrap_or_else(|| Path::new("."))
            .join(READY_MARKER_NAME)
    }

    /// The versioned routing policy carrying the daily ceiling. Honors
    /// `MAMBO_ROUTING_TABLE_PATH` when set (resolving relative paths against
    /// `config_root` so compose and host runs share the same value).
    #[must_use]
    pub fn routing_table_path(&self) -> PathBuf {
        model_gateway::RoutingTable::resolve_path(
            &self.config_root,
            self.routing_table_path_override.as_deref(),
        )
    }

    /// Every secret value that must never reach a log line or diagnostic.
    #[must_use]
    pub fn secrets(&self) -> Vec<&str> {
        let mut secrets = vec![self.database_url.as_str()];
        if let Some(url) = &self.webhook_url {
            secrets.push(url.as_str());
        }
        secrets
    }
}

/// Replaces every occurrence of each secret with `<redacted>`. Applied to
/// every error string before it can reach a log, journal, or test capture.
#[must_use]
pub fn redact(text: &str, secrets: &[&str]) -> String {
    let mut redacted = text.to_owned();
    for secret in secrets {
        if !secret.is_empty() {
            redacted = redacted.replace(secret, "<redacted>");
        }
    }
    redacted
}

#[cfg(test)]
mod tests {
    use super::*;

    fn base_vars() -> HashMap<String, String> {
        HashMap::from([(
            ENV_DATABASE_URL.to_owned(),
            "postgres://factory_writer:hunter2@db:5432/factory".to_owned(),
        )])
    }

    #[test]
    fn database_url_alone_yields_the_full_default_matrix() {
        let config = Config::from_vars(&base_vars()).unwrap();
        assert_eq!(config.channel, ChannelKind::Local);
        assert_eq!(config.alerts_path, PathBuf::from(DEFAULT_ALERTS_PATH));
        assert_eq!(config.state_path, PathBuf::from(DEFAULT_STATE_PATH));
        assert_eq!(config.webhook_url, None);
        assert_eq!(config.webhook_timeout_secs, 10);
        assert_eq!(config.interval_secs, 300);
        assert_eq!(config.reminder_secs, 21_600);
        assert_eq!(config.in_flight_max, 10);
        assert_eq!(config.awaiting_ratification_max, 5);
        assert!((config.spend_warn_fraction - 0.8).abs() < f64::EPSILON);
        assert_eq!(config.config_root, PathBuf::from("."));
        assert_eq!(
            config.backup_manifest_path,
            PathBuf::from(DEFAULT_BACKUP_MANIFEST_PATH)
        );
        assert_eq!(config.backup_max_age_secs, 86_400);
        assert_eq!(config.stuck_run_threshold_secs, 7_200);
        assert_eq!(
            config.ready_marker_path(),
            PathBuf::from("/var/lib/mambo/alerts/alerter-ready")
        );
        assert_eq!(
            config.routing_table_path(),
            PathBuf::from("./config/routing.v2.toml")
        );
    }

    #[test]
    fn missing_database_url_is_rejected_without_echoing_values() {
        let error = Config::from_vars(&HashMap::new()).unwrap_err();
        assert_eq!(error.to_string(), format!("{ENV_DATABASE_URL} is required"));
    }

    #[test]
    fn empty_values_count_as_unset() {
        let mut vars = base_vars();
        vars.insert(ENV_CHANNEL.to_owned(), "".to_owned());
        vars.insert(ENV_WEBHOOK_URL.to_owned(), " ".to_owned());
        let config = Config::from_vars(&vars).unwrap();
        assert_eq!(config.channel, ChannelKind::Local);
    }

    #[test]
    fn unknown_channel_is_rejected() {
        let mut vars = base_vars();
        vars.insert(ENV_CHANNEL.to_owned(), "slack".to_owned());
        assert!(Config::from_vars(&vars).is_err());
    }

    #[test]
    fn webhook_channel_requires_an_http_url() {
        let mut vars = base_vars();
        vars.insert(ENV_CHANNEL.to_owned(), "webhook".to_owned());
        let missing = Config::from_vars(&vars).unwrap_err();
        assert!(missing.to_string().contains(ENV_WEBHOOK_URL));

        vars.insert(ENV_WEBHOOK_URL.to_owned(), "ftp://example".to_owned());
        assert!(Config::from_vars(&vars).is_err());

        vars.insert(
            ENV_WEBHOOK_URL.to_owned(),
            "https://hooks.example/token-abc".to_owned(),
        );
        let config = Config::from_vars(&vars).unwrap();
        assert_eq!(config.channel, ChannelKind::Webhook);
        assert_eq!(
            config.webhook_url.as_deref(),
            Some("https://hooks.example/token-abc")
        );
    }

    #[test]
    fn backup_knobs_are_parsed_and_validated() {
        let mut vars = base_vars();
        vars.insert(
            ENV_BACKUP_MANIFEST_PATH.to_owned(),
            "/mnt/backups/manifest.jsonl".to_owned(),
        );
        vars.insert(ENV_BACKUP_MAX_AGE_SECS.to_owned(), "43200".to_owned());
        let config = Config::from_vars(&vars).unwrap();
        assert_eq!(
            config.backup_manifest_path,
            PathBuf::from("/mnt/backups/manifest.jsonl")
        );
        assert_eq!(config.backup_max_age_secs, 43_200);

        vars.insert(ENV_BACKUP_MAX_AGE_SECS.to_owned(), "0".to_owned());
        let error = Config::from_vars(&vars).unwrap_err();
        assert!(error.to_string().contains(ENV_BACKUP_MAX_AGE_SECS));
    }

    #[test]
    fn stuck_run_threshold_is_overridable_and_must_be_positive() {
        let mut vars = base_vars();
        vars.insert(ENV_STUCK_RUN_THRESHOLD_SECS.to_owned(), "3600".to_owned());
        let config = Config::from_vars(&vars).unwrap();
        assert_eq!(config.stuck_run_threshold_secs, 3_600);

        vars.insert(ENV_STUCK_RUN_THRESHOLD_SECS.to_owned(), "0".to_owned());
        let error = Config::from_vars(&vars).unwrap_err();
        assert!(error.to_string().contains(ENV_STUCK_RUN_THRESHOLD_SECS));
    }

    #[test]
    fn minimum_interval_and_timeout_are_enforced() {
        for (name, value) in [
            (ENV_INTERVAL_SECS, "0"),
            (ENV_WEBHOOK_TIMEOUT_SECS, "0"),
            (ENV_INTERVAL_SECS, "not-a-number"),
        ] {
            let mut vars = base_vars();
            vars.insert(name.to_owned(), value.to_owned());
            let error = Config::from_vars(&vars).unwrap_err();
            assert!(error.to_string().contains(name), "{error}");
            assert!(!error.to_string().contains(value) || value == "0");
        }
    }

    #[test]
    fn reminder_must_be_at_least_the_interval() {
        let mut vars = base_vars();
        vars.insert(ENV_INTERVAL_SECS.to_owned(), "600".to_owned());
        vars.insert(ENV_REMINDER_SECS.to_owned(), "599".to_owned());
        assert!(Config::from_vars(&vars).is_err());
        vars.insert(ENV_REMINDER_SECS.to_owned(), "600".to_owned());
        assert!(Config::from_vars(&vars).is_ok());
    }

    #[test]
    fn spend_fraction_bounds_are_enforced() {
        for bad in ["0", "0.0", "1.0001", "-0.5", "NaN", "inf", "abc"] {
            let mut vars = base_vars();
            vars.insert(ENV_SPEND_WARN_FRACTION.to_owned(), bad.to_owned());
            assert!(Config::from_vars(&vars).is_err(), "accepted {bad}");
        }
        for good in ["0.001", "0.8", "1", "1.0"] {
            let mut vars = base_vars();
            vars.insert(ENV_SPEND_WARN_FRACTION.to_owned(), good.to_owned());
            assert!(Config::from_vars(&vars).is_ok(), "rejected {good}");
        }
    }

    #[test]
    fn routing_table_path_honors_override_and_ignores_blank() {
        let mut vars = base_vars();
        vars.insert(ENV_CONFIG_ROOT.to_owned(), "/srv/repo".to_owned());
        vars.insert(
            ENV_ROUTING_TABLE_PATH.to_owned(),
            "config/routing.openrouter.toml".to_owned(),
        );
        let config = Config::from_vars(&vars).unwrap();
        assert_eq!(
            config.routing_table_path(),
            PathBuf::from("/srv/repo/config/routing.openrouter.toml")
        );

        vars.insert(
            ENV_ROUTING_TABLE_PATH.to_owned(),
            "/etc/mambo/routing.toml".to_owned(),
        );
        let absolute = Config::from_vars(&vars).unwrap();
        assert_eq!(
            absolute.routing_table_path(),
            PathBuf::from("/etc/mambo/routing.toml")
        );

        vars.insert(ENV_ROUTING_TABLE_PATH.to_owned(), "   ".to_owned());
        let fallback = Config::from_vars(&vars).unwrap();
        assert_eq!(
            fallback.routing_table_path(),
            PathBuf::from("/srv/repo/config/routing.v2.toml")
        );
    }

    #[test]
    fn redaction_strips_database_and_webhook_urls_with_credentials() {
        let mut vars = base_vars();
        vars.insert(ENV_CHANNEL.to_owned(), "webhook".to_owned());
        vars.insert(
            ENV_WEBHOOK_URL.to_owned(),
            "https://user:pass@hooks.example/secret-path".to_owned(),
        );
        let config = Config::from_vars(&vars).unwrap();
        let noisy = format!(
            "connect to {} failed; POST {} returned 500",
            config.database_url,
            config.webhook_url.as_deref().unwrap()
        );
        let clean = redact(&noisy, &config.secrets());
        assert!(!clean.contains("hunter2"));
        assert!(!clean.contains("secret-path"));
        assert!(!clean.contains("user:pass"));
        assert_eq!(
            clean,
            "connect to <redacted> failed; POST <redacted> returned 500"
        );
    }
}
