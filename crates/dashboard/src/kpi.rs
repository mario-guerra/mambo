//! MAMBO-6-05 (gap #97 remedy 5) first-pass yield KPI — the share of
//! execution runs whose FIRST review verdict was `go`, computed from
//! `execution_operations` over all history.
//!
//! One SELECT-only query per index render on the dashboard's
//! session-read-only pool (the same `default_transaction_read_only`
//! posture as every other dashboard read), guarded by the same
//! `to_regclass` capability probe the other execution-plane reads use:
//! a schema predating SALSA-2-11's execution plane simply renders no
//! KPI. No new routes, no schema change.

use sqlx::{PgPool, Row};

/// Capability probe (transcript/stage precedent): schemas without the
/// execution plane lack `execution_operations`; the KPI absents itself.
const CAPABILITY_SQL: &str = "SELECT (pg_catalog.to_regclass('public.execution_operations') IS NOT NULL) \
     AS has_execution_operations";

/// The one KPI query: per execution run, the verdict of its first
/// completed review operation (lowest attempt — the verdict the run's
/// code stage earned before any fix loop), then the `go` share over all
/// history. Runs whose first review has not completed yet contribute
/// nothing; runs without a review stage are out of population.
const FIRST_PASS_YIELD_SQL: &str = "SELECT \
     COUNT(*) FILTER (WHERE first_verdict = 'go')::bigint AS go_count, \
     COUNT(*)::bigint AS first_reviews \
     FROM (SELECT DISTINCT ON (request_id) stage_verdict AS first_verdict \
           FROM execution_operations \
           WHERE stage_name = 'review' AND state = 'completed' \
           ORDER BY request_id ASC, attempt ASC) first_reviews";

/// The SQL-produced aggregate (never summed in Rust): how many execution
/// runs have a completed first review, and how many of those were `go`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct FirstPassYield {
    pub(crate) go_count: i64,
    pub(crate) first_reviews: i64,
}

impl FirstPassYield {
    /// MAMBO-8-01 KPI card: the bare percentage, rounded as the standing
    /// line rounds it. `-` for an empty population — never a fabricated
    /// figure.
    pub(crate) fn percent_text(&self) -> String {
        if self.first_reviews == 0 {
            return "-".to_owned();
        }
        #[allow(clippy::cast_precision_loss)]
        let percent = (self.go_count as f64 / self.first_reviews as f64) * 100.0;
        format!("{percent:.0}")
    }

    /// The population behind the figure, always stated.
    pub(crate) fn population_note(&self) -> String {
        format!(
            "{} of {} first reviews, all history",
            self.go_count, self.first_reviews
        )
    }
}

/// Fetches the all-history first-pass yield, or `None` when the connected
/// schema predates the execution plane (capability probe).
///
/// # Errors
///
/// Propagates connection/query failures.
pub(crate) async fn first_pass_yield(pool: &PgPool) -> Result<Option<FirstPassYield>, sqlx::Error> {
    let capability = sqlx::query(CAPABILITY_SQL).fetch_one(pool).await?;
    if !capability.try_get::<bool, _>("has_execution_operations")? {
        return Ok(None);
    }
    let row = sqlx::query(FIRST_PASS_YIELD_SQL).fetch_one(pool).await?;
    Ok(Some(FirstPassYield {
        go_count: row.try_get("go_count")?,
        first_reviews: row.try_get("first_reviews")?,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The query shape is the contract: first verdict per run = lowest
    /// completed review attempt, SELECT-only, whole-history (no run-id
    /// binding).
    #[test]
    fn yield_sql_takes_the_lowest_completed_review_attempt_per_run() {
        assert!(FIRST_PASS_YIELD_SQL.contains("DISTINCT ON (request_id)"));
        assert!(FIRST_PASS_YIELD_SQL.contains("stage_name = 'review'"));
        assert!(FIRST_PASS_YIELD_SQL.contains("state = 'completed'"));
        assert!(FIRST_PASS_YIELD_SQL.contains("ORDER BY request_id ASC, attempt ASC"));
        assert!(
            !FIRST_PASS_YIELD_SQL.contains('$'),
            "whole history, no binds"
        );
    }

    #[test]
    fn percent_renders_the_rounded_figure_with_its_population() {
        let kpi = FirstPassYield {
            go_count: 3,
            first_reviews: 39,
        };
        assert_eq!(kpi.percent_text(), "8");
        assert_eq!(kpi.population_note(), "3 of 39 first reviews, all history");
    }

    #[test]
    fn percent_renders_one_hundred_when_every_first_review_was_go() {
        let kpi = FirstPassYield {
            go_count: 2,
            first_reviews: 2,
        };
        assert_eq!(kpi.percent_text(), "100");
        assert_eq!(kpi.population_note(), "2 of 2 first reviews, all history");
    }

    #[test]
    fn percent_is_honest_about_an_empty_population() {
        let kpi = FirstPassYield {
            go_count: 0,
            first_reviews: 0,
        };
        assert_eq!(kpi.percent_text(), "-");
        assert_eq!(kpi.population_note(), "0 of 0 first reviews, all history");
    }
}
