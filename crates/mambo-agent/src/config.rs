//! CLI declaration and fail-closed configuration resolution.
//!
//! Every boundary value is validated here before a [`AgentConfig`] exists:
//! gateway base URL, lease token, model, stage identity headers, numeric
//! bounds, workspace, and instruction text. A rejected configuration is one
//! [`AgentErrorCode::Config`] error.

use std::fmt;
use std::path::{Path, PathBuf};

use clap::Parser;
use reqwest::header::HeaderValue;

use crate::error::{AgentError, AgentErrorCode};

/// Environment variable carrying the stage lease token.
///
/// Verified in WP1 from `crates/stage-runner/src/adapters.rs` (which reads
/// `wire_profile::TOKEN_ENV`) and `crates/model-gateway/src/wire_profile.rs`,
/// where `TOKEN_ENV` is `"MAMBO_STAGE_TOKEN"`; recorded in
/// `docs/verified-facts/t1-facts.md`.
pub const LEASE_TOKEN_ENV: &str = "MAMBO_STAGE_TOKEN";
/// Environment variable carrying the gateway base URL.
pub const GATEWAY_BASE_URL_ENV: &str = "MAMBO_GATEWAY_BASE_URL";
/// Environment variable carrying the routed model identifier.
pub const MODEL_ENV: &str = "MAMBO_MODEL";
/// Environment variable carrying the stage request id header value.
pub const REQUEST_ID_ENV: &str = "MAMBO_REQUEST_ID";
/// Environment variable carrying the stage id header value.
pub const STAGE_ID_ENV: &str = "MAMBO_STAGE_ID";
/// Environment variable carrying the stage name header value.
pub const STAGE_NAME_ENV: &str = "MAMBO_STAGE_NAME";

/// Default turn ceiling (contract default `120`).
pub const DEFAULT_MAX_TURNS: u32 = 120;
/// Default tool-output byte cap (contract default `16384`).
pub const DEFAULT_MAX_TOOL_OUTPUT_BYTES: u64 = 16_384;
/// Default compaction threshold percentage (contract default `75`).
pub const DEFAULT_COMPACTION_THRESHOLD_PCT: u8 = 75;
/// Default command timeout in seconds (contract default `300`).
pub const DEFAULT_COMMAND_TIMEOUT_SECONDS: u64 = 300;
/// Default gateway request timeout in seconds (contract default `120`).
pub const DEFAULT_REQUEST_TIMEOUT_SECONDS: u64 = 120;

/// Command-line interface for the `mambo-agent` binary.
#[derive(Debug, Clone, Parser)]
#[command(
    name = "mambo-agent",
    version,
    about = "Headless coding agent for MAMBO execution stages"
)]
pub struct Cli {
    /// Maximum model turns before a `turn_cap` stop.
    #[arg(long, default_value_t = DEFAULT_MAX_TURNS)]
    pub max_turns: u32,
    /// Context window ceiling in tokens (required).
    #[arg(long)]
    pub max_context_tokens: u64,
    /// Maximum bytes of a tool result placed into model context.
    #[arg(long, default_value_t = DEFAULT_MAX_TOOL_OUTPUT_BYTES)]
    pub max_tool_output_bytes: u64,
    /// Context compaction trigger as a percentage of `max_context_tokens`.
    #[arg(long, default_value_t = DEFAULT_COMPACTION_THRESHOLD_PCT)]
    pub compaction_threshold_pct: u8,
    /// Timeout for a single tool command, in seconds.
    #[arg(long, default_value_t = DEFAULT_COMMAND_TIMEOUT_SECONDS)]
    pub command_timeout_seconds: u64,
    /// Total timeout for a gateway HTTP request, in seconds.
    #[arg(long, default_value_t = DEFAULT_REQUEST_TIMEOUT_SECONDS)]
    pub request_timeout_seconds: u64,
    /// Model identifier; overrides `MAMBO_MODEL`.
    #[arg(long)]
    pub model: Option<String>,
    /// Workspace root for the stage.
    #[arg(long)]
    pub workspace: PathBuf,
    /// Task instructions as inline text.
    #[arg(long)]
    pub instructions: Option<String>,
    /// Task instructions read from a file.
    #[arg(long)]
    pub instructions_file: Option<PathBuf>,
}

impl Cli {
    /// Resolve the process environment and filesystem into an [`AgentConfig`].
    pub fn resolve(&self) -> Result<AgentConfig, AgentError> {
        self.resolve_with(
            |name| std::env::var(name).ok(),
            |path| std::fs::read_to_string(path),
        )
    }

    /// Resolve against injected environment and file-reading seams.
    pub fn resolve_with<E, R>(&self, env: E, read_file: R) -> Result<AgentConfig, AgentError>
    where
        E: Fn(&str) -> Option<String>,
        R: Fn(&Path) -> std::io::Result<String>,
    {
        validate_bounds(self)?;

        let gateway_base_url = resolve_gateway_base_url(env(GATEWAY_BASE_URL_ENV))?;
        let lease_token = Secret::new(env(LEASE_TOKEN_ENV).unwrap_or_default())?;
        let model = resolve_model(self.model.as_deref(), env(MODEL_ENV))?;
        let stage_headers = StageHeaders {
            request_id: resolve_stage_header("request_id", REQUEST_ID_ENV, env(REQUEST_ID_ENV))?,
            stage_id: resolve_stage_header("stage_id", STAGE_ID_ENV, env(STAGE_ID_ENV))?,
            stage_name: resolve_stage_header("stage_name", STAGE_NAME_ENV, env(STAGE_NAME_ENV))?,
        };
        if self.workspace.as_os_str().is_empty() {
            return Err(config_error("--workspace must not be empty"));
        }
        let instructions = resolve_instructions(self, &read_file)?;

        Ok(AgentConfig {
            gateway_base_url,
            model,
            lease_token,
            stage_headers,
            max_turns: self.max_turns,
            max_context_tokens: self.max_context_tokens,
            max_tool_output_bytes: self.max_tool_output_bytes,
            compaction_threshold_pct: self.compaction_threshold_pct,
            command_timeout_seconds: self.command_timeout_seconds,
            request_timeout_seconds: self.request_timeout_seconds,
            workspace: self.workspace.clone(),
            instructions,
        })
    }
}

/// Resolved, immutable agent configuration.
///
/// Intentionally implements neither `Debug` nor `Display`: the value carries
/// the lease token, and only [`Secret`]'s redacting formatters may render it.
#[derive(Clone, PartialEq, Eq)]
pub struct AgentConfig {
    /// Gateway base URL without the `/v1/chat/completions` suffix.
    pub gateway_base_url: String,
    /// Routed model identifier.
    pub model: String,
    /// Stage lease token, redacted by its `Debug`/`Display` implementations.
    pub lease_token: Secret,
    /// Validated stage identity headers sent on every gateway request.
    pub stage_headers: StageHeaders,
    /// Maximum model turns before a `turn_cap` stop.
    pub max_turns: u32,
    /// Context window ceiling in tokens.
    pub max_context_tokens: u64,
    /// Maximum bytes of a tool result placed into model context.
    pub max_tool_output_bytes: u64,
    /// Context compaction trigger percentage.
    pub compaction_threshold_pct: u8,
    /// Timeout for a single tool command, in seconds.
    pub command_timeout_seconds: u64,
    /// Total timeout for a gateway request, in seconds.
    pub request_timeout_seconds: u64,
    /// Workspace root for the stage.
    pub workspace: PathBuf,
    /// Task instructions text.
    pub instructions: String,
}

/// Validated stage identity header values.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StageHeaders {
    /// `X-Mambo-Request-Id` value.
    pub request_id: HeaderValue,
    /// `X-Mambo-Stage-Id` value.
    pub stage_id: HeaderValue,
    /// `X-Mambo-Stage-Name` value.
    pub stage_name: HeaderValue,
}

/// Lease-token wrapper whose `Debug`/`Display` never print the token.
#[derive(Clone, PartialEq, Eq)]
pub struct Secret(String);

impl Secret {
    /// Wrap a non-empty lease token; empty or CR/LF-bearing values fail closed.
    pub fn new(value: impl Into<String>) -> Result<Self, AgentError> {
        let value = value.into();
        if value.is_empty() {
            return Err(config_error("lease token must not be empty"));
        }
        if value.contains('\r') || value.contains('\n') {
            return Err(config_error("lease token must not contain CR or LF"));
        }
        Ok(Self(value))
    }

    /// Borrow the raw token for the HTTP `Authorization` header only.
    #[must_use]
    pub fn expose(&self) -> &str {
        &self.0
    }

    /// Replace every occurrence of the token in `text` with `[REDACTED]`.
    #[must_use]
    pub fn redact(&self, text: &str) -> String {
        if self.0.is_empty() {
            text.to_owned()
        } else {
            text.replace(&self.0, "[REDACTED]")
        }
    }
}

impl fmt::Debug for Secret {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("Secret([REDACTED])")
    }
}

impl fmt::Display for Secret {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("[REDACTED]")
    }
}

fn config_error(message: impl Into<String>) -> AgentError {
    AgentError::new(AgentErrorCode::Config, message)
}

fn validate_bounds(cli: &Cli) -> Result<(), AgentError> {
    if cli.max_turns == 0 {
        return Err(config_error("--max-turns must be greater than zero"));
    }
    if cli.max_context_tokens == 0 {
        return Err(config_error(
            "--max-context-tokens must be greater than zero",
        ));
    }
    if cli.max_tool_output_bytes == 0 {
        return Err(config_error(
            "--max-tool-output-bytes must be greater than zero",
        ));
    }
    if cli.compaction_threshold_pct == 0 {
        return Err(config_error(
            "--compaction-threshold-pct must be greater than zero",
        ));
    }
    if cli.compaction_threshold_pct > 100 {
        return Err(config_error(
            "--compaction-threshold-pct must not exceed 100",
        ));
    }
    if cli.command_timeout_seconds == 0 {
        return Err(config_error(
            "--command-timeout-seconds must be greater than zero",
        ));
    }
    if cli.request_timeout_seconds == 0 {
        return Err(config_error(
            "--request-timeout-seconds must be greater than zero",
        ));
    }
    Ok(())
}

fn resolve_gateway_base_url(raw: Option<String>) -> Result<String, AgentError> {
    let raw = raw.unwrap_or_default();
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(config_error(format!(
            "{GATEWAY_BASE_URL_ENV} must not be empty"
        )));
    }
    if trimmed.contains('\r') || trimmed.contains('\n') {
        return Err(config_error(format!(
            "{GATEWAY_BASE_URL_ENV} must not contain CR or LF"
        )));
    }
    let parsed = reqwest::Url::parse(trimmed).map_err(|error| {
        config_error(format!(
            "{GATEWAY_BASE_URL_ENV} is not a valid URL: {error}"
        ))
    })?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return Err(config_error(format!(
            "{GATEWAY_BASE_URL_ENV} must use the http or https scheme"
        )));
    }
    Ok(trimmed.trim_end_matches('/').to_owned())
}

fn resolve_model(flag: Option<&str>, env: Option<String>) -> Result<String, AgentError> {
    let model = match flag {
        Some(model) => model.to_owned(),
        None => env.unwrap_or_default(),
    };
    if model.is_empty() {
        return Err(config_error(format!(
            "model must not be empty (set --model or {MODEL_ENV})"
        )));
    }
    if model.contains('\r') || model.contains('\n') {
        return Err(config_error("model must not contain CR or LF"));
    }
    Ok(model)
}

fn resolve_stage_header(
    field: &str,
    env_name: &str,
    raw: Option<String>,
) -> Result<HeaderValue, AgentError> {
    let Some(raw) = raw else {
        return Err(config_error(format!("{env_name} must be set ({field})")));
    };
    if raw.is_empty() {
        return Err(config_error(format!(
            "{env_name} must not be empty ({field})"
        )));
    }
    if raw.contains('\r') || raw.contains('\n') {
        return Err(config_error(format!(
            "{env_name} must not contain CR or LF ({field})"
        )));
    }
    raw.parse::<HeaderValue>().map_err(|_| {
        config_error(format!(
            "{env_name} is not a valid HTTP header value ({field})"
        ))
    })
}

fn resolve_instructions<R>(cli: &Cli, read_file: &R) -> Result<String, AgentError>
where
    R: Fn(&Path) -> std::io::Result<String>,
{
    match (&cli.instructions, &cli.instructions_file) {
        (Some(_), Some(_)) => Err(config_error(
            "--instructions and --instructions-file are mutually exclusive",
        )),
        (Some(text), None) => {
            if text.is_empty() {
                Err(config_error("--instructions must not be empty"))
            } else {
                Ok(text.clone())
            }
        }
        (None, Some(path)) => {
            if path.as_os_str().is_empty() {
                return Err(config_error("--instructions-file must not be empty"));
            }
            let content = read_file(path).map_err(|error| {
                config_error(format!(
                    "cannot read instructions file {}: {error}",
                    path.display()
                ))
            })?;
            if content.is_empty() {
                Err(config_error(format!(
                    "instructions file {} is empty",
                    path.display()
                )))
            } else {
                Ok(content)
            }
        }
        (None, None) => Err(config_error(
            "instructions are required via --instructions or --instructions-file",
        )),
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::io;

    use clap::error::ErrorKind;

    use super::*;

    fn base_args() -> Vec<&'static str> {
        vec![
            "mambo-agent",
            "--workspace",
            "/workspace",
            "--max-context-tokens",
            "100000",
            "--instructions",
            "do the work",
        ]
    }

    fn valid_env() -> HashMap<&'static str, &'static str> {
        HashMap::from([
            (GATEWAY_BASE_URL_ENV, "http://127.0.0.1:43117"),
            (LEASE_TOKEN_ENV, "test-token-placeholder"),
            (MODEL_ENV, "test-model"),
            (REQUEST_ID_ENV, "req-1"),
            (STAGE_ID_ENV, "stage-1"),
            (STAGE_NAME_ENV, "code"),
        ])
    }

    fn parse(args: &[&str]) -> Cli {
        Cli::try_parse_from(args).expect("valid cli arguments")
    }

    fn resolve_with_env(cli: &Cli, env: &HashMap<&str, &str>) -> Result<AgentConfig, AgentError> {
        cli.resolve_with(
            |name| env.get(name).map(|value| (*value).to_owned()),
            |_| Ok(String::new()),
        )
    }

    fn expect_config_error(result: Result<AgentConfig, AgentError>, needle: &str) {
        let error = match result {
            Ok(_) => panic!("expected a config error containing {needle:?}"),
            Err(error) => error,
        };
        assert_eq!(error.code(), AgentErrorCode::Config);
        assert!(
            error.message().contains(needle),
            "message {:?} should contain {needle:?}",
            error.message()
        );
    }

    #[test]
    fn version_flag_reports_the_crate_version_and_exits_zero() {
        let error = Cli::try_parse_from(["mambo-agent", "--version"])
            .expect_err("--version exits before a parsed command exists");
        assert_eq!(error.kind(), ErrorKind::DisplayVersion);
        assert_eq!(error.exit_code(), 0);
        assert!(error.to_string().contains(env!("CARGO_PKG_VERSION")));
    }

    #[test]
    fn defaults_match_the_contract_when_omitted() {
        let cli = parse(&base_args());
        let config = resolve_with_env(&cli, &valid_env()).expect("valid config");
        assert_eq!(config.max_turns, 120);
        assert_eq!(config.max_tool_output_bytes, 16_384);
        assert_eq!(config.compaction_threshold_pct, 75);
        assert_eq!(config.command_timeout_seconds, 300);
        assert_eq!(config.request_timeout_seconds, 120);
        assert_eq!(config.max_context_tokens, 100_000);
    }

    #[test]
    fn resolves_all_fields_from_env_and_cli() {
        let cli = parse(&base_args());
        let config = resolve_with_env(&cli, &valid_env()).expect("valid config");
        assert_eq!(config.gateway_base_url, "http://127.0.0.1:43117");
        assert_eq!(config.model, "test-model");
        assert_eq!(config.lease_token.expose(), "test-token-placeholder");
        assert_eq!(config.stage_headers.request_id, "req-1");
        assert_eq!(config.stage_headers.stage_id, "stage-1");
        assert_eq!(config.stage_headers.stage_name, "code");
        assert_eq!(config.workspace, PathBuf::from("/workspace"));
        assert_eq!(config.instructions, "do the work");
    }

    #[test]
    fn cli_values_override_defaults_and_model_flag_overrides_env() {
        let mut args = base_args();
        args.extend([
            "--max-turns",
            "7",
            "--max-tool-output-bytes",
            "99",
            "--compaction-threshold-pct",
            "60",
            "--command-timeout-seconds",
            "11",
            "--request-timeout-seconds",
            "13",
            "--model",
            "flag-model",
        ]);
        let cli = parse(&args);
        let config = resolve_with_env(&cli, &valid_env()).expect("valid config");
        assert_eq!(config.max_turns, 7);
        assert_eq!(config.max_tool_output_bytes, 99);
        assert_eq!(config.compaction_threshold_pct, 60);
        assert_eq!(config.command_timeout_seconds, 11);
        assert_eq!(config.request_timeout_seconds, 13);
        assert_eq!(config.model, "flag-model");
    }

    #[test]
    fn lease_token_is_read_from_the_verified_stage_runner_env_var() {
        assert_eq!(LEASE_TOKEN_ENV, "MAMBO_STAGE_TOKEN");
        let cli = parse(&base_args());
        let config = cli
            .resolve_with(
                |name| match name {
                    LEASE_TOKEN_ENV => Some("placeholder-from-stage-runner".to_owned()),
                    GATEWAY_BASE_URL_ENV => Some("http://127.0.0.1:43117".to_owned()),
                    MODEL_ENV => Some("test-model".to_owned()),
                    REQUEST_ID_ENV => Some("req-1".to_owned()),
                    STAGE_ID_ENV => Some("stage-1".to_owned()),
                    STAGE_NAME_ENV => Some("code".to_owned()),
                    _ => None,
                },
                |_| Ok(String::new()),
            )
            .expect("valid config");
        assert_eq!(config.lease_token.expose(), "placeholder-from-stage-runner");
        assert_eq!(config.lease_token.to_string(), "[REDACTED]");
    }

    #[test]
    fn rejects_empty_gateway_base_url() {
        let cli = parse(&base_args());
        let mut env = valid_env();
        env.insert(GATEWAY_BASE_URL_ENV, "");
        expect_config_error(resolve_with_env(&cli, &env), GATEWAY_BASE_URL_ENV);
    }

    #[test]
    fn rejects_empty_lease_token() {
        let cli = parse(&base_args());
        let mut env = valid_env();
        env.insert(LEASE_TOKEN_ENV, "");
        expect_config_error(resolve_with_env(&cli, &env), "lease token");
    }

    #[test]
    fn rejects_empty_model() {
        let cli = parse(&base_args());
        let mut env = valid_env();
        env.insert(MODEL_ENV, "");
        expect_config_error(resolve_with_env(&cli, &env), "model");
    }

    #[test]
    fn rejects_empty_or_crlf_stage_header_values() {
        for (env_name, env_var) in [
            ("request_id", REQUEST_ID_ENV),
            ("stage_id", STAGE_ID_ENV),
            ("stage_name", STAGE_NAME_ENV),
        ] {
            let cli = parse(&base_args());
            for value in ["", "a\rb", "a\nb"] {
                let mut env = valid_env();
                env.insert(env_var, value);
                expect_config_error(resolve_with_env(&cli, &env), env_name);
            }
        }
    }

    #[test]
    fn rejects_zero_numeric_bounds() {
        for (flag, value) in [
            ("--max-turns", "0"),
            ("--max-tool-output-bytes", "0"),
            ("--compaction-threshold-pct", "0"),
            ("--command-timeout-seconds", "0"),
            ("--request-timeout-seconds", "0"),
        ] {
            let mut args = base_args();
            args.extend([flag, value]);
            let cli = parse(&args);
            expect_config_error(resolve_with_env(&cli, &valid_env()), flag);
        }

        let zero_context = vec![
            "mambo-agent",
            "--workspace",
            "/workspace",
            "--max-context-tokens",
            "0",
            "--instructions",
            "do the work",
        ];
        let cli = parse(&zero_context);
        expect_config_error(resolve_with_env(&cli, &valid_env()), "--max-context-tokens");
    }

    #[test]
    fn rejects_out_of_range_compaction_threshold() {
        let mut args = base_args();
        args.extend(["--compaction-threshold-pct", "101"]);
        let cli = parse(&args);
        expect_config_error(
            resolve_with_env(&cli, &valid_env()),
            "--compaction-threshold-pct",
        );
    }

    #[test]
    fn rejects_conflicting_instruction_sources() {
        let mut args = base_args();
        args.extend(["--instructions-file", "/tmp/instructions.txt"]);
        let cli = parse(&args);
        expect_config_error(resolve_with_env(&cli, &valid_env()), "mutually exclusive");
    }

    #[test]
    fn rejects_unreadable_instruction_file() {
        let args = vec![
            "mambo-agent",
            "--workspace",
            "/workspace",
            "--max-context-tokens",
            "100000",
            "--instructions-file",
            "/missing-instructions.md",
        ];
        let cli = parse(&args);
        let result = cli.resolve_with(
            |name| valid_env().get(name).map(|value| (*value).to_owned()),
            |_| {
                Err(io::Error::new(
                    io::ErrorKind::NotFound,
                    "no such file or directory",
                ))
            },
        );
        expect_config_error(result, "cannot read instructions file");
    }

    #[test]
    fn rejects_missing_instructions() {
        let args = vec![
            "mambo-agent",
            "--workspace",
            "/workspace",
            "--max-context-tokens",
            "100000",
        ];
        let cli = parse(&args);
        expect_config_error(
            resolve_with_env(&cli, &valid_env()),
            "instructions are required",
        );
    }

    #[test]
    fn rejects_empty_instruction_file() {
        let args = vec![
            "mambo-agent",
            "--workspace",
            "/workspace",
            "--max-context-tokens",
            "100000",
            "--instructions-file",
            "/tmp/empty-instructions.md",
        ];
        let cli = parse(&args);
        let result = cli.resolve_with(
            |name| valid_env().get(name).map(|value| (*value).to_owned()),
            |_| Ok(String::new()),
        );
        expect_config_error(result, "is empty");
    }

    #[test]
    fn reads_instructions_from_file() {
        let args = vec![
            "mambo-agent",
            "--workspace",
            "/workspace",
            "--max-context-tokens",
            "100000",
            "--instructions-file",
            "/tmp/instructions.md",
        ];
        let cli = parse(&args);
        let config = cli
            .resolve_with(
                |name| valid_env().get(name).map(|value| (*value).to_owned()),
                |path| {
                    assert_eq!(path, Path::new("/tmp/instructions.md"));
                    Ok("from file".to_owned())
                },
            )
            .expect("valid config");
        assert_eq!(config.instructions, "from file");
    }

    #[test]
    fn secret_formatters_and_validation_redact_and_reject() {
        let secret = Secret::new("raw-token-value").expect("non-empty secret");
        assert_eq!(secret.expose(), "raw-token-value");
        assert_eq!(format!("{secret:?}"), "Secret([REDACTED])");
        assert_eq!(format!("{secret}"), "[REDACTED]");
        assert!(!format!("{secret:?} {secret}").contains("raw-token-value"));
        assert_eq!(secret.redact("x raw-token-value y"), "x [REDACTED] y");
        assert_eq!(
            Secret::new("").expect_err("empty token rejected").code(),
            AgentErrorCode::Config
        );
        assert_eq!(
            Secret::new("bad\ntoken")
                .expect_err("crlf token rejected")
                .code(),
            AgentErrorCode::Config
        );
    }
}
