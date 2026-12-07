//! Fail-closed loader for the GitHub App operational configuration
//! (`config/github-app.v1.toml`) and the out-of-repository private key.
//!
//! The config carries non-secret operational values only. The App private
//! key path comes exclusively from the `MAMBO_GITHUB_APP_PRIVATE_KEY_PATH`
//! environment variable; paths inside the worktree and key files readable
//! by other users are refused so the key can never be committed or leaked
//! through the repository.

use std::path::{Path, PathBuf};

/// Repository-relative location of the committed app config.
pub const GITHUB_APP_CONFIG_RELATIVE_PATH: &str = "config/github-app.v1.toml";

/// Environment variable naming the App private key PEM file. This is the
/// only channel through which key material reaches the publisher.
pub const PRIVATE_KEY_PATH_ENV: &str = "MAMBO_GITHUB_APP_PRIVATE_KEY_PATH";

/// Validated GitHub App operational configuration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitHubAppConfig {
    /// GitHub App client id: the JWT `iss` claim.
    pub app_client_id: String,
    /// Installation of the App on the target repository (strictly positive).
    pub installation_id: u64,
    /// The sole target repository in `owner/repo` form.
    pub repository: String,
    /// GitHub REST API base URL; https is mandatory.
    pub api_base_url: String,
    /// Config-pinned bot author/committer name (ticket N9.3).
    pub bot_name: String,
    /// Config-pinned bot author/committer email.
    pub bot_email: String,
}

/// Every way loading the config or private key can fail. All variants
/// refuse the whole operation: there are no partial loads.
#[derive(Debug, PartialEq, Eq)]
pub enum ConfigError {
    /// The config file could not be read.
    Unreadable(String),
    /// The file is not well-formed TOML or violates the v1 shape.
    Invalid(String),
    /// The private key path environment variable is unset or unusable.
    PrivateKey(String),
}

impl std::fmt::Display for ConfigError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Unreadable(detail) => write!(formatter, "github-app config unreadable: {detail}"),
            Self::Invalid(detail) => write!(formatter, "github-app config invalid: {detail}"),
            Self::PrivateKey(detail) => write!(formatter, "github-app private key: {detail}"),
        }
    }
}

impl std::error::Error for ConfigError {}

impl GitHubAppConfig {
    /// Parses and validates the v1 config from TOML text. Unknown fields,
    /// missing fields, empty values, a non-https API base, a zero
    /// installation id, and malformed repository or bot identities all
    /// refuse the whole config.
    pub fn from_toml_str(text: &str) -> Result<Self, ConfigError> {
        let table: toml::Table = text
            .parse()
            .map_err(|error| ConfigError::Invalid(format!("not well-formed TOML: {error}")))?;
        const KNOWN: [&str; 7] = [
            "version",
            "app_client_id",
            "installation_id",
            "repository",
            "api_base_url",
            "bot_name",
            "bot_email",
        ];
        for key in table.keys() {
            if !KNOWN.contains(&key.as_str()) {
                return Err(ConfigError::Invalid(format!("unknown field `{key}`")));
            }
        }
        let version = table
            .get("version")
            .and_then(toml::Value::as_integer)
            .ok_or_else(|| ConfigError::Invalid("missing integer `version`".to_owned()))?;
        if version != 1 {
            return Err(ConfigError::Invalid(format!(
                "unsupported version {version}; this loader understands exactly 1"
            )));
        }
        let field = |name: &str| -> Result<String, ConfigError> {
            let value = table
                .get(name)
                .and_then(toml::Value::as_str)
                .ok_or_else(|| ConfigError::Invalid(format!("missing string `{name}`")))?;
            if value.trim().is_empty() {
                return Err(ConfigError::Invalid(format!("empty `{name}`")));
            }
            Ok(value.to_owned())
        };
        let installation_id = table
            .get("installation_id")
            .and_then(toml::Value::as_integer)
            .ok_or_else(|| ConfigError::Invalid("missing integer `installation_id`".to_owned()))?;
        if installation_id <= 0 {
            return Err(ConfigError::Invalid(format!(
                "installation_id must be a positive integer, got {installation_id} \
                 (the committed placeholder 0 means the App is not registered yet)"
            )));
        }
        let repository = field("repository")?;
        if !is_owner_repo(&repository) {
            return Err(ConfigError::Invalid(format!(
                "repository must be `owner/repo`, got {repository:?}"
            )));
        }
        let api_base_url = field("api_base_url")?;
        if !api_base_url.starts_with("https://") {
            return Err(ConfigError::Invalid(format!(
                "api_base_url must be https, got {api_base_url:?}"
            )));
        }
        let bot_name = field("bot_name")?;
        let bot_email = field("bot_email")?;
        if !bot_email.contains('@') || bot_email.contains(char::is_whitespace) {
            return Err(ConfigError::Invalid(format!(
                "bot_email must be a plausible address, got {bot_email:?}"
            )));
        }
        Ok(Self {
            app_client_id: field("app_client_id")?,
            installation_id: installation_id as u64,
            repository,
            api_base_url,
            bot_name,
            bot_email,
        })
    }

    /// Loads and validates the config from a file.
    pub fn load(path: &Path) -> Result<Self, ConfigError> {
        let text = std::fs::read_to_string(path)
            .map_err(|error| ConfigError::Unreadable(format!("{}: {error}", path.display())))?;
        Self::from_toml_str(&text)
    }

    /// The `repo` half of `owner/repo` (the mint downscoping body wants the
    /// bare repository name).
    pub fn repository_name(&self) -> &str {
        self.repository
            .split_once('/')
            .map(|(_, name)| name)
            .unwrap_or(&self.repository)
    }
}

/// `owner/repo`: exactly one slash, both halves non-empty, drawn from
/// GitHub's identifier alphabet.
fn is_owner_repo(value: &str) -> bool {
    let Some((owner, repo)) = value.split_once('/') else {
        return false;
    };
    let part_ok = |part: &str| {
        !part.is_empty()
            && part
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
    };
    part_ok(owner) && part_ok(repo) && !repo.contains('/')
}

/// Resolves the App private key path from `MAMBO_GITHUB_APP_PRIVATE_KEY_PATH`
/// and reads the PEM bytes. Fail-closed: the variable must be set, the file
/// must exist, it must live outside `worktree_root` (so the key can never be
/// committed), and on Unix it must not be readable by group or other users.
pub fn read_private_key_pem(worktree_root: &Path) -> Result<Vec<u8>, ConfigError> {
    let raw = std::env::var(PRIVATE_KEY_PATH_ENV)
        .map_err(|_| ConfigError::PrivateKey(format!("{PRIVATE_KEY_PATH_ENV} is not set")))?;
    read_private_key_pem_at(worktree_root, Path::new(&raw))
}

/// The path-validating core of [`read_private_key_pem`], taking the key
/// path explicitly so the refusal rules are unit-testable.
pub fn read_private_key_pem_at(
    worktree_root: &Path,
    key_path: &Path,
) -> Result<Vec<u8>, ConfigError> {
    let canonical_key: PathBuf = key_path
        .canonicalize()
        .map_err(|error| ConfigError::PrivateKey(format!("{}: {error}", key_path.display())))?;
    if let Ok(canonical_root) = worktree_root.canonicalize()
        && canonical_key.starts_with(&canonical_root)
    {
        return Err(ConfigError::PrivateKey(format!(
            "{} is inside the worktree {}; the App key must never live where it could be committed",
            canonical_key.display(),
            canonical_root.display()
        )));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let metadata = std::fs::metadata(&canonical_key).map_err(|error| {
            ConfigError::PrivateKey(format!("{}: {error}", canonical_key.display()))
        })?;
        let mode = metadata.permissions().mode() & 0o777;
        if mode & 0o077 != 0 {
            return Err(ConfigError::PrivateKey(format!(
                "{} has mode {mode:03o}; the App key must not be readable by group or others",
                canonical_key.display()
            )));
        }
    }
    std::fs::read(&canonical_key)
        .map_err(|error| ConfigError::PrivateKey(format!("{}: {error}", canonical_key.display())))
}

#[cfg(test)]
mod tests {
    use super::*;

    const VALID: &str = r#"
version = 1
app_client_id = "Iv23liExample"
installation_id = 12345678
repository = "mario-guerra/mambo"
api_base_url = "https://api.github.com"
bot_name = "fab-mambo[bot]"
bot_email = "1234+fab-mambo[bot]@users.noreply.github.com"
"#;

    #[test]
    fn valid_config_loads_every_field() {
        let config = GitHubAppConfig::from_toml_str(VALID).unwrap();
        assert_eq!(config.app_client_id, "Iv23liExample");
        assert_eq!(config.installation_id, 12345678);
        assert_eq!(config.repository, "mario-guerra/mambo");
        assert_eq!(config.repository_name(), "mambo");
        assert_eq!(config.api_base_url, "https://api.github.com");
        assert_eq!(config.bot_name, "fab-mambo[bot]");
    }

    #[test]
    fn unknown_fields_wrong_version_and_empty_values_refuse() {
        let unknown = format!("{VALID}\nprivate_key = \"oops\"\n");
        assert!(matches!(
            GitHubAppConfig::from_toml_str(&unknown),
            Err(ConfigError::Invalid(detail)) if detail.contains("private_key")
        ));
        let wrong_version = VALID.replace("version = 1", "version = 2");
        assert!(GitHubAppConfig::from_toml_str(&wrong_version).is_err());
        let empty = VALID.replace("\"Iv23liExample\"", "\"  \"");
        assert!(GitHubAppConfig::from_toml_str(&empty).is_err());
        assert!(GitHubAppConfig::from_toml_str("").is_err());
        assert!(GitHubAppConfig::from_toml_str("not toml [").is_err());
    }

    #[test]
    fn zero_installation_id_fails_closed() {
        let placeholder = VALID.replace("installation_id = 12345678", "installation_id = 0");
        assert!(matches!(
            GitHubAppConfig::from_toml_str(&placeholder),
            Err(ConfigError::Invalid(detail)) if detail.contains("installation_id")
        ));
    }

    #[test]
    fn non_https_api_base_and_malformed_identities_refuse() {
        let http = VALID.replace("https://api.github.com", "http://api.github.com");
        assert!(GitHubAppConfig::from_toml_str(&http).is_err());
        let bad_repo = VALID.replace("mario-guerra/mambo", "not-a-repo");
        assert!(GitHubAppConfig::from_toml_str(&bad_repo).is_err());
        let nested_repo = VALID.replace("mario-guerra/mambo", "a/b/c");
        assert!(GitHubAppConfig::from_toml_str(&nested_repo).is_err());
        let bad_email = VALID.replace(
            "\"1234+fab-mambo[bot]@users.noreply.github.com\"",
            "\"not an email\"",
        );
        assert!(GitHubAppConfig::from_toml_str(&bad_email).is_err());
    }

    /// The committed repository config carries the live App registration
    /// (SALSA-2-15 operator precondition): it must stay valid TOML and must
    /// load cleanly. Before registration this test asserted the placeholder
    /// `installation_id = 0` kept publication fail-closed.
    #[test]
    fn committed_registered_config_loads() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .join(GITHUB_APP_CONFIG_RELATIVE_PATH);
        let text = std::fs::read_to_string(&path).expect("committed config exists");
        assert!(text.parse::<toml::Table>().is_ok(), "must stay valid TOML");
        let config = GitHubAppConfig::from_toml_str(&text).expect("registered config loads");
        assert!(config.installation_id != 0, "registration must be real");
    }

    #[cfg(unix)]
    #[test]
    fn private_key_rules_reject_worktree_and_permissive_files() {
        use std::os::unix::fs::PermissionsExt;
        let outside = tempfile::tempdir().unwrap();
        let worktree = tempfile::tempdir().unwrap();

        // Key inside the worktree: refused even with tight permissions.
        let inside_key = worktree.path().join("app.pem");
        std::fs::write(&inside_key, b"PEM").unwrap();
        std::fs::set_permissions(&inside_key, std::fs::Permissions::from_mode(0o600)).unwrap();
        assert!(matches!(
            read_private_key_pem_at(worktree.path(), &inside_key),
            Err(ConfigError::PrivateKey(detail)) if detail.contains("inside the worktree")
        ));

        // World/group-readable key outside the worktree: refused.
        let loose_key = outside.path().join("loose.pem");
        std::fs::write(&loose_key, b"PEM").unwrap();
        std::fs::set_permissions(&loose_key, std::fs::Permissions::from_mode(0o644)).unwrap();
        assert!(matches!(
            read_private_key_pem_at(worktree.path(), &loose_key),
            Err(ConfigError::PrivateKey(detail)) if detail.contains("mode 644")
        ));

        // Missing key: refused.
        assert!(
            read_private_key_pem_at(worktree.path(), &outside.path().join("absent.pem")).is_err()
        );

        // Tight key outside the worktree: read.
        let good_key = outside.path().join("good.pem");
        std::fs::write(&good_key, b"PEM BYTES").unwrap();
        std::fs::set_permissions(&good_key, std::fs::Permissions::from_mode(0o600)).unwrap();
        assert_eq!(
            read_private_key_pem_at(worktree.path(), &good_key).unwrap(),
            b"PEM BYTES"
        );
    }
}
