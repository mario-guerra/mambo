//! Plane A sandbox substrate (SALSA-2-09, ADR-0005): versioned fail-closed
//! configuration, per-stage workspace provisioning, and Docker-CLI lifecycle
//! for ephemeral stage containers whose only egress is a dedicated,
//! stage-scoped allowlisting forward proxy.
//!
//! This crate is the narrow substrate SALSA-2-10 builds on. It does not
//! dispatch agents, materialize skills, export artifacts, or parse verdicts.
//!
//! Isolation model (one set of resources per `{request_id, stage_id}`):
//! a uniquely named `internal: true` Docker network carries exactly two
//! containers — the stage container (workspace bind mount, proxy env only)
//! and its dedicated dual-homed proxy whose rendered native policy contains
//! only that stage's allowlist plus immutable
//! `{request_id, stage_id, stage_name}` attribution. `destroy` removes
//! everything; nothing a stage writes survives outside its workspace, and
//! the workspace itself is destroyed.

mod compose;
mod config;
mod error;
mod lifecycle;
mod names;
mod policy;
mod runner;
mod workspace;

pub use config::{
    DomainAllowlist, EXECUTION_STAGE_NAMES, GatewayEndpoint, ProxyConfig, SUPPORTED_CONFIG_VERSION,
    SandboxConfig, ToolchainConfig, allowlist_for, committed_toolchain, load_config,
};
pub use error::SandboxError;
pub use lifecycle::{
    SandboxHandle, StageCompletion, destroy, launch, launch_until, quiesce, wait,
    wait_and_quiesce_until,
};
pub use workspace::{WorkspaceHandle, provision_workspace};
