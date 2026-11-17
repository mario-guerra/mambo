use std::{future::Future, pin::Pin, sync::Arc, time::SystemTime};

use contracts::{Accounting, ModelInvocation};
use tokio::sync::Mutex;
use tokio_postgres::Client;

use crate::GatewayError;

pub type StoreFuture<'a> = Pin<Box<dyn Future<Output = Result<(), GatewayError>> + Send + 'a>>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InputArtifactAttribution {
    pub artifact_id: String,
    pub input_tokens: u64,
}

/// Complete durable gateway accounting record.
#[derive(Debug, Clone, PartialEq)]
pub struct AttributionRow {
    pub request_id: String,
    pub stage_id: String,
    pub invocation: ModelInvocation,
    pub routing_table_version: String,
    pub recorded_at: SystemTime,
    pub input_artifacts: Vec<InputArtifactAttribution>,
}

pub trait AttributionStore: Send + Sync {
    fn write<'a>(&'a self, row: &'a AttributionRow) -> StoreFuture<'a>;
}

#[derive(Debug)]
pub struct PostgresAttributionStore {
    client: Mutex<Client>,
}

impl PostgresAttributionStore {
    pub fn new(client: Client) -> Self {
        Self {
            client: Mutex::new(client),
        }
    }
}

impl AttributionStore for PostgresAttributionStore {
    fn write<'a>(&'a self, row: &'a AttributionRow) -> StoreFuture<'a> {
        Box::pin(async move {
            if row.invocation.accounting != Accounting::GatewayMetered {
                return Err(GatewayError::Attribution(
                    "gateway store accepts only gateway-metered rows".to_owned(),
                ));
            }
            let input_tokens = to_i64(row.invocation.input_tokens, "input_tokens")?;
            let cached_input_tokens = row
                .invocation
                .cached_input_tokens
                .map(|value| to_i64(value, "cached_input_tokens"))
                .transpose()?;
            let output_tokens = to_i64(row.invocation.output_tokens, "output_tokens")?;
            let cost_usd = row.invocation.cost_usd.ok_or_else(|| {
                GatewayError::Attribution("metered invocation requires cost_usd".to_owned())
            })?;

            let mut client = self.client.lock().await;
            let transaction = client
                .transaction()
                .await
                .map_err(|error| GatewayError::Attribution(error.to_string()))?;
            let result = transaction
                .query_one(
                    "INSERT INTO model_gateway_attribution \
                     (request_id, stage_id, provider, model, input_tokens, \
                      cached_input_tokens, output_tokens, cost_usd, accounting_class, \
                      routing_table_version, recorded_at) \
                     VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11) \
                     RETURNING invocation_id",
                    &[
                        &row.request_id,
                        &row.stage_id,
                        &row.invocation.provider,
                        &row.invocation.model,
                        &input_tokens,
                        &cached_input_tokens,
                        &output_tokens,
                        &cost_usd,
                        &"gateway-metered",
                        &row.routing_table_version,
                        &row.recorded_at,
                    ],
                )
                .await
                .map_err(|error| GatewayError::Attribution(error.to_string()))?;
            let invocation_id: i64 = result.get(0);
            for artifact in &row.input_artifacts {
                let artifact_tokens = to_i64(artifact.input_tokens, "artifact input_tokens")?;
                transaction
                    .execute(
                        "INSERT INTO model_gateway_input_artifact_attribution \
                         (invocation_id, artifact_id, input_tokens) VALUES ($1, $2, $3)",
                        &[&invocation_id, &artifact.artifact_id, &artifact_tokens],
                    )
                    .await
                    .map_err(|error| GatewayError::Attribution(error.to_string()))?;
            }
            transaction
                .commit()
                .await
                .map_err(|error| GatewayError::Attribution(error.to_string()))
        })
    }
}

fn to_i64(value: u64, field: &str) -> Result<i64, GatewayError> {
    i64::try_from(value)
        .map_err(|_| GatewayError::Attribution(format!("{field} exceeds Postgres BIGINT")))
}

#[derive(Clone)]
pub(crate) struct SharedStore(pub(crate) Arc<dyn AttributionStore>);
