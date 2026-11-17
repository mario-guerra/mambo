//! Disposable SF-1-02 Restate SDK capability spike.

use restate_sdk::prelude::*;
use serde::{Deserialize, Serialize};
use std::fs::OpenOptions;
use std::io::Write;
use std::time::Duration;

#[derive(Debug, Deserialize, Serialize)]
struct WorkflowRequest {
    scenario: String,
    #[serde(default)]
    timer_seconds: u64,
    #[serde(default)]
    max_loops: u8,
}

#[derive(Debug, Deserialize, Serialize)]
struct WorkflowResponse {
    scenario: String,
    detail: String,
}

#[derive(Debug, Deserialize, Serialize)]
struct StageRequest {
    stage: String,
    input: String,
}

#[derive(Debug, Deserialize, Serialize)]
struct StageResponse {
    stage: String,
    output: String,
}

struct StageRunner;

#[service(name = "StageRunner")]
impl StageRunner {
    #[handler(name = "execute")]
    async fn execute(
        &self,
        _ctx: Context<'_>,
        Json(request): Json<StageRequest>,
    ) -> HandlerResult<Json<StageResponse>> {
        Ok(Json(StageResponse {
            stage: request.stage,
            output: format!("accepted:{}", request.input),
        }))
    }
}

struct SpikeWorkflow;

#[workflow(name = "SpikeWorkflow")]
impl SpikeWorkflow {
    #[handler(name = "run")]
    async fn run(
        &self,
        ctx: WorkflowContext<'_>,
        Json(request): Json<WorkflowRequest>,
    ) -> HandlerResult<Json<WorkflowResponse>> {
        let detail = match request.scenario.as_str() {
            "sequential" => {
                journal_effect(&ctx, "sequential:step-1").await?;
                journal_effect(&ctx, "sequential:step-2").await?;
                ctx.sleep(Duration::from_secs(15)).await?;
                journal_effect(&ctx, "sequential:step-3").await?;
                "three journaled steps completed".to_owned()
            }
            "timer" => {
                if request.timer_seconds < 60 {
                    return Err(TerminalError::new("timer_seconds must be at least 60").into());
                }
                ctx.sleep(Duration::from_secs(request.timer_seconds))
                    .await?;
                journal_effect(&ctx, "timer:completed").await?;
                format!(
                    "durable timer completed after {} seconds",
                    request.timer_seconds
                )
            }
            "loop" => {
                if request.max_loops == 0 || request.max_loops > 3 {
                    return Err(TerminalError::new("max_loops must be between 1 and 3").into());
                }
                for iteration in 1..=request.max_loops {
                    journal_effect(&ctx, &format!("loop:iteration-{iteration}")).await?;
                    if iteration < request.max_loops {
                        ctx.sleep(Duration::from_secs(8)).await?;
                    }
                }
                format!("{} bounded iterations completed", request.max_loops)
            }
            "idempotency" => {
                journal_effect(&ctx, "idempotency:executed").await?;
                ctx.sleep(Duration::from_secs(2)).await?;
                "single workflow execution completed".to_owned()
            }
            "service-call" => {
                let Json(response) = ctx
                    .service_client::<StageRunnerClient>()
                    .execute(Json(StageRequest {
                        stage: "plan".to_owned(),
                        input: "request-42".to_owned(),
                    }))
                    .call()
                    .await?;
                format!("{}:{}", response.stage, response.output)
            }
            scenario => {
                return Err(TerminalError::new(format!("unknown scenario: {scenario}")).into());
            }
        };

        Ok(Json(WorkflowResponse {
            scenario: request.scenario,
            detail,
        }))
    }
}

async fn journal_effect(ctx: &WorkflowContext<'_>, label: &str) -> HandlerResult<String> {
    let effect = label.to_owned();
    let effect_for_run = effect.clone();
    ctx.run(move || async move {
        let path = std::env::var("SPIKE_EFFECT_LOG")
            .unwrap_or_else(|_| ".tmp/sf-1-02/effects.log".to_owned());
        let mut file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)
            .map_err(|error| {
                TerminalError::new(format!("failed to open effect log {path}: {error}"))
            })?;
        writeln!(file, "{effect_for_run}").map_err(|error| {
            TerminalError::new(format!("failed to append effect log {path}: {error}"))
        })?;
        Ok(effect_for_run)
    })
    .name(effect)
    .await
    .map_err(Into::into)
}

#[tokio::main]
async fn main() {
    HttpServer::new(
        Endpoint::builder()
            .bind(SpikeWorkflow)
            .bind(StageRunner)
            .build(),
    )
    .listen_and_serve("127.0.0.1:9080".parse().expect("valid endpoint address"))
    .await;
}
