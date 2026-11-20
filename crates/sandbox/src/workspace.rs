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
        assert_eq!(calls.len(), 2);
        assert!(calls[0].starts_with("git clone --quiet --no-hardlinks /src/repo"));
        assert!(calls[1].contains("checkout --quiet --detach deadbeef"));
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
