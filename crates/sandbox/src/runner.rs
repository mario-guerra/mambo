use std::ffi::OsString;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// How often deadline supervision polls a running child for completion.
const SUPERVISION_POLL: Duration = Duration::from_millis(20);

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

    /// Deadline-supervised execution (SALSA-2-10): run the command as a
    /// supervised child, observing completion against an absolute deadline.
    /// Reaching the deadline terminates and reaps the child and yields an
    /// `ErrorKind::TimedOut` error. The default implementation preserves the
    /// legacy synchronous behavior for runners that do not supervise.
    fn run_until(
        &self,
        program: &str,
        args: &[OsString],
        _deadline: Instant,
    ) -> std::io::Result<ExecOutput> {
        self.run(program, args)
    }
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

    fn run_until(
        &self,
        program: &str,
        args: &[OsString],
        deadline: Instant,
    ) -> std::io::Result<ExecOutput> {
        let mut child = Command::new(program)
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()?;
        let stdout = drain(child.stdout.take().expect("piped child stdout"));
        let stderr = drain(child.stderr.take().expect("piped child stderr"));
        loop {
            if let Some(status) = child.try_wait()? {
                return Ok(ExecOutput {
                    success: status.success(),
                    stdout: join_drained(stdout),
                    stderr: join_drained(stderr),
                });
            }
            if Instant::now() >= deadline {
                // Bounded termination and reaping: kill, then wait so no
                // zombie outlives the supervised call. The drain threads are
                // deliberately not joined: kill() reaches only the direct
                // child, and a forked grandchild (e.g. dash fork-execs its
                // -c command on some platforms) can hold the pipe write ends
                // open past the deadline. The threads read discarded output
                // and exit on their own once the pipes finally close.
                let _ = child.kill();
                let _ = child.wait();
                drop(stdout);
                drop(stderr);
                return Err(std::io::Error::new(
                    std::io::ErrorKind::TimedOut,
                    format!("{program} exceeded the stage deadline and was terminated"),
                ));
            }
            std::thread::sleep(SUPERVISION_POLL);
        }
    }
}

/// Read a child pipe to completion on a helper thread so a chatty child can
/// never block on a full pipe while the supervisor polls `try_wait`.
fn drain<R: std::io::Read + Send + 'static>(mut pipe: R) -> std::thread::JoinHandle<Vec<u8>> {
    std::thread::spawn(move || {
        let mut buffer = Vec::new();
        let _ = std::io::Read::read_to_end(&mut pipe, &mut buffer);
        buffer
    })
}

fn join_drained(handle: std::thread::JoinHandle<Vec<u8>>) -> String {
    String::from_utf8_lossy(&handle.join().unwrap_or_default()).into_owned()
}

#[cfg(test)]
mod tests {
    use super::{CommandRunner, SystemRunner};
    use std::ffi::OsString;
    use std::time::{Duration, Instant};

    #[test]
    fn run_until_returns_output_when_the_child_finishes_in_time() {
        let output = SystemRunner
            .run_until(
                "sh",
                &[OsString::from("-c"), OsString::from("echo supervised")],
                Instant::now() + Duration::from_secs(30),
            )
            .expect("fast child succeeds");
        assert!(output.success);
        assert_eq!(output.stdout.trim(), "supervised");
    }

    #[test]
    fn run_until_terminates_and_reaps_a_child_at_the_deadline() {
        let started = Instant::now();
        let error = SystemRunner
            .run_until(
                "sh",
                &[OsString::from("-c"), OsString::from("sleep 30")],
                started + Duration::from_millis(150),
            )
            .expect_err("hung child must time out");
        assert_eq!(error.kind(), std::io::ErrorKind::TimedOut);
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "termination was not bounded: {:?}",
            started.elapsed()
        );
    }
}

#[cfg(test)]
pub(crate) mod fake {
    use super::{CommandRunner, ExecOutput};
    use std::ffi::OsString;
    use std::sync::Mutex;

    type Responder = Box<dyn Fn(&str, &[String]) -> ExecOutput + Send>;

    /// Scripted runner: dispatches on the full joined command line and
    /// records every invocation for ordering/argument assertions. Commands
    /// whose joined line contains a configured hang marker simulate a child
    /// that never finishes: under deadline supervision they are "terminated
    /// at the deadline" (an `ErrorKind::TimedOut` error).
    pub(crate) struct FakeRunner {
        responder: Responder,
        hang_markers: Vec<String>,
        pub calls: Mutex<Vec<String>>,
    }

    impl FakeRunner {
        pub(crate) fn new(
            responder: impl Fn(&str, &[String]) -> ExecOutput + Send + 'static,
        ) -> Self {
            Self {
                responder: Box::new(responder),
                hang_markers: Vec::new(),
                calls: Mutex::new(Vec::new()),
            }
        }

        pub(crate) fn with_hang_marker(mut self, marker: impl Into<String>) -> Self {
            self.hang_markers.push(marker.into());
            self
        }

        pub(crate) fn calls(&self) -> Vec<String> {
            self.calls.lock().expect("calls lock").clone()
        }

        fn record(&self, program: &str, args: &[OsString]) -> (String, Vec<String>) {
            let args: Vec<String> = args
                .iter()
                .map(|a| a.to_string_lossy().into_owned())
                .collect();
            let line = format!("{program} {}", args.join(" "));
            self.calls.lock().expect("calls lock").push(line.clone());
            (line, args)
        }
    }

    impl CommandRunner for FakeRunner {
        fn run(&self, program: &str, args: &[OsString]) -> std::io::Result<ExecOutput> {
            let (line, args) = self.record(program, args);
            Ok((self.responder)(&line, &args))
        }

        fn run_until(
            &self,
            program: &str,
            args: &[OsString],
            _deadline: std::time::Instant,
        ) -> std::io::Result<ExecOutput> {
            let (line, args) = self.record(program, args);
            if self.hang_markers.iter().any(|marker| line.contains(marker)) {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::TimedOut,
                    format!("scripted hang: {line}"),
                ));
            }
            Ok((self.responder)(&line, &args))
        }
    }
}
