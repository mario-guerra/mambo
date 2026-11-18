#[tokio::main]
async fn main() {
    let runtime = orchestration::workflow::TrustedRuntimeConfig::from_env()
        .expect("trusted planning runtime configuration");
    orchestration::serve(
        "127.0.0.1:9081".parse().expect("valid endpoint address"),
        runtime,
    )
    .await;
}
