//! MAMBO-5-08 §2.3 — the read-only tool implementations.
//!
//! One brain: every database access here is either a call into the
//! `runs`/`dashboard`/`evidence` read libraries or a SELECT mirroring a
//! query those libraries already run (each mirror names its source). No
//! new query semantics are invented in this crate; presentation only.
//! Every result is bounded (see [`crate::limits`]) and carries
//! `truncated: true` whenever anything was cut. Unknown identifiers are
//! typed not-found refusals, never empty successes.

use std::collections::BTreeMap;
use std::sync::OnceLock;

use chrono::{DateTime, Utc};
use evidence::EvidenceStore;
use runs::{Queue, RunDetail, RunSummary, RunsError, RunsFilter, TimelineEvent};
use serde_json::{Value, json};
use sqlx::Row;

use crate::limits::{
    ARTIFACT_BYTES_DEFAULT, BYTE_CEILING, COST_GROUPS_CEILING, DEFECTS_CEILING,
    ESCALATION_SCAN_CEILING, EVIDENCE_LIST_CEILING, EVIDENCE_LIST_DEFAULT, LIST_RUNS_CEILING,
    LIST_RUNS_DEFAULT, QUIET_AFTER_SECONDS, STALLED_AFTER_SECONDS, TEXT_CHAR_CEILING,
    TRANSCRIPT_LINE_CEILING, TRANSCRIPT_LINE_DEFAULT, cap_bytes, cap_chars, tail_lines,
};
use crate::rearm;
use crate::{JsonObject, Operator, ToolFailure};

// ---------------------------------------------------------------------
// Mirrored SELECT statements. Each mirrors one query an existing read
// library already runs; none invents semantics.
// ---------------------------------------------------------------------

/// Capability probe (`runs`/`dashboard` precedent, `to_regclass`): the
/// orchestration tables may predate the connected schema.
const CAPABILITY_SQL: &str = "SELECT \
     (pg_catalog.to_regclass('public.execution_operations') IS NOT NULL) AS has_operations, \
     (pg_catalog.to_regclass('public.model_gateway_daily_spend') IS NOT NULL) AS has_ledger";

/// Mirror of `latest_completed_patch` in
/// `crates/orchestration/src/execution/persistence.rs` (SALSA-3-39): the
/// most recent completed patch-producing operation — any completed `fix`
/// beats `code`, higher attempts beat lower. SELECT only.
const COMPLETED_PATCH_SQL: &str = "SELECT output_digest_set FROM execution_operations \
     WHERE request_id = $1::uuid AND stage_name IN ('code', 'fix') \
     AND state = 'completed' \
     ORDER BY (stage_name = 'fix') DESC, attempt DESC LIMIT 1";

/// Mirror of the alerter's daily-spend reading
/// (`crates/alerter/src/checks/spend.rs`): the current UTC day's
/// `reserved_usd + attributed_usd` — the exact quantity the SALSA-3-04
/// ceiling refuses against. `COALESCE` covers the no-row-yet day.
const DAILY_SPEND_TODAY_SQL: &str = "SELECT COALESCE(\
         (SELECT reserved_usd + attributed_usd \
            FROM model_gateway_daily_spend \
           WHERE day = (now() AT TIME ZONE 'utc')::date), \
         0.0)::double precision AS spent_usd, \
       (now() AT TIME ZONE 'utc')::date::text AS utc_day";

/// The same reading for an explicit UTC date (same aggregate expression,
/// the day bound instead of server-derived).
const DAILY_SPEND_DATE_SQL: &str = "SELECT COALESCE(\
         (SELECT reserved_usd + attributed_usd \
            FROM model_gateway_daily_spend \
           WHERE day = $1::date), \
         0.0)::double precision AS spent_usd, \
       $1::date::text AS utc_day";

/// The patch artifact name a completed operation records (mirror of
/// `stage_runner::execution::PATCH_ARTIFACT`).
const PATCH_ARTIFACT: &str = "patch.v1";

/// The planning loop's stage order (MAMBO-5-04 §2.3, mirrored from
/// `crates/dashboard/src/progress.rs`).
const PLANNING_PIPELINE: [&str; 6] = [
    "architect",
    "critique",
    "pm",
    "tickets",
    "happy-gate",
    "product",
];

/// The execution loop's stage order (same source).
const EXECUTION_PIPELINE: [&str; 4] = ["code", "review", "fix", "test"];

/// The frozen stage contracts carrying loop budgets, embedded at build
/// time (read-only; the `dashboard` progress model embeds the same four).
const STAGE_CONTRACTS: [(&str, &str); 4] = [
    (
        "critique",
        include_str!("../../../contracts/stages/critique.v0.json"),
    ),
    (
        "happy-gate",
        include_str!("../../../contracts/stages/happy-gate.v0.json"),
    ),
    (
        "review",
        include_str!("../../../contracts/stages/review.v0.json"),
    ),
    (
        "test",
        include_str!("../../../contracts/stages/test.v0.json"),
    ),
];

/// The contract loop budget (`verdict_spec.max_loops`) for a stage,
/// parsed once from the embedded frozen contracts.
fn attempt_budget(stage: &str) -> Option<u64> {
    static BUDGETS: OnceLock<BTreeMap<&'static str, u64>> = OnceLock::new();
    BUDGETS
        .get_or_init(|| {
            STAGE_CONTRACTS
                .iter()
                .filter_map(|(name, text)| {
                    let contract: Value = serde_json::from_str(text).ok()?;
                    let budget = contract.get("verdict_spec")?.get("max_loops")?.as_u64()?;
                    Some((*name, budget))
                })
                .collect()
        })
        .get(stage)
        .copied()
}

// ---------------------------------------------------------------------
// Argument helpers.
// ---------------------------------------------------------------------

pub(crate) fn required_str<'a>(args: &'a JsonObject, name: &str) -> Result<&'a str, ToolFailure> {
    args.get(name)
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| ToolFailure::InvalidParams {
            detail: format!("`{name}` (non-empty string) is required"),
        })
}

fn optional_str<'a>(args: &'a JsonObject, name: &str) -> Result<Option<&'a str>, ToolFailure> {
    match args.get(name) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(value)) => Ok(Some(value.as_str())),
        Some(_) => Err(ToolFailure::InvalidParams {
            detail: format!("`{name}` must be a string"),
        }),
    }
}

fn optional_bool(args: &JsonObject, name: &str) -> Result<Option<bool>, ToolFailure> {
    match args.get(name) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Bool(value)) => Ok(Some(*value)),
        Some(_) => Err(ToolFailure::InvalidParams {
            detail: format!("`{name}` must be a boolean"),
        }),
    }
}

fn optional_usize(args: &JsonObject, name: &str) -> Result<Option<usize>, ToolFailure> {
    match args.get(name) {
        None | Some(Value::Null) => Ok(None),
        Some(value) => match value.as_u64() {
            Some(number) => Ok(Some(usize::try_from(number).map_err(|_| {
                ToolFailure::InvalidParams {
                    detail: format!("`{name}` is out of range"),
                }
            })?)),
            None => Err(ToolFailure::InvalidParams {
                detail: format!("`{name}` must be a non-negative integer"),
            }),
        },
    }
}

fn optional_i64(args: &JsonObject, name: &str) -> Result<Option<i64>, ToolFailure> {
    match args.get(name) {
        None | Some(Value::Null) => Ok(None),
        Some(value) => value
            .as_i64()
            .map(Some)
            .ok_or_else(|| ToolFailure::InvalidParams {
                detail: format!("`{name}` must be an integer"),
            }),
    }
}

/// UUID text (the `runs` library treats ids as canonical UUID text and
/// asks adapters to pre-validate — the dashboard route precedent).
pub(crate) fn validate_uuid(value: &str) -> Result<(), ToolFailure> {
    let bytes = value.as_bytes();
    let dashes = [8usize, 13, 18, 23];
    let shape_ok = bytes.len() == 36
        && bytes.iter().enumerate().all(|(index, byte)| {
            if dashes.contains(&index) {
                *byte == b'-'
            } else {
                byte.is_ascii_hexdigit()
            }
        });
    if shape_ok {
        Ok(())
    } else {
        Err(ToolFailure::InvalidParams {
            detail: "`request_id` must be canonical UUID text".to_owned(),
        })
    }
}

/// `sha256:<64 hex>` (the dashboard artifact route's validation shape).
fn validate_digest(value: &str) -> Result<(), ToolFailure> {
    let valid = value
        .strip_prefix("sha256:")
        .is_some_and(|hex| hex.len() == 64 && hex.bytes().all(|byte| byte.is_ascii_hexdigit()));
    if valid {
        Ok(())
    } else {
        Err(ToolFailure::InvalidParams {
            detail: "`digest` must have the shape sha256:<64 hex>".to_owned(),
        })
    }
}

fn parse_queue(value: &str) -> Result<Queue, ToolFailure> {
    for queue in [
        Queue::InFlight,
        Queue::AwaitingRatification,
        Queue::Escalated,
        Queue::Terminal,
    ] {
        if queue.as_str() == value {
            return Ok(queue);
        }
    }
    Err(ToolFailure::InvalidParams {
        detail: format!(
            "unknown queue `{value}`; expected one of in-flight, awaiting-ratification, \
             escalated, terminal"
        ),
    })
}

fn ts(at: &DateTime<Utc>) -> String {
    at.to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
}

// ---------------------------------------------------------------------
// Shared derivations (presentation over reused reads).
// ---------------------------------------------------------------------

/// A run's newest escalation facts from its timeline, when any.
struct EscalationFacts<'a> {
    at: &'a DateTime<Utc>,
    gate: &'a str,
    iterations: u32,
    defects: &'a [String],
    disposition: Option<&'a runs::EscalationDisposition>,
}

fn latest_escalation(detail: &RunDetail) -> Option<EscalationFacts<'_>> {
    detail.events.iter().rev().find_map(|event| match event {
        TimelineEvent::Escalation {
            at,
            gate,
            iterations,
            defects,
            disposition,
        } => Some(EscalationFacts {
            at,
            gate,
            iterations: *iterations,
            defects,
            disposition: disposition.as_ref(),
        }),
        _ => None,
    })
}

/// MAMBO-8-03 — the one-line reason the resolving record states, taken
/// from the newest disposition event of the run. `None` on pre-v3
/// history: those rulings stated no reason, and none is invented.
fn latest_disposition_summary(detail: &RunDetail) -> Option<&str> {
    detail.events.iter().rev().find_map(|event| match event {
        TimelineEvent::Disposition { summary, .. } => summary.as_deref(),
        _ => None,
    })
}

fn disposition_json(
    disposition: Option<&runs::EscalationDisposition>,
    summary: Option<&str>,
) -> Value {
    // The stated reason belongs to the disposition either way: a run
    // whose escalation record folded in no inline ruling can still
    // have a v3 resolution record that says why.
    let summary = summary.map_or(Value::Null, |line| {
        let (line, _) = cap_chars(line, TEXT_CHAR_CEILING);
        Value::String(line)
    });
    match disposition {
        None => json!({ "state": "unresolved", "summary": summary }),
        Some(disposition) => {
            let (text, text_truncated) = cap_chars(&disposition.text, TEXT_CHAR_CEILING);
            json!({
                "state": "resolved",
                "ruling": disposition.ruling,
                "author": disposition.author,
                "summary": summary,
                "text": text,
                "truncated": text_truncated,
            })
        }
    }
}

fn defects_json(defects: &[String]) -> (Vec<Value>, bool) {
    let mut truncated = defects.len() > DEFECTS_CEILING;
    let items = defects
        .iter()
        .take(DEFECTS_CEILING)
        .map(|defect| {
            let (text, cut) = cap_chars(defect, TEXT_CHAR_CEILING);
            truncated |= cut;
            json!({
                "text": text,
                "taxonomy": rearm::defect_taxonomy(defect),
            })
        })
        .collect();
    (items, truncated)
}

impl Operator {
    async fn capabilities(&self) -> Result<(bool, bool), ToolFailure> {
        let row = sqlx::query(CAPABILITY_SQL).fetch_one(&self.pool).await?;
        Ok((row.try_get("has_operations")?, row.try_get("has_ledger")?))
    }

    /// Whether a completed patch-producing operation exists for the run
    /// (SALSA-3-39 mirror; see [`COMPLETED_PATCH_SQL`]).
    pub(crate) async fn completed_patch_exists(
        &self,
        request_id: &str,
    ) -> Result<bool, ToolFailure> {
        let (has_operations, _) = self.capabilities().await?;
        if !has_operations {
            return Ok(false);
        }
        let row = sqlx::query(COMPLETED_PATCH_SQL)
            .bind(request_id)
            .fetch_optional(&self.pool)
            .await?;
        let Some(row) = row else { return Ok(false) };
        let outputs: Option<Value> = row.try_get("output_digest_set")?;
        Ok(outputs
            .as_ref()
            .and_then(Value::as_array)
            .is_some_and(|outputs| {
                outputs.iter().any(|output| {
                    output.get("name").and_then(Value::as_str) == Some(PATCH_ARTIFACT)
                })
            }))
    }

    /// The daily-ledger position (alerter mirror) plus the configured
    /// ceiling when a routing table is reachable. `None` when the schema
    /// predates the ledger.
    async fn daily_position(&self, utc_date: Option<&str>) -> Result<Value, ToolFailure> {
        let (_, has_ledger) = self.capabilities().await?;
        if !has_ledger {
            return Ok(Value::Null);
        }
        let row = match utc_date {
            Some(date) => {
                sqlx::query(DAILY_SPEND_DATE_SQL)
                    .bind(date)
                    .fetch_one(&self.pool)
                    .await?
            }
            None => {
                sqlx::query(DAILY_SPEND_TODAY_SQL)
                    .fetch_one(&self.pool)
                    .await?
            }
        };
        let spent_usd: f64 = row.try_get("spent_usd")?;
        let utc_day: String = row.try_get("utc_day")?;
        Ok(json!({
            "utc_day": utc_day,
            "spent_usd": spent_usd,
            "ceiling_usd": self.daily_ceiling_usd(),
        }))
    }

    // -----------------------------------------------------------------
    // Tools.
    // -----------------------------------------------------------------

    pub(crate) async fn list_runs(&self, args: &JsonObject) -> Result<Value, ToolFailure> {
        let limit = optional_usize(args, "limit")?
            .unwrap_or(LIST_RUNS_DEFAULT)
            .clamp(1, LIST_RUNS_CEILING);
        let queue = optional_str(args, "queue")?.map(parse_queue).transpose()?;
        let filter = RunsFilter {
            queue,
            orphans: false,
        };
        let mut summaries = self.store.list(&filter).await?;
        summaries.sort_by(|a, b| {
            (b.last_activity_at, &b.request_id).cmp(&(a.last_activity_at, &a.request_id))
        });
        let total = summaries.len();
        summaries.truncate(limit);
        let ids: Vec<String> = summaries
            .iter()
            .map(|summary| summary.request_id.clone())
            .collect();
        let facts = self.store.stage_facts(&ids).await?;
        let ops = self.store.stage_operations(&ids).await?;
        let runs: Vec<Value> = summaries
            .iter()
            .map(|summary| {
                let current = current_stage(
                    facts
                        .get(&summary.request_id)
                        .map_or(&[][..], Vec::as_slice),
                    ops.get(&summary.request_id).map_or(&[][..], Vec::as_slice),
                );
                json!({
                    "request_id": summary.request_id,
                    "workflow_type": summary.workflow_type,
                    "ticket_path": summary.ticket_path,
                    "risk_tier": summary.risk_tier,
                    "queue": summary.queue,
                    "sub_status": summary.sub_status,
                    "first_activity_at": ts(&summary.first_activity_at),
                    "last_activity_at": ts(&summary.last_activity_at),
                    "evidence_record_count": summary.evidence_record_count,
                    "stage": current,
                })
            })
            .collect();
        Ok(json!({
            "runs": runs,
            "total_runs": total,
            "truncated": total > limit,
        }))
    }

    pub(crate) async fn get_run(&self, args: &JsonObject) -> Result<Value, ToolFailure> {
        let request_id = required_str(args, "request_id")?;
        validate_uuid(request_id)?;
        let detail = self
            .store
            .show(request_id)
            .await?
            .ok_or_else(|| ToolFailure::NotFound {
                kind: "run",
                detail: format!("no run exists for request {request_id}"),
            })?;
        let ids = vec![request_id.to_owned()];
        let facts_map = self.store.stage_facts(&ids).await?;
        let ops_map = self.store.stage_operations(&ids).await?;
        let facts = facts_map.get(request_id).map_or(&[][..], Vec::as_slice);
        let ops = ops_map.get(request_id).map_or(&[][..], Vec::as_slice);
        let summary = &detail.summary;
        let now = Utc::now();

        // Liveness per the MAMBO-5-04 thresholds, over durable signals
        // only: evidence activity, envelope stage facts, operation rows.
        let mut last_signal = summary.last_activity_at;
        for fact in facts {
            last_signal = last_signal.max(fact.ended_at);
        }
        for op in ops {
            last_signal = last_signal.max(op.dispatched_at);
            if let Some(completed_at) = op.completed_at {
                last_signal = last_signal.max(completed_at);
            }
        }
        let age_seconds = (now - last_signal).num_seconds().max(0);
        let in_flight = summary.queue == Queue::InFlight;
        let liveness = if !in_flight {
            "not-in-flight"
        } else if age_seconds > STALLED_AFTER_SECONDS {
            "stalled"
        } else if age_seconds > QUIET_AFTER_SECONDS {
            "quiet"
        } else {
            "live"
        };

        let pipeline: Option<&[&str]> = match summary.workflow_type.as_str() {
            "plan" => Some(&PLANNING_PIPELINE),
            "execute" => Some(&EXECUTION_PIPELINE),
            _ => None,
        };
        let stages = pipeline.map(|pipeline| stage_rollup(pipeline, facts, ops));

        // Spend split from the timeline's SQL-produced per-stage rows.
        let stage_spend: Vec<Value> = detail
            .events
            .iter()
            .filter_map(|event| match event {
                TimelineEvent::Stage {
                    name,
                    spend: Some(spend),
                    attempts,
                    verdict,
                    ..
                } => Some(json!({
                    "stage": name,
                    "verdict": verdict,
                    "attempts": attempts,
                    "spend": spend,
                })),
                _ => None,
            })
            .collect();
        let request_budget_usd = self.request_budget_usd(&summary.workflow_type);
        let daily = self.daily_position(None).await?;

        let terminal = (summary.queue == Queue::Terminal).then(|| {
            json!({
                "sub_status": summary.sub_status,
                "last_activity_at": ts(&summary.last_activity_at),
                "latest_stage": detail.events.iter().rev().find_map(|event| match event {
                    TimelineEvent::Stage { name, verdict, attempts, .. } => Some(json!({
                        "name": name, "verdict": verdict, "attempts": attempts,
                    })),
                    _ => None,
                }),
            })
        });
        let escalation = latest_escalation(&detail).map(|facts| {
            let (defects, defects_truncated) = defects_json(facts.defects);
            json!({
                "at": ts(facts.at),
                "gate": facts.gate,
                "iterations": facts.iterations,
                "defects": defects,
                "disposition": disposition_json(
                    facts.disposition,
                    latest_disposition_summary(&detail),
                ),
                "truncated": defects_truncated,
            })
        });

        Ok(json!({
            "summary": summary,
            "progress": {
                "stages": stages,
                "current_stage": current_stage(facts, ops),
                "awaiting_first_evidence": in_flight && facts.is_empty() && ops.is_empty(),
                "last_signal_at": ts(&last_signal),
                "last_signal_age_seconds": age_seconds,
                "liveness": liveness,
                "quiet_after_seconds": QUIET_AFTER_SECONDS,
                "stalled_after_seconds": STALLED_AFTER_SECONDS,
            },
            "spend": {
                "request": detail.spend,
                "request_budget_usd": request_budget_usd,
                "stages": stage_spend,
                "daily": daily,
            },
            "escalation": escalation,
            "terminal": terminal,
            "truncated": false,
        }))
    }

    pub(crate) async fn list_escalations(&self, args: &JsonObject) -> Result<Value, ToolFailure> {
        let open_only = optional_bool(args, "open_only")?.unwrap_or(true);
        let mut summaries = self.store.list(&RunsFilter::default()).await?;
        summaries.sort_by(|a, b| {
            (b.last_activity_at, &b.request_id).cmp(&(a.last_activity_at, &a.request_id))
        });
        let candidates: Vec<&RunSummary> = summaries
            .iter()
            .filter(|summary| !open_only || summary.queue == Queue::Escalated)
            .collect();
        let total = candidates.len();
        let mut truncated = total > ESCALATION_SCAN_CEILING;
        let mut escalations = Vec::new();
        for summary in candidates.into_iter().take(ESCALATION_SCAN_CEILING) {
            let open = summary.queue == Queue::Escalated;
            if !open_only && !open && summary.queue != Queue::Terminal {
                // A healthy in-flight run cannot carry a live escalation;
                // skipping it keeps the scan's read volume proportionate.
                continue;
            }
            let Some(detail) = self.store.show(&summary.request_id).await? else {
                continue;
            };
            let Some(facts) = latest_escalation(&detail) else {
                if open {
                    // Escalated by classification, diagnosis unreadable —
                    // honesty over omission (the `unknown` sub-status).
                    escalations.push(json!({
                        "request_id": summary.request_id,
                        "open": true,
                        "gate": summary.sub_status.label(),
                        "ticket_path": summary.ticket_path,
                        "defects": [],
                        "disposition": { "state": "unresolved", "summary": Value::Null },
                        "last_activity_at": ts(&summary.last_activity_at),
                    }));
                }
                continue;
            };
            let (defects, defects_truncated) = defects_json(facts.defects);
            truncated |= defects_truncated;
            escalations.push(json!({
                "request_id": summary.request_id,
                "open": open,
                "gate": facts.gate,
                "stage": facts.gate,
                "iterations": facts.iterations,
                "ticket_path": summary.ticket_path,
                "defects": defects,
                "disposition": disposition_json(
                    facts.disposition,
                    latest_disposition_summary(&detail),
                ),
                "last_activity_at": ts(&summary.last_activity_at),
            }));
        }
        Ok(json!({
            "escalations": escalations,
            "open_only": open_only,
            "runs_examined_ceiling": ESCALATION_SCAN_CEILING,
            "truncated": truncated,
        }))
    }

    pub(crate) async fn get_escalation(&self, args: &JsonObject) -> Result<Value, ToolFailure> {
        let request_id = required_str(args, "request_id")?;
        validate_uuid(request_id)?;
        let detail = self
            .store
            .show(request_id)
            .await?
            .ok_or_else(|| ToolFailure::NotFound {
                kind: "run",
                detail: format!("no run exists for request {request_id}"),
            })?;
        let facts = latest_escalation(&detail).ok_or_else(|| ToolFailure::NotFound {
            kind: "escalation",
            detail: format!("run {request_id} has no recorded escalation"),
        })?;
        let completed_patch = self.completed_patch_exists(request_id).await?;
        let eligibility = rearm::decide(facts.gate, facts.defects, completed_patch);
        let (defects, defects_truncated) = defects_json(facts.defects);
        Ok(json!({
            "request_id": request_id,
            "open": detail.summary.queue == Queue::Escalated,
            "queue": detail.summary.queue,
            "sub_status": detail.summary.sub_status,
            "ticket_path": detail.summary.ticket_path,
            "at": ts(facts.at),
            "gate": facts.gate,
            "stage": facts.gate,
            "iterations": facts.iterations,
            "defects": defects,
            "disposition": disposition_json(
                facts.disposition,
                latest_disposition_summary(&detail),
            ),
            "completed_patch_exists": completed_patch,
            "rearm_eligibility": eligibility,
            "truncated": defects_truncated,
        }))
    }

    pub(crate) async fn get_evidence(&self, args: &JsonObject) -> Result<Value, ToolFailure> {
        let request_id = required_str(args, "request_id")?;
        validate_uuid(request_id)?;
        let since_seq = optional_i64(args, "since_seq")?;
        let limit = optional_usize(args, "limit")?
            .unwrap_or(EVIDENCE_LIST_DEFAULT)
            .clamp(1, EVIDENCE_LIST_CEILING);
        let records = EvidenceStore::new(self.pool.clone())
            .get_by_request_id(request_id)
            .await?;
        if records.is_empty() && self.store.show(request_id).await?.is_none() {
            return Err(ToolFailure::NotFound {
                kind: "run",
                detail: format!("no run exists for request {request_id}"),
            });
        }
        let selected: Vec<&evidence::EvidenceRecord> = records
            .iter()
            .filter(|record| since_seq.is_none_or(|seq| record.seq > seq))
            .collect();
        let total = selected.len();
        let items: Vec<Value> = selected
            .iter()
            .take(limit)
            .map(|record| summarize_record(record))
            .collect();
        Ok(json!({
            "request_id": request_id,
            "records": items,
            "total_matching": total,
            "truncated": total > limit,
        }))
    }

    pub(crate) async fn get_evidence_record(
        &self,
        args: &JsonObject,
    ) -> Result<Value, ToolFailure> {
        let seq = optional_i64(args, "seq")?.ok_or_else(|| ToolFailure::InvalidParams {
            detail: "`seq` (integer) is required".to_owned(),
        })?;
        let record = EvidenceStore::new(self.pool.clone())
            .get_by_seq(seq)
            .await?
            .ok_or_else(|| ToolFailure::NotFound {
                kind: "evidence-record",
                detail: format!("no evidence record exists at seq {seq}"),
            })?;
        let (envelope, truncated) = match std::str::from_utf8(&record.envelope) {
            Ok(text) => {
                let (bounded, cut) = cap_bytes(text, BYTE_CEILING);
                if cut {
                    (Value::String(bounded), true)
                } else {
                    // Stored envelopes are JSON; surface structure when
                    // parseable, raw text otherwise (read-side tolerance).
                    match serde_json::from_str::<Value>(&bounded) {
                        Ok(value) => (value, false),
                        Err(_) => (Value::String(bounded), false),
                    }
                }
            }
            Err(_) => (Value::Null, true),
        };
        Ok(json!({
            "seq": record.seq,
            "request_id": record.request_id,
            "record_hash": record.record_hash,
            "prev_record_hash": record.prev_record_hash,
            "envelope_bytes": record.envelope.len(),
            "envelope": envelope,
            "truncated": truncated,
        }))
    }

    pub(crate) async fn get_artifact(&self, args: &JsonObject) -> Result<Value, ToolFailure> {
        let digest = required_str(args, "digest")?;
        validate_digest(digest)?;
        let max_bytes = optional_usize(args, "max_bytes")?
            .unwrap_or(ARTIFACT_BYTES_DEFAULT)
            .clamp(1, BYTE_CEILING);
        let blob = self
            .store
            .artifact(digest)
            .await?
            .ok_or_else(|| ToolFailure::NotFound {
                kind: "artifact",
                detail: format!("no artifact exists for digest {digest}"),
            })?;
        let text = std::str::from_utf8(&blob.content).map_err(|_| ToolFailure::NotText {
            kind: blob.media_type.clone(),
            detail: format!(
                "artifact {digest} ({}) is not valid UTF-8 text; this read-only server \
                 refuses binary content rather than truncating it silently",
                blob.media_type
            ),
        })?;
        let (content, truncated) = cap_bytes(text, max_bytes);
        Ok(json!({
            "digest": digest,
            "media_type": blob.media_type,
            "total_bytes": blob.content.len(),
            "content": content,
            "truncated": truncated,
        }))
    }

    pub(crate) async fn get_transcript(&self, args: &JsonObject) -> Result<Value, ToolFailure> {
        let request_id = required_str(args, "request_id")?;
        validate_uuid(request_id)?;
        let requested_lines = optional_usize(args, "tail_lines")?
            .unwrap_or(TRANSCRIPT_LINE_DEFAULT)
            .clamp(1, TRANSCRIPT_LINE_CEILING);
        let ids = vec![request_id.to_owned()];
        // The SHARED dashboard read path (SALSA-3-42), not a fork: the
        // links query, then the bounded, already-redacted tail.
        let links = dashboard::transcript::transcript_links(&self.pool, &ids).await?;
        let Some(stage_links) = links.get(request_id).filter(|links| !links.is_empty()) else {
            if self.store.show(request_id).await?.is_none() {
                return Err(ToolFailure::NotFound {
                    kind: "run",
                    detail: format!("no run exists for request {request_id}"),
                });
            }
            return Err(ToolFailure::NotFound {
                kind: "transcript",
                detail: format!("run {request_id} has no stage transcript"),
            });
        };
        let link = stage_links.last().expect("non-empty link set");
        let tail = dashboard::transcript::transcript_tail(&self.pool, request_id, &link.stage_id)
            .await?
            .ok_or_else(|| ToolFailure::NotFound {
                kind: "transcript",
                detail: format!("run {request_id} has no stage transcript"),
            })?;
        let window_chunks = tail.chunks.len();
        let text: String = tail
            .chunks
            .iter()
            .map(|(_, content)| content.as_str())
            .collect();
        let (tailed, lines_cut) = tail_lines(&text, requested_lines);
        let (bounded, bytes_cut) = cap_bytes(tailed, BYTE_CEILING);
        let window_cut = tail.total_chunks > i64::try_from(window_chunks).unwrap_or(i64::MAX);
        Ok(json!({
            "request_id": request_id,
            "stage_id": link.stage_id,
            "stage_name": tail.stage_name,
            "attempt": tail.attempt,
            "open": tail.open,
            "total_chunks": tail.total_chunks,
            "window_chunks": window_chunks,
            "text": bounded,
            "truncated": lines_cut || bytes_cut || window_cut,
        }))
    }

    pub(crate) async fn get_costs(&self, args: &JsonObject) -> Result<Value, ToolFailure> {
        let request_id = optional_str(args, "request_id")?;
        let utc_date = optional_str(args, "utc_date")?;
        if let Some(date) = utc_date {
            let shape_ok = date.len() == 10
                && date.bytes().enumerate().all(|(index, byte)| {
                    if index == 4 || index == 7 {
                        byte == b'-'
                    } else {
                        byte.is_ascii_digit()
                    }
                });
            if !shape_ok {
                return Err(ToolFailure::InvalidParams {
                    detail: "`utc_date` must have the shape YYYY-MM-DD".to_owned(),
                });
            }
        }
        let daily = self.daily_position(utc_date).await?;
        if let Some(request_id) = request_id {
            validate_uuid(request_id)?;
            let detail =
                self.store
                    .show(request_id)
                    .await?
                    .ok_or_else(|| ToolFailure::NotFound {
                        kind: "run",
                        detail: format!("no run exists for request {request_id}"),
                    })?;
            let stages: Vec<Value> = detail
                .events
                .iter()
                .filter_map(|event| match event {
                    TimelineEvent::Stage {
                        name,
                        spend: Some(spend),
                        ..
                    } => Some(json!({ "stage": name, "spend": spend })),
                    TimelineEvent::UnattributedStageSpend {
                        stage_id, spend, ..
                    } => Some(json!({ "stage": stage_id, "spend": spend })),
                    _ => None,
                })
                .collect();
            return Ok(json!({
                "request": {
                    "request_id": request_id,
                    "totals": detail.spend,
                    "stages": stages,
                },
                "daily": daily,
                "truncated": false,
            }));
        }
        let report = self.store.spend().await?;
        let total_groups = report.groups.len();
        let groups: Vec<Value> = report
            .groups
            .iter()
            .take(COST_GROUPS_CEILING)
            .map(|group| {
                json!({
                    "ticket_path": group.ticket_path,
                    "totals": group.totals,
                    "requests": group.requests,
                })
            })
            .collect();
        Ok(json!({
            "factory": {
                "total": report.total,
                "by_stage": report.stages,
                "by_model": report.models,
                "groups": groups,
                "total_groups": total_groups,
            },
            "daily": daily,
            "truncated": total_groups > COST_GROUPS_CEILING,
        }))
    }
}

/// The currently running (open operation) or most recently recorded
/// stage, presentation over the reused MAMBO-5-04 reads.
fn current_stage(facts: &[runs::StageFact], ops: &[runs::StageOperation]) -> Value {
    if let Some(open) = ops.iter().rev().find(|op| !op.completed) {
        return json!({
            "name": open.stage_name,
            "attempt": open.attempt,
            "open": true,
            "since": ts(&open.dispatched_at),
        });
    }
    if let Some(op) = ops.last() {
        return json!({
            "name": op.stage_name,
            "attempt": op.attempt,
            "open": false,
            "verdict": op.stage_verdict,
        });
    }
    match facts.last() {
        Some(fact) => json!({
            "name": fact.name,
            "attempt": fact.attempts,
            "open": false,
            "verdict": fact.verdict,
        }),
        None => Value::Null,
    }
}

/// Per-stage attempt counters against the frozen contract budgets, from
/// the same two durable sources the dashboard progress model reads.
fn stage_rollup(
    pipeline: &[&str],
    facts: &[runs::StageFact],
    ops: &[runs::StageOperation],
) -> Vec<Value> {
    pipeline
        .iter()
        .map(|stage| {
            let op_attempts = ops
                .iter()
                .filter(|op| op.stage_name == *stage)
                .map(|op| u64::try_from(op.attempt).unwrap_or(0))
                .max();
            let fact_attempts = facts
                .iter()
                .filter(|fact| fact.name == *stage)
                .map(|fact| fact.attempts)
                .max();
            // Operation rows are the single source where they exist
            // (MAMBO-5-04: facts never double-count attempts).
            let attempts = op_attempts.or(fact_attempts).unwrap_or(0);
            let open = ops
                .iter()
                .any(|op| op.stage_name == *stage && !op.completed);
            let verdict = ops
                .iter()
                .rev()
                .find(|op| op.stage_name == *stage && op.completed)
                .and_then(|op| op.stage_verdict.clone())
                .or_else(|| {
                    facts
                        .iter()
                        .rev()
                        .find(|fact| fact.name == *stage)
                        .map(|fact| fact.verdict.clone())
                });
            json!({
                "name": stage,
                "attempts": attempts,
                "attempt_budget": attempt_budget(stage),
                "open": open,
                "verdict": verdict,
            })
        })
        .collect()
}

/// One evidence record's bounded summary: a tolerant JSON walk (the
/// `runs` read-side convention — unreadable envelopes degrade, never
/// error).
fn summarize_record(record: &evidence::EvidenceRecord) -> Value {
    let envelope: Option<Value> = serde_json::from_slice(&record.envelope).ok();
    let field = |name: &str| -> Option<String> {
        envelope.as_ref()?.get(name)?.as_str().map(str::to_owned)
    };
    let outcome_status = envelope
        .as_ref()
        .and_then(|value| value.get("outcome")?.get("status")?.as_str())
        .map(str::to_owned);
    let last_stage = envelope
        .as_ref()
        .and_then(|value| {
            value
                .get("stages")?
                .as_array()?
                .last()?
                .get("name")?
                .as_str()
        })
        .map(str::to_owned);
    json!({
        "seq": record.seq,
        "record_hash": record.record_hash,
        "schema_version": field("schema_version"),
        "kind": field("request_type"),
        "outcome_status": outcome_status,
        "stage": last_stage,
        "created_at": field("created_at"),
        "envelope_bytes": record.envelope.len(),
    })
}

impl From<RunsError> for ToolFailure {
    fn from(error: RunsError) -> Self {
        Self::Unavailable {
            detail: error.to_string(),
        }
    }
}

impl From<sqlx::Error> for ToolFailure {
    fn from(error: sqlx::Error) -> Self {
        Self::Unavailable {
            detail: format!("database error: {error}"),
        }
    }
}

impl From<evidence::EvidenceError> for ToolFailure {
    fn from(error: evidence::EvidenceError) -> Self {
        Self::Unavailable {
            detail: format!("evidence read failed: {error}"),
        }
    }
}
