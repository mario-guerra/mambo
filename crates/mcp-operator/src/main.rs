//! MAMBO-5-08 — `mcp-operator`: the read-only operator MCP server over
//! stdio. Protocol frames own stdout; diagnostics go to stderr only.

use mcp_operator::Operator;

fn main() -> std::process::ExitCode {
    let runtime = match tokio::runtime::Runtime::new() {
        Ok(runtime) => runtime,
        Err(error) => {
            eprintln!("mcp-operator: failed to start the async runtime: {error}");
            return std::process::ExitCode::FAILURE;
        }
    };
    match runtime.block_on(serve()) {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("mcp-operator: {message}");
            std::process::ExitCode::FAILURE
        }
    }
}

/// Connects the read-only pool from `FACTORY_READER_DATABASE_URL` and
/// serves the tool surface over stdio until the client disconnects.
/// Error text never carries the connection URL.
async fn serve() -> Result<(), String> {
    let operator = Operator::from_env()?;
    let service = rmcp::serve_server(operator, rmcp::transport::io::stdio())
        .await
        .map_err(|error| format!("stdio session failed to initialize: {error}"))?;
    service
        .waiting()
        .await
        .map_err(|error| format!("stdio session ended abnormally: {error}"))?;
    Ok(())
}
