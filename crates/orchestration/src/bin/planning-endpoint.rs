#[tokio::main]
async fn main() {
    let runtime = orchestration::workflow::TrustedRuntimeConfig::from_env()
        .expect("trusted planning runtime configuration");
    // SALSA-2-12 N3: the composed service binds the container interface so
    // Restate reaches it by service name; the default stays loopback-safe.
    let address = std::env::var("SALSA_PLANNING_ENDPOINT_BIND")
        .unwrap_or_else(|_| "127.0.0.1:9081".to_owned())
        .parse()
        .expect("valid endpoint bind address");
    orchestration::serve(address, runtime).await;
}
