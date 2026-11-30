//! Boot regression for E3-08 (SALSA-3-16): the real compiled
//! `intake-server` binary must construct its Tokio runtime before its
//! SQLx-backed store, or `connect_lazy` panics with "this functionality
//! requires a Tokio context" before the socket is ever bound.
//!
//! The test is unconditional and fully offline: `connect_lazy` never
//! dials at construction, so a syntactically valid but unreachable
//! `FACTORY_WRITER_DATABASE_URL` (loopback port 1, no credentials)
//! proves startup without any database. Per E3-06 the live `factory`
//! database is never touched. The spawned child is killed and reaped on
//! every exit path (success, assertion failure, timeout) by a drop
//! guard, leaving no residue.

use std::io::{Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

/// Placeholder database endpoint: parses as a PostgreSQL URL but points
/// at loopback port 1, which nothing listens on. Never logged verbatim.
const UNREACHABLE_DATABASE_URL: &str = "postgres://factory_boot_probe@127.0.0.1:1/void";

/// Bounded readiness window and poll cadence for the health probe.
const BOOT_DEADLINE: Duration = Duration::from_secs(30);
const POLL_INTERVAL: Duration = Duration::from_millis(50);

/// Kills and reaps the server child on every exit path.
struct ChildGuard(Child);

impl Drop for ChildGuard {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// Reserves a collision-resistant loopback port by binding port 0 and
/// releasing it immediately before the server reuses it.
fn free_loopback_port() -> u16 {
    TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
        .expect("bind an ephemeral loopback port")
        .local_addr()
        .expect("read the reserved port")
        .port()
}

/// Reads the child's captured stderr after exit, with the placeholder
/// database URL redacted so no connection string appears in diagnostics.
fn sanitized_stderr(child: &mut Child) -> String {
    let mut stderr = String::new();
    if let Some(mut pipe) = child.stderr.take() {
        let _ = pipe.read_to_string(&mut stderr);
    }
    stderr.replace(UNREACHABLE_DATABASE_URL, "<redacted database url>")
}

/// Sends the deployed health probe (`GET /requests/health-probe`, the
/// compose healthcheck contract) and returns the HTTP status line. The
/// route sits behind bearer auth, so an unauthenticated 401 proves the
/// server booted, bound its socket, and is routing requests.
fn probe_health(address: SocketAddr) -> Option<String> {
    let mut stream = TcpStream::connect_timeout(&address, POLL_INTERVAL).ok()?;
    stream.set_read_timeout(Some(Duration::from_secs(2))).ok()?;
    stream
        .write_all(
            b"GET /requests/health-probe HTTP/1.1\r\n\
              Host: 127.0.0.1\r\n\
              Connection: close\r\n\r\n",
        )
        .ok()?;
    let mut response = String::new();
    stream.read_to_string(&mut response).ok()?;
    response.lines().next().map(str::to_owned)
}

#[test]
fn compiled_binary_boots_with_lazy_unreachable_store() {
    let port = free_loopback_port();
    let address = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
    let repository_root = concat!(env!("CARGO_MANIFEST_DIR"), "/../..");

    let child = Command::new(env!("CARGO_BIN_EXE_intake-server"))
        .env_clear()
        .env("SALSA_OPERATOR_TOKEN", "boot-regression-token")
        .env("SALSA_REPOSITORY_SLUG", "salsa/boot-regression")
        .env("SALSA_REPOSITORY_PATH", repository_root)
        .env("SALSA_RESTATE_INGRESS_URL", "http://127.0.0.1:1")
        .env("FACTORY_WRITER_DATABASE_URL", UNREACHABLE_DATABASE_URL)
        .env("SALSA_INTAKE_BIND_ADDR", "127.0.0.1")
        .env("SALSA_INTAKE_PORT", port.to_string())
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn the compiled intake-server binary");
    let mut guard = ChildGuard(child);

    let deadline = Instant::now() + BOOT_DEADLINE;
    loop {
        if let Some(status) = guard.0.try_wait().expect("poll the server child") {
            panic!(
                "intake-server exited during startup (status: {status}); stderr:\n{}",
                sanitized_stderr(&mut guard.0)
            );
        }
        if let Some(status_line) = probe_health(address) {
            assert!(
                status_line.contains("401"),
                "health probe expects unauthenticated 401, got: {status_line}"
            );
            return;
        }
        assert!(
            Instant::now() < deadline,
            "intake-server did not answer the health probe within {BOOT_DEADLINE:?}"
        );
        std::thread::sleep(POLL_INTERVAL);
    }
}
