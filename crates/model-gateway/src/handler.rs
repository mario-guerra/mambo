//! Shared facade handler response shapes for the lease-token gate and the
//! verified budget-stop refusal (MAMBO-40175-03-F2).
//!
//! The `/v1/chat/completions` audit found the route, lease-token
//! verification, identity gate, budget reservation, and `usage.cost`
//! attribution already wired. This module makes the two response shapes the
//! route emits binding across every facade surface so the gateway emitter
//! and the `mambo-agent` mapper cannot drift:
//!
//! - auth rejection: HTTP 401 with the existing facade bodies
//!   (`missing bearer token` for an absent/empty bearer token and
//!   `token is not registered` for an unknown, invalid, or revoked
//!   lease token);
//! - budget stop: the verified HTTP 429 plain-text body
//!   `budget enforcement stopped invocation: <BudgetStop Debug>`
//!   (recorded in `crates/mambo-agent/docs/verified-facts/t3-facts.md` §3.2
//!   and pinned by `crates/mambo-agent/tests/fixtures/budget-stop.json`).
//!
//! `serde`/`serde_json` are not permitted in this crate; the shape is plain
//! text and needs no serialization.

use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};

use crate::budget::BudgetStop;

/// Status of the facade's lease-token auth rejection (existing behavior).
pub const AUTH_REJECTION_STATUS: u16 = 401;

/// Body for an absent or empty `Authorization: Bearer` lease token.
pub const MISSING_BEARER_BODY: &str = "missing bearer token";

/// Body for an unknown, invalid, or revoked (expired) lease token.
pub const UNKNOWN_TOKEN_BODY: &str = "token is not registered";

/// Status of the verified facade budget-stop refusal: `429 Too Many Requests`.
pub const BUDGET_STOP_STATUS: u16 = 429;

/// Content type of the verified facade budget-stop refusal body.
pub const BUDGET_STOP_CONTENT_TYPE: &str = "text/plain; charset=utf-8";

/// Stable body discriminator of the verified facade budget-stop refusal.
/// The remainder of the body is the gateway's `BudgetStop` variant name
/// (for example `TurnCapExceeded`).
pub const BUDGET_STOP_BODY_PREFIX: &str = "budget enforcement stopped invocation: ";

/// The existing facade auth-rejection response: HTTP 401 with the frozen
/// plain-text body.
#[must_use]
pub fn auth_rejection(body: &'static str) -> Response {
    (StatusCode::UNAUTHORIZED, body).into_response()
}

/// The verified budget-stop refusal body:
/// `budget enforcement stopped invocation: <BudgetStop Debug>`.
#[must_use]
pub fn budget_stop_body(stop: &BudgetStop) -> String {
    format!("{BUDGET_STOP_BODY_PREFIX}{stop:?}")
}

/// The verified budget-stop refusal response: HTTP 429,
/// `Content-Type: text/plain; charset=utf-8`, and the discriminating body.
#[must_use]
pub fn budget_stop_response(stop: &BudgetStop) -> Response {
    (
        StatusCode::TOO_MANY_REQUESTS,
        [(header::CONTENT_TYPE, BUDGET_STOP_CONTENT_TYPE)],
        budget_stop_body(stop),
    )
        .into_response()
}

#[cfg(test)]
mod tests {
    use axum::body::to_bytes;

    use super::*;
    use crate::json::{self, Value};

    /// The shared fixture is the single binding source for the verified
    /// budget-stop response shape: both the gateway emitter (here) and the
    /// `mambo-agent` mapper (`crates/mambo-agent/tests/budget_stop_mapping.rs`)
    /// assert against this one file.
    const BUDGET_STOP_FIXTURE: &str =
        include_str!("../../mambo-agent/tests/fixtures/budget-stop.json");

    fn fixture() -> Value {
        json::parse(BUDGET_STOP_FIXTURE).expect("budget-stop fixture is valid JSON")
    }

    #[test]
    fn verified_budget_stop_fixture_matches_the_gateway_emitter() {
        let fixture = fixture();
        let status = fixture
            .get("status")
            .and_then(Value::as_u64)
            .expect("fixture carries the numeric status");
        assert_eq!(status, u64::from(BUDGET_STOP_STATUS));
        assert_eq!(
            fixture.get("content_type").and_then(Value::as_str),
            Some(BUDGET_STOP_CONTENT_TYPE)
        );
        let body = fixture
            .get("body")
            .and_then(Value::as_str)
            .expect("fixture carries the response body");
        assert_eq!(
            body,
            budget_stop_body(&BudgetStop::TurnCapExceeded),
            "the fixture pins the exact body the emitter produces"
        );
        assert!(body.starts_with(BUDGET_STOP_BODY_PREFIX));
    }

    #[tokio::test]
    async fn budget_stop_response_emits_the_verified_status_content_type_and_body() {
        let response = budget_stop_response(&BudgetStop::WallTimeCapExceeded);
        assert_eq!(response.status().as_u16(), BUDGET_STOP_STATUS);
        assert_eq!(
            response
                .headers()
                .get(header::CONTENT_TYPE)
                .and_then(|value| value.to_str().ok()),
            Some(BUDGET_STOP_CONTENT_TYPE)
        );
        let body = to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("response body bytes");
        assert_eq!(
            String::from_utf8(body.to_vec()).expect("UTF-8 body"),
            "budget enforcement stopped invocation: WallTimeCapExceeded"
        );
    }

    #[tokio::test]
    async fn auth_rejection_keeps_the_existing_status_and_bodies() {
        for (constant, expected) in [
            (MISSING_BEARER_BODY, "missing bearer token"),
            (UNKNOWN_TOKEN_BODY, "token is not registered"),
        ] {
            let response = auth_rejection(constant);
            assert_eq!(response.status().as_u16(), AUTH_REJECTION_STATUS);
            let body = to_bytes(response.into_body(), usize::MAX)
                .await
                .expect("response body bytes");
            assert_eq!(
                String::from_utf8(body.to_vec()).expect("UTF-8 body"),
                expected
            );
        }
    }
}
