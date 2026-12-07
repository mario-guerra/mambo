//! Live Plane A conformance test (SALSA-2-09 N6). Requires a local Docker
//! daemon and the pinned sandbox image built via infra/plane-a/build.sh
//! (which also verifies digest agreement with config/plane-a.toml).
//!
//! Run explicitly:
//!   cargo test -p sandbox --test plane_a_live -- --ignored
//!
//! `cargo test --workspace` stays green without Docker because this test
//! is `#[ignore]`.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use sandbox::{SandboxError, destroy, launch, load_config, provision_workspace, wait};

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("repository root")
        .to_path_buf()
}

fn run(program: &str, args: &[&str]) -> (bool, String, String) {
    let output = Command::new(program)
        .args(args)
        .output()
        .unwrap_or_else(|error| panic!("{program} {args:?} could not start: {error}"));
    (
        output.status.success(),
        String::from_utf8_lossy(&output.stdout).into_owned(),
        String::from_utf8_lossy(&output.stderr).into_owned(),
    )
}

fn must(program: &str, args: &[&str]) -> String {
    let (success, stdout, stderr) = run(program, args);
    assert!(success, "{program} {args:?} failed: {stderr}");
    stdout
}

fn docker_exec_curl(container: &str, extra: &[&str], url: &str) -> (bool, String) {
    let mut args = vec!["exec", container, "curl", "-sS", "--max-time", "30"];
    args.extend_from_slice(extra);
    args.push(url);
    let (success, stdout, _stderr) = run("docker", &args);
    (success, stdout)
}

#[test]
#[ignore = "requires a local Docker daemon and the pinned Plane A image (infra/plane-a/build.sh)"]
fn plane_a_isolation_conformance() {
    let root = repo_root();
    let config = load_config(&root.join("config/plane-a.toml")).expect("committed config loads");

    // Prerequisite: the pinned manifest-digest reference is known to the
    // local daemon (i.e. the local-registry build workflow ran).
    let (present, _, stderr) = run("docker", &["image", "inspect", config.sandbox_image()]);
    assert!(
        present,
        "pinned sandbox image {} not present locally — run infra/plane-a/build.sh first ({stderr})",
        config.sandbox_image()
    );

    // Pinned-source workspace: a throwaway local git repo at a pinned ref.
    let scratch = root.join(".tmp/plane-a/live-test");
    let _ = fs::remove_dir_all(&scratch);
    fs::create_dir_all(&scratch).expect("scratch dir");
    let source = scratch.join("source-repo");
    let source_str = source.to_string_lossy().into_owned();
    must("git", &["init", "-q", &source_str]);
    must(
        "git",
        &[
            "-C",
            &source_str,
            "-c",
            "user.email=live@localhost",
            "-c",
            "user.name=live",
            "commit",
            "-q",
            "--allow-empty",
            "-m",
            "pinned",
        ],
    );
    let pinned_ref = must("git", &["-C", &source_str, "rev-parse", "HEAD"])
        .trim()
        .to_owned();

    let request_id = format!("live-{}", std::process::id());
    let stage_id = "s1";
    let workspace_root = scratch.join("workspaces");

    let workspace =
        provision_workspace(&workspace_root, &source, &pinned_ref, &request_id, stage_id)
            .expect("workspace provisions");
    let workspace_path = workspace.path().to_path_buf();
    assert!(workspace_path.join(".git").exists());

    let handle = launch(
        &config,
        workspace,
        &request_id,
        stage_id,
        "code",
        Duration::from_secs(600),
        &BTreeMap::new(),
        None,
    )
    .expect("launch succeeds");

    // Attribution labels + runtime non-root enforcement.
    let labels = must(
        "docker",
        &[
            "inspect",
            "--format",
            "{{index .Config.Labels \"mambo.request_id\"}} {{index .Config.Labels \"mambo.stage_name\"}}",
            handle.container_name(),
        ],
    );
    assert_eq!(labels.trim(), format!("{request_id} code"));
    let uid = must("docker", &["exec", handle.container_name(), "id", "-u"]);
    assert_ne!(uid.trim(), "0", "stage container must run as non-root");

    // The stage container must sit ONLY on its internal network.
    let networks = must(
        "docker",
        &[
            "inspect",
            "--format",
            "{{range $name, $_ := .NetworkSettings.Networks}}{{$name}} {{end}}",
            handle.container_name(),
        ],
    );
    assert_eq!(networks.trim(), handle.network_name());

    // N6 check 1: no proxy env, no direct route out.
    let (direct_ok, _, _) = run(
        "docker",
        &[
            "run",
            "--rm",
            "--network",
            handle.network_name(),
            config.sandbox_image(),
            "curl",
            "-sS",
            "--max-time",
            "10",
            "-o",
            "/dev/null",
            "https://github.com",
        ],
    );
    assert!(
        !direct_ok,
        "internal-network container must not reach the internet directly"
    );

    // N6 check 2: allowlisted domain through the stage proxy → HTTP 200.
    let mut status = String::new();
    for _ in 0..5 {
        let (ok, stdout) = docker_exec_curl(
            handle.container_name(),
            &[
                "--retry",
                "2",
                "--retry-connrefused",
                "-o",
                "/dev/null",
                "-w",
                "%{http_code}",
            ],
            "https://github.com",
        );
        status = stdout;
        if ok && status == "200" {
            break;
        }
        std::thread::sleep(Duration::from_secs(2));
    }
    assert_eq!(
        status, "200",
        "allowlisted domain must return 200 through the proxy"
    );

    // N6 check 3: non-allowlisted domain is denied and the denial appears
    // in the stage proxy's structured log with exact attribution.
    let (blocked_ok, _) = docker_exec_curl(
        handle.container_name(),
        &["-o", "/dev/null"],
        "https://example.com",
    );
    assert!(
        !blocked_ok,
        "non-allowlisted domain must be denied by the proxy"
    );
    std::thread::sleep(Duration::from_secs(1));
    let log = fs::read_to_string(handle.proxy_state_dir().join("log/mambo-access.log"))
        .expect("stage proxy structured log is host-readable");
    let denial = log
        .lines()
        .find(|line| line.contains("verdict=TCP_DENIED") && line.contains("dst=example.com"))
        .unwrap_or_else(|| panic!("no structured denial line found in: {log}"));
    assert!(denial.contains(&format!("request_id={request_id}")));
    assert!(denial.contains(&format!("stage_id={stage_id}")));
    assert!(denial.contains("stage_name=code"));

    // N6 check 4: destroy removes container, proxy, network, proxy state,
    // and workspace — and is repeatable through the same handle.
    destroy(&handle).expect("destroy succeeds");
    for name in [handle.container_name(), handle.proxy_container_name()] {
        let (still_there, _, _) = run("docker", &["container", "inspect", name]);
        assert!(!still_there, "{name} must be gone after destroy");
    }
    let (net_there, _, _) = run("docker", &["network", "inspect", handle.network_name()]);
    assert!(!net_there, "stage network must be gone after destroy");
    assert!(!handle.proxy_state_dir().exists());
    assert!(!workspace_path.exists());
    destroy(&handle).expect("destroy is idempotent");

    // Timeout path, live: a second stage hits its wall-time bound; wait
    // cleans up completely and destroy afterwards still succeeds.
    let workspace2 = provision_workspace(&workspace_root, &source, &pinned_ref, &request_id, "s2")
        .expect("second workspace");
    let handle2 = launch(
        &config,
        workspace2,
        &request_id,
        "s2",
        "code",
        Duration::from_secs(2),
        &BTreeMap::new(),
        None,
    )
    .expect("second launch");
    match wait(&handle2) {
        Err(SandboxError::Timeout { container_name }) => {
            assert_eq!(container_name, handle2.container_name());
        }
        other => panic!("expected Timeout, got {other:?}"),
    }
    let (still_there, _, _) = run(
        "docker",
        &["container", "inspect", handle2.container_name()],
    );
    assert!(!still_there, "timed-out container must be cleaned up");
    assert!(!handle2.workspace_path().exists());
    destroy(&handle2).expect("destroy after timeout succeeds");

    let _ = fs::remove_dir_all(&scratch);
}
