use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};

use crate::error::SandboxError;
use crate::names::{StageIdentity, validate_pinned_ref};
use crate::runner::{CommandRunner, SystemRunner};

/// A provisioned per-stage workspace: a clean checkout of the target repo
/// at the request's pinned ref, in a directory owned by exactly one
/// `{request_id, stage_id}`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkspaceHandle {
    path: PathBuf,
    request_id: String,
    stage_id: String,
}

impl WorkspaceHandle {
    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn request_id(&self) -> &str {
        &self.request_id
    }

    pub fn stage_id(&self) -> &str {
        &self.stage_id
    }
}

/// Materialize a clean checkout of `repository` at `pinned_ref` into
/// `<workspace_root>/<request_id>-<stage_id>/`. Rejects reuse of an
/// existing directory; a failed checkout removes its partial state and
/// fails loudly.
pub fn provision_workspace(
    workspace_root: &Path,
    repository: &Path,
    pinned_ref: &str,
    request_id: &str,
    stage_id: &str,
) -> Result<WorkspaceHandle, SandboxError> {
    provision_workspace_with(
        &SystemRunner,
        workspace_root,
        repository,
        pinned_ref,
        request_id,
        stage_id,
    )
}

pub(crate) fn provision_workspace_with(
    runner: &dyn CommandRunner,
    workspace_root: &Path,
    repository: &Path,
    pinned_ref: &str,
    request_id: &str,
    stage_id: &str,
) -> Result<WorkspaceHandle, SandboxError> {
    // stage_name is not part of workspace identity; validate the two ids.
    let identity = StageIdentity::new(request_id, stage_id, "code")?;
    validate_pinned_ref(pinned_ref)?;

    let path = workspace_root.join(identity.suffix());
    if path.exists() {
        return Err(SandboxError::WorkspaceAlreadyExists(path));
    }
    fs::create_dir_all(workspace_root).map_err(|error| {
        SandboxError::CheckoutFailed(format!(
            "cannot create workspace root {}: {error}",
            workspace_root.display()
        ))
    })?;

    // Fetch-on-miss (gap #59, execution path): the pinned commit may
    // postdate the source clone's last fetch. Probe the source repository
    // for the commit and fetch from its origin once before refusing, the
    // same self-healing contract as context-snapshot alignment.
    let probe_args: Vec<OsString> = vec![
        OsString::from("-C"),
        repository.as_os_str().to_owned(),
        OsString::from("cat-file"),
        OsString::from("-e"),
        OsString::from(format!("{pinned_ref}^{{commit}}")),
    ];
    if run_git_step(runner, &probe_args, &path, "pinned commit probe").is_err() {
        let fetch_args: Vec<OsString> = vec![
            OsString::from("-C"),
            repository.as_os_str().to_owned(),
            OsString::from("fetch"),
            OsString::from("--quiet"),
            OsString::from("origin"),
        ];
        run_git_step(
            runner,
            &fetch_args,
            &path,
            "git fetch (pinned commit missing from source clone)",
        )?;
        run_git_step(runner, &probe_args, &path, "pinned commit probe").map_err(|_| {
            SandboxError::CheckoutFailed(format!(
                "pinned commit {pinned_ref} is not present in source repository {} even after \
                 fetching origin; the pin source and this clone's origin disagree",
                repository.display()
            ))
        })?;
    }

    let clone_args: Vec<OsString> = vec![
        OsString::from("clone"),
        OsString::from("--quiet"),
        OsString::from("--no-hardlinks"),
        repository.as_os_str().to_owned(),
        path.as_os_str().to_owned(),
    ];
    run_git_step(runner, &clone_args, &path, "git clone")?;

    let checkout_args: Vec<OsString> = vec![
        OsString::from("-C"),
        path.as_os_str().to_owned(),
        OsString::from("checkout"),
        OsString::from("--quiet"),
        OsString::from("--detach"),
        OsString::from(pinned_ref),
    ];
    run_git_step(runner, &checkout_args, &path, "git checkout")?;

    Ok(WorkspaceHandle {
        path,
        request_id: request_id.to_owned(),
        stage_id: stage_id.to_owned(),
    })
}

fn run_git_step(
    runner: &dyn CommandRunner,
    args: &[OsString],
    partial: &Path,
    step: &str,
) -> Result<(), SandboxError> {
    let failure = match runner.run("git", args) {
        Ok(output) if output.success => return Ok(()),
        Ok(output) => format!("{step} failed: {}", output.stderr.trim()),
        Err(error) => format!("{step} could not start: {error}"),
    };
    // Remove partial state before surfacing the failure; if removal also
    // fails, surface both.
    match fs::remove_dir_all(partial) {
        Ok(()) => Err(SandboxError::CheckoutFailed(failure)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            Err(SandboxError::CheckoutFailed(failure))
        }
        Err(error) => Err(SandboxError::CheckoutFailed(format!(
            "{failure}; additionally, partial workspace {} could not be removed: {error}",
            partial.display()
        ))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runner::ExecOutput;
    use crate::runner::fake::FakeRunner;

    fn temp_root(tag: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!(
            "salsa-sandbox-ws-{tag}-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = fs::remove_dir_all(&root);
        root
    }

    #[test]
    fn rejects_invalid_identifiers_before_touching_disk() {
        let root = temp_root("ids");
        let result = provision_workspace(&root, Path::new("/nowhere"), "abc", "Bad Id", "s1");
        assert!(matches!(
            result,
            Err(SandboxError::InvalidIdentifier {
                field: "request_id",
                ..
            })
        ));
        assert!(!root.exists());
    }

    #[test]
    fn rejects_option_like_pinned_ref() {
        let root = temp_root("ref");
        let result = provision_workspace(&root, Path::new("/nowhere"), "--force", "r1", "s1");
        assert!(matches!(
            result,
            Err(SandboxError::InvalidIdentifier {
                field: "pinned_ref",
                ..
            })
        ));
    }

    #[test]
    fn rejects_existing_workspace_directory() {
        let root = temp_root("reuse");
        let existing = root.join("r1-s1");
        fs::create_dir_all(&existing).expect("precreate");
        let result = provision_workspace(&root, Path::new("/nowhere"), "abc", "r1", "s1");
        assert_eq!(result, Err(SandboxError::WorkspaceAlreadyExists(existing)));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn failed_clone_is_loud_and_leaves_no_partial_state() {
        let root = temp_root("fail");
        let runner = FakeRunner::new(|_, _| ExecOutput::err("fatal: repository not found"));
        let result =
            provision_workspace_with(&runner, &root, Path::new("/nowhere"), "abc", "r1", "s1");
        assert!(matches!(result, Err(SandboxError::CheckoutFailed(_))));
        assert!(!root.join("r1-s1").exists());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn git_commands_are_argument_vectors_with_validated_inputs() {
        let root = temp_root("args");
        let runner = FakeRunner::new(|_, _| ExecOutput::ok(""));
        let handle = provision_workspace_with(
            &runner,
            &root,
            Path::new("/src/repo"),
            "deadbeef",
            "r1",
            "s1",
        )
        .expect("provisioned");
        assert_eq!(handle.path(), root.join("r1-s1"));
        assert_eq!(handle.request_id(), "r1");
        assert_eq!(handle.stage_id(), "s1");
        let calls = runner.calls();
        assert_eq!(calls.len(), 3);
        assert!(calls[0].contains("cat-file -e deadbeef^{commit}"));
        assert!(calls[1].starts_with("git clone --quiet --no-hardlinks /src/repo"));
        assert!(calls[2].contains("checkout --quiet --detach deadbeef"));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn missing_pinned_commit_triggers_one_fetch_then_proceeds() {
        let root = temp_root("fetchmiss");
        let probes = std::sync::atomic::AtomicUsize::new(0);
        let runner = FakeRunner::new(move |_, args| {
            let line = args.join(" ");
            if line.contains("cat-file") {
                // First probe misses; the post-fetch probe succeeds.
                if probes.fetch_add(1, std::sync::atomic::Ordering::SeqCst) == 0 {
                    return ExecOutput::err("fatal: Not a valid object name");
                }
            }
            ExecOutput::ok("")
        });
        let handle = provision_workspace_with(
            &runner,
            &root,
            Path::new("/src/repo"),
            "deadbeef",
            "r1",
            "s1",
        )
        .expect("provisioned after fetch-on-miss");
        assert_eq!(handle.path(), root.join("r1-s1"));
        let calls = runner.calls();
        assert_eq!(calls.len(), 5);
        assert!(calls[0].contains("cat-file -e deadbeef^{commit}"));
        assert!(calls[1].contains("fetch --quiet origin"));
        assert!(calls[1].starts_with("git -C /src/repo"));
        assert!(calls[2].contains("cat-file -e deadbeef^{commit}"));
        assert!(calls[3].starts_with("git clone"));
        assert!(calls[4].contains("checkout --quiet --detach deadbeef"));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn pinned_commit_missing_even_after_fetch_is_an_operator_readable_refusal() {
        let root = temp_root("fetchfail");
        let runner = FakeRunner::new(|_, args| {
            let line = args.join(" ");
            if line.contains("cat-file") {
                ExecOutput::err("fatal: Not a valid object name")
            } else {
                ExecOutput::ok("")
            }
        });
        let result = provision_workspace_with(
            &runner,
            &root,
            Path::new("/src/repo"),
            "deadbeef",
            "r1",
            "s1",
        );
        match result {
            Err(SandboxError::CheckoutFailed(detail)) => {
                assert!(detail.contains("deadbeef"));
                assert!(detail.contains("/src/repo"));
                assert!(detail.contains("even after fetching origin"));
            }
            other => panic!("expected CheckoutFailed, got {other:?}"),
        }
        assert!(!root.join("r1-s1").exists());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn provisions_real_git_checkout_at_pinned_ref() {
        let root = temp_root("real");
        let source = temp_root("real-src");
        let runner = SystemRunner;
        let git = |args: &[&str]| {
            let args: Vec<OsString> = args.iter().map(OsString::from).collect();
            let output = runner.run("git", &args).expect("git runs");
            assert!(output.success, "git {args:?}: {}", output.stderr);
            output.stdout
        };
        fs::create_dir_all(&source).expect("source dir");
        let src = source.to_string_lossy().into_owned();
        git(&["init", "-q", &src]);
        git(&[
            "-C",
            &src,
            "-c",
            "user.email=t@localhost",
            "-c",
            "user.name=t",
            "commit",
            "-q",
            "--allow-empty",
            "-m",
            "pinned",
        ]);
        let pinned = git(&["-C", &src, "rev-parse", "HEAD"]).trim().to_owned();

        let handle = provision_workspace(&root, &source, &pinned, "r1", "s1").expect("provision");
        assert!(handle.path().join(".git").exists());
        let head_args: Vec<OsString> =
            ["-C", &handle.path().to_string_lossy(), "rev-parse", "HEAD"]
                .iter()
                .map(OsString::from)
                .collect();
        let head = runner.run("git", &head_args).expect("rev-parse");
        assert_eq!(head.stdout.trim(), pinned);

        // Reuse of the same {request_id, stage_id} is rejected.
        assert!(matches!(
            provision_workspace(&root, &source, &pinned, "r1", "s1"),
            Err(SandboxError::WorkspaceAlreadyExists(_))
        ));
        let _ = fs::remove_dir_all(&root);
        let _ = fs::remove_dir_all(&source);
    }
}
