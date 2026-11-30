//! Boot regression per E3-08 / SALSA-3-16 (intake precedent,
//! `crates/intake/tests/boot.rs`): the real compiled `dashboard` binary
//! must construct its Tokio runtime before its SQLx pool, or
//! `connect_lazy_with` panics with "this functionality requires a Tokio
//! context" before the socket is ever bound.
//!
//! The test is unconditional and fully offline: the pool is lazy and
//! `/health` never touches state, so a syntactically valid but
//! unreachable `FACTORY_WRITER_DATABASE_URL` (loopback port 1) proves
//! startup — and a live `/health` — without any database. The spawned
//! child is killed and reaped on every exit path by a drop guard.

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

/// Sends the compose healthcheck probe (`GET /health`) and returns the
/// HTTP status line. The route is DB-independent, so a 200 proves the
/// server booted, bound its socket, and is routing requests with the
/// database down.
fn probe_health(address: SocketAddr) -> Option<String> {
    let mut stream = TcpStream::connect_timeout(&address, POLL_INTERVAL).ok()?;
    stream.set_read_timeout(Some(Duration::from_secs(2))).ok()?;
    stream
        .write_all(
            b"GET /health HTTP/1.1\r\n\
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

    let child = Command::new(env!("CARGO_BIN_EXE_dashboard"))
        .env_clear()
        .env("FACTORY_WRITER_DATABASE_URL", UNREACHABLE_DATABASE_URL)
        .env("SALSA_DASHBOARD_BIND_ADDR", "127.0.0.1")
        .env("SALSA_DASHBOARD_PORT", port.to_string())
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn the compiled dashboard binary");
    let mut guard = ChildGuard(child);

    let deadline = Instant::now() + BOOT_DEADLINE;
    loop {
        if let Some(status) = guard.0.try_wait().expect("poll the server child") {
            panic!(
                "dashboard exited during startup (status: {status}); stderr:\n{}",
                sanitized_stderr(&mut guard.0)
            );
        }
        if let Some(status_line) = probe_health(address) {
            assert!(
                status_line.contains("200"),
                "health probe expects a DB-independent 200, got: {status_line}"
            );
            return;
        }
        assert!(
            Instant::now() < deadline,
            "dashboard did not answer the health probe within {BOOT_DEADLINE:?}"
        );
        std::thread::sleep(POLL_INTERVAL);
    }
}
