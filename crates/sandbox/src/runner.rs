use std::ffi::OsString;
use std::process::Command;

/// Captured result of one subprocess invocation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ExecOutput {
    pub success: bool,
    pub stdout: String,
    pub stderr: String,
}

impl ExecOutput {
    #[cfg(test)]
    pub(crate) fn ok(stdout: &str) -> Self {
        Self {
            success: true,
            stdout: stdout.to_owned(),
            stderr: String::new(),
        }
    }

    #[cfg(test)]
    pub(crate) fn err(stderr: &str) -> Self {
        Self {
            success: false,
            stdout: String::new(),
            stderr: stderr.to_owned(),
        }
    }
}

/// Injected command-execution seam: production uses [`SystemRunner`]
/// (argument vectors via `std::process::Command`, never a shell); unit
/// tests script responses without Docker.
pub(crate) trait CommandRunner {
    fn run(&self, program: &str, args: &[OsString]) -> std::io::Result<ExecOutput>;
}

/// Real subprocess execution. Inherits no extra environment handling —
/// callers pass everything explicitly as arguments.
pub(crate) struct SystemRunner;

impl CommandRunner for SystemRunner {
    fn run(&self, program: &str, args: &[OsString]) -> std::io::Result<ExecOutput> {
        let output = Command::new(program).args(args).output()?;
        Ok(ExecOutput {
            success: output.status.success(),
            stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
        })
    }
}

#[cfg(test)]
pub(crate) mod fake {
    use super::{CommandRunner, ExecOutput};
    use std::ffi::OsString;
    use std::sync::Mutex;

    type Responder = Box<dyn Fn(&str, &[String]) -> ExecOutput + Send>;

    /// Scripted runner: dispatches on the full joined command line and
    /// records every invocation for ordering/argument assertions.
    pub(crate) struct FakeRunner {
        responder: Responder,
        pub calls: Mutex<Vec<String>>,
    }

    impl FakeRunner {
        pub(crate) fn new(
            responder: impl Fn(&str, &[String]) -> ExecOutput + Send + 'static,
        ) -> Self {
            Self {
                responder: Box::new(responder),
                calls: Mutex::new(Vec::new()),
            }
        }

        pub(crate) fn calls(&self) -> Vec<String> {
            self.calls.lock().expect("calls lock").clone()
        }
    }

    impl CommandRunner for FakeRunner {
        fn run(&self, program: &str, args: &[OsString]) -> std::io::Result<ExecOutput> {
            let args: Vec<String> = args
                .iter()
                .map(|a| a.to_string_lossy().into_owned())
                .collect();
            let line = format!("{program} {}", args.join(" "));
            self.calls.lock().expect("calls lock").push(line.clone());
            Ok((self.responder)(&line, &args))
        }
    }
}
