//! Shared contract, evidence, span, and attribution consistency checks.

pub mod binding;
pub mod execution;

use std::collections::{HashMap, HashSet};

use contracts::{
    Accounting, EvidenceEnvelope, ModelInvocation, StageContract, StageKind, StageRecord,
    StageVerdict, VerdictKind,
};
use serde::Serialize;
use uuid::{Variant, Version};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpanRecord {
    pub request_id: String,
    pub stage_id: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct AttributionRecord {
    pub invocation_id: i64,
    pub request_id: String,
    pub stage_id: String,
    pub invocation_index: usize,
    pub invocation: ModelInvocation,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ConsistencyIssue {
    pub stage_name: String,
    pub stage_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub invocation_index: Option<usize>,
    pub field: String,
    pub expected: String,
    pub actual: String,
}

impl ConsistencyIssue {
    #[must_use]
    pub fn message(&self) -> String {
        let invocation = self
            .invocation_index
            .map(|index| format!(" invocation {index}"))
            .unwrap_or_default();
        format!(
            "stage {} ({}){invocation} field {}: expected {}, actual {}",
            self.stage_name, self.stage_id, self.field, self.expected, self.actual
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ConsistencyReport {
    pub request_id: String,
    pub status: &'static str,
    pub stages_checked: usize,
    pub invocations_checked: usize,
    pub issues: Vec<ConsistencyIssue>,
}

impl ConsistencyReport {
    #[must_use]
    pub fn is_clean(&self) -> bool {
        self.issues.is_empty()
    }
}

#[must_use]
pub fn check_consistency(
    envelope: &EvidenceEnvelope,
    contracts: &[StageContract],
    spans: &[SpanRecord],
    attributions: &[AttributionRecord],
) -> ConsistencyReport {
    let request_id = envelope.request_id.to_string();
    let mut issues = Vec::new();
    let mut stage_ids = HashSet::new();
    let mut stages_by_id = HashMap::new();
    let mut invocations_checked = 0;

    for stage in &envelope.stages {
        let stage_id = stage.stage_id.to_string();
        stages_by_id.insert(stage_id.clone(), stage);
        if stage.stage_id.get_version() != Some(Version::SortRand)
            || stage.stage_id.get_variant() != Variant::RFC4122
        {
            issue(
                &mut issues,
                stage,
                None,
                "stage_id",
                "valid UUIDv7",
                &stage_id,
            );
        }
        if !stage_ids.insert(stage_id.clone()) {
            issue(
                &mut issues,
                stage,
                None,
                "stage_id",
                "unique within envelope",
                &stage_id,
            );
        }

        match contracts
            .iter()
            .find(|contract| contract.name == stage.name)
        {
            Some(contract) => check_contract(stage, contract, &mut issues),
            None => issue(
                &mut issues,
                stage,
                None,
                "contract",
                &format!("contracts/stages/{}.v0.json", stage.name.as_str()),
                "missing",
            ),
        }

        let matching_spans = spans
            .iter()
            .filter(|span| span.stage_id == stage_id && span.request_id == request_id)
            .count();
        if matching_spans == 0 {
            issue(
                &mut issues,
                stage,
                None,
                "span",
                "one span with matching factory.request_id and factory.stage_id",
                "missing",
            );
        }

        let invocations = stage.model_invocations.as_deref().unwrap_or_default();
        invocations_checked += invocations.len();
        for (index, invocation) in invocations.iter().enumerate() {
            let matches = attributions
                .iter()
                .filter(|row| {
                    row.request_id == request_id
                        && row.stage_id == stage_id
                        && row.invocation_index == index
                })
                .collect::<Vec<_>>();
            match matches.as_slice() {
                [] => issue(
                    &mut issues,
                    stage,
                    Some(index),
                    "attribution_row",
                    "exactly one matching row",
                    "missing",
                ),
                [row] => compare_invocation(stage, index, invocation, row, &mut issues),
                rows => issue(
                    &mut issues,
                    stage,
                    Some(index),
                    "attribution_row",
                    "exactly one matching row",
                    &format!("{} rows", rows.len()),
                ),
            }
        }
    }

    for row in attributions {
        let Some(stage) = stages_by_id.get(&row.stage_id) else {
            issues.push(ConsistencyIssue {
                stage_name: "<unknown>".to_owned(),
                stage_id: row.stage_id.clone(),
                invocation_index: Some(row.invocation_index),
                field: "attribution_row".to_owned(),
                expected: "matching evidence stage and invocation".to_owned(),
                actual: format!("orphan attribution row {}", row.invocation_id),
            });
            continue;
        };
        let invocation_count = stage.model_invocations.as_ref().map_or(0, Vec::len);
        if row.request_id != request_id {
            issue(
                &mut issues,
                stage,
                Some(row.invocation_index),
                "request_id",
                &request_id,
                &row.request_id,
            );
        } else if row.invocation_index >= invocation_count {
            issue(
                &mut issues,
                stage,
                Some(row.invocation_index),
                "attribution_row",
                "matching evidence invocation",
                &format!("orphan attribution row {}", row.invocation_id),
            );
        }
    }

    let expected_cost = envelope
        .stages
        .iter()
        .flat_map(|stage| stage.model_invocations.as_deref().unwrap_or_default())
        .filter(|invocation| invocation.accounting != Accounting::SubscriptionImputed)
        .filter_map(|invocation| invocation.cost_usd)
        .sum::<f64>();
    if !equal_cost(envelope.economics.model_cost_usd, expected_cost) {
        issues.push(ConsistencyIssue {
            stage_name: "<economics>".to_owned(),
            stage_id: "<request>".to_owned(),
            invocation_index: None,
            field: "economics.model_cost_usd".to_owned(),
            expected: expected_cost.to_string(),
            actual: envelope.economics.model_cost_usd.to_string(),
        });
    }

    ConsistencyReport {
        request_id,
        status: if issues.is_empty() {
            "clean"
        } else {
            "inconsistent"
        },
        stages_checked: envelope.stages.len(),
        invocations_checked,
        issues,
    }
}

fn check_contract(
    stage: &StageRecord,
    contract: &StageContract,
    issues: &mut Vec<ConsistencyIssue>,
) {
    if stage.kind != contract.kind {
        issue(
            issues,
            stage,
            None,
            "kind",
            contract.kind.as_str(),
            stage.kind.as_str(),
        );
    }
    if stage.verdict_kind != contract.verdict_spec.kind {
        issue(
            issues,
            stage,
            None,
            "verdict_kind",
            contract.verdict_spec.kind.as_str(),
            stage.verdict_kind.as_str(),
        );
    }
    let legal = match stage.verdict_kind {
        VerdictKind::PassFail => matches!(stage.verdict, StageVerdict::Pass | StageVerdict::Fail),
        VerdictKind::GoHold => matches!(stage.verdict, StageVerdict::Go | StageVerdict::Hold),
        VerdictKind::ReportOnly => stage.verdict == StageVerdict::Report,
    };
    if !legal {
        issue(
            issues,
            stage,
            None,
            "verdict",
            &format!("legal for {}", stage.verdict_kind.as_str()),
            stage.verdict.as_str(),
        );
    }
    let repairs = stage.format_repairs.unwrap_or(0);
    if repairs > u64::from(contract.retry.max_format_repairs) {
        issue(
            issues,
            stage,
            None,
            "format_repairs",
            &format!("<= {}", contract.retry.max_format_repairs),
            &repairs.to_string(),
        );
    }

    let invocation_count = stage.model_invocations.as_ref().map_or(0, Vec::len);
    match stage.kind {
        StageKind::Deterministic => {
            if invocation_count != 0 {
                issue(
                    issues,
                    stage,
                    None,
                    "model_invocations",
                    "0 for deterministic stage",
                    &invocation_count.to_string(),
                );
            }
            if repairs != 0 {
                issue(
                    issues,
                    stage,
                    None,
                    "format_repairs",
                    "0 for deterministic stage",
                    &repairs.to_string(),
                );
            }
            if stage.pre_invocation_failure.is_some() {
                issue(
                    issues,
                    stage,
                    None,
                    "pre_invocation_failure",
                    "absent for deterministic stage",
                    "present",
                );
            }
        }
        StageKind::Probabilistic => {
            if stage.pre_invocation_failure.is_some() && invocation_count != 0 {
                issue(
                    issues,
                    stage,
                    None,
                    "model_invocations",
                    "0 with pre_invocation_failure",
                    &invocation_count.to_string(),
                );
            } else if stage.pre_invocation_failure.is_none() && invocation_count == 0 {
                issue(
                    issues,
                    stage,
                    None,
                    "model_invocations",
                    ">= 1 without pre_invocation_failure",
                    "0",
                );
            }
            if stage.pre_invocation_failure.is_some() && repairs != 0 {
                issue(
                    issues,
                    stage,
                    None,
                    "format_repairs",
                    "0 with pre_invocation_failure",
                    &repairs.to_string(),
                );
            }
            if stage.pre_invocation_failure.is_some()
                && !matches!(
                    stage.verdict,
                    StageVerdict::Fail | StageVerdict::Hold | StageVerdict::Report
                )
            {
                issue(
                    issues,
                    stage,
                    None,
                    "verdict",
                    "failing verdict with pre_invocation_failure",
                    stage.verdict.as_str(),
                );
            }
        }
    }
}

fn compare_invocation(
    stage: &StageRecord,
    index: usize,
    expected: &ModelInvocation,
    row: &AttributionRecord,
    issues: &mut Vec<ConsistencyIssue>,
) {
    compare_field(
        issues,
        stage,
        index,
        "provider",
        &expected.provider,
        &row.invocation.provider,
    );
    compare_field(
        issues,
        stage,
        index,
        "model",
        &expected.model,
        &row.invocation.model,
    );
    compare_field(
        issues,
        stage,
        index,
        "input_tokens",
        &expected.input_tokens.to_string(),
        &row.invocation.input_tokens.to_string(),
    );
    compare_field(
        issues,
        stage,
        index,
        "cached_input_tokens",
        &format!("{:?}", expected.cached_input_tokens),
        &format!("{:?}", row.invocation.cached_input_tokens),
    );
    compare_field(
        issues,
        stage,
        index,
        "output_tokens",
        &expected.output_tokens.to_string(),
        &row.invocation.output_tokens.to_string(),
    );
    if !equal_optional_cost(expected.cost_usd, row.invocation.cost_usd) {
        compare_field(
            issues,
            stage,
            index,
            "cost_usd",
            &format!("{:?}", expected.cost_usd),
            &format!("{:?}", row.invocation.cost_usd),
        );
    }
    compare_field(
        issues,
        stage,
        index,
        "accounting",
        expected.accounting.as_str(),
        row.invocation.accounting.as_str(),
    );
}

fn compare_field(
    issues: &mut Vec<ConsistencyIssue>,
    stage: &StageRecord,
    index: usize,
    field: &str,
    expected: &str,
    actual: &str,
) {
    if expected != actual {
        issue(issues, stage, Some(index), field, expected, actual);
    }
}

fn issue(
    issues: &mut Vec<ConsistencyIssue>,
    stage: &StageRecord,
    invocation_index: Option<usize>,
    field: &str,
    expected: &str,
    actual: &str,
) {
    issues.push(ConsistencyIssue {
        stage_name: stage.name.as_str().to_owned(),
        stage_id: stage.stage_id.to_string(),
        invocation_index,
        field: field.to_owned(),
        expected: expected.to_owned(),
        actual: actual.to_owned(),
    });
}

fn equal_optional_cost(left: Option<f64>, right: Option<f64>) -> bool {
    match (left, right) {
        (Some(left), Some(right)) => equal_cost(left, right),
        (None, None) => true,
        _ => false,
    }
}

fn equal_cost(left: f64, right: f64) -> bool {
    (left - right).abs() <= f64::EPSILON * left.abs().max(right.abs()).max(1.0)
}
