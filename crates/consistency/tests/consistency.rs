//! ADR-0007 verification bill: contract↔evidence and evidence↔span↔attribution.

use std::{fs, path::PathBuf, time::SystemTime};

use artifact_store::ArtifactStore;
use consistency::{AttributionRecord, SpanRecord, check_consistency};
use contracts::{
    Accounting, EvidenceEnvelope, ModelInvocation, RequestEnvelope, StageContract, VerdictKind,
};
use evidence::{EvidenceStore, telemetry::Telemetry};
use model_gateway::{AttributionRow, AttributionStore, PostgresAttributionStore};
use opentelemetry::Value;
use opentelemetry_sdk::trace::{InMemorySpanExporter, SdkTracerProvider};
use orchestration::workflow::{PlanningRequest, TrustedRuntimeConfig, run_local};
use serde_json::json;
use sqlx::{Connection, PgConnection, PgPool};
use stage_runner::{GatewayReply, InvocationFailure, testing::ScriptedGateway};
use tempfile::TempDir;

struct Fixture {
    checkouts: TempDir,
}

impl Fixture {
    fn new() -> Self {
        let checkouts = tempfile::tempdir().expect("checkout root");
        fs::create_dir_all(checkouts.path().join("fixture/src")).expect("source directory");
        fs::write(
            checkouts.path().join("fixture/src/lib.rs"),
            "pub fn fixture() {}\n",
        )
        .expect("source");
        Self { checkouts }
    }

    fn request(&self) -> PlanningRequest {
        let request: RequestEnvelope = serde_json::from_value(json!({
            "schema_version":"request-envelope.v0", "id":"01900000-0000-7000-8000-000000001018",
            "created_at":"2026-11-17T12:00:00Z", "type":"plan", "requester":{"principal":"operator","kind":"human"},
            "purpose":"Consistency fixture", "targets":[{"repo":"fixture/repo","ref":"HEAD","paths":["src/lib.rs"]}],
            "outcome":"Planning package", "risk":{"tier":"T0","reversibility":"reversible"},
            "authority":{"max_credential_ttl_seconds":300}, "budgets":{"wall_time_seconds":3600,"cost_usd":20.0},
            "execution_profile":{"plane_requirements":["linux-container"]}, "rollout_profile":"plan-only"
        }))
        .expect("typed request");
        PlanningRequest {
            request,
            target_refs: vec!["fixture/repo@0123456789abcdef".to_owned()],
            checkout_ref: "fixture".to_owned(),
            context_budget_bytes: 1_000_000,
            operator_guidance: None,
        }
    }

    fn runtime(&self, artifact_database_url: String) -> TrustedRuntimeConfig {
        let root = workspace_root();
        TrustedRuntimeConfig {
            checkout_root: self.checkouts.path().to_path_buf(),
            repository_root: root.clone(),
            contract_root: root.join("contracts/stages"),
            artifact_database_url,
            local_publish_repository: None,
        }
    }
}

fn workspace_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn invocation(index: usize) -> ModelInvocation {
    ModelInvocation {
        provider: "scripted-provider".to_owned(),
        model: format!("scripted-model-{index}"),
        input_tokens: 100,
        cached_input_tokens: Some(20),
        output_tokens: 25,
        cost_usd: Some(0.10),
        accounting: Accounting::GatewayMetered,
        imputation_method: None,
    }
}

fn gateway() -> ScriptedGateway {
    let outputs = [
        "```verdict\nREPORT\n```",
        "```verdict\nGO\n```",
        "```verdict\nGO\n```",
        "```verdict\nREPORT\n```",
    ];
    ScriptedGateway::new(
        outputs
            .iter()
            .map(|output| {
                Ok(GatewayReply {
                    output: (*output).to_owned(),
                })
            })
            .collect::<Vec<Result<_, InvocationFailure>>>(),
    )
    .with_accounting((0..outputs.len()).map(invocation).collect())
}

fn load_contracts(envelope: &EvidenceEnvelope) -> Vec<StageContract> {
    envelope
        .stages
        .iter()
        .map(|stage| {
            let path =
                workspace_root().join(format!("contracts/stages/{}.v0.json", stage.name.as_str()));
            serde_json::from_slice(&fs::read(path).expect("stage contract"))
                .expect("typed contract")
        })
        .collect()
}

fn attribute(span: &opentelemetry_sdk::trace::SpanData, key: &str) -> Option<String> {
    span.attributes.iter().find_map(|attribute| {
        (attribute.key.as_str() == key).then(|| match &attribute.value {
            Value::String(value) => value.to_string(),
            value => value.to_string(),
        })
    })
}

#[tokio::test]
#[ignore = "requires the SF-1-04 PostgreSQL stack and FACTORY_*_DATABASE_URL"]
async fn real_workflow_store_spans_and_attribution_are_consistent_and_corruption_is_named() {
    let migrate_url = std::env::var("FACTORY_MIGRATE_DATABASE_URL")
        .expect("FACTORY_MIGRATE_DATABASE_URL must identify factory_migrate");
    let writer_url = std::env::var("FACTORY_WRITER_DATABASE_URL")
        .expect("FACTORY_WRITER_DATABASE_URL must identify factory_writer");
    let attribution_url = std::env::var("MAMBO_ATTRIBUTION_DATABASE_URL")
        .expect("MAMBO_ATTRIBUTION_DATABASE_URL must identify factory_writer");
    let mut test_lock = PgConnection::connect(&migrate_url)
        .await
        .expect("migration connection");
    sqlx::query("SELECT pg_advisory_lock(106)")
        .execute(&mut test_lock)
        .await
        .expect("shared integration-test lock");
    let migrate_pool = PgPool::connect(&migrate_url).await.expect("migration pool");
    sqlx::raw_sql(
        "DROP TABLE IF EXISTS model_gateway_input_artifact_attribution, \
         model_gateway_attribution, evidence_records, chain_head, mint_audit, attribution CASCADE",
    )
    .execute(&migrate_pool)
    .await
    .expect("reset consistency stores");
    sqlx::raw_sql(include_str!(
        "../../evidence/migrations/0001_evidence_store.sql"
    ))
    .execute(&migrate_pool)
    .await
    .expect("evidence migration");
    sqlx::raw_sql(include_str!(
        "../../model-gateway/migrations/0001_model_attribution.sql"
    ))
    .execute(&migrate_pool)
    .await
    .expect("attribution migration");
    // The artifact store is additive-only on the dev stack: create the table
    // when absent, never drop or truncate existing artifacts.
    let artifacts_table_exists: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM information_schema.tables \
         WHERE table_schema = 'public' AND table_name = 'artifacts')",
    )
    .fetch_one(&migrate_pool)
    .await
    .expect("artifact table lookup");
    if !artifacts_table_exists {
        sqlx::raw_sql(include_str!(
            "../../artifact-store/migrations/0001_artifact_store.sql"
        ))
        .execute(&migrate_pool)
        .await
        .expect("artifact migration");
    }

    let exporter = InMemorySpanExporter::default();
    let provider = SdkTracerProvider::builder()
        .with_simple_exporter(exporter.clone())
        .build();
    let telemetry = Telemetry::from_provider(provider.clone());
    let fixture = Fixture::new();
    let artifact_store =
        ArtifactStore::new(PgPool::connect(&writer_url).await.expect("artifact pool"));
    let envelope = run_local(
        fixture.request(),
        &fixture.runtime(writer_url.clone()),
        &mut gateway(),
        Some(&telemetry),
        &artifact_store,
    )
    .await
    .expect("real planning workflow");
    provider.force_flush().expect("span export");

    let evidence_store =
        EvidenceStore::new(PgPool::connect(&writer_url).await.expect("writer pool"));
    evidence_store
        .append(&serde_json::to_vec(&envelope).expect("serialize envelope"))
        .await
        .expect("append terminal envelope");

    let (attribution_client, connection) =
        tokio_postgres::connect(&attribution_url, tokio_postgres::NoTls)
            .await
            .expect("attribution connection");
    tokio::spawn(async move { connection.await.expect("attribution connection task") });
    let attribution_store = PostgresAttributionStore::new(attribution_client);
    for stage in &envelope.stages {
        for invocation in stage.model_invocations.as_deref().unwrap_or_default() {
            attribution_store
                .write(&AttributionRow {
                    request_id: envelope.request_id.to_string(),
                    stage_id: stage.stage_id.to_string(),
                    invocation: invocation.clone(),
                    routing_table_version: "consistency-fixture.v1".to_owned(),
                    recorded_at: SystemTime::now(),
                    input_artifacts: Vec::new(),
                })
                .await
                .expect("real attribution write");
        }
    }

    let stored = evidence_store
        .get_by_request_id(&envelope.request_id.to_string())
        .await
        .expect("stored evidence");
    let stored_envelope: EvidenceEnvelope =
        serde_json::from_slice(&stored[0].envelope).expect("typed stored envelope");
    let spans = exporter
        .get_finished_spans()
        .expect("finished spans")
        .iter()
        .filter_map(|span| {
            Some(SpanRecord {
                request_id: attribute(span, evidence::telemetry::REQUEST_ID_ATTRIBUTE)?,
                stage_id: attribute(span, evidence::telemetry::STAGE_ID_ATTRIBUTE)?,
            })
        })
        .collect::<Vec<_>>();
    let (query_client, query_connection) =
        tokio_postgres::connect(&attribution_url, tokio_postgres::NoTls)
            .await
            .expect("attribution query connection");
    tokio::spawn(async move { query_connection.await.expect("attribution query task") });
    let rows = query_client
        .query(
            "SELECT invocation_id, request_id, stage_id, provider, model, input_tokens, \
             cached_input_tokens, output_tokens, cost_usd, accounting_class, \
             row_number() OVER (PARTITION BY stage_id ORDER BY invocation_id) - 1 AS invocation_index \
             FROM model_gateway_attribution WHERE request_id = $1 ORDER BY invocation_id",
            &[&envelope.request_id.to_string()],
        )
        .await
        .expect("query attribution rows")
        .into_iter()
        .map(|row| AttributionRecord {
            invocation_id: row.get("invocation_id"),
            request_id: row.get("request_id"),
            stage_id: row.get("stage_id"),
            invocation_index: usize::try_from(row.get::<_, i64>("invocation_index"))
                .expect("nonnegative invocation index"),
            invocation: ModelInvocation {
                provider: row.get("provider"),
                model: row.get("model"),
                input_tokens: u64::try_from(row.get::<_, i64>("input_tokens")).expect("tokens"),
                cached_input_tokens: row
                    .get::<_, Option<i64>>("cached_input_tokens")
                    .map(|value| u64::try_from(value).expect("cached tokens")),
                output_tokens: u64::try_from(row.get::<_, i64>("output_tokens"))
                    .expect("tokens"),
                cost_usd: Some(row.get("cost_usd")),
                accounting: Accounting::GatewayMetered,
                imputation_method: None,
            },
        })
        .collect::<Vec<_>>();
    let contracts = load_contracts(&stored_envelope);

    let report = check_consistency(&stored_envelope, &contracts, &spans, &rows);
    assert!(report.is_clean(), "{:?}", report.issues);

    let mut wrong_verdict = stored_envelope.clone();
    let wrong_stage = wrong_verdict
        .stages
        .iter_mut()
        .find(|stage| stage.name.as_str() == "architect")
        .expect("architect stage");
    wrong_stage.verdict_kind = VerdictKind::PassFail;
    let wrong_stage_id = wrong_stage.stage_id.to_string();
    let report = check_consistency(&wrong_verdict, &contracts, &spans, &rows);
    assert!(report.issues.iter().any(|issue| {
        issue.stage_name == "architect"
            && issue.stage_id == wrong_stage_id
            && issue.field == "verdict_kind"
            && issue.expected == "report-only"
            && issue.actual == "pass-fail"
    }));

    let missing_stage = &stored_envelope.stages[0];
    let missing_spans = spans
        .iter()
        .filter(|span| span.stage_id != missing_stage.stage_id.to_string())
        .cloned()
        .collect::<Vec<_>>();
    let report = check_consistency(&stored_envelope, &contracts, &missing_spans, &rows);
    assert!(report.issues.iter().any(|issue| {
        issue.stage_name == missing_stage.name.as_str()
            && issue.stage_id == missing_stage.stage_id.to_string()
            && issue.field == "span"
            && issue.actual == "missing"
    }));

    let mut orphan_rows = rows.clone();
    let mut orphan = rows[0].clone();
    let orphan_stage = stored_envelope
        .stages
        .iter()
        .find(|stage| stage.stage_id.to_string() == orphan.stage_id)
        .expect("orphan source stage");
    orphan.invocation_id += 10_000;
    orphan.invocation_index = orphan_stage
        .model_invocations
        .as_ref()
        .expect("invocations")
        .len();
    orphan_rows.push(orphan.clone());
    let report = check_consistency(&stored_envelope, &contracts, &spans, &orphan_rows);
    assert!(report.issues.iter().any(|issue| {
        issue.stage_name == orphan_stage.name.as_str()
            && issue.invocation_index == Some(orphan.invocation_index)
            && issue.field == "attribution_row"
            && issue.actual.contains("orphan attribution row")
    }));

    let mut mismatched_rows = rows.clone();
    mismatched_rows[0].invocation.cost_usd = Some(9.99);
    let mismatch = &mismatched_rows[0];
    let mismatch_stage = stored_envelope
        .stages
        .iter()
        .find(|stage| stage.stage_id.to_string() == mismatch.stage_id)
        .expect("mismatch stage");
    let report = check_consistency(&stored_envelope, &contracts, &spans, &mismatched_rows);
    assert!(report.issues.iter().any(|issue| {
        issue.stage_name == mismatch_stage.name.as_str()
            && issue.stage_id == mismatch.stage_id
            && issue.invocation_index == Some(mismatch.invocation_index)
            && issue.field == "cost_usd"
            && issue.expected == "Some(0.1)"
            && issue.actual == "Some(9.99)"
    }));
}
