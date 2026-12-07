//! MAMBO-6-07 — the submission-time ticket-shape advisory, shared by
//! CLI `salsa plan` and the MCP `submit_work` verb so both surfaces
//! render byte-identical advice (enterprise gap #90).
//!
//! The classification itself lives in [`contracts::ticket_shape`] and
//! is pure; this module gathers the repository facts (which
//! `products/<name>` roots exist), renders the operator-facing lines,
//! and records the result as request measures in the factory-owned
//! `request_measures` table (migration
//! `salsa-cli/0002_request_measures.sql`) — the same "frozen envelope
//! schemas get a factory table, not a new envelope kind" posture as
//! `operator_action_records` (MAMBO-5-09), and the measure-string
//! precedent of `execution.budget_rearm.*` (MAMBO-6-03).
//!
//! Advisory only, by construction: callers compute and record the
//! advisory strictly after admission succeeds, and every failure in
//! this module is reported as a warning — never an admission error.

use std::collections::BTreeSet;
use std::path::Path;

use contracts::ticket_shape::{RepoShapeFacts, ShapeAssessment, classify_ticket_shape};

/// Measure key for the recommendation, e.g.
/// `intake.ticket_shape.recommendation=program-fleet`.
pub const RECOMMENDATION_MEASURE_KEY: &str = "intake.ticket_shape.recommendation";
/// Measure key for the fired signals, e.g.
/// `intake.ticket_shape.signals=greenfield-product:products/x` —
/// comma-separated `name:detail` tokens, or the literal `none`.
pub const SIGNALS_MEASURE_KEY: &str = "intake.ticket_shape.signals";

/// The computed advisory for one submitted ticket.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShapeAdvisory {
    pub assessment: ShapeAssessment,
}

impl ShapeAdvisory {
    /// The stable recommendation token (`single-pipeline` or
    /// `program-fleet`).
    #[must_use]
    pub const fn recommendation(&self) -> &'static str {
        self.assessment.recommendation.as_str()
    }

    /// The operator-facing render, one string per line. CLI `salsa
    /// plan` prints exactly these lines and MCP `submit_work` returns
    /// exactly these lines, so the two surfaces can never drift.
    #[must_use]
    pub fn lines(&self) -> Vec<String> {
        let mut lines = vec![format!(
            "ticket shape:  {} (advisory: the operator decides; admission was not affected)",
            self.recommendation()
        )];
        for signal in &self.assessment.signals {
            lines.push(format!(
                "  shape signal: {} — {}",
                signal.token(),
                signal.describe()
            ));
        }
        lines
    }

    /// The request measures to record, in the `key=value` grammar of
    /// the `execution.budget_rearm.*` precedent.
    #[must_use]
    pub fn measures(&self) -> Vec<String> {
        let signals = if self.assessment.signals.is_empty() {
            "none".to_owned()
        } else {
            self.assessment
                .signals
                .iter()
                .map(contracts::ticket_shape::ShapeSignal::token)
                .collect::<Vec<_>>()
                .join(",")
        };
        vec![
            format!("{RECOMMENDATION_MEASURE_KEY}={}", self.recommendation()),
            format!("{SIGNALS_MEASURE_KEY}={signals}"),
        ]
    }
}

/// Reads the ticket text and the repository's existing product roots,
/// then classifies. Pure classification over caller-local IO: nothing
/// here talks to intake, the database, or the network.
pub fn assess_ticket(repo_root: &Path, ticket_path: &Path) -> Result<ShapeAdvisory, String> {
    let ticket_text = std::fs::read_to_string(ticket_path)
        .map_err(|error| format!("could not read ticket '{}': {error}", ticket_path.display()))?;
    let facts = repo_shape_facts(repo_root);
    Ok(ShapeAdvisory {
        assessment: classify_ticket_shape(&ticket_text, &facts),
    })
}

/// The repository facts the classifier needs: every existing
/// `products/<name>` directory under the repository root. A repository
/// without a `products/` directory simply has no roots.
#[must_use]
pub fn repo_shape_facts(repo_root: &Path) -> RepoShapeFacts {
    let mut existing_product_roots = BTreeSet::new();
    if let Ok(entries) = std::fs::read_dir(repo_root.join("products")) {
        for entry in entries.flatten() {
            if entry.path().is_dir()
                && let Some(name) = entry.file_name().to_str()
            {
                existing_product_roots.insert(format!("products/{name}"));
            }
        }
    }
    RepoShapeFacts {
        existing_product_roots,
    }
}

/// Appends the advisory's measures to `request_measures`. Callers
/// treat any error as a warning: recording is observability, never an
/// admission gate.
pub async fn record_measures(
    pool: &sqlx::PgPool,
    request_id: &str,
    recorded_by: &str,
    advisory: &ShapeAdvisory,
) -> Result<(), String> {
    for measure in advisory.measures() {
        sqlx::query(
            "INSERT INTO request_measures (request_id, measure, recorded_by) \
             VALUES ($1::uuid, $2, $3)",
        )
        .bind(request_id)
        .bind(&measure)
        .bind(recorded_by)
        .execute(pool)
        .await
        .map_err(|error| format!("request-measure insert failed: {error}"))?;
    }
    Ok(())
}

/// [`record_measures`] over a fresh connection from `database_url`,
/// for the CLI path that holds no pool.
pub async fn record_measures_at(
    database_url: &str,
    request_id: &str,
    recorded_by: &str,
    advisory: &ShapeAdvisory,
) -> Result<(), String> {
    let pool = sqlx::PgPool::connect(database_url)
        .await
        .map_err(|error| format!("database connect failed: {error}"))?;
    let result = record_measures(&pool, request_id, recorded_by, advisory).await;
    pool.close().await;
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use contracts::ticket_shape::{ShapeRecommendation, ShapeSignal};

    fn fleet_advisory() -> ShapeAdvisory {
        ShapeAdvisory {
            assessment: ShapeAssessment {
                recommendation: ShapeRecommendation::ProgramFleet,
                signals: vec![
                    ShapeSignal::AcceptanceCriteriaCount { count: 10 },
                    ShapeSignal::GreenfieldProduct {
                        missing_root: "products/widget".to_owned(),
                    },
                ],
            },
        }
    }

    fn single_advisory() -> ShapeAdvisory {
        ShapeAdvisory {
            assessment: ShapeAssessment {
                recommendation: ShapeRecommendation::SinglePipeline,
                signals: Vec::new(),
            },
        }
    }

    #[test]
    fn lines_render_recommendation_then_one_line_per_signal() {
        let lines = fleet_advisory().lines();
        assert_eq!(lines.len(), 3);
        assert_eq!(
            lines[0],
            "ticket shape:  program-fleet (advisory: the operator decides; admission was not \
             affected)"
        );
        assert!(lines[1].starts_with("  shape signal: acceptance-criteria-count:10 — "));
        assert!(lines[2].starts_with("  shape signal: greenfield-product:products/widget — "));
    }

    #[test]
    fn measures_follow_the_key_value_grammar() {
        assert_eq!(
            fleet_advisory().measures(),
            vec![
                "intake.ticket_shape.recommendation=program-fleet".to_owned(),
                "intake.ticket_shape.signals=acceptance-criteria-count:10,greenfield-product:products/widget"
                    .to_owned(),
            ]
        );
    }

    #[test]
    fn no_fired_signals_record_the_literal_none() {
        let advisory = single_advisory();
        assert_eq!(advisory.lines().len(), 1);
        assert_eq!(
            advisory.measures(),
            vec![
                "intake.ticket_shape.recommendation=single-pipeline".to_owned(),
                "intake.ticket_shape.signals=none".to_owned(),
            ]
        );
    }

    #[test]
    fn repo_shape_facts_lists_only_product_directories() {
        let root = std::env::temp_dir().join(format!("shape-facts-{}", std::process::id()));
        let products = root.join("products");
        std::fs::create_dir_all(products.join("widget")).expect("create product dir");
        std::fs::write(products.join("notes.md"), "not a root").expect("write file");
        let facts = repo_shape_facts(&root);
        assert_eq!(
            facts.existing_product_roots,
            BTreeSet::from(["products/widget".to_owned()])
        );
        std::fs::remove_dir_all(&root).expect("cleanup");
        // No products/ directory at all: no roots, no error.
        assert!(
            repo_shape_facts(Path::new("/nonexistent"))
                .existing_product_roots
                .is_empty()
        );
    }
}
