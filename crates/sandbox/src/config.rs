use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use crate::error::SandboxError;

/// The exact config version this crate supports; anything else rejects.
pub const SUPPORTED_CONFIG_VERSION: &str = "plane-a.v1";

/// Recognized execution-stage vocabulary (SALSA-2-02: the Plane A
/// execution loop is `code → review → fix → test`, plus the MAMBO-3-50
/// deterministic `verify` arbiter — `contracts/stages/verify.v0.json`).
/// Planning stages run in-process and never reach Plane A.
/// `config/plane-a.toml` must carry an explicit allowlist for every one
/// of these names and for nothing else.
pub const EXECUTION_STAGE_NAMES: [&str; 5] = ["code", "fix", "review", "test", "verify"];

/// Validated, immutable Plane A configuration (`config/plane-a.toml`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SandboxConfig {
    version: String,
    sandbox_image: String,
    compose_file: PathBuf,
    proxy: ProxyConfig,
    stage_allowlists: BTreeMap<String, DomainAllowlist>,
    gateway_sandbox_host: Option<String>,
    toolchain: Option<ToolchainConfig>,
}

/// Authoritative manifest of binaries and pinned versions baked into the
/// Plane A sandbox image (`[toolchain]` in `config/plane-a.toml`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolchainConfig {
    pub rustc: String,
    pub node: String,
    pub pnpm: String,
    pub playwright: String,
    pub available_commands: Vec<String>,
    pub unavailable_tools: Vec<String>,
}

impl ToolchainConfig {
    /// Deterministic prompt block injected into planning stages (`architect`,
    /// `tickets`, program decomposition) so plans and tickets never pick
    /// tools or browser revisions absent from the offline Plane A sandbox.
    #[must_use]
    pub fn planning_prompt_block(&self) -> String {
        format!(
            "\n\nPLANE A SANDBOX TOOLCHAIN (authoritative; verified at image build time):\n\
             - Installed runtimes and exact pins: rustc {rustc}, node {node}, npm (bundled with node), \
             pnpm {pnpm}, playwright {playwright} (offline Chromium revision is keyed to playwright {playwright} — \
             any JS/TS product using Playwright MUST pin `@playwright/test` and `playwright` to exactly `{playwright}`).\n\
             - Available commands on PATH (both login shells and shell-free `docker exec` test stages): {avail}.\n\
             - NOT installed (do NOT require in tickets, package.json, or test-commands.v2.toml): {unavail}.\n\
             - Any JS/TS product registered in `config/test-commands.v2.toml` MUST include its deterministic install step \
             (`[\"npm\", \"ci\"]` or `[\"pnpm\", \"install\", \"--frozen-lockfile\"]`) BEFORE `build`/`test`/`lint` commands, \
             because clean test checkouts do not commit `node_modules`.\n\
             - Secret-scanner hygiene (`gitleaks` at publish admission): test fixtures MUST use short, low-entropy synthetic \
             placeholders (e.g. `\"test-placeholder\"`) and NEVER high-entropy hex/base64 strings or key-like literals next \
             to identifiers such as `apiKey`, `secret`, `token`, or `credential`, or publish admission will refuse the patch.",
            rustc = self.rustc,
            node = self.node,
            pnpm = self.pnpm,
            playwright = self.playwright,
            avail = self.available_commands.join(", "),
            unavail = self.unavailable_tools.join(", "),
        )
    }
}

/// The container-visible model-gateway endpoint for a stage that holds a
/// facade lease (SALSA-2-21, E2-20 option (a)): the configured
/// `[gateway].sandbox_host` plus the facade's actually-bound port. Carried
/// through launch into policy render, where it becomes the tightest-scope
/// plain-HTTP allow for exactly this `host:port`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GatewayEndpoint {
    host: String,
    port: u16,
}

impl GatewayEndpoint {
    /// Fail-closed constructor: the host must be an exact DNS hostname and
    /// the port nonzero, otherwise no policy may be rendered from it.
    pub fn new(host: &str, port: u16) -> Result<Self, SandboxError> {
        validate_hostname(host)
            .map_err(|reason| SandboxError::InvalidConfig(format!("gateway host: {reason}")))?;
        if port == 0 {
            return Err(SandboxError::InvalidConfig(
                "gateway port must be in 1..=65535".to_owned(),
            ));
        }
        Ok(Self {
            host: host.to_owned(),
            port,
        })
    }

    #[must_use]
    pub fn host(&self) -> &str {
        &self.host
    }

    #[must_use]
    pub const fn port(&self) -> u16 {
        self.port
    }
}

/// Stage-proxy settings from `[proxy]`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProxyConfig {
    /// Digest-pinned proxy image reference.
    pub image: String,
    /// Prefix for per-stage `internal: true` Docker network names.
    pub internal_network_prefix: String,
    /// Name of the shared egress-capable network (compose-owned); only
    /// stage proxies are ever attached to it.
    pub egress_network: String,
    /// DNS alias of the stage proxy on the stage's internal network.
    pub host: String,
    /// Proxy listen port.
    pub port: u16,
    /// Root for per-stage generated proxy state (rendered policy + logs).
    pub denial_log_root: PathBuf,
    /// The proxy's native policy template.
    pub policy_template: PathBuf,
}

/// Immutable per-stage egress allowlist: exact DNS hostnames only.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DomainAllowlist {
    hosts: Vec<String>,
}

impl DomainAllowlist {
    pub fn hosts(&self) -> &[String] {
        &self.hosts
    }
}

impl SandboxConfig {
    pub fn version(&self) -> &str {
        &self.version
    }

    /// Digest-pinned sandbox image reference (`name@sha256:<64 hex>`).
    pub fn sandbox_image(&self) -> &str {
        &self.sandbox_image
    }

    /// Repository part of the sandbox image reference (before `@`).
    pub fn sandbox_repository(&self) -> &str {
        self.sandbox_image
            .split_once('@')
            .map(|(repo, _)| repo)
            .unwrap_or(&self.sandbox_image)
    }

    pub fn compose_file(&self) -> &Path {
        &self.compose_file
    }

    pub fn proxy(&self) -> &ProxyConfig {
        &self.proxy
    }

    /// The hostname at which stage containers (via the stage proxy) reach
    /// host-loopback factory services, from the optional `[gateway]`
    /// section. `None` when the section is absent: stages that hold a
    /// facade lease must then fail closed instead of launching an agent
    /// that can never reach the gateway (SALSA-2-21).
    #[must_use]
    pub fn gateway_sandbox_host(&self) -> Option<&str> {
        self.gateway_sandbox_host.as_deref()
    }

    /// Authoritative Plane A sandbox toolchain manifest from `[toolchain]`.
    #[must_use]
    pub fn toolchain(&self) -> Option<&ToolchainConfig> {
        self.toolchain.as_ref()
    }
}

/// Returns the `[toolchain]` manifest parsed from the committed
/// `config/plane-a.toml` (validated by unit tests in this crate).
#[must_use]
pub fn committed_toolchain() -> ToolchainConfig {
    let source = include_str!("../../../config/plane-a.toml");
    parse_config(source, Path::new("."))
        .expect("committed config/plane-a.toml must parse")
        .toolchain
        .expect("committed config/plane-a.toml must carry [toolchain]")
}

/// Load and validate `config/plane-a.toml`. Fail-closed: missing or
/// malformed fields, an unknown version, an unpinned image reference,
/// unknown stage names, or an unknown key all reject. Relative paths are
/// resolved against the parent of the directory containing the config
/// file (the repository root for the committed layout).
pub fn load_config(path: &Path) -> Result<SandboxConfig, SandboxError> {
    let canonical = fs::canonicalize(path).map_err(|error| {
        SandboxError::InvalidConfig(format!("cannot locate {}: {error}", path.display()))
    })?;
    let source = fs::read_to_string(&canonical).map_err(|error| {
        SandboxError::InvalidConfig(format!("cannot read {}: {error}", canonical.display()))
    })?;
    let base = canonical
        .parent()
        .and_then(Path::parent)
        .ok_or_else(|| {
            SandboxError::InvalidConfig("config file has no resolvable repository root".to_owned())
        })?
        .to_path_buf();
    parse_config(&source, &base)
}

pub(crate) fn parse_config(source: &str, base: &Path) -> Result<SandboxConfig, SandboxError> {
    let document: toml::Value = toml::from_str(source)
        .map_err(|error| SandboxError::InvalidConfig(format!("cannot parse TOML: {error}")))?;
    let table = document
        .as_table()
        .ok_or_else(|| SandboxError::InvalidConfig("root must be a table".to_owned()))?;

    reject_unknown_keys(
        table,
        &[
            "version",
            "compose_file",
            "sandbox_image",
            "proxy",
            "stage_allowlists",
            "gateway",
            "toolchain",
        ],
        "top level",
    )?;

    let version = required_string(table, "version", "top level")?.to_owned();
    if version != SUPPORTED_CONFIG_VERSION {
        return Err(SandboxError::UnsupportedConfigVersion(version));
    }

    let compose_file = resolve_path(base, required_string(table, "compose_file", "top level")?)?;

    let sandbox_table = required_table(table, "sandbox_image")?;
    reject_unknown_keys(sandbox_table, &["reference"], "sandbox_image")?;
    let sandbox_image = required_string(sandbox_table, "reference", "sandbox_image")?.to_owned();
    validate_pinned_reference(&sandbox_image)?;

    let proxy_table = required_table(table, "proxy")?;
    reject_unknown_keys(
        proxy_table,
        &[
            "image",
            "internal_network_prefix",
            "egress_network",
            "host",
            "port",
            "denial_log_root",
            "policy_template",
        ],
        "proxy",
    )?;
    let proxy_image = required_string(proxy_table, "image", "proxy")?.to_owned();
    validate_pinned_reference(&proxy_image)?;
    let internal_network_prefix =
        required_string(proxy_table, "internal_network_prefix", "proxy")?.to_owned();
    validate_resource_token("proxy.internal_network_prefix", &internal_network_prefix)?;
    let egress_network = required_string(proxy_table, "egress_network", "proxy")?.to_owned();
    validate_resource_token("proxy.egress_network", &egress_network)?;
    let proxy_host = required_string(proxy_table, "host", "proxy")?.to_owned();
    validate_hostname(&proxy_host)
        .map_err(|reason| SandboxError::InvalidConfig(format!("proxy.host: {reason}")))?;
    let port = proxy_table
        .get("port")
        .and_then(toml::Value::as_integer)
        .ok_or_else(|| SandboxError::InvalidConfig("proxy.port must be an integer".to_owned()))?;
    let port = u16::try_from(port)
        .ok()
        .filter(|value| *value != 0)
        .ok_or_else(|| SandboxError::InvalidConfig("proxy.port must be in 1..=65535".to_owned()))?;
    let denial_log_root = resolve_path(
        base,
        required_string(proxy_table, "denial_log_root", "proxy")?,
    )?;
    let policy_template = resolve_path(
        base,
        required_string(proxy_table, "policy_template", "proxy")?,
    )?;

    let allowlist_table = required_table(table, "stage_allowlists")?;
    let mut stage_allowlists = BTreeMap::new();
    for (stage, value) in allowlist_table {
        if !EXECUTION_STAGE_NAMES.contains(&stage.as_str()) {
            return Err(SandboxError::InvalidConfig(format!(
                "stage_allowlists contains unrecognized stage name: {stage}"
            )));
        }
        let hosts = value.as_array().ok_or_else(|| {
            SandboxError::InvalidConfig(format!("stage_allowlists.{stage} must be an array"))
        })?;
        if hosts.is_empty() {
            return Err(SandboxError::InvalidConfig(format!(
                "stage_allowlists.{stage} must not be empty (there is no default-allow list; \
                 an egress-free stage still names its policy explicitly)"
            )));
        }
        let mut parsed = Vec::with_capacity(hosts.len());
        for host in hosts {
            let host = host.as_str().ok_or_else(|| {
                SandboxError::InvalidConfig(format!(
                    "stage_allowlists.{stage} entries must be strings"
                ))
            })?;
            validate_hostname(host).map_err(|reason| {
                SandboxError::InvalidConfig(format!("stage_allowlists.{stage}: {reason}"))
            })?;
            if parsed.contains(&host.to_owned()) {
                return Err(SandboxError::InvalidConfig(format!(
                    "stage_allowlists.{stage} lists {host} twice"
                )));
            }
            parsed.push(host.to_owned());
        }
        stage_allowlists.insert(stage.clone(), DomainAllowlist { hosts: parsed });
    }
    for stage in EXECUTION_STAGE_NAMES {
        if !stage_allowlists.contains_key(stage) {
            return Err(SandboxError::InvalidConfig(format!(
                "stage_allowlists is missing required execution stage: {stage}"
            )));
        }
    }

    // Optional `[gateway]` section (SALSA-2-21): when present it must be
    // well-formed and carry a valid hostname; when absent, leased stages
    // fail closed at the runner instead of launching unreachable agents.
    let gateway_sandbox_host = match table.get("gateway") {
        None => None,
        Some(value) => {
            let gateway_table = value
                .as_table()
                .ok_or_else(|| SandboxError::InvalidConfig("gateway must be a table".to_owned()))?;
            reject_unknown_keys(gateway_table, &["sandbox_host"], "gateway")?;
            let host = required_string(gateway_table, "sandbox_host", "gateway")?;
            validate_hostname(host).map_err(|reason| {
                SandboxError::InvalidConfig(format!("gateway.sandbox_host: {reason}"))
            })?;
            Some(host.to_owned())
        }
    };

    let toolchain = match table.get("toolchain") {
        None => None,
        Some(value) => {
            let tc = value.as_table().ok_or_else(|| {
                SandboxError::InvalidConfig("toolchain must be a table".to_owned())
            })?;
            reject_unknown_keys(
                tc,
                &[
                    "rustc",
                    "node",
                    "pnpm",
                    "playwright",
                    "available_commands",
                    "unavailable_tools",
                ],
                "toolchain",
            )?;
            let parse_nonempty_list = |key: &str| -> Result<Vec<String>, SandboxError> {
                let items = tc.get(key).and_then(toml::Value::as_array).ok_or_else(|| {
                    SandboxError::InvalidConfig(format!("toolchain.{key} must be an array"))
                })?;
                if items.is_empty() {
                    return Err(SandboxError::InvalidConfig(format!(
                        "toolchain.{key} must not be empty"
                    )));
                }
                items
                    .iter()
                    .map(|item| {
                        item.as_str()
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                            .map(ToOwned::to_owned)
                            .ok_or_else(|| {
                                SandboxError::InvalidConfig(format!(
                                    "toolchain.{key} entries must be non-empty strings"
                                ))
                            })
                    })
                    .collect()
            };
            Some(ToolchainConfig {
                rustc: required_string(tc, "rustc", "toolchain")?.to_owned(),
                node: required_string(tc, "node", "toolchain")?.to_owned(),
                pnpm: required_string(tc, "pnpm", "toolchain")?.to_owned(),
                playwright: required_string(tc, "playwright", "toolchain")?.to_owned(),
                available_commands: parse_nonempty_list("available_commands")?,
                unavailable_tools: parse_nonempty_list("unavailable_tools")?,
            })
        }
    };

    Ok(SandboxConfig {
        version,
        sandbox_image,
        compose_file,
        proxy: ProxyConfig {
            image: proxy_image,
            internal_network_prefix,
            egress_network,
            host: proxy_host,
            port,
            denial_log_root,
            policy_template,
        },
        stage_allowlists,
        gateway_sandbox_host,
        toolchain,
    })
}

/// Resolve the egress allowlist for a stage name. Fail-closed: a stage
/// name without an explicit configured allowlist is an error, never a
/// default-allow.
pub fn allowlist_for<'a>(
    config: &'a SandboxConfig,
    stage_name: &str,
) -> Result<&'a DomainAllowlist, SandboxError> {
    config
        .stage_allowlists
        .get(stage_name)
        .ok_or_else(|| SandboxError::UnknownStageName(stage_name.to_owned()))
}

fn resolve_path(base: &Path, value: &str) -> Result<PathBuf, SandboxError> {
    if value.trim().is_empty() {
        return Err(SandboxError::InvalidConfig(
            "path values must not be empty".to_owned(),
        ));
    }
    let path = Path::new(value);
    Ok(if path.is_absolute() {
        path.to_path_buf()
    } else {
        base.join(path)
    })
}

fn required_table<'a>(table: &'a toml::Table, name: &str) -> Result<&'a toml::Table, SandboxError> {
    table
        .get(name)
        .and_then(toml::Value::as_table)
        .ok_or_else(|| SandboxError::InvalidConfig(format!("{name} table is required")))
}

fn required_string<'a>(
    table: &'a toml::Table,
    name: &str,
    context: &str,
) -> Result<&'a str, SandboxError> {
    let value = table
        .get(name)
        .and_then(toml::Value::as_str)
        .ok_or_else(|| {
            SandboxError::InvalidConfig(format!("{context}: {name} string is required"))
        })?;
    if value.trim().is_empty() {
        return Err(SandboxError::InvalidConfig(format!(
            "{context}: {name} must not be empty"
        )));
    }
    Ok(value)
}

fn reject_unknown_keys(
    table: &toml::Table,
    allowed: &[&str],
    context: &str,
) -> Result<(), SandboxError> {
    for key in table.keys() {
        if !allowed.contains(&key.as_str()) {
            return Err(SandboxError::InvalidConfig(format!(
                "{context}: unknown key {key}"
            )));
        }
    }
    Ok(())
}

/// Accept only `name@sha256:<64 lowercase hex>`; reject tags (including
/// `latest`), bare digests, and bare image IDs.
pub(crate) fn validate_pinned_reference(reference: &str) -> Result<(), SandboxError> {
    let reject = || SandboxError::UnpinnedImageReference(reference.to_owned());
    let (repository, digest) = reference.split_once('@').ok_or_else(reject)?;
    let hex = digest.strip_prefix("sha256:").ok_or_else(reject)?;
    if hex.len() != 64
        || !hex
            .chars()
            .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
    {
        return Err(reject());
    }
    if repository.is_empty()
        || repository.contains('@')
        || !repository
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || "./:-_".contains(c))
    {
        return Err(reject());
    }
    // A colon in the final path segment is a tag; a colon before the first
    // slash is a registry port, which is fine.
    let last_segment = repository.rsplit('/').next().unwrap_or(repository);
    if last_segment.contains(':') {
        return Err(reject());
    }
    if !repository.contains('/') && repository.contains(':') {
        return Err(reject());
    }
    Ok(())
}

/// Exact DNS hostnames only: no scheme, path, port, wildcard, underscore,
/// or IP literal.
pub(crate) fn validate_hostname(host: &str) -> Result<(), String> {
    if host.is_empty() || host.len() > 253 {
        return Err(format!("invalid hostname length: {host:?}"));
    }
    let labels: Vec<&str> = host.split('.').collect();
    for label in &labels {
        if label.is_empty() || label.len() > 63 {
            return Err(format!("invalid hostname label in {host:?}"));
        }
        if !label
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
        {
            return Err(format!(
                "hostname {host:?} must be lowercase DNS (no scheme/path/port/wildcard)"
            ));
        }
        if label.starts_with('-') || label.ends_with('-') {
            return Err(format!(
                "hostname label starts/ends with hyphen in {host:?}"
            ));
        }
    }
    if labels
        .iter()
        .all(|label| label.chars().all(|c| c.is_ascii_digit()))
    {
        return Err(format!("IP literals are not allowed: {host:?}"));
    }
    Ok(())
}

/// Docker resource name tokens from config (network names/prefixes).
fn validate_resource_token(field: &str, value: &str) -> Result<(), SandboxError> {
    let valid = !value.is_empty()
        && value.len() <= 64
        && value
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
        && !value.starts_with('-')
        && !value.ends_with('-');
    if valid {
        Ok(())
    } else {
        Err(SandboxError::InvalidConfig(format!(
            "{field} must be lowercase alphanumeric/hyphen: {value:?}"
        )))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DIGEST: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

    fn valid_source() -> String {
        format!(
            r#"
version = "plane-a.v1"
compose_file = "infra/plane-a/docker-compose.yml"

[sandbox_image]
reference = "127.0.0.1:5010/mambo/plane-a-sandbox@sha256:{DIGEST}"

[proxy]
image = "docker.io/ubuntu/squid@sha256:{DIGEST}"
internal_network_prefix = "mambo-plane-a-net"
egress_network = "mambo-plane-a-egress"
host = "proxy"
port = 3128
denial_log_root = ".tmp/plane-a"
policy_template = "infra/plane-a/squid-policy.conf.tmpl"

[stage_allowlists]
code = ["host.docker.internal", "github.com"]
review = ["host.docker.internal"]
fix = ["github.com"]
test = ["crates.io"]
verify = ["crates.io"]

[gateway]
sandbox_host = "host.docker.internal"
"#
        )
    }

    fn parse(source: &str) -> Result<SandboxConfig, SandboxError> {
        parse_config(source, Path::new("/repo"))
    }

    #[test]
    fn valid_config_parses_and_resolves_paths() {
        let config = parse(&valid_source()).expect("valid config");
        assert_eq!(config.version(), SUPPORTED_CONFIG_VERSION);
        assert_eq!(
            config.sandbox_repository(),
            "127.0.0.1:5010/mambo/plane-a-sandbox"
        );
        assert_eq!(
            config.compose_file(),
            Path::new("/repo/infra/plane-a/docker-compose.yml")
        );
        assert_eq!(
            config.proxy().denial_log_root,
            PathBuf::from("/repo/.tmp/plane-a")
        );
        assert_eq!(config.proxy().port, 3128);
    }

    #[test]
    fn committed_config_is_structurally_valid() {
        // The committed file's digest value changes with each pinned build;
        // structural validity (version, pinning, stage coverage) must hold.
        let source = include_str!("../../../config/plane-a.toml");
        let config = parse(source).expect("committed config/plane-a.toml must validate");
        for stage in EXECUTION_STAGE_NAMES {
            assert!(
                !allowlist_for(&config, stage)
                    .expect("stage")
                    .hosts()
                    .is_empty()
            );
        }
        let tc = config
            .toolchain()
            .expect("committed config/plane-a.toml must declare [toolchain]");
        assert_eq!(tc.pnpm, "10.34.10");
        assert_eq!(tc.playwright, "1.65.2");
        assert!(tc.available_commands.iter().any(|c| c == "pnpm"));
        assert!(tc.unavailable_tools.iter().any(|c| c == "bun"));
        assert!(tc.planning_prompt_block().contains("playwright 1.65.2"));
    }

    #[test]
    fn unknown_version_rejects() {
        let source = valid_source().replace("plane-a.v1", "plane-a.v9");
        assert_eq!(
            parse(&source),
            Err(SandboxError::UnsupportedConfigVersion(
                "plane-a.v9".to_owned()
            ))
        );
    }

    #[test]
    fn missing_version_rejects() {
        let source = valid_source().replace("version = \"plane-a.v1\"", "");
        assert!(matches!(
            parse(&source),
            Err(SandboxError::InvalidConfig(_))
        ));
    }

    #[test]
    fn floating_tag_rejects() {
        let source = valid_source().replace(
            &format!("127.0.0.1:5010/mambo/plane-a-sandbox@sha256:{DIGEST}"),
            "127.0.0.1:5010/mambo/plane-a-sandbox:latest",
        );
        assert!(matches!(
            parse(&source),
            Err(SandboxError::UnpinnedImageReference(_))
        ));
    }

    #[test]
    fn tag_plus_digest_rejects() {
        let source =
            valid_source().replace("plane-a-sandbox@sha256:", "plane-a-sandbox:v1@sha256:");
        assert!(matches!(
            parse(&source),
            Err(SandboxError::UnpinnedImageReference(_))
        ));
    }

    #[test]
    fn bare_image_id_rejects() {
        let source = valid_source().replace(
            &format!("127.0.0.1:5010/mambo/plane-a-sandbox@sha256:{DIGEST}"),
            &format!("sha256:{DIGEST}"),
        );
        assert!(matches!(
            parse(&source),
            Err(SandboxError::UnpinnedImageReference(_))
        ));
    }

    #[test]
    fn short_digest_rejects() {
        let source = valid_source().replace(DIGEST, &DIGEST[..63]);
        assert!(matches!(
            parse(&source),
            Err(SandboxError::UnpinnedImageReference(_))
        ));
    }

    #[test]
    fn unknown_stage_name_in_config_rejects() {
        let source = format!("{}\nplanning = [\"github.com\"]\n", valid_source());
        assert!(matches!(
            parse(&source),
            Err(SandboxError::InvalidConfig(_))
        ));
    }

    #[test]
    fn missing_stage_rejects() {
        let source = valid_source().replace("test = [\"crates.io\"]", "");
        assert!(matches!(
            parse(&source),
            Err(SandboxError::InvalidConfig(_))
        ));
    }

    #[test]
    fn empty_allowlist_rejects() {
        let source = valid_source().replace("test = [\"crates.io\"]", "test = []");
        assert!(matches!(
            parse(&source),
            Err(SandboxError::InvalidConfig(_))
        ));
    }

    #[test]
    fn hostname_with_scheme_rejects() {
        let source = valid_source().replace("\"crates.io\"", "\"https://crates.io\"");
        assert!(matches!(
            parse(&source),
            Err(SandboxError::InvalidConfig(_))
        ));
    }

    #[test]
    fn wildcard_hostname_rejects() {
        let source = valid_source().replace("\"crates.io\"", "\"*.crates.io\"");
        assert!(matches!(
            parse(&source),
            Err(SandboxError::InvalidConfig(_))
        ));
    }

    #[test]
    fn ip_literal_rejects() {
        let source = valid_source().replace("\"crates.io\"", "\"10.0.0.1\"");
        assert!(matches!(
            parse(&source),
            Err(SandboxError::InvalidConfig(_))
        ));
    }

    #[test]
    fn hostname_with_port_rejects() {
        let source = valid_source().replace("\"crates.io\"", "\"crates.io:443\"");
        assert!(matches!(
            parse(&source),
            Err(SandboxError::InvalidConfig(_))
        ));
    }

    #[test]
    fn duplicate_host_rejects() {
        let source = valid_source().replace(
            "test = [\"crates.io\"]",
            "test = [\"crates.io\", \"crates.io\"]",
        );
        assert!(matches!(
            parse(&source),
            Err(SandboxError::InvalidConfig(_))
        ));
    }

    #[test]
    fn unknown_top_level_key_rejects() {
        let source = format!("{}\nextra = 1\n", valid_source());
        assert!(matches!(
            parse(&source),
            Err(SandboxError::InvalidConfig(_))
        ));
    }

    #[test]
    fn zero_port_rejects() {
        let source = valid_source().replace("port = 3128", "port = 0");
        assert!(matches!(
            parse(&source),
            Err(SandboxError::InvalidConfig(_))
        ));
    }

    #[test]
    fn gateway_section_parses_and_exposes_the_sandbox_host() {
        let config = parse(&valid_source()).expect("valid config");
        assert_eq!(config.gateway_sandbox_host(), Some("host.docker.internal"));
    }

    #[test]
    fn missing_gateway_section_resolves_to_none() {
        let source =
            valid_source().replace("[gateway]\nsandbox_host = \"host.docker.internal\"\n", "");
        let config = parse(&source).expect("valid config without gateway");
        assert_eq!(config.gateway_sandbox_host(), None);
    }

    #[test]
    fn empty_gateway_sandbox_host_rejects() {
        let source = valid_source().replace(
            "sandbox_host = \"host.docker.internal\"",
            "sandbox_host = \"\"",
        );
        assert!(matches!(
            parse(&source),
            Err(SandboxError::InvalidConfig(_))
        ));
    }

    #[test]
    fn invalid_gateway_sandbox_host_rejects() {
        for bad in ["http://host.docker.internal", "10.0.0.1", "host:8080"] {
            let source = valid_source().replace(
                "sandbox_host = \"host.docker.internal\"",
                &format!("sandbox_host = \"{bad}\""),
            );
            assert!(
                matches!(parse(&source), Err(SandboxError::InvalidConfig(_))),
                "expected rejection for {bad:?}"
            );
        }
    }

    #[test]
    fn unknown_gateway_key_rejects() {
        let source = format!("{}port = 1234\n", valid_source());
        assert!(matches!(
            parse(&source),
            Err(SandboxError::InvalidConfig(_))
        ));
    }

    #[test]
    fn gateway_endpoint_fails_closed_on_invalid_host_or_port() {
        assert!(GatewayEndpoint::new("host.docker.internal", 43117).is_ok());
        assert!(matches!(
            GatewayEndpoint::new("host.docker.internal", 0),
            Err(SandboxError::InvalidConfig(_))
        ));
        assert!(matches!(
            GatewayEndpoint::new("", 43117),
            Err(SandboxError::InvalidConfig(_))
        ));
        assert!(matches!(
            GatewayEndpoint::new("10.0.0.1", 43117),
            Err(SandboxError::InvalidConfig(_))
        ));
    }

    #[test]
    fn allowlist_lookup_is_fail_closed() {
        let config = parse(&valid_source()).expect("valid config");
        assert_eq!(
            allowlist_for(&config, "deploy"),
            Err(SandboxError::UnknownStageName("deploy".to_owned()))
        );
        let hosts = allowlist_for(&config, "code").expect("configured stage");
        assert_eq!(hosts.hosts(), ["host.docker.internal", "github.com"]);
    }
}
