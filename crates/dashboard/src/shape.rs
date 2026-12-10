//! MAMBO-6-07 — the read-only ticket-shape advisory on the run detail
//! page: the recommendation and fired signals that CLI/MCP submission
//! recorded as `intake.ticket_shape.*` request measures (gap #90).
//!
//! One SELECT-only read per detail render on the dashboard's
//! session-read-only pool, guarded by the same `to_regclass` capability
//! probe as the other optional surfaces: a schema without the
//! `request_measures` table (migration
//! `mambo-cli/0002_request_measures.sql`) simply renders no advisory,
//! as does a run with no recorded shape measures. Read-only by design:
//! the dashboard renders what submission recorded and offers no verb.

use sqlx::{PgPool, Row};

/// Capability probe: schemas predating MAMBO-6-07 lack
/// `request_measures`; the advisory absents itself.
const CAPABILITY_SQL: &str = "SELECT (pg_catalog.to_regclass('public.request_measures') IS NOT NULL) \
     AS has_request_measures";

/// All shape measures for one run, oldest first so a re-recorded
/// advisory (an idempotent resubmission) lets the newest value win.
const MEASURES_SQL: &str = "SELECT measure FROM request_measures \
     WHERE request_id = $1::uuid AND measure LIKE 'intake.ticket_shape.%' \
     ORDER BY recorded_at ASC, measure ASC";

/// The rendered advisory: the recommendation token and the fired
/// signal tokens (empty when submission recorded `signals=none`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ShapeAdvisoryView {
    pub(crate) recommendation: String,
    pub(crate) signals: Vec<String>,
}

impl ShapeAdvisoryView {
    /// MAMBO-8-01 D5: the recommendation token said in plain words, so
    /// the line reads as a sentence to the operator it serves. An
    /// unrecognized token is quoted verbatim rather than guessed at.
    pub(crate) fn plain_shape(&self) -> String {
        match self.recommendation.as_str() {
            "single-pipeline" => "a single pipeline".to_owned(),
            "program-fleet" => "a program — several pipelines run as a fleet".to_owned(),
            other => format!("the \"{other}\" shape"),
        }
    }
}

/// Fetches the run's recorded ticket-shape advisory, or `None` when the
/// schema lacks the table or the run has no shape measures.
///
/// # Errors
///
/// Propagates database errors; the caller renders its uniform
/// database-error page.
pub(crate) async fn ticket_shape(
    pool: &PgPool,
    request_id: &str,
) -> Result<Option<ShapeAdvisoryView>, sqlx::Error> {
    let capability = sqlx::query(CAPABILITY_SQL).fetch_one(pool).await?;
    if !capability.try_get::<bool, _>("has_request_measures")? {
        return Ok(None);
    }
    let rows = sqlx::query(MEASURES_SQL)
        .bind(request_id)
        .fetch_all(pool)
        .await?;
    let mut measures = Vec::with_capacity(rows.len());
    for row in &rows {
        measures.push(row.try_get::<String, _>("measure")?);
    }
    Ok(view_from_measures(&measures))
}

/// Folds the measure strings into the view: `None` without a recorded
/// recommendation; the `signals=none` sentinel renders no signal rows.
fn view_from_measures(measures: &[String]) -> Option<ShapeAdvisoryView> {
    let mut recommendation = None;
    let mut signals = Vec::new();
    for measure in measures {
        if let Some(value) = measure.strip_prefix("intake.ticket_shape.recommendation=") {
            recommendation = Some(value.to_owned());
        } else if let Some(value) = measure.strip_prefix("intake.ticket_shape.signals=") {
            signals = if value == "none" {
                Vec::new()
            } else {
                value.split(',').map(str::to_owned).collect()
            };
        }
    }
    recommendation.map(|recommendation| ShapeAdvisoryView {
        recommendation,
        signals,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn measures_fold_into_recommendation_and_signals() {
        let measures = vec![
            "intake.ticket_shape.recommendation=program-fleet".to_owned(),
            "intake.ticket_shape.signals=acceptance-criteria-count:10,greenfield-product:products/x"
                .to_owned(),
        ];
        let view = view_from_measures(&measures).expect("view");
        assert_eq!(view.recommendation, "program-fleet");
        assert_eq!(
            view.signals,
            vec![
                "acceptance-criteria-count:10".to_owned(),
                "greenfield-product:products/x".to_owned(),
            ]
        );
    }

    #[test]
    fn the_none_sentinel_renders_no_signals() {
        let measures = vec![
            "intake.ticket_shape.recommendation=single-pipeline".to_owned(),
            "intake.ticket_shape.signals=none".to_owned(),
        ];
        let view = view_from_measures(&measures).expect("view");
        assert_eq!(view.recommendation, "single-pipeline");
        assert!(view.signals.is_empty());
    }

    #[test]
    fn no_recommendation_measure_means_no_view() {
        assert_eq!(view_from_measures(&[]), None);
        assert_eq!(
            view_from_measures(&["intake.ticket_shape.signals=none".to_owned()]),
            None
        );
    }

    #[test]
    fn a_rerecorded_advisory_lets_the_newest_value_win() {
        let measures = vec![
            "intake.ticket_shape.recommendation=single-pipeline".to_owned(),
            "intake.ticket_shape.signals=none".to_owned(),
            "intake.ticket_shape.recommendation=program-fleet".to_owned(),
            "intake.ticket_shape.signals=subsystem-density:5".to_owned(),
        ];
        let view = view_from_measures(&measures).expect("view");
        assert_eq!(view.recommendation, "program-fleet");
        assert_eq!(view.signals, vec!["subsystem-density:5".to_owned()]);
    }

    /// MAMBO-8-01 D5: the recommendation token reads as plain English,
    /// and a token the dashboard does not know is quoted rather than
    /// guessed at.
    #[test]
    fn the_recommendation_is_said_in_plain_words() {
        let plain = |token: &str| {
            ShapeAdvisoryView {
                recommendation: token.to_owned(),
                signals: Vec::new(),
            }
            .plain_shape()
        };
        assert_eq!(plain("single-pipeline"), "a single pipeline");
        assert_eq!(
            plain("program-fleet"),
            "a program — several pipelines run as a fleet"
        );
        assert_eq!(plain("fan-out"), "the \"fan-out\" shape");
    }
}
