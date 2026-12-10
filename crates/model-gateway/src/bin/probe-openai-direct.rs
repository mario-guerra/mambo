//! Operator live probe for the OpenAI-direct provider seam (MAMBO-8-03
//! §2.4; pattern: v1's `probe:openai`). Performs ONE minimal real call per
//! active path against `MAMBO_MODEL_GATEWAY_BASE_URL` (default
//! `https://api.openai.com`), authenticated with
//! `MAMBO_MODEL_GATEWAY_API_KEY` from the environment:
//!
//! 1. **Gateway relay, planning-class route** (`pm`): `POST
//!    {base}/v1/chat/completions` with the exact relay body shape the
//!    gateway sends for planning stages (streaming, usage in the final
//!    chunk).
//! 2. **Codex harness mint, builder route** (`code`): `POST
//!    {base}/v1/responses` with the minimal conforming frozen
//!    responses-profile body (SALSA-2-20), usage from the terminal
//!    `response.completed` event.
//!
//! Models and price cards come from `config/routing.v2.toml`, so the probe
//! exercises the ratified routes and prints the same attributed cost the
//! ledger would compute (uncached input + cached input + output, at the
//! route's per-token card). Success prints model, usage, and attributed
//! cost and exits 0; any failure prints the provider error classification
//! (HTTP class plus the provider's `type`/`code`/`param` — never the
//! credential, never whole bodies) and exits 1.
//!
//! This binary is the post-swap acceptance step for MAMBO-8-03 AC5. It is
//! NOT wired into any offline test command: `cargo test` never builds or
//! runs it, and no offline test invokes the network.

use std::{
    env,
    path::{Path, PathBuf},
    process::ExitCode,
    time::Duration,
};

use model_gateway::{PriceCard, RoutingTable};

const BASE_URL_ENV: &str = "MAMBO_MODEL_GATEWAY_BASE_URL";
const API_KEY_ENV: &str = "MAMBO_MODEL_GATEWAY_API_KEY";
const DEFAULT_BASE_URL: &str = "https://api.openai.com";

/// Planning-class route probed over the relay's chat-completions shape.
const PLANNING_ROUTE: &str = "pm";
/// Builder route probed over the codex responses pass-through shape.
const BUILDER_ROUTE: &str = "code";

/// Generous single-call timeout: a reasoning model answering one word.
const PROBE_TIMEOUT: Duration = Duration::from_secs(120);

/// The one-word task keeps both calls minimal and the cost eyeball-able
/// against the pricing snapshot (MAMBO-8-03 live seam 3).
const PROBE_PROMPT: &str = "Reply with the single word ok.";

fn workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("workspace root")
        .to_path_buf()
}

#[tokio::main]
async fn main() -> ExitCode {
    let Ok(api_key) = env::var(API_KEY_ENV) else {
        eprintln!(
            "probe:openai-direct FAILED — {API_KEY_ENV} is not set (the operator pastes \
             the demo key into the environment; it is never written to a tracked file)"
        );
        return ExitCode::FAILURE;
    };
    let base_url = env::var(BASE_URL_ENV).unwrap_or_else(|_| DEFAULT_BASE_URL.to_owned());
    let base = base_url.trim_end_matches('/').to_owned();

    let table = match RoutingTable::load(workspace_root().join("config/routing.v2.toml")) {
        Ok(table) => table,
        Err(error) => {
            eprintln!("probe:openai-direct FAILED — cannot load routing table: {error}");
            return ExitCode::FAILURE;
        }
    };

    let client = match reqwest::Client::builder().timeout(PROBE_TIMEOUT).build() {
        Ok(client) => client,
        Err(error) => {
            eprintln!("probe:openai-direct FAILED — cannot build HTTP client: {error}");
            return ExitCode::FAILURE;
        }
    };

    println!("probe:openai-direct — base URL {base}");
    let mut failed = false;
    if let Err(reason) = probe_gateway_relay(&client, &base, &api_key, &table).await {
        eprintln!("probe:gateway-relay FAILED — {reason}");
        failed = true;
    }
    // The codex-mint leg exercises the OpenAI responses surface; it only
    // applies while the builder route is OpenAI-pinned. With the builder
    // on the Anthropic Messages relay, the leg is skipped — not failed —
    // so the probe stays honest under either active provider.
    match table.route(BUILDER_ROUTE) {
        Ok(route) if route.provider != "openai-compatible" => {
            println!(
                "probe:codex-mint SKIPPED — builder route `{BUILDER_ROUTE}` is pinned to \
                 provider `{}`, not an OpenAI responses path",
                route.provider
            );
        }
        _ => {
            if let Err(reason) = probe_codex_mint(&client, &base, &api_key, &table).await {
                eprintln!("probe:codex-mint FAILED — {reason}");
                failed = true;
            }
        }
    }
    if failed {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    }
}

/// One real call over the gateway relay's planning shape: `POST
/// {base}/v1/chat/completions`, the exact body the gateway builds for
/// planning-class routes (streaming with usage in the final chunk).
async fn probe_gateway_relay(
    client: &reqwest::Client,
    base: &str,
    api_key: &str,
    table: &RoutingTable,
) -> Result<(), String> {
    let route = table
        .route(PLANNING_ROUTE)
        .map_err(|error| error.to_string())?;
    let body = format!(
        "{{\"model\":{model},\"messages\":[{{\"role\":\"user\",\"content\":{prompt}}}],\
         \"max_completion_tokens\":64,\"reasoning_effort\":{effort},\"stream\":true,\
         \"stream_options\":{{\"include_usage\":true}}}}",
        model = json_string(&route.model),
        prompt = json_string(PROBE_PROMPT),
        effort = json_string(&route.reasoning_effort),
    );
    let sse = post_sse(
        client,
        &format!("{base}/v1/chat/completions"),
        api_key,
        &body,
    )
    .await?;
    let usage_payload = sse
        .lines()
        .filter_map(|line| line.strip_prefix("data:").map(str::trim))
        .rfind(|payload| payload.contains("\"prompt_tokens\""))
        .ok_or("stream carried no usage chunk (stream_options.include_usage)")?;
    let input = extract_u64(usage_payload, "prompt_tokens")
        .ok_or("usage chunk carried no prompt_tokens")?;
    let output = extract_u64(usage_payload, "completion_tokens")
        .ok_or("usage chunk carried no completion_tokens")?;
    let cached = extract_u64(usage_payload, "cached_tokens").unwrap_or(0);
    report(
        "probe:gateway-relay",
        PLANNING_ROUTE,
        &route.model,
        input,
        cached,
        output,
        route.price,
    );
    Ok(())
}

/// One real call over the codex harness's builder shape: `POST
/// {base}/v1/responses` with the minimal conforming frozen
/// responses-profile body, usage from the terminal `response.completed`
/// event — the same relay surface the facade forwards verbatim.
async fn probe_codex_mint(
    client: &reqwest::Client,
    base: &str,
    api_key: &str,
    table: &RoutingTable,
) -> Result<(), String> {
    let route = table
        .route(BUILDER_ROUTE)
        .map_err(|error| error.to_string())?;
    let body = format!(
        "{{\"model\":{model},\"stream\":true,\"store\":false,\"input\":[{{\"type\":\"message\",\
         \"role\":\"user\",\"content\":[{{\"type\":\"input_text\",\"text\":{prompt}}}]}}]}}",
        model = json_string(&route.model),
        prompt = json_string(PROBE_PROMPT),
    );
    let sse = post_sse(client, &format!("{base}/v1/responses"), api_key, &body).await?;
    let completed = sse
        .lines()
        .filter_map(|line| line.strip_prefix("data:").map(str::trim))
        .find(|payload| payload.contains("\"response.completed\""))
        .ok_or("stream carried no response.completed event")?;
    let input = extract_u64(completed, "input_tokens")
        .ok_or("response.completed usage carried no input_tokens")?;
    let output = extract_u64(completed, "output_tokens")
        .ok_or("response.completed usage carried no output_tokens")?;
    let cached = extract_u64(completed, "cached_tokens").unwrap_or(0);
    report(
        "probe:codex-mint",
        BUILDER_ROUTE,
        &route.model,
        input,
        cached,
        output,
        route.price,
    );
    Ok(())
}

/// POST a streaming request; return the SSE body on HTTP success, the
/// provider error classification otherwise (transport / timeout / client /
/// server, plus the provider's `type`/`code`/`param` fields — never the
/// credential, never whole bodies).
async fn post_sse(
    client: &reqwest::Client,
    url: &str,
    api_key: &str,
    body: &str,
) -> Result<String, String> {
    let response = client
        .post(url)
        .bearer_auth(api_key)
        .header("content-type", "application/json")
        .header("accept", "text/event-stream")
        .body(body.to_owned())
        .send()
        .await
        .map_err(|error| {
            if error.is_timeout() {
                "provider timeout".to_owned()
            } else {
                format!("provider transport error reaching {url}: {error}")
            }
        })?;
    let status = response.status();
    let text = response
        .text()
        .await
        .map_err(|error| format!("provider transport error reading the response: {error}"))?;
    if status.is_success() {
        return Ok(text);
    }
    let class = if status.is_client_error() {
        "client error"
    } else if status.is_server_error() {
        "server error"
    } else {
        "unexpected status"
    };
    Err(format!(
        "provider {class} — status={status} type={} code={} param={}",
        extract_string(&text, "type").unwrap_or("-"),
        extract_string(&text, "code").unwrap_or("-"),
        extract_string(&text, "param").unwrap_or("-"),
    ))
}

#[allow(clippy::cast_precision_loss)] // token counts are far below 2^52
fn report(
    label: &str,
    route_class: &str,
    model: &str,
    input: u64,
    cached: u64,
    output: u64,
    price: PriceCard,
) {
    let uncached = input.saturating_sub(cached);
    let cost = uncached as f64 * price.input_usd_per_token
        + cached as f64 * price.cached_input_usd_per_token
        + output as f64 * price.output_usd_per_token;
    println!("{label} OK");
    println!("  route:           {route_class}");
    println!("  model:           {model}");
    println!("  usage:           input={input} cached_input={cached} output={output}");
    println!("  attributed cost: ${cost:.8} (route price card, routing.v2)");
}

/// Minimal JSON string encoding for the two operator-controlled values the
/// probe sends (model names and the fixed prompt).
fn json_string(value: &str) -> String {
    let mut encoded = String::with_capacity(value.len() + 2);
    encoded.push('"');
    for character in value.chars() {
        match character {
            '"' => encoded.push_str("\\\""),
            '\\' => encoded.push_str("\\\\"),
            '\n' => encoded.push_str("\\n"),
            '\r' => encoded.push_str("\\r"),
            '\t' => encoded.push_str("\\t"),
            control if (control as u32) < 0x20 => {
                encoded.push_str(&format!("\\u{:04x}", control as u32));
            }
            other => encoded.push(other),
        }
    }
    encoded.push('"');
    encoded
}

/// First unsigned integer following `"key":` in `payload`. The probed keys
/// (`prompt_tokens`, `completion_tokens`, `input_tokens`, `output_tokens`,
/// `cached_tokens`) are unambiguous as exact `"key":` literals in both
/// provider stream shapes.
fn extract_u64(payload: &str, key: &str) -> Option<u64> {
    let marker = format!("\"{key}\":");
    let start = payload.find(&marker)? + marker.len();
    let digits: String = payload[start..]
        .chars()
        .skip_while(char::is_ascii_whitespace)
        .take_while(char::is_ascii_digit)
        .collect();
    digits.parse().ok()
}

/// First string value following `"key":"` in `payload`, for the provider
/// error classification fields (`type`, `code`, `param`).
fn extract_string<'a>(payload: &'a str, key: &str) -> Option<&'a str> {
    let marker = format!("\"{key}\":\"");
    let start = payload.find(&marker)? + marker.len();
    let end = payload[start..].find('"')?;
    Some(&payload[start..start + end])
}
