//! Verified model-gateway facade budget-stop response mapping
//! (MAMBO-40175-03-F2).
//!
//! The facade emits a budget stop as HTTP `429 Too Many Requests` with a
//! `text/plain; charset=utf-8` body whose discriminator is the stable prefix
//! `budget enforcement stopped invocation: ` followed by the gateway's
//! `BudgetStop` variant name (for example `TurnCapExceeded`). The exact
//! shape was verified from `crates/model-gateway/src/facade.rs` and is
//! recorded in `docs/verified-facts/t3-facts.md` §3.2 and pinned by the
//! shared fixture `tests/fixtures/budget-stop.json`.
//!
//! This replaces the T1 placeholder heuristic (HTTP `402`, or any 4xx whose
//! JSON body carried a budget-marked `error.code`/`code` or
//! `budget_stop: true`), which did not recognize the verified facade shape.

/// HTTP status of the verified facade budget-stop response.
pub const BUDGET_STOP_STATUS: u16 = 429;

/// Stable body discriminator of the verified facade budget-stop response.
pub const BUDGET_STOP_BODY_PREFIX: &str = "budget enforcement stopped invocation: ";

/// Whether a non-2xx gateway response is the verified facade budget-stop
/// shape: HTTP 429 whose plain-text body starts with the verified
/// discriminator and names a budget-stop variant.
#[must_use]
pub fn is_budget_stop(status: u16, body: &str) -> bool {
    if status != BUDGET_STOP_STATUS {
        return false;
    }
    body.trim_end_matches(['\r', '\n'])
        .strip_prefix(BUDGET_STOP_BODY_PREFIX)
        .is_some_and(|stop| !stop.trim().is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    const BUDGET_STOP_FIXTURE: &str = include_str!("../tests/fixtures/budget-stop.json");

    fn fixture_field(name: &str) -> serde_json::Value {
        let fixture: serde_json::Value =
            serde_json::from_str(BUDGET_STOP_FIXTURE).expect("budget-stop fixture is valid JSON");
        fixture
            .get(name)
            .unwrap_or_else(|| panic!("fixture missing {name}"))
            .clone()
    }

    #[test]
    fn shared_fixture_is_the_verified_429_plain_text_shape() {
        let status = fixture_field("status")
            .as_u64()
            .expect("fixture status is numeric");
        assert_eq!(status, u64::from(BUDGET_STOP_STATUS));
        let content_type = fixture_field("content_type");
        assert_eq!(content_type, "text/plain; charset=utf-8");
        let body = fixture_field("body");
        let body = body.as_str().expect("fixture body is a string");
        assert!(body.starts_with(BUDGET_STOP_BODY_PREFIX));
        assert!(is_budget_stop(
            u16::try_from(status).expect("status fits u16"),
            body
        ));
    }

    #[test]
    fn maps_every_verified_budget_stop_body_and_rejects_neighbouring_shapes() {
        for body in [
            "budget enforcement stopped invocation: AdmissionRefused",
            "budget enforcement stopped invocation: TurnCapExceeded",
            "budget enforcement stopped invocation: DailyCeilingReached",
            "budget enforcement stopped invocation: WallTimeCapExceeded\n",
        ] {
            assert!(is_budget_stop(429, body), "must map: {body:?}");
        }
        for (status, body) in [
            (
                402,
                "budget enforcement stopped invocation: TurnCapExceeded",
            ),
            (
                500,
                "budget enforcement stopped invocation: TurnCapExceeded",
            ),
            (
                200,
                "budget enforcement stopped invocation: TurnCapExceeded",
            ),
            (429, "budget enforcement stopped invocation: "),
            (429, "rate limited"),
            (429, r#"{"error":{"code":"budget_stop"}}"#),
            (429, r#"{"budget_stop":true}"#),
        ] {
            assert!(
                !is_budget_stop(status, body),
                "must not map: {status} {body:?}"
            );
        }
    }
}
