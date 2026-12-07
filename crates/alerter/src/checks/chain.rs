//! Chain-integrity check: the direct `evidence::verify_chain` library
//! seam (discovery §2). Never shells out to `mambo verify-chain` and never
//! parses CLI output; the verification runs inside the library's own
//! `REPEATABLE READ READ ONLY` transaction.

use evidence::ChainVerification;
use serde_json::json;
use sqlx::PgPool;

use crate::state::Observation;

/// Runs the verification. The returned error string is unredacted — the
/// caller redacts before use.
///
/// # Errors
///
/// The formatted `EvidenceError` on connection or verification failure.
pub async fn run(pool: &PgPool) -> Result<ChainVerification, String> {
    evidence::verify_chain(pool)
        .await
        .map_err(|error| format!("chain verification failed: {error}"))
}

/// Derives the `chain_broken` observation from a successful verification.
#[must_use]
pub fn conditions(verification: &ChainVerification) -> Vec<(String, Observation)> {
    let observation = match verification {
        ChainVerification::Clean { .. } => Observation::Inactive,
        ChainVerification::Broken(chain_break) => Observation::Active(json!({
            "seq": chain_break.seq,
            "reason": chain_break.reason.as_str(),
        })),
    };
    vec![(crate::event::CHAIN_BROKEN.to_owned(), observation)]
}

#[cfg(test)]
mod tests {
    use super::*;
    use evidence::{ChainBreak, ChainBreakReason, ChainHead};

    #[test]
    fn clean_chain_is_inactive() {
        let verification = ChainVerification::Clean {
            records_checked: 42,
            chain_head: ChainHead {
                last_seq: 42,
                last_hash: "f".repeat(64),
            },
        };
        let conditions = conditions(&verification);
        assert_eq!(conditions.len(), 1);
        assert_eq!(conditions[0].0, crate::event::CHAIN_BROKEN);
        assert_eq!(conditions[0].1, Observation::Inactive);
    }

    #[test]
    fn broken_chain_is_active_with_seq_and_reason() {
        let verification = ChainVerification::Broken(ChainBreak {
            seq: 7,
            reason: ChainBreakReason::RecordHashMismatch,
        });
        let conditions = conditions(&verification);
        let Observation::Active(detail) = &conditions[0].1 else {
            panic!("expected active");
        };
        assert_eq!(detail["seq"], 7);
        assert_eq!(detail["reason"], "record_hash_mismatch");
    }
}
