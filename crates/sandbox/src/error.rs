use std::fmt;
use std::path::PathBuf;

/// Typed, fail-closed error taxonomy for the Plane A sandbox lifecycle.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SandboxError {
    /// The `docker` CLI is absent or the daemon is unusable.
    DockerUnavailable,
    /// Malformed or incomplete configuration (also covers topology
    /// disagreement between `config/plane-a.toml` and the Plane A compose
    /// file).
    InvalidConfig(String),
    /// The config file declares a version this crate does not support.
    UnsupportedConfigVersion(String),
    /// An image reference is not a `name@sha256:<64 hex>` digest pin.
    UnpinnedImageReference(String),
    /// Allowlist lookup for a stage name with no configured policy.
    UnknownStageName(String),
    /// A caller-supplied identifier failed validation.
    InvalidIdentifier { field: &'static str, value: String },
    /// Workspace directory reuse was rejected.
    WorkspaceAlreadyExists(PathBuf),
    /// Git checkout of the pinned ref failed.
    CheckoutFailed(String),
    /// Stage proxy policy rendering, native validation, or startup failed.
    ProxyProvisionFailed(String),
    /// A Docker CLI invocation failed.
    DockerCommandFailed {
        operation: &'static str,
        detail: String,
    },
    /// The stage exceeded its wall-time bound; resources were cleaned up.
    Timeout { container_name: String },
    /// Quiescence could not remove the stage runtime (containers/network)
    /// while retaining the workspace. Loud; callers must destroy.
    QuiesceFailed {
        container_name: String,
        detail: String,
    },
    /// Cleanup could not remove every stage resource. Loud, never silent.
    DestroyFailed {
        container_name: String,
        workspace: PathBuf,
        detail: String,
    },
}

impl fmt::Display for SandboxError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::DockerUnavailable => {
                write!(f, "docker CLI unavailable or daemon not responding")
            }
            Self::InvalidConfig(reason) => write!(f, "invalid plane-a config: {reason}"),
            Self::UnsupportedConfigVersion(version) => {
                write!(f, "unsupported plane-a config version: {version}")
            }
            Self::UnpinnedImageReference(reference) => {
                write!(f, "image reference is not digest-pinned: {reference}")
            }
            Self::UnknownStageName(stage) => {
                write!(f, "no egress allowlist configured for stage name: {stage}")
            }
            Self::InvalidIdentifier { field, value } => {
                write!(f, "invalid identifier for {field}: {value:?}")
            }
            Self::WorkspaceAlreadyExists(path) => {
                write!(f, "workspace directory already exists: {}", path.display())
            }
            Self::CheckoutFailed(detail) => write!(f, "workspace checkout failed: {detail}"),
            Self::ProxyProvisionFailed(detail) => {
                write!(f, "stage proxy provisioning failed: {detail}")
            }
            Self::DockerCommandFailed { operation, detail } => {
                write!(f, "docker {operation} failed: {detail}")
            }
            Self::Timeout { container_name } => {
                write!(f, "sandbox {container_name} exceeded its wall-time bound")
            }
            Self::QuiesceFailed {
                container_name,
                detail,
            } => {
                write!(f, "quiesce of {container_name} incomplete: {detail}")
            }
            Self::DestroyFailed {
                container_name,
                workspace,
                detail,
            } => write!(
                f,
                "destroy of {container_name} (workspace {}) incomplete: {detail}",
                workspace.display()
            ),
        }
    }
}

impl std::error::Error for SandboxError {}
