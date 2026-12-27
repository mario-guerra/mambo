use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use crate::compose::{check_agreement, parse_compose_topology};
use crate::config::{GatewayEndpoint, SandboxConfig, allowlist_for};
use crate::error::SandboxError;
use crate::names::{ResourceNames, StageIdentity};
use crate::policy::render_policy;
use crate::runner::{CommandRunner, ExecOutput, SystemRunner};
use crate::workspace::WorkspaceHandle;

/// Proxy environment is crate-owned; callers may not override it.
const RESERVED_ENV_KEYS: [&str; 6] = [
    "HTTP_PROXY",
    "HTTPS_PROXY",
    "NO_PROXY",
    "http_proxy",
    "https_proxy",
    "no_proxy",
];

const PROXY_READY_ATTEMPTS: u32 = 50;
const POLL_INTERVAL: Duration = Duration::from_millis(100);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Terminal {
    Completed,
    TimedOut,
    Destroyed,
    /// Stage runtime (containers/network) removed, workspace retained
    /// (SALSA-2-10 quiescence). `destroy` remains the workspace remover.
    Quiesced,
}

/// Typed completion of `wait_and_quiesce_until` (SALSA-2-10): in both cases
/// the stage runtime is gone and the workspace is retained for export —
/// `TimedOut` marks the deadline-expiry path (best-effort export only).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StageCompletion {
    Completed,
    TimedOut,
}

/// Grace granted to each post-expiry cleanup command so launch-timeout
/// cleanup can still remove partial resources under supervision.
const CLEANUP_COMMAND_GRACE: Duration = Duration::from_secs(15);

/// Deadline-authoritative command supervision (SALSA-2-10): before the
/// absolute deadline every command is supervised against it; the first
/// command to observe expiry marks the runner expired and fails with a
/// typed timeout. Subsequent commands are cleanup and run under a bounded
/// per-command grace instead, so partial resources can still be removed.
struct DeadlineRunner<'a> {
    inner: &'a dyn CommandRunner,
    deadline: Instant,
    expired: std::sync::atomic::AtomicBool,
}

impl<'a> DeadlineRunner<'a> {
    fn new(inner: &'a dyn CommandRunner, deadline: Instant) -> Self {
        Self {
            inner,
            deadline,
            expired: std::sync::atomic::AtomicBool::new(false),
        }
    }

    fn expired(&self) -> bool {
        self.expired.load(std::sync::atomic::Ordering::SeqCst)
    }

    fn mark_expired(&self) {
        self.expired
            .store(true, std::sync::atomic::Ordering::SeqCst);
    }
}

impl CommandRunner for DeadlineRunner<'_> {
    fn run(&self, program: &str, args: &[OsString]) -> std::io::Result<ExecOutput> {
        if self.expired() {
            return self
                .inner
                .run_until(program, args, Instant::now() + CLEANUP_COMMAND_GRACE);
        }
        if Instant::now() >= self.deadline {
            self.mark_expired();
            return Err(std::io::Error::new(
                std::io::ErrorKind::TimedOut,
                "stage deadline expired before the command could start",
            ));
        }
        match self.inner.run_until(program, args, self.deadline) {
            Err(error) if error.kind() == std::io::ErrorKind::TimedOut => {
                self.mark_expired();
                Err(error)
            }
            other => other,
        }
    }
}

/// Stable, non-consuming descriptor of every stage lifecycle resource plus
/// the handle-local cleanup owner. `destroy(&SandboxHandle)` is repeatable;
/// the internal mutex serializes timeout cleanup against explicit destroy
/// so exactly one path deletes resources.
#[derive(Debug, Clone)]
pub struct SandboxHandle {
    sandbox_container: String,
    proxy_container: String,
    network: String,
    workspace: PathBuf,
    proxy_state_dir: PathBuf,
    deadline: Instant,
    terminal: Arc<Mutex<Option<Terminal>>>,
}

impl SandboxHandle {
    pub fn container_name(&self) -> &str {
        &self.sandbox_container
    }

    pub fn proxy_container_name(&self) -> &str {
        &self.proxy_container
    }

    pub fn network_name(&self) -> &str {
        &self.network
    }

    pub fn workspace_path(&self) -> &Path {
        &self.workspace
    }

    /// Per-stage generated proxy state (rendered policy + structured logs).
    pub fn proxy_state_dir(&self) -> &Path {
        &self.proxy_state_dir
    }

    fn lock_terminal(&self) -> std::sync::MutexGuard<'_, Option<Terminal>> {
        self.terminal.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Launch the stage sandbox: resolve the stage allowlist (fail-closed),
/// verify config/compose/image agreement, render + natively validate the
/// stage proxy policy, create the dedicated `internal: true` network and
/// dual-homed proxy, then start the stage container attached ONLY to the
/// internal network with proxy environment set and `{request_id, stage_id,
/// stage_name}` labels. No privileged mode, no docker socket, no named
/// volumes, no implicit credentials — only `explicit_environment` is added.
/// A `gateway` endpoint (facade-leased stages, SALSA-2-21) adds the single
/// host:port plain-HTTP allow to the rendered proxy policy.
#[expect(
    clippy::too_many_arguments,
    reason = "launch surface mirrors the per-stage identity and policy inputs"
)]
pub fn launch(
    config: &SandboxConfig,
    workspace: WorkspaceHandle,
    request_id: &str,
    stage_id: &str,
    stage_name: &str,
    timeout: Duration,
    explicit_environment: &BTreeMap<OsString, OsString>,
    gateway: Option<&GatewayEndpoint>,
) -> Result<SandboxHandle, SandboxError> {
    let identity = StageIdentity::new(request_id, stage_id, stage_name)?;
    launch_with(
        &SystemRunner,
        config,
        workspace,
        &identity,
        timeout,
        explicit_environment,
        gateway,
    )
}

/// Observe the workload: returns `Ok(())` when the stage container exits on
/// its own (or the handle was already destroyed), `Err(Timeout)` after the
/// wall-time bound expires AND complete stage-resource cleanup succeeded.
/// A failed timeout cleanup is a loud cleanup-bearing error.
pub fn wait(handle: &SandboxHandle) -> Result<(), SandboxError> {
    wait_with(&SystemRunner, handle)
}

/// Remove the stage container, stage proxy, stage network, generated proxy
/// state, and workspace, then verify each is absent. Idempotent and
/// non-consuming: repeated calls (including after a timeout) succeed once
/// the resources are gone. A residual resource is a loud `DestroyFailed`.
pub fn destroy(handle: &SandboxHandle) -> Result<(), SandboxError> {
    destroy_with(&SystemRunner, handle)
}

/// Quiesce the stage (SALSA-2-10, E-SALSA-2-10-02): stop and remove the
/// workload container, proxy container, and stage network, verify their
/// absence, and RETAIN the workspace directory (and proxy state) so the
/// runner can export artifacts from a tree no workload process can mutate.
/// Idempotent; `destroy` afterwards removes the retained workspace/state.
pub fn quiesce(handle: &SandboxHandle) -> Result<(), SandboxError> {
    quiesce_with(&SystemRunner, handle)
}

/// Observe the workload against a caller-owned absolute deadline, then
/// quiesce (SALSA-2-10). Normal exit quiesces and returns
/// `StageCompletion::Completed`. A reached — or already expired — deadline
/// kills the workload and quiesces immediately (no fresh polling interval),
/// returning `StageCompletion::TimedOut`; the workspace is retained in both
/// cases for (best-effort, on timeout) export. Quiesce failure is a typed
/// `QuiesceFailed`; callers must destroy.
pub fn wait_and_quiesce_until(
    handle: &SandboxHandle,
    deadline: Instant,
) -> Result<StageCompletion, SandboxError> {
    wait_and_quiesce_until_with(&SystemRunner, handle, deadline)
}

/// Launch at a caller-established absolute deadline (SALSA-2-10, E2-15
/// ratified): every launch-side Docker command — preflight, image
/// inspection/pull, native policy validation, network/proxy/container
/// creation, and readiness polling — is supervised against the one supplied
/// deadline. A pre-expired deadline is a typed timeout with no Docker work.
/// A deadline reached mid-launch terminates the in-flight Docker client,
/// removes the partial stage resources (bounded per-command grace), verifies
/// absence, and surfaces the typed timeout as the primary error. The
/// returned handle's wall-time bound is the same absolute deadline.
#[expect(
    clippy::too_many_arguments,
    reason = "launch surface mirrors the per-stage identity and policy inputs"
)]
pub fn launch_until(
    config: &SandboxConfig,
    workspace: WorkspaceHandle,
    request_id: &str,
    stage_id: &str,
    stage_name: &str,
    deadline: Instant,
    explicit_environment: &BTreeMap<OsString, OsString>,
    gateway: Option<&GatewayEndpoint>,
) -> Result<SandboxHandle, SandboxError> {
    let identity = StageIdentity::new(request_id, stage_id, stage_name)?;
    launch_until_with(
        &SystemRunner,
        config,
        workspace,
        &identity,
        deadline,
        explicit_environment,
        gateway,
    )
}

pub(crate) fn launch_until_with(
    inner: &dyn CommandRunner,
    config: &SandboxConfig,
    workspace: WorkspaceHandle,
    identity: &StageIdentity,
    deadline: Instant,
    explicit_environment: &BTreeMap<OsString, OsString>,
    gateway: Option<&GatewayEndpoint>,
) -> Result<SandboxHandle, SandboxError> {
    // Deterministic names derive before any external work; a pre-expired
    // deadline must start no Docker command.
    let names = ResourceNames::derive(
        identity,
        &config.proxy().internal_network_prefix,
        &config.proxy().denial_log_root,
    );
    if Instant::now() >= deadline {
        return Err(SandboxError::Timeout {
            container_name: names.sandbox_container,
        });
    }
    let workspace_path = workspace.path().to_path_buf();
    let runner = DeadlineRunner::new(inner, deadline);
    match launch_attempt(
        &runner,
        config,
        workspace,
        identity,
        LaunchDeadline::Absolute(deadline),
        explicit_environment,
        gateway,
    ) {
        Ok(handle) => Ok(handle),
        Err((error, cleanup_failure)) => {
            if runner.expired() {
                // Expiry is causal: the typed timeout is primary; a failed
                // partial-resource cleanup is a loud cleanup-bearing error.
                match cleanup_failure {
                    None => Err(SandboxError::Timeout {
                        container_name: names.sandbox_container,
                    }),
                    Some(detail) => Err(SandboxError::DestroyFailed {
                        container_name: names.sandbox_container,
                        workspace: workspace_path,
                        detail: format!("launch timeout cleanup incomplete: {detail}"),
                    }),
                }
            } else {
                Err(append_cleanup_detail(error, cleanup_failure))
            }
        }
    }
}

/// How the handle's wall-time bound is established: the legacy relative
/// timeout (measured from successful launch) or a caller-owned absolute
/// deadline shared across the whole stage lifecycle (SALSA-2-10).
enum LaunchDeadline {
    Relative(Duration),
    Absolute(Instant),
}

pub(crate) fn launch_with(
    runner: &dyn CommandRunner,
    config: &SandboxConfig,
    workspace: WorkspaceHandle,
    identity: &StageIdentity,
    timeout: Duration,
    explicit_environment: &BTreeMap<OsString, OsString>,
    gateway: Option<&GatewayEndpoint>,
) -> Result<SandboxHandle, SandboxError> {
    if timeout.is_zero() {
        return Err(SandboxError::InvalidConfig(
            "launch timeout must be positive".to_owned(),
        ));
    }
    match launch_attempt(
        runner,
        config,
        workspace,
        identity,
        LaunchDeadline::Relative(timeout),
        explicit_environment,
        gateway,
    ) {
        Ok(handle) => Ok(handle),
        Err((error, cleanup_failure)) => Err(append_cleanup_detail(error, cleanup_failure)),
    }
}

/// Shared launch body. On failure returns the primary error plus the detail
/// of a failed partial-resource cleanup (if cleanup itself failed), so each
/// entry point can shape its own typed error without losing either part.
fn launch_attempt(
    runner: &dyn CommandRunner,
    config: &SandboxConfig,
    workspace: WorkspaceHandle,
    identity: &StageIdentity,
    deadline: LaunchDeadline,
    explicit_environment: &BTreeMap<OsString, OsString>,
    gateway: Option<&GatewayEndpoint>,
) -> Result<SandboxHandle, (SandboxError, Option<String>)> {
    let prepared = prepare_launch(
        runner,
        config,
        &workspace,
        identity,
        explicit_environment,
        gateway,
    )
    .map_err(|error| (error, None))?;

    // Dedicated internal network → dual-homed proxy → stage container.
    let result = start_stage_resources(
        runner,
        config,
        identity,
        &prepared.names,
        &prepared.workspace_path,
        &prepared.policy_file,
        &prepared.log_dir,
        explicit_environment,
    );
    if let Err(error) = result {
        let cleanup = cleanup_resources(runner, &prepared.names, &prepared.workspace_path);
        return Err((error, cleanup.err()));
    }

    Ok(SandboxHandle {
        sandbox_container: prepared.names.sandbox_container,
        proxy_container: prepared.names.proxy_container,
        network: prepared.names.network,
        workspace: prepared.workspace_path,
        proxy_state_dir: prepared.names.proxy_state_dir,
        deadline: match deadline {
            LaunchDeadline::Relative(timeout) => Instant::now() + timeout,
            LaunchDeadline::Absolute(instant) => instant,
        },
        terminal: Arc::new(Mutex::new(None)),
    })
}

struct PreparedLaunch {
    names: ResourceNames,
    workspace_path: PathBuf,
    policy_file: PathBuf,
    log_dir: PathBuf,
}

/// Everything before the first stage Docker resource exists: identity/env
/// validation, Docker preflight, topology conformance, image checks, and
/// native policy rendering/validation.
fn prepare_launch(
    runner: &dyn CommandRunner,
    config: &SandboxConfig,
    workspace: &WorkspaceHandle,
    identity: &StageIdentity,
    explicit_environment: &BTreeMap<OsString, OsString>,
    gateway: Option<&GatewayEndpoint>,
) -> Result<PreparedLaunch, SandboxError> {
    if workspace.request_id() != identity.request_id || workspace.stage_id() != identity.stage_id {
        return Err(SandboxError::InvalidIdentifier {
            field: "workspace_binding",
            value: format!(
                "workspace {}-{} does not match launch identity {}",
                workspace.request_id(),
                workspace.stage_id(),
                identity.suffix()
            ),
        });
    }
    validate_environment(explicit_environment)?;

    // Policy resolution precedes every Docker resource creation.
    let allowlist = allowlist_for(config, &identity.stage_name)?.clone();

    // Docker preflight.
    let version = run_docker(runner, &["version", "--format", "{{.Server.Version}}"]);
    match version {
        Ok(output) if output.success => {}
        _ => return Err(SandboxError::DockerUnavailable),
    }

    // Single-source topology conformance: config vs compose.
    let compose_source = fs::read_to_string(config.compose_file()).map_err(|error| {
        SandboxError::InvalidConfig(format!(
            "cannot read compose file {}: {error}",
            config.compose_file().display()
        ))
    })?;
    let topology = parse_compose_topology(&compose_source)?;
    check_agreement(config, &topology)?;

    // The pinned sandbox image must be present under its digest reference
    // and must run non-root. Pull-on-miss (gap #59, image path): a host
    // cleanup can evict the image while the plane-A registry still holds
    // it, so a local miss attempts exactly one `docker pull` of the same
    // pinned reference and re-inspects before refusing.
    let user = sandbox_image_user(runner, config.sandbox_image())?;
    let user = user.stdout.trim().to_owned();
    if user.is_empty() || user == "root" || user == "0" {
        return Err(SandboxError::InvalidConfig(format!(
            "sandbox image must declare a non-root user, found {user:?}"
        )));
    }

    // Proxy image: pull by digest if not already present.
    let proxy_image = config.proxy().image.clone();
    let present = run_docker(
        runner,
        &["image", "inspect", "--format", "{{.Id}}", &proxy_image],
    );
    if !matches!(present, Ok(output) if output.success) {
        docker_step(
            runner,
            "pull proxy image",
            &["pull", &proxy_image],
            "cannot pull the pinned proxy image",
        )?;
    }

    if !workspace.path().is_dir() {
        return Err(SandboxError::InvalidConfig(format!(
            "workspace directory {} does not exist",
            workspace.path().display()
        )));
    }

    let names = ResourceNames::derive(
        identity,
        &config.proxy().internal_network_prefix,
        &config.proxy().denial_log_root,
    );
    let workspace_path = workspace.path().to_path_buf();

    // Stage-scoped proxy state: reject reuse, then render + validate the
    // native policy BEFORE creating any Docker resource.
    if names.proxy_state_dir.exists() {
        return Err(SandboxError::ProxyProvisionFailed(format!(
            "stage proxy state {} already exists",
            names.proxy_state_dir.display()
        )));
    }
    let log_dir = names.proxy_state_dir.join("log");
    fs::create_dir_all(&log_dir).map_err(|error| {
        SandboxError::ProxyProvisionFailed(format!("cannot create proxy state dir: {error}"))
    })?;
    make_world_writable(&log_dir);

    let policy_file = names.proxy_state_dir.join("squid.conf");
    let provision = provision_policy(runner, config, identity, &allowlist, &policy_file, gateway);
    if let Err(error) = provision {
        let _ = fs::remove_dir_all(&names.proxy_state_dir);
        return Err(error);
    }

    Ok(PreparedLaunch {
        names,
        workspace_path,
        policy_file,
        log_dir,
    })
}

fn provision_policy(
    runner: &dyn CommandRunner,
    config: &SandboxConfig,
    identity: &StageIdentity,
    allowlist: &crate::config::DomainAllowlist,
    policy_file: &Path,
    gateway: Option<&GatewayEndpoint>,
) -> Result<(), SandboxError> {
    let template = fs::read_to_string(&config.proxy().policy_template).map_err(|error| {
        SandboxError::ProxyProvisionFailed(format!(
            "cannot read policy template {}: {error}",
            config.proxy().policy_template.display()
        ))
    })?;
    let rendered = render_policy(&template, identity, allowlist, config.proxy().port, gateway)?;
    fs::write(policy_file, rendered).map_err(|error| {
        SandboxError::ProxyProvisionFailed(format!("cannot write rendered policy: {error}"))
    })?;

    // Native validation with the pinned proxy image: `squid -k parse`.
    let mount = format!("{}:/etc/squid/squid.conf:ro", policy_file.display());
    let output = run_docker(
        runner,
        &[
            "run",
            "--rm",
            "--entrypoint",
            "squid",
            "-v",
            &mount,
            &config.proxy().image,
            "-k",
            "parse",
            "-f",
            "/etc/squid/squid.conf",
        ],
    )
    .map_err(|error| {
        SandboxError::ProxyProvisionFailed(format!(
            "native policy validation could not run: {error}"
        ))
    })?;
    if !output.success {
        return Err(SandboxError::ProxyProvisionFailed(format!(
            "rendered policy failed native validation: {}",
            tail(&output.stderr)
        )));
    }
    Ok(())
}

#[expect(
    clippy::too_many_arguments,
    reason = "internal launch step over already-validated launch state"
)]
fn start_stage_resources(
    runner: &dyn CommandRunner,
    config: &SandboxConfig,
    identity: &StageIdentity,
    names: &ResourceNames,
    workspace_path: &Path,
    policy_file: &Path,
    log_dir: &Path,
    explicit_environment: &BTreeMap<OsString, OsString>,
) -> Result<(), SandboxError> {
    let labels = identity.labels();
    let label_args = |mut command: Vec<OsString>| -> Vec<OsString> {
        for label in &labels {
            command.push(OsString::from("--label"));
            command.push(OsString::from(label));
        }
        command
    };

    // 1. Dedicated internal network: no route out, ever.
    let mut network_create = label_args(to_os(&["network", "create", "--internal"]));
    network_create.push(OsString::from(&names.network));
    docker_os_step(runner, "network create", &network_create)?;

    // 2. Stage proxy, dual-homed: created on the internal network, then
    //    connected to the egress network, then started.
    let mut proxy_create = to_os(&["create", "--name"]);
    proxy_create.push(OsString::from(&names.proxy_container));
    proxy_create.extend(to_os(&["--network"]));
    proxy_create.push(OsString::from(&names.network));
    proxy_create.extend(to_os(&["--network-alias"]));
    proxy_create.push(OsString::from(&config.proxy().host));
    proxy_create.extend(to_os(&["-v"]));
    proxy_create.push(OsString::from(format!(
        "{}:/etc/squid/squid.conf:ro",
        policy_file.display()
    )));
    proxy_create.extend(to_os(&["-v"]));
    proxy_create.push(OsString::from(format!(
        "{}:/var/log/squid",
        log_dir.display()
    )));
    let mut proxy_create = label_args(proxy_create);
    proxy_create.push(OsString::from(&config.proxy().image));
    docker_os_step(runner, "create proxy", &proxy_create)?;

    let mut connect = to_os(&["network", "connect"]);
    connect.push(OsString::from(&config.proxy().egress_network));
    connect.push(OsString::from(&names.proxy_container));
    docker_os_step(runner, "network connect", &connect)?;

    let mut start = to_os(&["start"]);
    start.push(OsString::from(&names.proxy_container));
    docker_os_step(runner, "start proxy", &start)?;

    let mut ready = false;
    for attempt in 0..PROXY_READY_ATTEMPTS {
        let output = run_docker(
            runner,
            &[
                "container",
                "inspect",
                "--format",
                "{{.State.Running}}",
                &names.proxy_container,
            ],
        );
        if matches!(&output, Ok(o) if o.success && o.stdout.trim() == "true") {
            // Gap #100: `State.Running` is process state, not service
            // readiness — squid accepts on 3128 only a few seconds after
            // start, and the stage's first proxied request raced it.
            // Readiness is accept()-verified from inside the proxy
            // container (bash `/dev/tcp`, present in the pinned image).
            let probe = run_docker(
                runner,
                &[
                    "exec",
                    &names.proxy_container,
                    "bash",
                    "-c",
                    "exec 3<>/dev/tcp/127.0.0.1/3128",
                ],
            );
            if matches!(&probe, Ok(o) if o.success) {
                ready = true;
                break;
            }
            if matches!(&probe, Err(error) if error.kind() == std::io::ErrorKind::TimedOut) {
                break;
            }
        }
        // Deadline-supervised launches (SALSA-2-10): readiness polling
        // consumes the shared stage deadline; expiry ends polling at once
        // instead of granting the fixed attempt window. The legacy
        // SystemRunner never reports TimedOut, so legacy launch behavior
        // is unchanged.
        if matches!(&output, Err(error) if error.kind() == std::io::ErrorKind::TimedOut) {
            break;
        }
        if attempt + 1 < PROXY_READY_ATTEMPTS {
            std::thread::sleep(POLL_INTERVAL);
        }
    }
    if !ready {
        return Err(SandboxError::ProxyProvisionFailed(format!(
            "stage proxy {} did not start accepting connections",
            names.proxy_container
        )));
    }

    // 3. Stage container: internal network ONLY, workspace bind mount
    //    plus shared content-addressable pnpm store volume, proxy env
    //    plus explicit caller env ONLY.
    let mut run = to_os(&["run", "-d", "--name"]);
    run.push(OsString::from(&names.sandbox_container));
    run.extend(to_os(&["--network"]));
    run.push(OsString::from(&names.network));
    run.extend(to_os(&["-v"]));
    run.push(OsString::from(format!(
        "{}:/workspace",
        workspace_path.display()
    )));
    run.extend(to_os(&["-v", "mambo-pnpm-store:/var/cache/pnpm-store"]));
    run.extend(to_os(&["-w", "/workspace"]));
    run.extend(to_os(&["-e", "npm_config_store_dir=/var/cache/pnpm-store"]));
    let proxy_endpoint = format!("http://{}:{}", config.proxy().host, config.proxy().port);
    for key in ["HTTP_PROXY", "HTTPS_PROXY", "http_proxy", "https_proxy"] {
        run.push(OsString::from("-e"));
        run.push(OsString::from(format!("{key}={proxy_endpoint}")));
    }
    for key in ["NO_PROXY", "no_proxy"] {
        run.push(OsString::from("-e"));
        run.push(OsString::from(format!("{key}=localhost,127.0.0.1")));
    }
    for (key, value) in explicit_environment {
        let mut pair = key.clone();
        pair.push("=");
        pair.push(value);
        run.push(OsString::from("-e"));
        run.push(pair);
    }
    let mut run = label_args(run);
    run.push(OsString::from(config.sandbox_image()));
    docker_os_step(runner, "run sandbox", &run)?;

    Ok(())
}

pub(crate) fn wait_with(
    runner: &dyn CommandRunner,
    handle: &SandboxHandle,
) -> Result<(), SandboxError> {
    loop {
        match *handle.lock_terminal() {
            Some(Terminal::Completed) | Some(Terminal::Destroyed) | Some(Terminal::Quiesced) => {
                return Ok(());
            }
            Some(Terminal::TimedOut) => {
                return Err(SandboxError::Timeout {
                    container_name: handle.sandbox_container.clone(),
                });
            }
            None => {}
        }

        if Instant::now() >= handle.deadline {
            let mut terminal = handle.lock_terminal();
            // Someone else may have reached a terminal state while we
            // waited for the cleanup owner lock.
            match *terminal {
                Some(Terminal::Completed)
                | Some(Terminal::Destroyed)
                | Some(Terminal::Quiesced) => {
                    return Ok(());
                }
                Some(Terminal::TimedOut) => {
                    return Err(SandboxError::Timeout {
                        container_name: handle.sandbox_container.clone(),
                    });
                }
                None => {}
            }
            // Kill, then run the same complete cleanup path destroy uses.
            let _ = run_docker(runner, &["kill", &handle.sandbox_container]);
            let names = handle_names(handle);
            match cleanup_resources(runner, &names, &handle.workspace) {
                Ok(()) => {
                    *terminal = Some(Terminal::TimedOut);
                    return Err(SandboxError::Timeout {
                        container_name: handle.sandbox_container.clone(),
                    });
                }
                Err(detail) => {
                    // Terminal state stays unset: destroy may retry.
                    return Err(SandboxError::DestroyFailed {
                        container_name: handle.sandbox_container.clone(),
                        workspace: handle.workspace.clone(),
                        detail: format!("timeout cleanup incomplete: {detail}"),
                    });
                }
            }
        }

        let status = run_docker(
            runner,
            &[
                "container",
                "inspect",
                "--format",
                "{{.State.Status}}",
                &handle.sandbox_container,
            ],
        )
        .map_err(|error| SandboxError::DockerCommandFailed {
            operation: "container inspect",
            detail: error.to_string(),
        })?;

        if status.success {
            match status.stdout.trim() {
                "exited" | "dead" => {
                    let mut terminal = handle.lock_terminal();
                    match *terminal {
                        Some(Terminal::Destroyed)
                        | Some(Terminal::Completed)
                        | Some(Terminal::Quiesced) => {
                            return Ok(());
                        }
                        Some(Terminal::TimedOut) => {
                            return Err(SandboxError::Timeout {
                                container_name: handle.sandbox_container.clone(),
                            });
                        }
                        None => {
                            *terminal = Some(Terminal::Completed);
                            return Ok(());
                        }
                    }
                }
                _ => std::thread::sleep(POLL_INTERVAL),
            }
        } else {
            // Container is gone without this handle observing completion.
            return match *handle.lock_terminal() {
                Some(Terminal::Destroyed)
                | Some(Terminal::Completed)
                | Some(Terminal::Quiesced) => Ok(()),
                Some(Terminal::TimedOut) => Err(SandboxError::Timeout {
                    container_name: handle.sandbox_container.clone(),
                }),
                None => Err(SandboxError::DockerCommandFailed {
                    operation: "container inspect",
                    detail: tail(&status.stderr),
                }),
            };
        }
    }
}

pub(crate) fn destroy_with(
    runner: &dyn CommandRunner,
    handle: &SandboxHandle,
) -> Result<(), SandboxError> {
    // The handle-local cleanup owner: serializes against timeout cleanup.
    let mut terminal = handle.lock_terminal();
    let names = handle_names(handle);
    cleanup_resources(runner, &names, &handle.workspace).map_err(|detail| {
        SandboxError::DestroyFailed {
            container_name: handle.sandbox_container.clone(),
            workspace: handle.workspace.clone(),
            detail,
        }
    })?;
    if terminal.is_none() {
        *terminal = Some(Terminal::Destroyed);
    }
    Ok(())
}

pub(crate) fn quiesce_with(
    runner: &dyn CommandRunner,
    handle: &SandboxHandle,
) -> Result<(), SandboxError> {
    let mut terminal = handle.lock_terminal();
    quiesce_locked(runner, handle, &mut terminal)
}

/// Quiescence body; the caller holds the terminal lock (the handle-local
/// cleanup owner), serializing against timeout cleanup and destroy.
fn quiesce_locked(
    runner: &dyn CommandRunner,
    handle: &SandboxHandle,
    terminal: &mut Option<Terminal>,
) -> Result<(), SandboxError> {
    let names = handle_names(handle);
    let failures = remove_runtime_resources(runner, &names);
    if !failures.is_empty() {
        // Terminal state stays as-is: destroy may retry full cleanup.
        return Err(SandboxError::QuiesceFailed {
            container_name: handle.sandbox_container.clone(),
            detail: failures.join("; "),
        });
    }
    // Completed upgrades to Quiesced; TimedOut/Destroyed keep their stronger
    // meaning (their cleanup already removed the workspace).
    if matches!(*terminal, None | Some(Terminal::Completed)) {
        *terminal = Some(Terminal::Quiesced);
    }
    Ok(())
}

pub(crate) fn wait_and_quiesce_until_with(
    runner: &dyn CommandRunner,
    handle: &SandboxHandle,
    deadline: Instant,
) -> Result<StageCompletion, SandboxError> {
    loop {
        {
            let mut terminal = handle.lock_terminal();
            match *terminal {
                Some(Terminal::Quiesced) | Some(Terminal::Destroyed) => {
                    return Ok(StageCompletion::Completed);
                }
                Some(Terminal::Completed) => {
                    quiesce_locked(runner, handle, &mut terminal)?;
                    return Ok(StageCompletion::Completed);
                }
                Some(Terminal::TimedOut) => {
                    // Legacy wait() timeout already removed everything,
                    // including the workspace: nothing is exportable.
                    return Err(SandboxError::Timeout {
                        container_name: handle.sandbox_container.clone(),
                    });
                }
                None => {}
            }
            // Deadline authority: an expired deadline (including one that
            // expired before this call) kills the workload and quiesces
            // immediately — no new polling interval is granted.
            if Instant::now() >= deadline {
                let _ = run_docker(runner, &["kill", &handle.sandbox_container]);
                quiesce_locked(runner, handle, &mut terminal)?;
                return Ok(StageCompletion::TimedOut);
            }
        }

        let status = run_docker(
            runner,
            &[
                "container",
                "inspect",
                "--format",
                "{{.State.Status}}",
                &handle.sandbox_container,
            ],
        )
        .map_err(|error| SandboxError::DockerCommandFailed {
            operation: "container inspect",
            detail: error.to_string(),
        })?;

        if status.success {
            match status.stdout.trim() {
                "exited" | "dead" => {
                    let mut terminal = handle.lock_terminal();
                    quiesce_locked(runner, handle, &mut terminal)?;
                    return Ok(StageCompletion::Completed);
                }
                _ => {
                    let remaining = deadline.saturating_duration_since(Instant::now());
                    std::thread::sleep(POLL_INTERVAL.min(remaining));
                }
            }
        } else {
            // Container is gone without this handle observing completion.
            return Err(SandboxError::DockerCommandFailed {
                operation: "container inspect",
                detail: tail(&status.stderr),
            });
        }
    }
}

fn handle_names(handle: &SandboxHandle) -> ResourceNames {
    ResourceNames {
        sandbox_container: handle.sandbox_container.clone(),
        proxy_container: handle.proxy_container.clone(),
        network: handle.network.clone(),
        proxy_state_dir: handle.proxy_state_dir.clone(),
    }
}

/// Complete stage-resource cleanup with absence verification. Absent
/// resources are success; anything that cannot be removed is reported.
fn cleanup_resources(
    runner: &dyn CommandRunner,
    names: &ResourceNames,
    workspace: &Path,
) -> Result<(), String> {
    let mut failures = remove_runtime_resources(runner, names);

    for path in [names.proxy_state_dir.as_path(), workspace] {
        if let Err(error) = fs::remove_dir_all(path)
            && error.kind() != std::io::ErrorKind::NotFound
        {
            failures.push(format!("remove {}: {error}", path.display()));
        }
    }
    for path in [names.proxy_state_dir.as_path(), workspace] {
        if path.exists() {
            failures.push(format!("{} still present", path.display()));
        }
    }

    if failures.is_empty() {
        Ok(())
    } else {
        Err(failures.join("; "))
    }
}

/// Remove the Docker runtime resources (both containers and the stage
/// network) and verify their absence. Shared by full cleanup/destroy and by
/// quiescence, which retains the workspace and proxy state on disk. Absent
/// resources are success; every failure is reported.
fn remove_runtime_resources(runner: &dyn CommandRunner, names: &ResourceNames) -> Vec<String> {
    let mut failures = Vec::new();

    for container in [&names.sandbox_container, &names.proxy_container] {
        if let Err(detail) = remove_tolerant(runner, &["rm", "-f", container], "no such container")
        {
            failures.push(format!("remove container {container}: {detail}"));
        }
    }
    if let Err(detail) = remove_tolerant(runner, &["network", "rm", &names.network], "not found") {
        failures.push(format!("remove network {}: {detail}", names.network));
    }

    // Verify absence of every resource; never infer from a prior call.
    for container in [&names.sandbox_container, &names.proxy_container] {
        match run_docker(runner, &["container", "inspect", container]) {
            Ok(output) if output.success => {
                failures.push(format!("container {container} still present"));
            }
            Ok(_) => {}
            Err(error) => failures.push(format!("cannot verify container {container}: {error}")),
        }
    }
    match run_docker(runner, &["network", "inspect", &names.network]) {
        Ok(output) if output.success => {
            failures.push(format!("network {} still present", names.network));
        }
        Ok(_) => {}
        Err(error) => failures.push(format!("cannot verify network: {error}")),
    }

    failures
}

fn remove_tolerant(
    runner: &dyn CommandRunner,
    docker_args: &[&str],
    absent_marker: &str,
) -> Result<(), String> {
    match run_docker(runner, docker_args) {
        Ok(output) if output.success => Ok(()),
        Ok(output) => {
            let stderr = output.stderr.to_lowercase();
            if stderr.contains(absent_marker) || stderr.contains("no such") {
                Ok(())
            } else {
                Err(tail(&output.stderr))
            }
        }
        Err(error) => Err(error.to_string()),
    }
}

fn validate_environment(
    explicit_environment: &BTreeMap<OsString, OsString>,
) -> Result<(), SandboxError> {
    for key in explicit_environment.keys() {
        let text = key.to_str().unwrap_or("");
        let mut chars = text.chars();
        let valid_first = chars
            .next()
            .is_some_and(|c| c.is_ascii_alphabetic() || c == '_');
        let valid_rest = chars.all(|c| c.is_ascii_alphanumeric() || c == '_');
        if !valid_first || !valid_rest {
            return Err(SandboxError::InvalidIdentifier {
                field: "environment",
                value: key.to_string_lossy().into_owned(),
            });
        }
        if RESERVED_ENV_KEYS.contains(&text) {
            return Err(SandboxError::InvalidIdentifier {
                field: "environment",
                value: format!("{text} is crate-owned proxy environment"),
            });
        }
    }
    Ok(())
}

fn run_docker(
    runner: &dyn CommandRunner,
    parts: &[&str],
) -> std::io::Result<crate::runner::ExecOutput> {
    runner.run("docker", &to_os(parts))
}

/// Inspects the pinned sandbox image's configured user, self-healing a
/// local miss with exactly one `docker pull` of the same digest reference
/// before failing (the image-path mirror of the gap #59 fetch-on-miss
/// contract). When the pull also fails, the error names both remedies in
/// order: the pull from the registry failed, so rebuild with
/// infra/plane-a/build.sh, carrying the pinned reference and the
/// underlying error text.
fn sandbox_image_user(
    runner: &dyn CommandRunner,
    image: &str,
) -> Result<crate::runner::ExecOutput, SandboxError> {
    let inspect_args = ["image", "inspect", "--format", "{{.Config.User}}", image];
    if let Ok(output) = run_docker(runner, &inspect_args)
        && output.success
    {
        return Ok(output);
    }
    let pull_failure = match run_docker(runner, &["pull", image]) {
        Ok(output) if output.success => None,
        Ok(output) => Some(tail(&output.stderr)),
        Err(error) => Some(error.to_string()),
    };
    if let Some(detail) = pull_failure {
        return Err(SandboxError::DockerCommandFailed {
            operation: "image inspect",
            detail: format!(
                "pinned sandbox image {image} is not present locally and `docker pull \
                 {image}` from the registry failed, so rebuild it with \
                 infra/plane-a/build.sh: {detail}"
            ),
        });
    }
    docker_step(
        runner,
        "image inspect",
        &inspect_args,
        "pinned sandbox image is not inspectable even after a successful pull; run \
         infra/plane-a/build.sh",
    )
}

fn docker_step(
    runner: &dyn CommandRunner,
    operation: &'static str,
    parts: &[&str],
    hint: &str,
) -> Result<crate::runner::ExecOutput, SandboxError> {
    match run_docker(runner, parts) {
        Ok(output) if output.success => Ok(output),
        Ok(output) => Err(SandboxError::DockerCommandFailed {
            operation,
            detail: format!("{hint}: {}", tail(&output.stderr)),
        }),
        Err(error) => Err(SandboxError::DockerCommandFailed {
            operation,
            detail: error.to_string(),
        }),
    }
}

fn docker_os_step(
    runner: &dyn CommandRunner,
    operation: &'static str,
    args: &[OsString],
) -> Result<(), SandboxError> {
    match runner.run("docker", args) {
        Ok(output) if output.success => Ok(()),
        Ok(output) => Err(SandboxError::DockerCommandFailed {
            operation,
            detail: tail(&output.stderr),
        }),
        Err(error) => Err(SandboxError::DockerCommandFailed {
            operation,
            detail: error.to_string(),
        }),
    }
}

fn append_cleanup_detail(error: SandboxError, cleanup_failure: Option<String>) -> SandboxError {
    let Some(detail) = cleanup_failure else {
        return error;
    };
    match error {
        SandboxError::DockerCommandFailed {
            operation,
            detail: original,
        } => SandboxError::DockerCommandFailed {
            operation,
            detail: format!("{original}; launch cleanup also failed: {detail}"),
        },
        SandboxError::ProxyProvisionFailed(original) => SandboxError::ProxyProvisionFailed(
            format!("{original}; launch cleanup also failed: {detail}"),
        ),
        other => other,
    }
}

fn to_os(parts: &[&str]) -> Vec<OsString> {
    parts.iter().map(OsString::from).collect()
}

fn tail(text: &str) -> String {
    let trimmed = text.trim();
    let mut start = trimmed.len().saturating_sub(400);
    while start > 0 && !trimmed.is_char_boundary(start) {
        start -= 1;
    }
    trimmed[start..].to_owned()
}

#[cfg(unix)]
fn make_world_writable(path: &Path) {
    use std::os::unix::fs::PermissionsExt;
    let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o777));
}

#[cfg(not(unix))]
fn make_world_writable(_path: &Path) {}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::parse_config;
    use crate::runner::ExecOutput;
    use crate::runner::fake::FakeRunner;
    use crate::workspace::provision_workspace_with;

    const DIGEST: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
    const TEMPLATE: &str = include_str!("../../../infra/plane-a/squid-policy.conf.tmpl");

    struct Fixture {
        root: PathBuf,
        config: SandboxConfig,
        workspace: WorkspaceHandle,
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.root);
        }
    }

    fn fixture(tag: &str) -> Fixture {
        let root = std::env::temp_dir().join(format!(
            "mambo-sandbox-lc-{tag}-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("infra/plane-a")).expect("infra dir");
        fs::write(root.join("infra/plane-a/squid-policy.conf.tmpl"), TEMPLATE).expect("template");
        fs::write(
            root.join("infra/plane-a/docker-compose.yml"),
            format!(
                "x-plane-a:\n  registry_endpoint: \"127.0.0.1:5010\"\n  sandbox_repository: \"127.0.0.1:5010/mambo/plane-a-sandbox\"\n  egress_network: \"mambo-plane-a-egress\"\n  proxy_image: \"docker.io/ubuntu/squid@sha256:{DIGEST}\"\n"
            ),
        )
        .expect("compose");
        let source = format!(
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
denial_log_root = "state"
policy_template = "infra/plane-a/squid-policy.conf.tmpl"
[stage_allowlists]
code = ["host.docker.internal", "github.com"]
review = ["host.docker.internal"]
fix = ["github.com"]
test = ["crates.io"]
verify = ["crates.io"]
"#
        );
        let config = parse_config(&source, &root).expect("config");
        let git = FakeRunner::new(|line, args| {
            if line.starts_with("git clone") {
                fs::create_dir_all(args.last().expect("clone target")).expect("workspace dir");
            }
            ExecOutput::ok("")
        });
        let workspace =
            provision_workspace_with(&git, &root.join("ws"), Path::new("/src"), "abc", "r1", "s1")
                .expect("workspace");
        Fixture {
            root,
            config,
            workspace,
        }
    }

    /// Scripted happy-path Docker daemon.
    fn happy_responder(line: &str, _args: &[String]) -> ExecOutput {
        if line.starts_with("docker version") {
            ExecOutput::ok("29.0.0\n")
        } else if line.contains("{{.Config.User}}") {
            ExecOutput::ok("sandbox\n")
        } else if line.contains("{{.Id}}") {
            ExecOutput::ok("sha256:abc\n")
        } else if line.contains("--entrypoint squid") {
            ExecOutput::ok("")
        } else if line.contains("{{.State.Running}}") {
            ExecOutput::ok("true\n")
        } else if line.starts_with("docker exec") && line.contains("/dev/tcp/127.0.0.1/3128") {
            // Gap #100 accept-probe: proxy answering on 3128.
            ExecOutput::ok("")
        } else if line.contains("{{.State.Status}}") {
            ExecOutput::ok("exited\n")
        } else if line.starts_with("docker network create")
            || line.starts_with("docker create")
            || line.starts_with("docker network connect")
            || line.starts_with("docker start")
            || line.starts_with("docker run -d")
            || line.starts_with("docker rm -f")
            || line.starts_with("docker network rm")
            || line.starts_with("docker kill")
        {
            ExecOutput::ok("id\n")
        } else if line.starts_with("docker container inspect")
            || line.starts_with("docker network inspect")
        {
            // Absence verification: resource gone.
            ExecOutput::err("Error: No such object")
        } else {
            panic!("unexpected docker invocation: {line}")
        }
    }

    fn identity() -> StageIdentity {
        StageIdentity::new("r1", "s1", "code").expect("identity")
    }

    fn launch_happy(fixture: &Fixture, runner: &FakeRunner) -> SandboxHandle {
        launch_with(
            runner,
            &fixture.config,
            fixture.workspace.clone(),
            &identity(),
            Duration::from_secs(300),
            &BTreeMap::new(),
            None,
        )
        .expect("launch succeeds")
    }

    #[test]
    fn launch_constructs_the_isolated_per_stage_topology() {
        let fixture = fixture("happy");
        let runner = FakeRunner::new(happy_responder);
        let handle = launch_happy(&fixture, &runner);

        assert_eq!(handle.container_name(), "mambo-plane-a-r1-s1");
        assert_eq!(handle.proxy_container_name(), "mambo-plane-a-proxy-r1-s1");
        assert_eq!(handle.network_name(), "mambo-plane-a-net-r1-s1");

        let calls = runner.calls();
        let find = |needle: &str| {
            calls
                .iter()
                .position(|call| call.contains(needle))
                .unwrap_or_else(|| panic!("missing call containing {needle:?}"))
        };

        // Ordering: policy validation before any Docker resource exists;
        // internal network before proxy; proxy dual-homing before start;
        // the stage container last.
        let validate = find("--entrypoint squid");
        let network = find("network create --internal");
        let proxy_create = find("docker create --name mambo-plane-a-proxy-r1-s1");
        let connect = find("network connect mambo-plane-a-egress mambo-plane-a-proxy-r1-s1");
        let start = find("docker start mambo-plane-a-proxy-r1-s1");
        let sandbox = find("docker run -d --name mambo-plane-a-r1-s1");
        assert!(validate < network && network < proxy_create);
        assert!(proxy_create < connect && connect < start && start < sandbox);

        // The rendered policy exists and carries exactly the stage policy.
        let rendered =
            fs::read_to_string(handle.proxy_state_dir().join("squid.conf")).expect("policy");
        assert!(rendered.contains("acl mambo_allowed_dst dstdomain github.com"));
        assert!(rendered.contains("request_id=r1 stage_id=s1 stage_name=code"));

        // The stage container joins ONLY the internal network with proxy
        // env, workspace mount, labels, and no privilege escape hatches.
        let run_line = &calls[sandbox];
        assert!(run_line.contains("--network mambo-plane-a-net-r1-s1"));
        assert!(!run_line.contains("mambo-plane-a-egress"));
        assert!(run_line.contains("-e HTTP_PROXY=http://proxy:3128"));
        assert!(run_line.contains("-e NO_PROXY=localhost,127.0.0.1"));
        assert!(run_line.contains(":/workspace"));
        assert!(run_line.contains("mambo-pnpm-store:/var/cache/pnpm-store"));
        assert!(run_line.contains("-e npm_config_store_dir=/var/cache/pnpm-store"));
        assert!(run_line.contains("--label mambo.request_id=r1"));
        assert!(run_line.contains("--label mambo.stage_name=code"));
        assert!(run_line.contains("--label mambo.plane=linux-container"));
        assert!(run_line.contains(&format!("@sha256:{DIGEST}")));
        assert!(!run_line.contains("--privileged"));
        assert!(!run_line.contains("docker.sock"));
        // Proxy is the only dual-homed resource.
        assert!(calls[proxy_create].contains("--network mambo-plane-a-net-r1-s1"));
        assert!(calls[connect].contains("mambo-plane-a-egress"));
    }

    /// Gap #100: readiness is accept()-verified, not process-state-only.
    /// A proxy whose squid is still initializing (probe refused twice,
    /// then accepting) delays the stage container until the probe
    /// succeeds; a proxy that never accepts fails the launch even though
    /// `State.Running` is true throughout.
    #[test]
    fn proxy_readiness_requires_the_accept_probe_not_just_running_state() {
        use std::sync::atomic::{AtomicU32, Ordering};
        let probes = std::sync::Arc::new(AtomicU32::new(0));
        let seen = std::sync::Arc::clone(&probes);
        let slow_squid = move |line: &str, args: &[String]| {
            if line.starts_with("docker exec") && line.contains("/dev/tcp/127.0.0.1/3128") {
                // Refused on the first two probes, accepting afterwards.
                if seen.fetch_add(1, Ordering::SeqCst) < 2 {
                    return ExecOutput::err("bash: connect: Connection refused");
                }
                return ExecOutput::ok("");
            }
            happy_responder(line, args)
        };
        let slow_fixture = fixture("slow-squid");
        let runner = FakeRunner::new(slow_squid);
        let handle = launch_happy(&slow_fixture, &runner);
        assert_eq!(probes.load(Ordering::SeqCst), 3, "two refusals, one accept");
        // The stage container starts only after the accepting probe.
        let calls = runner.calls();
        let last_probe = calls
            .iter()
            .rposition(|c| c.contains("/dev/tcp/127.0.0.1/3128"))
            .expect("probe recorded");
        let sandbox = calls
            .iter()
            .position(|c| c.starts_with("docker run -d --name mambo-plane-a-r1-s1"))
            .expect("stage container started");
        assert!(last_probe < sandbox, "stage starts after proxy accepts");
        drop(handle);

        let never_accepts = |line: &str, args: &[String]| {
            if line.starts_with("docker exec") && line.contains("/dev/tcp/127.0.0.1/3128") {
                return ExecOutput::err("bash: connect: Connection refused");
            }
            happy_responder(line, args)
        };
        let stuck_fixture = fixture("never-accepts");
        let runner = FakeRunner::new(never_accepts);
        let error = launch_with(
            &runner,
            &stuck_fixture.config,
            stuck_fixture.workspace.clone(),
            &identity(),
            Duration::from_secs(300),
            &BTreeMap::new(),
            None,
        )
        .expect_err("launch must fail when the proxy never accepts");
        assert!(
            matches!(&error, SandboxError::ProxyProvisionFailed(detail)
                if detail.contains("did not start accepting connections")),
            "typed proxy failure: {error:?}"
        );
    }

    // SALSA-2-21: a launch carrying a gateway endpoint renders the single
    // host:port gateway allow into the stage proxy policy; a launch
    // without one renders no gateway rules at all.
    #[test]
    fn launch_renders_gateway_rules_only_when_an_endpoint_is_supplied() {
        let gateway_fixture = fixture("gateway");
        let runner = FakeRunner::new(happy_responder);
        let gateway =
            GatewayEndpoint::new("host.docker.internal", 43117).expect("gateway endpoint");
        let handle = launch_with(
            &runner,
            &gateway_fixture.config,
            gateway_fixture.workspace.clone(),
            &identity(),
            Duration::from_secs(300),
            &BTreeMap::new(),
            Some(&gateway),
        )
        .expect("launch succeeds");
        let rendered =
            fs::read_to_string(handle.proxy_state_dir().join("squid.conf")).expect("policy");
        assert!(rendered.contains("acl mambo_gateway_dst dstdomain host.docker.internal"));
        assert!(rendered.contains("acl mambo_gateway_port port 43117"));
        assert!(rendered.contains("http_access deny mambo_connect mambo_gateway_port"));
        assert!(rendered.contains("http_access allow mambo_gateway_dst mambo_gateway_port"));
        destroy_with(&runner, &handle).expect("destroy");

        let plain_fixture = fixture("no-gateway");
        let handle = launch_happy(&plain_fixture, &runner);
        let rendered =
            fs::read_to_string(handle.proxy_state_dir().join("squid.conf")).expect("policy");
        assert!(!rendered.contains("mambo_gateway"));
    }

    #[test]
    fn launch_resolves_the_allowlist_before_any_docker_resource() {
        let fixture = fixture("unknown-stage");
        let runner = FakeRunner::new(happy_responder);
        let result = launch_with(
            &runner,
            &fixture.config,
            fixture.workspace.clone(),
            &StageIdentity::new("r1", "s1", "deploy").expect("identity"),
            Duration::from_secs(300),
            &BTreeMap::new(),
            None,
        );
        assert_eq!(
            result.unwrap_err(),
            SandboxError::UnknownStageName("deploy".to_owned())
        );
        assert!(
            runner.calls().is_empty(),
            "no Docker call may precede policy resolution"
        );
    }

    #[test]
    fn launch_fails_closed_when_docker_is_unavailable() {
        let fixture = fixture("no-docker");
        let runner = FakeRunner::new(|line, _| {
            if line.starts_with("docker version") {
                ExecOutput::err("Cannot connect to the Docker daemon")
            } else {
                panic!("nothing beyond preflight may run: {line}")
            }
        });
        let result = launch_with(
            &runner,
            &fixture.config,
            fixture.workspace.clone(),
            &identity(),
            Duration::from_secs(300),
            &BTreeMap::new(),
            None,
        );
        assert_eq!(result.unwrap_err(), SandboxError::DockerUnavailable);
    }

    #[test]
    fn launch_rejects_a_root_sandbox_image() {
        let fixture = fixture("root-image");
        let runner = FakeRunner::new(|line, args| {
            if line.contains("{{.Config.User}}") {
                ExecOutput::ok("root\n")
            } else {
                happy_responder(line, args)
            }
        });
        let result = launch_with(
            &runner,
            &fixture.config,
            fixture.workspace.clone(),
            &identity(),
            Duration::from_secs(300),
            &BTreeMap::new(),
            None,
        );
        assert!(matches!(result, Err(SandboxError::InvalidConfig(_))));
        assert!(
            !runner
                .calls()
                .iter()
                .any(|call| call.contains("network create")),
            "no stage resource may be created for a root image"
        );
    }

    /// A locally present pinned image is used as-is: no pull runs.
    #[test]
    fn present_sandbox_image_is_never_pulled() {
        let fixture = fixture("image-present");
        let runner = FakeRunner::new(happy_responder);
        launch_happy(&fixture, &runner);
        assert!(
            !runner
                .calls()
                .iter()
                .any(|call| call.starts_with("docker pull")),
            "no pull may run when the pinned image is present"
        );
    }

    /// A local image miss self-heals with exactly one pull of the same
    /// pinned digest reference, then launch proceeds normally.
    #[test]
    fn missing_sandbox_image_is_pulled_once_then_launch_proceeds() {
        let fixture = fixture("image-pull");
        let pinned = fixture.config.sandbox_image().to_owned();
        let inspects = std::sync::atomic::AtomicUsize::new(0);
        let runner = FakeRunner::new(move |line, args| {
            if line.contains("{{.Config.User}}") {
                if inspects.fetch_add(1, std::sync::atomic::Ordering::SeqCst) == 0 {
                    ExecOutput::err("No such image")
                } else {
                    ExecOutput::ok("sandbox\n")
                }
            } else if line == format!("docker pull {pinned}") {
                ExecOutput::ok("")
            } else {
                happy_responder(line, args)
            }
        });
        launch_happy(&fixture, &runner);

        let calls = runner.calls();
        let pull_line = format!("docker pull {}", fixture.config.sandbox_image());
        let pulls: Vec<usize> = calls
            .iter()
            .enumerate()
            .filter(|(_, call)| **call == pull_line)
            .map(|(index, _)| index)
            .collect();
        assert_eq!(pulls.len(), 1, "exactly one pull of the pinned reference");
        let user_inspects: Vec<usize> = calls
            .iter()
            .enumerate()
            .filter(|(_, call)| call.contains("{{.Config.User}}"))
            .map(|(index, _)| index)
            .collect();
        assert_eq!(user_inspects.len(), 2, "miss, pull, then re-inspect");
        assert!(user_inspects[0] < pulls[0] && pulls[0] < user_inspects[1]);
    }

    /// When the self-heal pull also fails, the refusal names both remedies
    /// in order (pull from the registry failed, so rebuild with
    /// infra/plane-a/build.sh) with the pinned reference and the underlying
    /// error text.
    #[test]
    fn failed_pull_of_missing_sandbox_image_names_both_remedies() {
        let fixture = fixture("image-pull-fail");
        let runner = FakeRunner::new(|line, args| {
            if line.contains("{{.Config.User}}") {
                ExecOutput::err("No such image")
            } else if line.starts_with("docker pull") {
                ExecOutput::err("manifest unknown")
            } else {
                happy_responder(line, args)
            }
        });
        let result = launch_with(
            &runner,
            &fixture.config,
            fixture.workspace.clone(),
            &identity(),
            Duration::from_secs(300),
            &BTreeMap::new(),
            None,
        );
        let Err(SandboxError::DockerCommandFailed { operation, detail }) = result else {
            panic!("expected DockerCommandFailed");
        };
        assert_eq!(operation, "image inspect");
        assert!(
            detail.contains(fixture.config.sandbox_image()),
            "detail names the pinned reference: {detail}"
        );
        assert!(
            detail.contains("manifest unknown"),
            "detail carries the pull error text: {detail}"
        );
        let pull = detail
            .find("docker pull")
            .expect("detail names the attempted pull");
        let rebuild = detail
            .find("infra/plane-a/build.sh")
            .expect("detail names the rebuild remedy");
        assert!(pull < rebuild, "remedies in order (pull, then rebuild)");
        assert!(
            !runner
                .calls()
                .iter()
                .any(|call| call.contains("network create")),
            "no stage resource may be created for a missing image"
        );
    }

    #[test]
    fn launch_rejects_compose_disagreement_before_creating_resources() {
        let fixture = fixture("compose-mismatch");
        fs::write(
            fixture.root.join("infra/plane-a/docker-compose.yml"),
            format!(
                "x-plane-a:\n  registry_endpoint: \"127.0.0.1:5010\"\n  sandbox_repository: \"127.0.0.1:5010/mambo/plane-a-sandbox\"\n  egress_network: \"other-egress\"\n  proxy_image: \"docker.io/ubuntu/squid@sha256:{DIGEST}\"\n"
            ),
        )
        .expect("compose");
        let runner = FakeRunner::new(happy_responder);
        let result = launch_with(
            &runner,
            &fixture.config,
            fixture.workspace.clone(),
            &identity(),
            Duration::from_secs(300),
            &BTreeMap::new(),
            None,
        );
        assert!(matches!(result, Err(SandboxError::InvalidConfig(_))));
        assert!(
            !runner
                .calls()
                .iter()
                .any(|call| call.contains("network create"))
        );
    }

    #[test]
    fn launch_cleans_up_everything_when_the_stage_container_fails_to_start() {
        let fixture = fixture("run-fails");
        let runner = FakeRunner::new(|line, args| {
            if line.starts_with("docker run -d") {
                ExecOutput::err("boom")
            } else {
                happy_responder(line, args)
            }
        });
        let workspace_path = fixture.workspace.path().to_path_buf();
        let result = launch_with(
            &runner,
            &fixture.config,
            fixture.workspace.clone(),
            &identity(),
            Duration::from_secs(300),
            &BTreeMap::new(),
            None,
        );
        assert!(matches!(
            result,
            Err(SandboxError::DockerCommandFailed {
                operation: "run sandbox",
                ..
            })
        ));
        let calls = runner.calls();
        assert!(
            calls
                .iter()
                .any(|c| c == "docker rm -f mambo-plane-a-proxy-r1-s1")
        );
        assert!(
            calls
                .iter()
                .any(|c| c == "docker network rm mambo-plane-a-net-r1-s1")
        );
        assert!(!fixture.root.join("state/r1-s1").exists());
        assert!(!workspace_path.exists());
    }

    #[test]
    fn launch_rejects_reserved_and_malformed_environment_keys() {
        let fixture = fixture("env");
        let runner = FakeRunner::new(happy_responder);
        for bad in ["HTTP_PROXY", "no_proxy", "BAD KEY", "1LEADING"] {
            let mut env = BTreeMap::new();
            env.insert(OsString::from(bad), OsString::from("x"));
            let result = launch_with(
                &runner,
                &fixture.config,
                fixture.workspace.clone(),
                &identity(),
                Duration::from_secs(300),
                &env,
                None,
            );
            assert!(
                matches!(
                    result,
                    Err(SandboxError::InvalidIdentifier {
                        field: "environment",
                        ..
                    })
                ),
                "expected rejection for {bad:?}"
            );
        }
        assert!(runner.calls().is_empty());
    }

    #[test]
    fn launch_passes_only_explicit_caller_environment() {
        let fixture = fixture("env-ok");
        let runner = FakeRunner::new(happy_responder);
        let mut env = BTreeMap::new();
        env.insert(OsString::from("STAGE_TOKEN"), OsString::from("abc123"));
        let handle = launch_with(
            &runner,
            &fixture.config,
            fixture.workspace.clone(),
            &identity(),
            Duration::from_secs(300),
            &env,
            None,
        )
        .expect("launch");
        let calls = runner.calls();
        let run_line = calls
            .iter()
            .find(|c| c.starts_with("docker run -d"))
            .expect("sandbox run");
        assert!(run_line.contains("-e STAGE_TOKEN=abc123"));
        drop(handle);
    }

    #[test]
    fn wait_observes_completion_and_is_stable() {
        let fixture = fixture("wait-done");
        let runner = FakeRunner::new(happy_responder);
        let handle = launch_happy(&fixture, &runner);
        assert_eq!(wait_with(&runner, &handle), Ok(()));
        let calls_after_first = runner.calls().len();
        // Terminal state short-circuits: no further Docker traffic.
        assert_eq!(wait_with(&runner, &handle), Ok(()));
        assert_eq!(runner.calls().len(), calls_after_first);
    }

    #[test]
    fn wait_timeout_kills_cleans_up_and_destroy_stays_idempotent() {
        let fixture = fixture("timeout");
        let runner = FakeRunner::new(happy_responder);
        let handle = launch_with(
            &runner,
            &fixture.config,
            fixture.workspace.clone(),
            &identity(),
            Duration::from_nanos(1),
            &BTreeMap::new(),
            None,
        )
        .expect("launch");
        std::thread::sleep(Duration::from_millis(2));
        let result = wait_with(&runner, &handle);
        assert_eq!(
            result,
            Err(SandboxError::Timeout {
                container_name: "mambo-plane-a-r1-s1".to_owned()
            })
        );
        let calls = runner.calls();
        assert!(calls.iter().any(|c| c == "docker kill mambo-plane-a-r1-s1"));
        assert!(
            calls
                .iter()
                .any(|c| c == "docker rm -f mambo-plane-a-r1-s1")
        );
        assert!(
            calls
                .iter()
                .any(|c| c == "docker rm -f mambo-plane-a-proxy-r1-s1")
        );
        assert!(
            calls
                .iter()
                .any(|c| c == "docker network rm mambo-plane-a-net-r1-s1")
        );
        assert!(!handle.workspace_path().exists());
        assert!(!handle.proxy_state_dir().exists());
        // Timeout is sticky; destroy after timeout is clean-success.
        assert_eq!(
            wait_with(&runner, &handle),
            Err(SandboxError::Timeout {
                container_name: "mambo-plane-a-r1-s1".to_owned()
            })
        );
        assert_eq!(destroy_with(&runner, &handle), Ok(()));
        assert_eq!(destroy_with(&runner, &handle), Ok(()));
    }

    #[test]
    fn destroy_is_repeatable_and_non_consuming() {
        let fixture = fixture("destroy");
        let runner = FakeRunner::new(happy_responder);
        let handle = launch_happy(&fixture, &runner);
        assert_eq!(destroy_with(&runner, &handle), Ok(()));
        assert!(!handle.workspace_path().exists());
        assert!(!handle.proxy_state_dir().exists());
        // Second destroy verifies absence again and still succeeds.
        assert_eq!(destroy_with(&runner, &handle), Ok(()));
        // destroy-then-wait resolves to the terminal destroyed state.
        assert_eq!(wait_with(&runner, &handle), Ok(()));
    }

    #[test]
    fn destroy_failure_is_loud() {
        let fixture = fixture("destroy-fail");
        let runner = FakeRunner::new(happy_responder);
        let handle = launch_happy(&fixture, &runner);
        let failing = FakeRunner::new(|line, args| {
            if line == "docker rm -f mambo-plane-a-r1-s1"
                || line == "docker container inspect mambo-plane-a-r1-s1"
            {
                // Removal fails and the container is verifiably still there.
                if line.starts_with("docker rm") {
                    ExecOutput::err("daemon on fire")
                } else {
                    ExecOutput::ok("[{}]")
                }
            } else {
                happy_responder(line, args)
            }
        });
        let result = destroy_with(&failing, &handle);
        match result {
            Err(SandboxError::DestroyFailed { detail, .. }) => {
                assert!(detail.contains("daemon on fire"));
                assert!(detail.contains("still present"));
            }
            other => panic!("expected DestroyFailed, got {other:?}"),
        }
        // After the failure, a successful environment destroys cleanly.
        assert_eq!(destroy_with(&runner, &handle), Ok(()));
    }

    #[test]
    fn launch_rejects_workspace_identity_mismatch() {
        let fixture = fixture("ws-mismatch");
        let runner = FakeRunner::new(happy_responder);
        let result = launch_with(
            &runner,
            &fixture.config,
            fixture.workspace.clone(),
            &StageIdentity::new("other", "s1", "code").expect("identity"),
            Duration::from_secs(300),
            &BTreeMap::new(),
            None,
        );
        assert!(matches!(
            result,
            Err(SandboxError::InvalidIdentifier {
                field: "workspace_binding",
                ..
            })
        ));
        assert!(runner.calls().is_empty());
    }

    #[test]
    fn launch_rejects_stale_proxy_state() {
        let fixture = fixture("stale-state");
        fs::create_dir_all(fixture.root.join("state/r1-s1")).expect("stale dir");
        let runner = FakeRunner::new(happy_responder);
        let result = launch_with(
            &runner,
            &fixture.config,
            fixture.workspace.clone(),
            &identity(),
            Duration::from_secs(300),
            &BTreeMap::new(),
            None,
        );
        assert!(matches!(result, Err(SandboxError::ProxyProvisionFailed(_))));
        assert!(
            !runner
                .calls()
                .iter()
                .any(|call| call.contains("network create"))
        );
    }

    // --- SALSA-2-10: quiescence + deadline-authoritative lifecycle ---

    #[test]
    fn quiesce_removes_runtime_resources_and_retains_the_workspace() {
        let fixture = fixture("quiesce");
        let runner = FakeRunner::new(happy_responder);
        let handle = launch_happy(&fixture, &runner);

        assert_eq!(quiesce_with(&runner, &handle), Ok(()));

        let calls = runner.calls();
        assert!(
            calls
                .iter()
                .any(|c| c == "docker rm -f mambo-plane-a-r1-s1")
        );
        assert!(
            calls
                .iter()
                .any(|c| c == "docker rm -f mambo-plane-a-proxy-r1-s1")
        );
        assert!(
            calls
                .iter()
                .any(|c| c == "docker network rm mambo-plane-a-net-r1-s1")
        );
        // Absence of every runtime resource is verified, never inferred.
        assert!(
            calls
                .iter()
                .any(|c| c == "docker container inspect mambo-plane-a-r1-s1")
        );
        assert!(
            calls
                .iter()
                .any(|c| c == "docker network inspect mambo-plane-a-net-r1-s1")
        );
        // The workspace (and stage proxy state) survive quiescence.
        assert!(handle.workspace_path().exists());
        assert!(handle.proxy_state_dir().exists());
        // Quiesced is a clean terminal for the legacy observer.
        assert_eq!(wait_with(&runner, &handle), Ok(()));
        // Quiesce is idempotent.
        assert_eq!(quiesce_with(&runner, &handle), Ok(()));
        assert!(handle.workspace_path().exists());
    }

    #[test]
    fn destroy_after_quiesce_removes_the_retained_workspace() {
        let fixture = fixture("quiesce-destroy");
        let runner = FakeRunner::new(happy_responder);
        let handle = launch_happy(&fixture, &runner);

        assert_eq!(quiesce_with(&runner, &handle), Ok(()));
        assert!(handle.workspace_path().exists());
        assert_eq!(destroy_with(&runner, &handle), Ok(()));
        assert!(!handle.workspace_path().exists());
        assert!(!handle.proxy_state_dir().exists());
        // Destroy stays idempotent after quiesce.
        assert_eq!(destroy_with(&runner, &handle), Ok(()));
    }

    #[test]
    fn quiesce_failure_is_typed_and_destroy_can_still_run() {
        let fixture = fixture("quiesce-fail");
        // The stage container survives `rm -f`: absence verification sees it.
        let runner = FakeRunner::new(|line, args| {
            if line == "docker container inspect mambo-plane-a-r1-s1" {
                ExecOutput::ok("[{}]\n")
            } else {
                happy_responder(line, args)
            }
        });
        let handle = launch_happy(&fixture, &runner);

        let result = quiesce_with(&runner, &handle);
        assert_eq!(
            result,
            Err(SandboxError::QuiesceFailed {
                container_name: "mambo-plane-a-r1-s1".to_owned(),
                detail: "container mambo-plane-a-r1-s1 still present".to_owned(),
            })
        );
        // No terminal state was recorded; the workspace is untouched.
        assert!(handle.workspace_path().exists());
    }

    #[test]
    fn wait_and_quiesce_observes_exit_quiesces_and_retains_the_workspace() {
        let fixture = fixture("wq-exit");
        let runner = FakeRunner::new(happy_responder);
        let handle = launch_happy(&fixture, &runner);

        let deadline = Instant::now() + Duration::from_secs(300);
        let result = wait_and_quiesce_until_with(&runner, &handle, deadline);
        assert_eq!(result, Ok(StageCompletion::Completed));
        assert!(handle.workspace_path().exists());
        assert!(
            !runner.calls().iter().any(|c| c.starts_with("docker kill")),
            "normal completion must not kill the workload"
        );
        // Stable: repeated observation is terminal-driven, Docker-free.
        let before = runner.calls().len();
        assert_eq!(
            wait_and_quiesce_until_with(&runner, &handle, deadline),
            Ok(StageCompletion::Completed)
        );
        assert_eq!(runner.calls().len(), before);
        // Destroy still removes the retained workspace.
        assert_eq!(destroy_with(&runner, &handle), Ok(()));
        assert!(!handle.workspace_path().exists());
    }

    #[test]
    fn wait_and_quiesce_expired_deadline_kills_quiesces_and_retains_workspace() {
        let fixture = fixture("wq-timeout");
        let runner = FakeRunner::new(happy_responder);
        let handle = launch_happy(&fixture, &runner);

        // The deadline has already passed: no fresh polling interval.
        let result = wait_and_quiesce_until_with(&runner, &handle, Instant::now());
        assert_eq!(result, Ok(StageCompletion::TimedOut));
        let calls = runner.calls();
        assert!(calls.iter().any(|c| c == "docker kill mambo-plane-a-r1-s1"));
        assert!(
            calls
                .iter()
                .any(|c| c == "docker rm -f mambo-plane-a-r1-s1")
        );
        assert!(
            calls
                .iter()
                .any(|c| c == "docker network rm mambo-plane-a-net-r1-s1")
        );
        // Timeout retains the workspace for best-effort export (E2-15).
        assert!(handle.workspace_path().exists());
        assert_eq!(destroy_with(&runner, &handle), Ok(()));
        assert!(!handle.workspace_path().exists());
    }

    #[test]
    fn launch_until_with_a_pre_expired_deadline_runs_no_docker_command() {
        let fixture = fixture("lu-pre-expired");
        let runner = FakeRunner::new(happy_responder);

        let result = launch_until_with(
            &runner,
            &fixture.config,
            fixture.workspace.clone(),
            &identity(),
            Instant::now() - Duration::from_millis(1),
            &BTreeMap::new(),
            None,
        );
        assert_eq!(
            result.expect_err("pre-expired deadline must fail"),
            SandboxError::Timeout {
                container_name: "mambo-plane-a-r1-s1".to_owned()
            }
        );
        assert!(runner.calls().is_empty(), "no Docker work may start");
    }

    #[test]
    fn launch_until_terminates_a_hung_launch_and_cleans_up_partial_resources() {
        let fixture = fixture("lu-hang");
        // The Docker client hangs while starting the proxy container.
        let runner = FakeRunner::new(happy_responder).with_hang_marker("docker start");

        let result = launch_until_with(
            &runner,
            &fixture.config,
            fixture.workspace.clone(),
            &identity(),
            Instant::now() + Duration::from_secs(300),
            &BTreeMap::new(),
            None,
        );
        assert_eq!(
            result.expect_err("hung launch must time out"),
            SandboxError::Timeout {
                container_name: "mambo-plane-a-r1-s1".to_owned()
            }
        );
        // Partial resources were removed under the post-expiry grace and
        // absence was verified.
        let calls = runner.calls();
        assert!(
            calls
                .iter()
                .any(|c| c == "docker rm -f mambo-plane-a-proxy-r1-s1")
        );
        assert!(
            calls
                .iter()
                .any(|c| c == "docker network rm mambo-plane-a-net-r1-s1")
        );
        assert!(
            calls
                .iter()
                .any(|c| c == "docker container inspect mambo-plane-a-proxy-r1-s1")
        );
    }

    #[test]
    fn launch_until_readiness_polling_stops_at_the_deadline() {
        let fixture = fixture("lu-ready");
        // The proxy never reports ready; without deadline authority the
        // readiness loop would poll for its full fixed window.
        let runner = FakeRunner::new(|line, args| {
            if line.contains("{{.State.Running}}") {
                ExecOutput::ok("false\n")
            } else {
                happy_responder(line, args)
            }
        });

        let started = Instant::now();
        let result = launch_until_with(
            &runner,
            &fixture.config,
            fixture.workspace.clone(),
            &identity(),
            started + Duration::from_millis(250),
            &BTreeMap::new(),
            None,
        );
        let elapsed = started.elapsed();
        assert_eq!(
            result.expect_err("unready proxy must time out at the deadline"),
            SandboxError::Timeout {
                container_name: "mambo-plane-a-r1-s1".to_owned()
            }
        );
        // Far below the fixed 50 × 100ms readiness window: the deadline,
        // not the attempt budget, ended polling.
        assert!(
            elapsed < Duration::from_secs(2),
            "readiness polling ignored the deadline: {elapsed:?}"
        );
    }

    #[test]
    fn launch_until_success_binds_the_handle_to_the_caller_deadline() {
        let fixture = fixture("lu-happy");
        let runner = FakeRunner::new(happy_responder);

        let deadline = Instant::now() + Duration::from_secs(300);
        let handle = launch_until_with(
            &runner,
            &fixture.config,
            fixture.workspace.clone(),
            &identity(),
            deadline,
            &BTreeMap::new(),
            None,
        )
        .expect("launch succeeds");
        assert_eq!(handle.deadline, deadline);
        assert_eq!(handle.container_name(), "mambo-plane-a-r1-s1");
        assert_eq!(
            wait_and_quiesce_until_with(&runner, &handle, deadline),
            Ok(StageCompletion::Completed)
        );
        assert!(handle.workspace_path().exists());
        assert_eq!(destroy_with(&runner, &handle), Ok(()));
    }
}
